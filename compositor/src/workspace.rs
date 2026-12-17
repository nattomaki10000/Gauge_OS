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
//! - `Fullscreen` （特急）: one window (the focused one when the mode was
//!   entered) fills the output with the xdg-shell fullscreen state set;
//!   the other windows on the workspace are unmapped (hidden).
//!
//! Floating geometry is remembered when leaving Floating mode, so
//! cycling back restores the previous position and size. Windows created
//! while tiling/fullscreen keep their tiled size as their initial
//! floating geometry.

use smithay::{
    desktop::{Space, Window},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Rectangle, Size},
};

use crate::config::LayoutMode;

pub fn surface_of(window: &Window) -> WlSurface {
    window.toplevel().unwrap().wl_surface().clone()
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
    /// Last focused window on this workspace, restored on 転線 (switch).
    pub last_focused: Option<WlSurface>,
    /// Window shown in fullscreen mode.
    fullscreen_target: Option<WlSurface>,
    /// Floating geometry remembered when leaving Floating mode.
    saved_geometry: Vec<(WlSurface, Rectangle<i32, Logical>)>,
    /// Set when returning to Floating so saved geometry is re-applied
    /// (position *and* size) instead of only mapping hidden windows.
    restore_floating: bool,
}

impl Workspace {
    pub fn new(layout: LayoutMode) -> Self {
        Self {
            space: Space::default(),
            layout,
            area: None,
            windows: Vec::new(),
            last_focused: None,
            fullscreen_target: None,
            saved_geometry: Vec::new(),
            restore_floating: false,
        }
    }

    pub fn contains(&self, surface: &WlSurface) -> bool {
        self.windows.iter().any(|w| &surface_of(w) == surface)
    }

    pub fn window(&self, surface: &WlSurface) -> Option<Window> {
        self.windows
            .iter()
            .find(|w| &surface_of(w) == surface)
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
            self.apply_layout();
        }
    }

    pub fn area(&self) -> Option<Rectangle<i32, Logical>> {
        self.area
    }

    fn saved(&self, surface: &WlSurface) -> Option<Rectangle<i32, Logical>> {
        self.saved_geometry
            .iter()
            .find(|(s, _)| s == surface)
            .map(|(_, geo)| *geo)
    }

    pub fn set_saved_geometry(&mut self, surface: WlSurface, geo: Rectangle<i32, Logical>) {
        if let Some(entry) = self.saved_geometry.iter_mut().find(|(s, _)| *s == surface) {
            entry.1 = geo;
        } else {
            self.saved_geometry.push((surface, geo));
        }
    }

    pub fn take_saved_geometry(&mut self, surface: &WlSurface) -> Option<Rectangle<i32, Logical>> {
        let pos = self.saved_geometry.iter().position(|(s, _)| s == surface)?;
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
                Some((surface_of(window), Rectangle::new(loc, size)))
            })
            .collect();
        for (surface, geo) in geos {
            self.set_saved_geometry(surface, geo);
        }
    }

    /// Add a window to this workspace and arrange. In fullscreen mode
    /// the new window becomes the fullscreen target so it is visible.
    pub fn add_window(&mut self, window: Window) {
        if self.layout == LayoutMode::Fullscreen {
            self.fullscreen_target = Some(surface_of(&window));
        }
        self.windows.push(window);
        self.apply_layout();
    }

    /// Remove a window (moved to another 番線 or destroyed).
    pub fn remove_window(&mut self, surface: &WlSurface) -> Option<Window> {
        let pos = self
            .windows
            .iter()
            .position(|w| &surface_of(w) == surface)?;
        let window = self.windows.remove(pos);
        self.space.unmap_elem(&window);
        if self.last_focused.as_ref() == Some(surface) {
            self.last_focused = None;
        }
        if self.fullscreen_target.as_ref() == Some(surface) {
            self.fullscreen_target = None;
        }
        self.apply_layout();
        Some(window)
    }

    /// Drop destroyed windows. Returns true if anything was removed.
    pub fn retain_alive(&mut self) -> bool {
        use smithay::utils::IsAlive;
        let before = self.windows.len();
        let dead: Vec<WlSurface> = self
            .windows
            .iter()
            .filter(|w| !w.alive())
            .map(surface_of)
            .collect();
        if dead.is_empty() {
            return false;
        }
        for surface in &dead {
            self.remove_window(surface);
        }
        self.windows.len() != before
    }

    pub fn set_fullscreen_target(&mut self, surface: WlSurface) {
        self.fullscreen_target = Some(surface);
    }

    pub fn fullscreen_target(&self) -> Option<&WlSurface> {
        self.fullscreen_target.as_ref()
    }

    /// Switch layout mode, remembering floating geometry on the way out
    /// of Floating and restoring it on the way back.
    pub fn set_layout(&mut self, layout: LayoutMode) {
        if self.layout == layout {
            return;
        }
        if self.layout == LayoutMode::Floating {
            self.save_floating_geometry();
        }
        if layout == LayoutMode::Floating {
            self.restore_floating = true;
        }
        self.layout = layout;
        self.apply_layout();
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
                for (window, rect) in self.windows.iter().zip(rects) {
                    self.space.map_element(window.clone(), rect.loc, false);
                    configure(window, Some(rect.size), false, true);
                }
            }
            LayoutMode::Fullscreen => {
                let target = self
                    .fullscreen_target
                    .clone()
                    .filter(|s| self.contains(s))
                    .or_else(|| self.windows.last().map(surface_of));
                self.fullscreen_target = target.clone();
                for window in &self.windows {
                    if Some(surface_of(window)) == target {
                        self.space.map_element(window.clone(), area.loc, false);
                        configure(window, Some(area.size), true, false);
                    } else {
                        self.space.unmap_elem(window);
                        configure(window, None, false, false);
                    }
                }
            }
        }
    }

    fn apply_floating(&mut self) {
        let restore = std::mem::take(&mut self.restore_floating);
        for window in &self.windows {
            let surface = surface_of(window);
            let mapped_loc = self.space.element_location(window);
            if restore {
                // Coming back from tiling/fullscreen: restore the
                // remembered position and size.
                let geo = self.saved(&surface).unwrap_or_else(|| {
                    Rectangle::new(mapped_loc.unwrap_or_default(), window.geometry().size)
                });
                self.space.map_element(window.clone(), geo.loc, false);
                configure(window, Some(geo.size), false, false);
            } else if mapped_loc.is_none() {
                // New or previously hidden window: place at its saved
                // position if it has one, else at the origin. Size is
                // left to the client unless we have a saved one.
                let saved = self.saved(&surface);
                let loc = saved
                    .map(|g| g.loc)
                    .unwrap_or_else(|| self.area.map(|a| a.loc).unwrap_or_default());
                self.space.map_element(window.clone(), loc, false);
                configure(window, saved.map(|g| g.size), false, false);
            } else {
                // Already placed: only clear tiling/fullscreen states.
                configure(window, None, false, false);
            }
        }
    }
}

/// Set size + fullscreen/tiled states on a toplevel and send a configure
/// if anything changed. `size: None` leaves the size to the client.
fn configure(window: &Window, size: Option<Size<i32, Logical>>, fullscreen: bool, tiled: bool) {
    let Some(toplevel) = window.toplevel() else {
        return;
    };
    toplevel.with_pending_state(|state| {
        if let Some(size) = size {
            state.size = Some(size);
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
    fn tile_respects_area_offset() {
        let a = Rectangle::new((100, 50).into(), (800, 600).into());
        let rects = tile_rects(3, a);
        assert_gapless(&rects, a);
        assert_eq!(rects[0].loc, (100, 50).into());
    }
}
