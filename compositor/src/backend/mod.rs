//! Display/input backends.
//!
//! Phase 0 only ships the nested `winit` backend: the compositor runs as a
//! window inside an existing Wayland/X11 session, which is how it is tested
//! in a VM. The next step is a `udev` backend (DRM/KMS + libinput + libseat)
//! so it can run directly on a TTY; it will live next to `winit` here and
//! share the same `Compositor` state and input handling.

pub mod winit;
