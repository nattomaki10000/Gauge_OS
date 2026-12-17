//! Display/input backends.
//!
//! Two backends share the same `Compositor` state and input handling:
//!
//! - `winit`: nested inside an existing Wayland/X11 session (development
//!   and VM testing inside sway etc.).
//! - `udev`: DRM/KMS + GBM/EGL + libinput + libseat, for running directly
//!   on a TTY (the eventual Gauge OS session).
//!
//! Selection (`--backend` CLI flag wins over `backend` in
//! `~/.config/gauge/config.toml`, which wins over the `auto` default):
//! `auto` picks `winit` when a host session is present (`WAYLAND_DISPLAY`
//! or `DISPLAY` set and non-empty) and `udev` otherwise, so plain
//! `gauge-comp` on a TTY starts the DRM backend while the same command
//! inside sway stays nested.

pub mod cursor;
pub mod udev;
pub mod winit;

use crate::config::BackendChoice;

/// A concrete backend after resolving `auto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectedBackend {
    Winit,
    Udev,
}

impl SelectedBackend {
    pub fn name(self) -> &'static str {
        match self {
            SelectedBackend::Winit => "winit",
            SelectedBackend::Udev => "udev",
        }
    }
}

/// Resolve the backend to run.
///
/// `cli` is the `--backend` value if given, `config` the configured
/// choice, and `host_session` whether a host Wayland/X11 session appears
/// to be present (see [`host_session_present`]).
pub fn resolve(
    cli: Option<BackendChoice>,
    config: BackendChoice,
    host_session: bool,
) -> SelectedBackend {
    match cli.unwrap_or(config) {
        BackendChoice::Winit => SelectedBackend::Winit,
        BackendChoice::Udev => SelectedBackend::Udev,
        BackendChoice::Auto => {
            if host_session {
                SelectedBackend::Winit
            } else {
                SelectedBackend::Udev
            }
        }
    }
}

/// Whether a host session is present, judged by the usual environment
/// variables. Empty values count as unset.
pub fn host_session_present() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_picks_winit_inside_a_session_and_udev_on_a_tty() {
        assert_eq!(
            resolve(None, BackendChoice::Auto, true),
            SelectedBackend::Winit
        );
        assert_eq!(
            resolve(None, BackendChoice::Auto, false),
            SelectedBackend::Udev
        );
    }

    #[test]
    fn config_choice_beats_auto_detection() {
        assert_eq!(
            resolve(None, BackendChoice::Udev, true),
            SelectedBackend::Udev
        );
        assert_eq!(
            resolve(None, BackendChoice::Winit, false),
            SelectedBackend::Winit
        );
    }

    #[test]
    fn cli_choice_beats_config() {
        assert_eq!(
            resolve(Some(BackendChoice::Winit), BackendChoice::Udev, false),
            SelectedBackend::Winit
        );
        assert_eq!(
            resolve(Some(BackendChoice::Auto), BackendChoice::Udev, true),
            SelectedBackend::Winit
        );
    }
}
