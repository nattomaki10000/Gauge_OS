//! ext-session-lock-v1 （入庫）: the handler trait glue.
//!
//! All policy (which locker to accept, focus, rendering, crash
//! recovery) lives in `crate::lock`; this only forwards Smithay's
//! callbacks into it. The global is visible to every client, like
//! the input-method global (see `state.rs`): any client may ask
//! to lock, but only one locker is accepted at a time and a
//! refused client gets `finished` immediately.

use smithay::{
    output::Output,
    reexports::wayland_server::protocol::wl_output::WlOutput,
    wayland::session_lock::{
        LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
    },
};

use crate::Compositor;

impl SessionLockHandler for Compositor {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        self.on_lock_request(confirmation);
    }

    fn unlock(&mut self) {
        self.on_unlock();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        // Smithay only calls this for outputs that still exist.
        if let Some(output) = Output::from_resource(&output) {
            self.on_lock_surface(surface, output);
        }
    }
}
