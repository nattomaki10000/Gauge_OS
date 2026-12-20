//! Session lock （入庫）: ext-session-lock-v1 support.
//!
//! The compositor side of the protocol (Smithay's
//! `wayland::session_lock`); the lock screen itself is an external
//! client, swaylock by default (Super+L, config `lock_key` /
//! `lock_command`). See `crate::handlers::session_lock` for the
//! handler trait implementation; the state machine and all policy
//! live here.
//!
//! Security invariants while [`LockPhase::is_locked`]:
//!
//! - Both backends render only the lock surfaces over a solid
//!   black background — no windows, no 発車標バー, no launcher,
//!   no notification cards, no popups (see
//!   [`Compositor::lock_render_elements`]).
//! - Keyboard focus is the lock surface; compositor keybinds are
//!   reduced to VT switching and Super+L (relaunch after a crash).
//!   In particular Super+Shift+Q (quit) and the screenshot keys do
//!   nothing while locked.
//! - Pointer hit-testing only ever finds the lock surface
//!   (`Compositor::surface_under`).
//! - Screenshots and wlr-screencopy are refused, so a client
//!   cannot capture the hidden session (or the lock screen).
//! - Shell commands (overview focus / 転線） are consumed and
//!   dropped, and virtual-keyboard injection from ordinary
//!   clients is dropped.
//!
//! If the lock client dies without unlocking, the session stays
//! locked on a black screen (that is what ext-session-lock
//! requires — unlocking would expose the session). Recovery is
//! Super+L, which spawns a fresh lock client that takes over, or
//! switching VT / restarting the VM. The compositor itself keeps
//! running and logs the crash.

use std::time::{Duration, Instant};

use smithay::{
    backend::renderer::{
        ImportAll, ImportMem,
        element::{
            Kind,
            solid::{SolidColorBuffer, SolidColorRenderElement},
            surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
        },
        gles::GlesRenderer,
    },
    desktop::utils::send_frames_surface_tree,
    input::pointer::CursorImageStatus,
    output::Output,
    reexports::wayland_server::Resource,
    utils::{Logical, Point, SERIAL_COUNTER, Size},
    wayland::{
        input_method::InputMethodSeat,
        session_lock::{LockSurface, SessionLocker},
    },
};

use crate::Compositor;

smithay::render_elements! {
    /// What a locked output draws, front to back: the lock
    /// client's surface tree, then solid black underneath (so no
    /// previously presented session content can show through
    /// anywhere the lock surface does not cover, and the damage
    /// tracker always repaints the whole output on lock).
    pub LockRenderElements<R> where R: ImportAll + ImportMem;
    Surface=WaylandSurfaceRenderElement<R>,
    Background=SolidColorRenderElement,
}

impl<R> std::fmt::Debug for LockRenderElements<R>
where
    R: smithay::backend::renderer::Renderer + ImportAll + ImportMem,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Surface(arg0) => f.debug_tuple("Surface").field(arg0).finish(),
            Self::Background(arg0) => f.debug_tuple("Background").field(arg0).finish(),
            Self::_GenericCatcher(arg0) => f.debug_tuple("_GenericCatcher").field(arg0).finish(),
        }
    }
}

/// Where the session lock stands. Pure state machine (no Wayland
/// objects) so the transitions are unit-testable; [`Compositor`]
/// owns the matching protocol objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LockPhase {
    /// Normal session.
    #[default]
    Unlocked,
    /// A lock client asked to lock; we have switched rendering
    /// and input over but not yet sent the `locked` event (that
    /// happens after the first cleared frame, see
    /// [`Compositor::confirm_pending_lock`]).
    Locking,
    /// Locked and confirmed to the client.
    Locked,
    /// The lock client died without unlocking. The session stays
    /// locked (black screen) until a new lock client takes over
    /// and unlocks properly.
    Defunct,
}

/// What to do with a new ext-session-lock request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockRequestDecision {
    /// Take this client as the locker (fresh lock, or takeover
    /// after the previous locker died).
    Accept,
    /// Someone already holds (or is taking) the lock; reply
    /// `finished` by dropping the confirmation.
    Reject,
}

/// What Super+L should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockSpawnDecision {
    /// Spawn the lock command.
    Spawn,
    /// Already locked (or locking): do nothing.
    AlreadyLocked,
    /// A lock command was spawned moments ago and has not locked
    /// yet; do not spawn a second one racing it.
    JustSpawned,
}

/// How long after spawning the lock command Super+L is ignored
/// while still unlocked (the client needs a moment to connect
/// and send its lock request; a second copy would just be
/// rejected). Also bounds retries when the command is missing.
pub const LOCK_SPAWN_COOLDOWN: Duration = Duration::from_secs(2);

impl LockPhase {
    /// Whether normal session content must be hidden and input
    /// restricted to the lock surface. True in every phase except
    /// [`LockPhase::Unlocked`] — including `Defunct`, where there
    /// is no lock surface left to show.
    pub fn is_locked(self) -> bool {
        self != LockPhase::Unlocked
    }

    pub fn on_lock_request(self) -> LockRequestDecision {
        match self {
            LockPhase::Unlocked | LockPhase::Defunct => LockRequestDecision::Accept,
            LockPhase::Locking | LockPhase::Locked => LockRequestDecision::Reject,
        }
    }

    /// The `locked` event has been sent.
    pub fn on_confirmed(self) -> LockPhase {
        match self {
            LockPhase::Locking => LockPhase::Locked,
            other => other,
        }
    }

    /// The owning lock client disconnected without unlocking.
    pub fn on_client_gone(self) -> LockPhase {
        match self {
            LockPhase::Locking | LockPhase::Locked => LockPhase::Defunct,
            other => other,
        }
    }

    /// The owning lock client sent `unlock_and_destroy`. Smithay
    /// only forwards this when the session is locked by that
    /// client, so other phases are left untouched defensively.
    pub fn on_unlock(self) -> LockPhase {
        match self {
            LockPhase::Locked | LockPhase::Locking => LockPhase::Unlocked,
            other => other,
        }
    }

    /// Super+L: `since_spawn` is how long ago we last spawned the
    /// lock command, if ever.
    pub fn spawn_decision(self, since_spawn: Option<Duration>) -> LockSpawnDecision {
        match self {
            LockPhase::Locking | LockPhase::Locked => LockSpawnDecision::AlreadyLocked,
            LockPhase::Unlocked | LockPhase::Defunct => {
                if since_spawn.is_some_and(|elapsed| elapsed < LOCK_SPAWN_COOLDOWN) {
                    LockSpawnDecision::JustSpawned
                } else {
                    LockSpawnDecision::Spawn
                }
            }
        }
    }
}

impl Compositor {
    /// Whether the session is locked (or locking / defunct) and
    /// normal content must stay hidden. See [`LockPhase`].
    pub fn is_locked(&self) -> bool {
        self.lock_phase.is_locked()
    }

    /// Super+L: spawn the configured lock command （入庫）.
    ///
    /// The command is split on whitespace (no shell quoting),
    /// like `shell_command` / `input_method_command`. A missing
    /// binary is only a warning — the session simply stays
    /// unlocked, which the log says plainly. While defunct this
    /// is the recovery path: the new client takes over the lock
    /// and can unlock it with the password.
    pub fn spawn_lock(&mut self) {
        let since_spawn = self.lock_spawned_at.map(|at| at.elapsed());
        match self.lock_phase.spawn_decision(since_spawn) {
            LockSpawnDecision::AlreadyLocked => {
                eprintln!("gauge-comp: 入庫中（ロック済み）なので Super+L は無視します");
                return;
            }
            LockSpawnDecision::JustSpawned => {
                eprintln!("gauge-comp: ロックコマンド起動直後のため Super+L は無視します");
                return;
            }
            LockSpawnDecision::Spawn => {}
        }
        let command = self.config.lock_command.clone();
        let mut parts = command.split_whitespace();
        let Some(program) = parts.next() else {
            eprintln!("gauge-comp: lock_command is empty; cannot lock （入庫できません）");
            return;
        };
        match std::process::Command::new(program).args(parts).spawn() {
            Ok(mut child) => {
                self.lock_spawned_at = Some(Instant::now());
                eprintln!(
                    "gauge-comp: 入庫のためロックコマンドを起動: {command:?} (pid {})",
                    child.id()
                );
                std::thread::spawn(move || match child.wait() {
                    // swaylock exits 0 after a successful unlock;
                    // anything else while we still think we are
                    // locked is handled by the defunct check in
                    // `refresh`, this is just the log trail.
                    Ok(status) => {
                        eprintln!("gauge-comp: lock command exited ({status})");
                    }
                    Err(err) => eprintln!("gauge-comp: lock command wait failed: {err}"),
                });
            }
            Err(err) => {
                // Record the attempt so holding Super+L does not
                // spam spawns; the session is NOT locked.
                self.lock_spawned_at = Some(Instant::now());
                eprintln!(
                    "gauge-comp: could not start lock command {program:?}: {err} \
                     (session is NOT locked; install swaylock, \
                     or set lock_command in ~/.config/gauge/config.toml)"
                );
            }
        }
    }

    /// A client sent ext-session-lock `lock`. Called from the
    /// `SessionLockHandler` implementation.
    pub fn on_lock_request(&mut self, confirmation: SessionLocker) {
        match self.lock_phase.on_lock_request() {
            LockRequestDecision::Reject => {
                eprintln!(
                    "gauge-comp: 既に入庫中のため、別のロック要求を断りました \
                     (already locked; refusing another lock client)"
                );
                // Dropping the confirmation sends `finished`.
                drop(confirmation);
            }
            LockRequestDecision::Accept => {
                let takeover = self.lock_phase == LockPhase::Defunct;
                self.lock_phase = LockPhase::Locking;
                self.current_lock = Some(confirmation.ext_session_lock().clone());
                self.pending_locker = Some(confirmation);
                self.lock_surfaces.clear();
                // Nothing of the session may keep input: drop any
                // pointer grab (move/resize/DnD), clear keyboard
                // focus (the lock surface takes it when it
                // appears), reset the cursor image a client chose,
                // and deactivate windows.
                if let Some(pointer) = self.seat.get_pointer() {
                    pointer.unset_grab(
                        self,
                        SERIAL_COUNTER.next_serial(),
                        smithay::backend::input::InputTime::now(),
                    );
                }
                for window in &self.workspace().windows {
                    window.set_activated(false);
                    if let Some(toplevel) = window.toplevel() {
                        toplevel.send_pending_configure();
                    }
                }
                if let Some(keyboard) = self.seat.get_keyboard() {
                    // Drop an XWayland keyboard grab if one is
                    // active, so an X11 app cannot keep receiving
                    // keys (the password) while locked. The input
                    // method's grab is left alone: it deactivates
                    // with the focus change below, and unsetting it
                    // would break Japanese input after unlock.
                    if keyboard.is_grabbed()
                        && self.seat.input_method().keyboard_grab_client().is_none()
                    {
                        keyboard.unset_grab(self);
                    }
                    let serial = SERIAL_COUNTER.next_serial();
                    keyboard.set_focus(self, None, serial);
                }
                self.cursor_status = CursorImageStatus::default_named();
                self.refresh_pointer_focus();
                if takeover {
                    eprintln!(
                        "gauge-comp: 入庫を引き継ぎました \
                         (new lock client took over after the previous one died)"
                    );
                } else {
                    eprintln!("gauge-comp: 入庫します (locking session)");
                }
                // With no output there is no frame to wait for and
                // nothing on screen to protect; confirm at once so
                // the client is not left hanging.
                if self.output.is_none() {
                    self.confirm_pending_lock();
                }
            }
        }
    }

    /// Send the `locked` event once a cleared (lock-only) frame
    /// has been submitted. Called from [`Compositor::refresh`],
    /// which both backends run right after submitting/queueing a
    /// frame, so by the time the client hears `locked` no normal
    /// session content is in the presented or queued frame.
    pub fn confirm_pending_lock(&mut self) {
        if self.lock_phase != LockPhase::Locking {
            return;
        }
        let Some(locker) = self.pending_locker.take() else {
            return;
        };
        if self
            .current_lock
            .as_ref()
            .is_some_and(|lock| !lock.is_alive())
        {
            // Died before we could confirm; `check_lock_health`
            // moves us to Defunct. Dropping sends `finished` to a
            // dead client, which is harmless.
            drop(locker);
            return;
        }
        locker.lock();
        self.lock_phase = self.lock_phase.on_confirmed();
        eprintln!("gauge-comp: 入庫完了 (session locked)");
    }

    /// A new lock surface appeared for `output`. Called from the
    /// `SessionLockHandler` implementation; Smithay sends the
    /// initial configure right after we return, so we only set
    /// the pending size here.
    pub fn on_lock_surface(&mut self, surface: LockSurface, output: Output) {
        if self.current_lock.as_ref() != Some(surface.ext_session_lock()) {
            // Surface from a lock client we refused (or one that
            // already died): never display it, never focus it.
            eprintln!("gauge-comp: 入庫を引き受けていないクライアントのロック画面を無視しました");
            return;
        }
        self.configure_lock_surface(&surface, &output);
        // Replace any previous surface for this output.
        self.lock_surfaces.retain(|(o, _)| o != &output);
        self.lock_surfaces.push((output, surface.clone()));
        self.focus_lock_surface(&surface);
        self.refresh_pointer_focus();
    }

    /// The owning client unlocked (`unlock_and_destroy`).
    pub fn on_unlock(&mut self) {
        self.lock_phase = self.lock_phase.on_unlock();
        self.pending_locker = None;
        self.current_lock = None;
        self.lock_surfaces.clear();
        self.cursor_status = CursorImageStatus::default_named();
        // Focus back to where the user left off on this 番線.
        let target = self
            .workspace()
            .last_focused
            .clone()
            .filter(|window| self.workspace().contains_window(window))
            .filter(|window| self.space().element_location(window).is_some())
            .or_else(|| self.workspace().topmost_visible_window());
        self.focus_window(target);
        self.refresh_pointer_focus();
        eprintln!("gauge-comp: 出庫しました (session unlocked)");
    }

    /// Per-frame lock housekeeping, called from
    /// [`Compositor::refresh`]: prune dead lock surfaces and
    /// detect a lock client that died without unlocking.
    pub fn check_lock_health(&mut self) {
        if !self.is_locked() {
            return;
        }
        let before = self.lock_surfaces.len();
        self.lock_surfaces.retain(|(_, surface)| surface.alive());
        if self.lock_surfaces.len() != before && self.lock_phase == LockPhase::Locked {
            eprintln!(
                "gauge-comp: ロック画面が消えましたが入庫は継続します \
                 (lock surface gone; session stays locked)"
            );
        }
        let client_gone = self
            .current_lock
            .as_ref()
            .is_some_and(|lock| !lock.is_alive());
        if client_gone && matches!(self.lock_phase, LockPhase::Locking | LockPhase::Locked) {
            self.lock_phase = self.lock_phase.on_client_gone();
            self.pending_locker = None;
            self.current_lock = None;
            self.lock_surfaces.clear();
            if let Some(keyboard) = self.seat.get_keyboard() {
                let serial = SERIAL_COUNTER.next_serial();
                keyboard.set_focus(self, None, serial);
            }
            self.cursor_status = CursorImageStatus::default_named();
            self.refresh_pointer_focus();
            eprintln!(
                "gauge-comp: ロッククライアントが解除せずに終了しました。\
                 安全のため入庫（黒画面）を維持します。\
                 Super+L でロック画面を再起動するか、\
                 Ctrl+Alt+F2 で別VTへ逃げてください \
                 (lock client died; session stays locked)"
            );
        }
    }

    /// The lock surface for `output`, if one is mapped.
    pub fn lock_surface_for(&self, output: &Output) -> Option<&LockSurface> {
        self.lock_surfaces
            .iter()
            .find(|(o, surface)| o == output && surface.alive())
            .map(|(_, surface)| surface)
    }

    /// Render elements for a locked output: lock surface tree
    /// over solid black. Both backends use this instead of the
    /// normal space/layer elements while [`Compositor::is_locked`].
    pub fn lock_render_elements(
        &mut self,
        renderer: &mut GlesRenderer,
        output: &Output,
    ) -> Vec<LockRenderElements<GlesRenderer>> {
        let scale = output.current_scale().fractional_scale();
        let output_geo = self
            .space()
            .output_geometry(output)
            .unwrap_or_else(|| smithay::utils::Rectangle::from_size(self.output_size(output)));
        let location = output_geo.loc.to_f64().to_physical(scale).to_i32_round();
        let mut elements: Vec<LockRenderElements<GlesRenderer>> = Vec::new();
        if let Some(surface) = self.lock_surface_for(output) {
            elements.extend(render_elements_from_surface_tree(
                renderer,
                surface.wl_surface(),
                location,
                scale,
                1.0,
                Kind::Unspecified,
            ));
        }
        self.lock_background
            .update(output_geo.size, [0.0, 0.0, 0.0, 1.0]);
        elements.push(LockRenderElements::Background(
            SolidColorRenderElement::from_buffer(
                &self.lock_background,
                location,
                scale,
                1.0,
                Kind::Unspecified,
            ),
        ));
        elements
    }

    /// Frame callbacks for the lock surface(s) on `output`, in
    /// place of the window/layer callbacks while locked.
    pub fn send_lock_frames(&self, output: &Output) {
        if let Some(surface) = self.lock_surface_for(output) {
            send_frames_surface_tree(
                surface.wl_surface(),
                output,
                self.start_time.elapsed(),
                Some(std::time::Duration::ZERO),
                |_, _| Some(output.clone()),
            );
        }
    }

    /// Output size changed (winit resize): re-configure the lock
    /// surface so it keeps covering the whole output.
    pub fn on_output_resized(&mut self, output: &Output) {
        let surfaces: Vec<LockSurface> = self
            .lock_surfaces
            .iter()
            .filter(|(o, _)| o == output)
            .map(|(_, surface)| surface.clone())
            .collect();
        for surface in surfaces {
            self.configure_lock_surface(&surface, output);
            surface.send_configure();
        }
    }

    /// Logical size of `output` (for lock surface configures).
    fn output_size(&self, output: &Output) -> Size<i32, Logical> {
        if let Some(geo) = self.space().output_geometry(output) {
            return geo.size;
        }
        match output.current_mode() {
            Some(mode) => mode
                .size
                .to_f64()
                .to_logical(output.current_scale().fractional_scale())
                .to_i32_round(),
            None => (0, 0).into(),
        }
    }

    fn configure_lock_surface(&self, surface: &LockSurface, output: &Output) {
        let size = self.output_size(output);
        let size: Size<u32, Logical> = (size.w.max(1) as u32, size.h.max(1) as u32).into();
        surface.with_pending_state(|state| state.size = Some(size));
    }

    fn focus_lock_surface(&mut self, surface: &LockSurface) {
        for window in &self.workspace().windows {
            window.set_activated(false);
            if let Some(toplevel) = window.toplevel() {
                toplevel.send_pending_configure();
            }
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            let serial = SERIAL_COUNTER.next_serial();
            keyboard.set_focus(self, Some(surface.wl_surface().clone()), serial);
        }
    }

    /// Pointer hit-test while locked: only the lock surface for
    /// the (single) output, wherever the pointer is on it.
    pub fn lock_surface_under(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(
        smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        Point<f64, Logical>,
    )> {
        let output = self.output.as_ref()?;
        let output_geo = self.space().output_geometry(output)?;
        if !output_geo.to_f64().contains(pos) {
            return None;
        }
        let surface = self.lock_surface_for(output)?;
        Some((surface.wl_surface().clone(), output_geo.loc.to_f64()))
    }
}

/// The solid black background drawn under lock surfaces; kept in
/// the compositor state so its element ID is stable across
/// frames (damage tracking).
pub fn new_lock_background() -> SolidColorBuffer {
    SolidColorBuffer::new((0, 0), [0.0, 0.0, 0.0, 1.0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_phases_hide_the_session() {
        assert!(!LockPhase::Unlocked.is_locked());
        assert!(LockPhase::Locking.is_locked());
        assert!(LockPhase::Locked.is_locked());
        // Even with no lock client left, content stays hidden.
        assert!(LockPhase::Defunct.is_locked());
    }

    #[test]
    fn lock_request_accepted_unless_already_locked() {
        assert_eq!(
            LockPhase::Unlocked.on_lock_request(),
            LockRequestDecision::Accept
        );
        // Takeover after the previous locker died.
        assert_eq!(
            LockPhase::Defunct.on_lock_request(),
            LockRequestDecision::Accept
        );
        assert_eq!(
            LockPhase::Locking.on_lock_request(),
            LockRequestDecision::Reject
        );
        assert_eq!(
            LockPhase::Locked.on_lock_request(),
            LockRequestDecision::Reject
        );
    }

    #[test]
    fn normal_lock_unlock_cycle() {
        let phase = LockPhase::Unlocked;
        assert_eq!(phase.on_lock_request(), LockRequestDecision::Accept);
        let phase = LockPhase::Locking.on_confirmed();
        assert_eq!(phase, LockPhase::Locked);
        assert_eq!(phase.on_unlock(), LockPhase::Unlocked);
    }

    #[test]
    fn client_death_keeps_session_locked_until_takeover_unlocks() {
        assert_eq!(LockPhase::Locked.on_client_gone(), LockPhase::Defunct);
        assert_eq!(LockPhase::Locking.on_client_gone(), LockPhase::Defunct);
        // Defunct never unlocks by itself...
        assert_eq!(LockPhase::Defunct.on_unlock(), LockPhase::Defunct);
        assert_eq!(LockPhase::Defunct.on_client_gone(), LockPhase::Defunct);
        // ...a fresh locker takes over and unlocks properly.
        assert_eq!(
            LockPhase::Defunct.on_lock_request(),
            LockRequestDecision::Accept
        );
        assert_eq!(LockPhase::Locking.on_confirmed(), LockPhase::Locked);
        assert_eq!(LockPhase::Locked.on_unlock(), LockPhase::Unlocked);
    }

    #[test]
    fn stray_events_do_not_change_unlocked_state() {
        assert_eq!(LockPhase::Unlocked.on_confirmed(), LockPhase::Unlocked);
        assert_eq!(LockPhase::Unlocked.on_client_gone(), LockPhase::Unlocked);
        assert_eq!(LockPhase::Unlocked.on_unlock(), LockPhase::Unlocked);
    }

    #[test]
    fn spawn_decision_by_phase_and_cooldown() {
        assert_eq!(
            LockPhase::Unlocked.spawn_decision(None),
            LockSpawnDecision::Spawn
        );
        assert_eq!(
            LockPhase::Unlocked.spawn_decision(Some(LOCK_SPAWN_COOLDOWN)),
            LockSpawnDecision::Spawn
        );
        assert_eq!(
            LockPhase::Unlocked.spawn_decision(Some(Duration::from_millis(100))),
            LockSpawnDecision::JustSpawned
        );
        // Recovery from a dead locker spawns again...
        assert_eq!(
            LockPhase::Defunct.spawn_decision(None),
            LockSpawnDecision::Spawn
        );
        // ...but never while a locker is alive.
        assert_eq!(
            LockPhase::Locked.spawn_decision(None),
            LockSpawnDecision::AlreadyLocked
        );
        assert_eq!(
            LockPhase::Locking.spawn_decision(None),
            LockSpawnDecision::AlreadyLocked
        );
    }
}
