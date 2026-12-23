//! Workspaces （番線） and per-workspace layout （混在レイアウト).
//!
//! Each workspace owns a Smithay [`Space`]; only the current workspace's
//! space is rendered and receives pointer input, so windows on other
//! 番線 are neither drawn nor hit-tested. Each workspace also carries its
//! own [`LayoutMode`]:
//!
//! - `Floating` （普通）: free placement, drag move/resize as before.
//! - `Tiling` （編成）: windows split the output area with no gaps
//!   (see [`tile_rects`]). Drag move/resize requests are ignored while
//!   tiling; switch back to Floating to move windows freely.
//! - `Formation` （連結， 編成レイアウト）: windows are coupled in one
//!   horizontal row like cars of a train, each `formation_width_ratio`
//!   of the usable width and full height. When the row exceeds the
//!   output, it scrolls sideways to keep the focused car visible
//!   (see [`formation_rects`] / [`formation_scroll_for`]). New windows
//!   join the end of the formation; closing one closes the gap.
//! - `Fullscreen` （特急）: one window (the focused one when the mode was
//!   entered) fills the output with the xdg-shell fullscreen state set;
//!   the other windows on the workspace are unmapped (hidden).
//!
//! Floating geometry is remembered when leaving Floating mode, so
//! cycling back restores the previous position and size. Windows created
//! while tiling/fullscreen keep their tiled size as their initial
//! floating geometry.
//!
//! Motion （動き）: when animations are enabled (config `animations`
//! / `animation_ms`), 連結 scrolling eases to its target instead of
//! jumping, switching to this 番線 slides the windows in from the
//! side, and layout switches / window open-close interpolate window
//! *positions* (sizes apply immediately, so clients never see a
//! stream of resizes). See `crate::animation`. The compositor
//! advances tweens once per frame via [`Workspace::tick_animations`];
//! with animations off everything is exactly as before.
//!
//! Both xdg-shell (Wayland) and X11 (XWayland) windows live here as
//! Smithay [`Window`]s and share the layout logic; only the configure
//! mechanism differs (xdg configure vs. X11 configure). X11
//! override-redirect windows (menus, tooltips) are tracked separately:
//! they are mapped at the position the client asked for, are not
//! tiled/fullscreened, and never take keyboard focus from us.

use std::time::{Duration, Instant};

use smithay::{
    desktop::{Space, Window},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, Size},
    wayland::seat::WaylandFocus,
};

use crate::animation::Tween;
use crate::config::LayoutMode;

/// Position interpolation for one window (layout switch, open,
/// close): eases from the captured location to the layout target.
struct LocTween {
    window: Window,
    from: Point<i32, Logical>,
    to: Point<i32, Logical>,
    start: Instant,
    duration: Duration,
}

impl LocTween {
    fn value(&self, now: Instant) -> Point<i32, Logical> {
        let x = Tween::new(
            self.from.x as f64,
            self.to.x as f64,
            self.start,
            self.duration,
        );
        let y = Tween::new(
            self.from.y as f64,
            self.to.y as f64,
            self.start,
            self.duration,
        );
        (x.value(now).round() as i32, y.value(now).round() as i32).into()
    }

    fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) >= self.duration
    }
}

/// The wl_surface backing a window, if it has one yet. X11 windows
/// only get their wl_surface once XWayland associates the two, which
/// can lag behind the X11 map request, so this is an `Option` and
/// window identity everywhere else is the [`Window`] itself.
pub fn surface_of(window: &Window) -> Option<WlSurface> {
    window.wl_surface().map(|surface| surface.into_owned())
}

/// Whether a window is an X11 override-redirect window.
pub fn is_override_redirect(window: &Window) -> bool {
    window
        .x11_surface()
        .is_some_and(|surface| surface.is_override_redirect())
}

/// Split `area` into `count` gapless rectangles for tiling.
///
/// Windows are laid out in rows. The row/column counts follow the output
/// aspect: a wide output gets more columns, a tall output more rows.
/// Each row's width is split evenly among the windows in that row, so
/// there are never gaps even when the last row is short. Remainder
/// pixels go to the first rows/columns.
pub fn tile_rects(count: usize, area: Rectangle<i32, Logical>) -> Vec<Rectangle<i32, Logical>> {
    if count == 0 {
        return Vec::new();
    }
    let (rows, _cols) = grid_shape(count, area.size);
    // Distribute windows over rows as evenly as possible; earlier rows
    // get the remainder.
    let base = count / rows;
    let extra = count % rows;
    let mut rects = Vec::with_capacity(count);
    let mut y = area.loc.y;
    for row in 0..rows {
        let in_row = base + usize::from(row < extra);
        let height = split_len(area.size.h, rows, row);
        let mut x = area.loc.x;
        for col in 0..in_row {
            let width = split_len(area.size.w, in_row, col);
            rects.push(Rectangle::new((x, y).into(), (width, height).into()));
            x += width;
        }
        y += height;
    }
    rects
}

/// Width of one 連結 car: `ratio` of the usable width, at least 1px
/// and never wider than the area.
pub fn formation_car_width(area_width: i32, ratio: f64) -> i32 {
    let ratio = crate::config::clamp_formation_width_ratio(ratio);
    ((area_width as f64 * ratio).round() as i32).clamp(1, area_width.max(1))
}

/// Rectangles for 連結: `count` cars coupled left-to-right, each
/// `ratio` of the usable width and full height, shifted left by
/// `scroll` px. Cars may lie partly or fully off-screen; that is
/// the point of the scrolling row.
pub fn formation_rects(
    count: usize,
    area: Rectangle<i32, Logical>,
    ratio: f64,
    scroll: i32,
) -> Vec<Rectangle<i32, Logical>> {
    let car = formation_car_width(area.size.w, ratio);
    (0..count)
        .map(|i| {
            Rectangle::new(
                (area.loc.x + i as i32 * car - scroll, area.loc.y).into(),
                (car, area.size.h).into(),
            )
        })
        .collect()
}

/// Scroll offset that keeps car `index` fully visible, moving as
/// little as possible from `scroll`, clamped so the row never
/// scrolls past either end (no blank space when it fits).
pub fn formation_scroll_for(
    index: usize,
    count: usize,
    area_width: i32,
    ratio: f64,
    scroll: i32,
) -> i32 {
    let car = formation_car_width(area_width, ratio);
    let total = car * count as i32;
    let max_scroll = (total - area_width).max(0);
    let left = index as i32 * car;
    let right = left + car;
    let mut next = scroll;
    if left < next {
        next = left;
    } else if right > next + area_width {
        next = right - area_width;
    }
    next.clamp(0, max_scroll)
}

/// (rows, cols) for `count` windows in an area of `size`.
fn grid_shape(count: usize, size: Size<i32, Logical>) -> (usize, usize) {
    // Start from a square-ish grid, then bias by aspect ratio.
    let mut cols = (count as f64).sqrt().ceil() as usize;
    if size.w > size.h {
        // Wide: prefer columns (2 windows side by side, 3 = 2+1, ...).
        while cols * cols < count {
            cols += 1;
        }
    } else if size.h > size.w {
        // Tall: prefer rows.
        cols = ((count as f64).sqrt()).floor() as usize;
        if cols == 0 {
            cols = 1;
        }
    }
    let rows = count.div_ceil(cols);
    (rows, cols)
}

/// Length of segment `index` when `total` is split into `parts`,
/// distributing the remainder over the first segments.
fn split_len(total: i32, parts: usize, index: usize) -> i32 {
    let parts = parts as i32;
    let base = total / parts;
    let remainder = total % parts;
    base + i32::from((index as i32) < remainder)
}

pub struct Workspace {
    pub space: Space<Window>,
    pub layout: LayoutMode,
    /// Usable area for tiling/fullscreen: the output geometry minus
    /// layer-shell exclusive zones (e.g. the 発車標バー）. Set by the
    /// compositor; `None` until an output exists.
    area: Option<Rectangle<i32, Logical>>,
    /// All windows belonging to this workspace, in arrival order
    /// (号車順）. Includes windows hidden by fullscreen mode.
    pub windows: Vec<Window>,
    /// X11 override-redirect windows (menus/tooltips) belonging to
    /// this workspace. Mapped in `space` above managed windows, but
    /// excluded from layout, focus and the occupied indicator.
    pub override_redirect: Vec<Window>,
    /// Last focused window on this workspace, restored on 転線 (switch).
    pub last_focused: Option<Window>,
    /// Window shown in fullscreen mode.
    fullscreen_target: Option<Window>,
    /// Floating geometry remembered when leaving Floating mode.
    saved_geometry: Vec<(Window, Rectangle<i32, Logical>)>,
    /// Set when returning to Floating so saved geometry is re-applied
    /// (position *and* size) instead of only mapping hidden windows.
    restore_floating: bool,
    /// 連結 car width ratio (config `formation_width_ratio`).
    formation_ratio: f64,
    /// 連結 horizontal scroll offset in px (the target; the
    /// displayed offset eases towards it when animating).
    formation_scroll: i32,
    /// Index of the car the scroll follows (focused / newest).
    formation_focus: usize,
    /// Config `animations`: animate scroll / slide / positions.
    animations: bool,
    /// Config `animation_ms`: tween duration (0 = instant).
    animation_ms: u32,
    /// Displayed 連結 scroll offset (eases to `formation_scroll`).
    scroll_display: f64,
    scroll_tween: Option<Tween>,
    /// 転線 slide-in offset in px (eases to 0), added to every
    /// managed window's displayed x.
    slide_display: f64,
    slide_tween: Option<Tween>,
    /// Per-window position interpolation in flight.
    loc_tweens: Vec<LocTween>,
    /// Layout target location per managed window (without slide /
    /// scroll-display offsets), recorded by `apply_layout` so
    /// `tick_animations` can reposition without re-arranging.
    target_locs: Vec<(Window, Point<i32, Logical>)>,
}

impl Workspace {
    pub fn new(layout: LayoutMode) -> Self {
        Self {
            space: Space::default(),
            layout,
            area: None,
            windows: Vec::new(),
            override_redirect: Vec::new(),
            last_focused: None,
            fullscreen_target: None,
            saved_geometry: Vec::new(),
            restore_floating: false,
            formation_ratio: crate::config::DEFAULT_FORMATION_WIDTH_RATIO,
            formation_scroll: 0,
            formation_focus: 0,
            animations: true,
            animation_ms: crate::config::DEFAULT_ANIMATION_MS,
            scroll_display: 0.0,
            scroll_tween: None,
            slide_display: 0.0,
            slide_tween: None,
            loc_tweens: Vec::new(),
            target_locs: Vec::new(),
        }
    }

    /// Whether a managed window with this wl_surface is here.
    pub fn contains_surface(&self, surface: &WlSurface) -> bool {
        self.window_by_surface(surface).is_some()
    }

    /// Managed window by wl_surface (xdg toplevels and associated
    /// X11 windows).
    pub fn window_by_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.windows
            .iter()
            .find(|w| surface_of(w).as_ref() == Some(surface))
            .cloned()
    }

    /// Any window here (managed or override-redirect) by wl_surface.
    /// Used for commits, which arrive for both kinds.
    pub fn any_window_by_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.window_by_surface(surface).or_else(|| {
            self.override_redirect
                .iter()
                .find(|w| surface_of(w).as_ref() == Some(surface))
                .cloned()
        })
    }

    /// Managed window by its X11 surface.
    pub fn window_by_x11(&self, surface: &smithay::xwayland::X11Surface) -> Option<Window> {
        self.windows
            .iter()
            .find(|w| w.x11_surface() == Some(surface))
            .cloned()
    }

    /// Override-redirect window by its X11 surface.
    pub fn override_redirect_by_x11(
        &self,
        surface: &smithay::xwayland::X11Surface,
    ) -> Option<Window> {
        self.override_redirect
            .iter()
            .find(|w| w.x11_surface() == Some(surface))
            .cloned()
    }

    pub fn contains_window(&self, window: &Window) -> bool {
        self.windows.contains(window)
    }

    /// Topmost managed window currently mapped in the space
    /// (override-redirect windows never count as focus targets).
    pub fn topmost_visible_window(&self) -> Option<Window> {
        self.space
            .elements()
            .rev()
            .find(|w| self.windows.contains(w))
            .cloned()
    }

    fn output_geometry(&self) -> Option<Rectangle<i32, Logical>> {
        if let Some(area) = self.area {
            return Some(area);
        }
        let output = self.space.outputs().next()?;
        self.space.output_geometry(output)
    }

    /// Set the usable area (output minus exclusive zones) and
    /// re-arrange if it changed.
    pub fn set_area(&mut self, area: Rectangle<i32, Logical>) {
        if self.area != Some(area) {
            self.area = Some(area);
            // A resize invalidates in-flight motion; snap to the
            // new geometry instead of easing across it.
            self.loc_tweens.clear();
            self.slide_tween = None;
            self.slide_display = 0.0;
            self.apply_layout();
            self.scroll_tween = None;
            self.scroll_display = self.formation_scroll as f64;
            self.reposition();
        }
    }

    pub fn area(&self) -> Option<Rectangle<i32, Logical>> {
        self.area
    }

    pub fn set_formation_ratio(&mut self, ratio: f64) {
        self.formation_ratio = crate::config::clamp_formation_width_ratio(ratio);
    }

    /// Config `animations` / `animation_ms`, set once at startup.
    pub fn set_animations(&mut self, enabled: bool, animation_ms: u32) {
        self.animations = enabled;
        self.animation_ms = crate::config::clamp_animation_ms(animation_ms);
    }

    /// Tween duration, or `None` when motion is instant
    /// (animations off or `animation_ms = 0`).
    fn anim_duration(&self) -> Option<Duration> {
        (self.animations && self.animation_ms > 0)
            .then(|| Duration::from_millis(self.animation_ms as u64))
    }

    /// Whether any tween is in flight.
    pub fn animating(&self) -> bool {
        self.scroll_tween.is_some() || self.slide_tween.is_some() || !self.loc_tweens.is_empty()
    }

    /// Displayed location for a window whose layout target is
    /// `target`: position tween if one is running, else the target
    /// shifted by the not-yet-settled 連結 scroll, plus the 転線
    /// slide offset either way.
    fn displayed_loc(
        &self,
        window: &Window,
        target: Point<i32, Logical>,
        now: Instant,
    ) -> Point<i32, Logical> {
        let base = match self.loc_tweens.iter().find(|t| &t.window == window) {
            Some(tween) => tween.value(now),
            None if self.layout == LayoutMode::Formation => {
                let delta = self.formation_scroll as f64 - self.scroll_display;
                (target.x + delta.round() as i32, target.y).into()
            }
            None => target,
        };
        (base.x + self.slide_display.round() as i32, base.y).into()
    }

    /// Record `target` as the window's layout location and map it
    /// at its displayed (possibly mid-animation) location.
    fn map_displayed(&mut self, window: &Window, target: Point<i32, Logical>) {
        if let Some(entry) = self.target_locs.iter_mut().find(|(w, _)| w == window) {
            entry.1 = target;
        } else {
            self.target_locs.push((window.clone(), target));
        }
        let loc = self.displayed_loc(window, target, Instant::now());
        self.space.map_element(window.clone(), loc, false);
    }

    /// Re-map every managed window at its current displayed
    /// location. Only mapped windows move; hidden （特急） windows
    /// stay hidden. Override-redirect windows are not touched.
    fn reposition(&mut self) {
        let now = Instant::now();
        let targets = self.target_locs.clone();
        for (window, target) in targets {
            if self.space.element_location(&window).is_some() {
                let loc = self.displayed_loc(&window, target, now);
                self.space.map_element(window, loc, false);
            }
        }
        // Keep X11 menus/tooltips above the moved windows.
        let ors: Vec<_> = self
            .override_redirect
            .iter()
            .filter_map(|w| self.space.element_location(w).map(|loc| (w.clone(), loc)))
            .collect();
        for (window, loc) in ors {
            self.space.map_element(window, loc, true);
        }
    }

    /// Advance all tweens to `now`, repositioning windows while
    /// anything moves. Returns true while an animation is still
    /// in flight. Called once per frame by the compositor; a
    /// no-op (and no repositioning) when nothing is animating,
    /// so idle frames cost nothing here.
    pub fn tick_animations(&mut self, now: Instant) -> bool {
        if !self.animating() {
            return false;
        }
        if let Some(tween) = self.scroll_tween {
            self.scroll_display = tween.value(now);
            if tween.done(now) {
                self.scroll_display = tween.target();
                self.scroll_tween = None;
            }
        }
        if let Some(tween) = self.slide_tween {
            self.slide_display = tween.value(now);
            if tween.done(now) {
                self.slide_display = 0.0;
                self.slide_tween = None;
            }
        }
        self.loc_tweens.retain(|tween| !tween.done(now));
        self.reposition();
        self.animating()
    }

    /// 転線 slide-in: windows arrive from the side the train is
    /// heading to (`direction` +1 = higher 番線， in from the
    /// right; -1 = in from the left) and settle into place.
    /// Call before `apply_layout` on switch so the first frame
    /// already carries the offset.
    pub fn start_slide(&mut self, direction: i32) {
        let Some(duration) = self.anim_duration() else {
            return;
        };
        let Some(area) = self.output_geometry() else {
            return;
        };
        let from = direction.signum() as f64 * area.size.w as f64 * 0.35;
        if from == 0.0 {
            return;
        }
        self.slide_display = from;
        self.slide_tween = Some(Tween::new(from, 0.0, Instant::now(), duration));
    }

    /// Capture displayed locations, for position interpolation
    /// across a layout change / open / close.
    fn capture_locs(&self) -> Vec<(Window, Point<i32, Logical>)> {
        self.windows
            .iter()
            .filter_map(|w| self.space.element_location(w).map(|loc| (w.clone(), loc)))
            .collect()
    }

    /// Start position tweens from `before` locations to the
    /// current layout targets. Windows without a captured
    /// location (newly shown) arrive from `arrival_offset` away
    /// from their target. No-op when animations are off.
    fn animate_from(
        &mut self,
        before: &[(Window, Point<i32, Logical>)],
        arrival_offset: Point<i32, Logical>,
    ) {
        let Some(duration) = self.anim_duration() else {
            return;
        };
        let now = Instant::now();
        let targets = self.target_locs.clone();
        for (window, target) in targets {
            if self.space.element_location(&window).is_none() {
                continue; // hidden （特急）: nothing to slide
            }
            let from = before
                .iter()
                .find(|(w, _)| *w == window)
                .map(|(_, loc)| *loc)
                .unwrap_or_else(|| {
                    (target.x + arrival_offset.x, target.y + arrival_offset.y).into()
                });
            // `from` was a displayed location; strip the slide
            // offset so displayed_loc does not add it twice.
            let from = (from.x - self.slide_display.round() as i32, from.y).into();
            self.loc_tweens.retain(|t| t.window != window);
            if from != target {
                self.loc_tweens.push(LocTween {
                    window,
                    from,
                    to: target,
                    start: now,
                    duration,
                });
            }
        }
        self.reposition();
    }

    /// Scroll 連結 so `window`'s car is fully visible and re-arrange.
    /// No-op in other layouts.
    pub fn ensure_visible(&mut self, window: &Window) {
        if self.layout != LayoutMode::Formation {
            return;
        }
        if let Some(index) = self.windows.iter().position(|w| w == window) {
            self.formation_focus = index;
            self.apply_layout();
        }
    }

    fn saved(&self, window: &Window) -> Option<Rectangle<i32, Logical>> {
        self.saved_geometry
            .iter()
            .find(|(w, _)| w == window)
            .map(|(_, geo)| *geo)
    }

    pub fn set_saved_geometry(&mut self, window: Window, geo: Rectangle<i32, Logical>) {
        if let Some(entry) = self.saved_geometry.iter_mut().find(|(w, _)| *w == window) {
            entry.1 = geo;
        } else {
            self.saved_geometry.push((window, geo));
        }
    }

    pub fn take_saved_geometry(&mut self, window: &Window) -> Option<Rectangle<i32, Logical>> {
        let pos = self.saved_geometry.iter().position(|(w, _)| w == window)?;
        Some(self.saved_geometry.remove(pos).1)
    }

    /// Remember the current floating geometry of every mapped window.
    fn save_floating_geometry(&mut self) {
        let geos: Vec<_> = self
            .windows
            .iter()
            .filter_map(|window| {
                let loc = self.space.element_location(window)?;
                let size = window.geometry().size;
                if size.w <= 0 || size.h <= 0 {
                    return None; // not committed yet; nothing to remember
                }
                Some((window.clone(), Rectangle::new(loc, size)))
            })
            .collect();
        for (window, geo) in geos {
            self.set_saved_geometry(window, geo);
        }
    }

    /// Add a window to this workspace and arrange. In fullscreen mode
    /// the new window becomes the fullscreen target so it is visible.
    pub fn add_window(&mut self, window: Window) {
        let before = self.capture_locs();
        if self.layout == LayoutMode::Fullscreen {
            self.fullscreen_target = Some(window.clone());
        }
        self.windows.push(window);
        // 連結: the new car joins the end and scrolls into view
        // (the scroll itself eases when animations are on).
        self.formation_focus = self.windows.len() - 1;
        self.apply_layout();
        if self.layout != LayoutMode::Formation {
            // Existing windows glide to their new slots; the new
            // one arrives from the right, like a train pulling in.
            self.animate_from(&before, (64, 0).into());
        }
    }

    /// Map an X11 override-redirect window at the position the client
    /// requested. It stays above managed windows and is not laid out.
    pub fn add_override_redirect(
        &mut self,
        window: Window,
        loc: smithay::utils::Point<i32, Logical>,
    ) {
        if !self.override_redirect.contains(&window) {
            self.override_redirect.push(window.clone());
        }
        self.space.map_element(window, loc, true);
    }

    /// Remove an override-redirect window (unmapped or destroyed).
    pub fn remove_override_redirect(&mut self, window: &Window) {
        self.override_redirect.retain(|w| w != window);
        self.space.unmap_elem(window);
    }

    /// Remove a window (moved to another 番線 or destroyed).
    pub fn remove_window(&mut self, window: &Window) -> Option<Window> {
        let before = self.capture_locs();
        let pos = self.windows.iter().position(|w| w == window)?;
        let window = self.windows.remove(pos);
        self.space.unmap_elem(&window);
        if self.last_focused.as_ref() == Some(&window) {
            self.last_focused = None;
        }
        if self.fullscreen_target.as_ref() == Some(&window) {
            self.fullscreen_target = None;
        }
        self.saved_geometry.retain(|(w, _)| w != &window);
        self.loc_tweens.retain(|t| t.window != window);
        self.target_locs.retain(|(w, _)| w != &window);
        // 連結: remaining cars close the gap (apply_layout clamps
        // the scroll); keep the followed index in range.
        self.formation_focus = self
            .formation_focus
            .min(self.windows.len().saturating_sub(1));
        self.apply_layout();
        if self.layout != LayoutMode::Formation {
            // Remaining windows glide together to close the gap.
            // (連結 closes its gap via the eased scroll instead.)
            self.animate_from(&before, (0, 0).into());
        }
        Some(window)
    }

    /// Drop destroyed windows. Returns true if anything was removed.
    pub fn retain_alive(&mut self) -> bool {
        use smithay::utils::IsAlive;
        let before = self.windows.len();
        let dead: Vec<Window> = self
            .windows
            .iter()
            .filter(|w| !w.alive())
            .cloned()
            .collect();
        let dead_or: Vec<Window> = self
            .override_redirect
            .iter()
            .filter(|w| !w.alive())
            .cloned()
            .collect();
        for window in &dead_or {
            self.remove_override_redirect(window);
        }
        if dead.is_empty() {
            return false;
        }
        for window in &dead {
            self.remove_window(window);
        }
        self.windows.len() != before
    }

    pub fn set_fullscreen_target(&mut self, window: Window) {
        self.fullscreen_target = Some(window);
    }

    pub fn fullscreen_target(&self) -> Option<&Window> {
        self.fullscreen_target.as_ref()
    }

    /// Switch layout mode, remembering floating geometry on the way out
    /// of Floating and restoring it on the way back.
    pub fn set_layout(&mut self, layout: LayoutMode) {
        if self.layout == layout {
            return;
        }
        let before = self.capture_locs();
        if self.layout == LayoutMode::Floating {
            self.save_floating_geometry();
        }
        if layout == LayoutMode::Floating {
            self.restore_floating = true;
        }
        self.layout = layout;
        self.apply_layout();
        if layout == LayoutMode::Formation {
            // Position tweens carry the motion into 連結， so the
            // scroll itself starts settled (later focus scrolls
            // still ease).
            self.scroll_tween = None;
            self.scroll_display = self.formation_scroll as f64;
        }
        // Windows glide from where they were to their new slots;
        // newly shown ones （特急から戻った車両など) rise into place.
        self.animate_from(&before, (0, 48).into());
    }

    /// Arrange windows according to the current layout mode.
    /// Safe to call repeatedly (window open/close, output resize, ...).
    pub fn apply_layout(&mut self) {
        let Some(area) = self.output_geometry() else {
            // No output yet (backend not initialized); windows are
            // mapped plainly and arranged once an output exists.
            for window in &self.windows {
                if self.space.element_location(window).is_none() {
                    self.space.map_element(window.clone(), (0, 0), false);
                }
            }
            return;
        };
        match self.layout {
            LayoutMode::Floating => self.apply_floating(),
            LayoutMode::Tiling => {
                let rects = tile_rects(self.windows.len(), area);
                for (window, rect) in self.windows.clone().iter().zip(rects) {
                    self.map_displayed(window, rect.loc);
                    configure(window, Some(rect), false, true);
                }
            }
            LayoutMode::Formation => {
                let target_scroll = formation_scroll_for(
                    self.formation_focus
                        .min(self.windows.len().saturating_sub(1)),
                    self.windows.len(),
                    area.size.w,
                    self.formation_ratio,
                    self.formation_scroll,
                );
                if target_scroll != self.formation_scroll {
                    // Ease the row to the new scroll offset; a
                    // retarget mid-flight continues from wherever
                    // the row currently is.
                    match self.anim_duration() {
                        Some(duration) => {
                            self.scroll_tween = Some(Tween::new(
                                self.scroll_display,
                                target_scroll as f64,
                                Instant::now(),
                                duration,
                            ));
                        }
                        None => {
                            self.scroll_tween = None;
                            self.scroll_display = target_scroll as f64;
                        }
                    }
                    self.formation_scroll = target_scroll;
                }
                let rects = formation_rects(
                    self.windows.len(),
                    area,
                    self.formation_ratio,
                    self.formation_scroll,
                );
                for (window, rect) in self.windows.clone().iter().zip(rects) {
                    self.map_displayed(window, rect.loc);
                    configure(window, Some(rect), false, true);
                }
            }
            LayoutMode::Fullscreen => {
                let target = self
                    .fullscreen_target
                    .clone()
                    .filter(|w| self.windows.contains(w))
                    .or_else(|| self.windows.last().cloned());
                self.fullscreen_target = target.clone();
                for window in &self.windows.clone() {
                    if Some(window) == target.as_ref() {
                        self.map_displayed(window, area.loc);
                        configure(window, Some(area), true, false);
                    } else {
                        self.space.unmap_elem(window);
                        self.target_locs.retain(|(w, _)| w != window);
                        self.loc_tweens.retain(|t| &t.window != window);
                        configure(window, None, false, false);
                    }
                }
            }
        }
        // Override-redirect windows (X11 menus/tooltips) always stay
        // on top of managed windows at their client-chosen position.
        let ors: Vec<_> = self
            .override_redirect
            .iter()
            .filter_map(|w| self.space.element_location(w).map(|loc| (w.clone(), loc)))
            .collect();
        for (window, loc) in ors {
            self.space.map_element(window, loc, true);
        }
    }

    fn apply_floating(&mut self) {
        let restore = std::mem::take(&mut self.restore_floating);
        for window in &self.windows.clone() {
            let mapped_loc = self.space.element_location(window);
            if restore {
                // Coming back from tiling/fullscreen: restore the
                // remembered position and size.
                let geo = self.saved(window).unwrap_or_else(|| {
                    Rectangle::new(mapped_loc.unwrap_or_default(), window.geometry().size)
                });
                self.map_displayed(window, geo.loc);
                configure(window, Some(geo), false, false);
            } else if mapped_loc.is_none() {
                // New or previously hidden window: place at its saved
                // position if it has one, else at the usable-area
                // origin. Wayland clients choose their own size; X11
                // windows are configured explicitly (keeping the size
                // they asked for) so the X server agrees with where
                // we mapped them.
                let saved = self.saved(window);
                let loc = saved
                    .map(|g| g.loc)
                    .unwrap_or_else(|| self.area.map(|a| a.loc).unwrap_or_default());
                self.map_displayed(window, loc);
                let rect = match saved {
                    Some(geo) => Some(geo),
                    None if window.x11_surface().is_some() => {
                        let size = window.geometry().size;
                        (size.w > 0 && size.h > 0).then(|| Rectangle::new(loc, size))
                    }
                    None => None,
                };
                configure(window, rect, false, false);
            } else {
                // Already placed: only clear tiling/fullscreen
                // states. Refresh the recorded target (the user
                // may have dragged it) without moving it: the
                // target is the displayed location minus any
                // slide offset still settling.
                let target = (
                    mapped_loc.unwrap().x - self.slide_display.round() as i32,
                    mapped_loc.unwrap().y,
                )
                    .into();
                if let Some(entry) = self.target_locs.iter_mut().find(|(w, _)| w == window) {
                    entry.1 = target;
                } else {
                    self.target_locs.push((window.clone(), target));
                }
                configure(window, None, false, false);
            }
        }
    }
}

/// Apply geometry + fullscreen/tiled states to a window, whichever
/// protocol it speaks. `rect: None` leaves the size to the client
/// (only meaningful for xdg-shell; X11 windows keep their last
/// configure). Errors from X11 configure (window already gone) are
/// ignored — the window is on its way out anyway.
fn configure(
    window: &Window,
    rect: Option<Rectangle<i32, Logical>>,
    fullscreen: bool,
    tiled: bool,
) {
    if let Some(toplevel) = window.toplevel() {
        toplevel.with_pending_state(|state| {
            if let Some(rect) = rect {
                state.size = Some(rect.size);
            }
            if fullscreen {
                state.states.set(xdg_toplevel::State::Fullscreen);
            } else {
                state.states.unset(xdg_toplevel::State::Fullscreen);
            }
            for edge in [
                xdg_toplevel::State::TiledLeft,
                xdg_toplevel::State::TiledRight,
                xdg_toplevel::State::TiledTop,
                xdg_toplevel::State::TiledBottom,
            ] {
                if tiled {
                    state.states.set(edge);
                } else {
                    state.states.unset(edge);
                }
            }
        });
        toplevel.send_pending_configure();
    } else if let Some(x11) = window.x11_surface() {
        if x11.is_fullscreen() != fullscreen {
            let _ = x11.set_fullscreen(fullscreen);
        }
        if let Some(rect) = rect
            && x11.last_configure() != rect
        {
            let _ = x11.configure(rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(w: i32, h: i32) -> Rectangle<i32, Logical> {
        Rectangle::new((0, 0).into(), (w, h).into())
    }

    fn assert_gapless(rects: &[Rectangle<i32, Logical>], area: Rectangle<i32, Logical>) {
        let covered: i64 = rects
            .iter()
            .map(|r| r.size.w as i64 * r.size.h as i64)
            .sum();
        assert_eq!(covered, area.size.w as i64 * area.size.h as i64);
        for r in rects {
            assert!(r.loc.x >= area.loc.x && r.loc.y >= area.loc.y);
            assert!(r.loc.x + r.size.w <= area.loc.x + area.size.w);
            assert!(r.loc.y + r.size.h <= area.loc.y + area.size.h);
            assert!(r.size.w > 0 && r.size.h > 0);
        }
        // No overlaps.
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert!(a.intersection(*b).is_none(), "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn tile_zero_and_one() {
        assert!(tile_rects(0, area(1280, 720)).is_empty());
        assert_eq!(tile_rects(1, area(1280, 720)), vec![area(1280, 720)]);
    }

    #[test]
    fn tile_two_side_by_side_on_wide_output() {
        let rects = tile_rects(2, area(1280, 720));
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0], Rectangle::new((0, 0).into(), (640, 720).into()));
        assert_eq!(rects[1], Rectangle::new((640, 0).into(), (640, 720).into()));
    }

    #[test]
    fn tile_two_stacked_on_tall_output() {
        let rects = tile_rects(2, area(720, 1280));
        assert_eq!(rects[0], Rectangle::new((0, 0).into(), (720, 640).into()));
        assert_eq!(rects[1], Rectangle::new((0, 640).into(), (720, 640).into()));
    }

    #[test]
    fn tile_is_gapless_for_many_counts() {
        for count in 1..=16 {
            for (w, h) in [
                (1280, 720),
                (1920, 1080),
                (720, 1280),
                (1000, 1000),
                (1365, 767),
            ] {
                let a = area(w, h);
                let rects = tile_rects(count, a);
                assert_eq!(rects.len(), count);
                assert_gapless(&rects, a);
            }
        }
    }

    #[test]
    fn formation_couples_cars_in_a_row() {
        let rects = formation_rects(3, area(1280, 720), 0.5, 0);
        assert_eq!(rects[0], Rectangle::new((0, 0).into(), (640, 720).into()));
        assert_eq!(rects[1].loc.x, 640);
        assert_eq!(rects[2].loc.x, 1280); // off-screen until scrolled
        let scrolled = formation_rects(3, area(1280, 720), 0.5, 640);
        assert_eq!(scrolled[2].loc.x, 640);
        assert_eq!(formation_car_width(1000, 9.0), 1000);
        assert_eq!(formation_car_width(1000, 0.0), 200);
    }

    #[test]
    fn formation_scroll_follows_focus_and_clamps() {
        // 4 cars of 640 in 1280: max scroll 1280.
        assert_eq!(formation_scroll_for(0, 4, 1280, 0.5, 1280), 0);
        assert_eq!(formation_scroll_for(3, 4, 1280, 0.5, 0), 1280);
        // Already visible: no movement.
        assert_eq!(formation_scroll_for(1, 4, 1280, 0.5, 0), 0);
        assert_eq!(formation_scroll_for(2, 4, 1280, 0.5, 640), 640);
        // Row fits: never scrolls.
        assert_eq!(formation_scroll_for(1, 2, 1280, 0.5, 500), 0);
        // Closing cars clamps a stale scroll.
        assert_eq!(formation_scroll_for(1, 2, 1280, 0.5, 1280), 0);
    }

    #[test]
    fn slide_animation_settles_and_can_be_disabled() {
        let mut ws = Workspace::new(LayoutMode::Floating);
        ws.set_area(area(1280, 720));
        assert!(!ws.animating());
        // Idle tick is a no-op.
        assert!(!ws.tick_animations(Instant::now()));

        ws.start_slide(1);
        assert!(ws.animating());
        assert!(ws.slide_display > 0.0);
        // Still moving shortly after, settled after the duration.
        assert!(ws.tick_animations(Instant::now()));
        let later = Instant::now() + Duration::from_millis(500);
        assert!(!ws.tick_animations(later));
        assert_eq!(ws.slide_display, 0.0);

        // Other direction slides in from the left.
        ws.start_slide(-1);
        assert!(ws.slide_display < 0.0);
        assert!(!ws.tick_animations(Instant::now() + Duration::from_millis(500)));

        // animations = false and animation_ms = 0 are both instant.
        ws.set_animations(false, 220);
        ws.start_slide(1);
        assert!(!ws.animating());
        assert_eq!(ws.slide_display, 0.0);
        ws.set_animations(true, 0);
        ws.start_slide(1);
        assert!(!ws.animating());
    }

    #[test]
    fn tile_respects_area_offset() {
        let a = Rectangle::new((100, 50).into(), (800, 600).into());
        let rects = tile_rects(3, a);
        assert_gapless(&rects, a);
        assert_eq!(rects[0].loc, (100, 50).into());
    }
}
