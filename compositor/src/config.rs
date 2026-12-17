//! Minimal configuration stub.
//!
//! Gauge OS design principle: window management is *mixed* — floating,
//! tiling, fullscreen/focus, background and minimized are per-window /
//! per-workspace choices, not a global assumption — and new features should
//! generally be selectable via settings instead of forced. Configuration
//! lives in `~/.config/gauge/config.toml`; the compositor must run with
//! sensible defaults when the file does not exist.
//!
//! This stub intentionally parses only a few keys with a tiny hand-rolled
//! parser (no extra dependency yet):
//!
//! ```toml
//! # ~/.config/gauge/config.toml
//! terminal = "foot"          # terminal launched by Super+Return
//! default_layout = "floating" # "floating" | "tiling" | "fullscreen"
//! backend = "auto"           # "auto" | "winit" | "udev"
//! ```
//!
//! A later phase will replace this with a real TOML parser, keybind
//! settings, and per-workspace (番線) layout state. `LayoutMode` already
//! exists as an enum so layout is a property, not a global assumption.

use std::path::PathBuf;

/// How windows on a workspace are arranged. Per-workspace/per-window in the
/// full design; currently only the configured default is carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutMode {
    /// 普通: free-floating windows.
    #[default]
    Floating,
    /// 編成: tiled windows.
    Tiling,
    /// 特急: fullscreen / focus.
    Fullscreen,
}

impl LayoutMode {
    fn from_str(s: &str) -> Option<Self> {
        match s {
            "floating" => Some(Self::Floating),
            "tiling" => Some(Self::Tiling),
            "fullscreen" => Some(Self::Fullscreen),
            _ => None,
        }
    }
}

/// Which display/input backend to run.
///
/// - `Auto`: nested `winit` when a host session is present
///   (`WAYLAND_DISPLAY` or `DISPLAY` set), otherwise the `udev`/DRM
///   backend for running directly on a TTY.
/// - `Winit`: always nested inside an existing Wayland/X11 session.
/// - `Udev`: always DRM/KMS + libinput + libseat (TTY / real hardware).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendChoice {
    #[default]
    Auto,
    Winit,
    Udev,
}

impl BackendChoice {
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "winit" => Some(Self::Winit),
            "udev" => Some(Self::Udev),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    /// Terminal command for Super+Return. `None` = $TERMINAL, then foot,
    /// then weston-terminal.
    pub terminal: Option<String>,
    /// Layout applied to new workspaces.
    pub default_layout: LayoutMode,
    /// Backend selection; the `--backend` CLI flag overrides this.
    pub backend: BackendChoice,
}

impl Config {
    /// Load `~/.config/gauge/config.toml` if present; defaults otherwise.
    /// Parse errors never prevent startup — unknown/invalid lines are ignored.
    pub fn load() -> Self {
        let mut config = Config::default();
        let Some(path) = config_path() else {
            return config;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return config;
        };
        config.parse(&text);
        config
    }

    fn parse(&mut self, text: &str) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            // Strip a trailing comment and surrounding quotes.
            let value = value
                .split('#')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"');
            match key.trim() {
                "terminal" if !value.is_empty() => self.terminal = Some(value.to_string()),
                "default_layout" => {
                    if let Some(mode) = LayoutMode::from_str(value) {
                        self.default_layout = mode;
                    }
                }
                "backend" => {
                    if let Some(backend) = BackendChoice::from_str(value) {
                        self.backend = backend;
                    }
                }
                _ => {}
            }
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("gauge").join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_without_config() {
        let config = Config::default();
        assert_eq!(config.backend, BackendChoice::Auto);
        assert_eq!(config.default_layout, LayoutMode::Floating);
        assert!(config.terminal.is_none());
    }

    #[test]
    fn parses_known_keys_and_ignores_the_rest() {
        let mut config = Config::default();
        config.parse(
            "terminal = \"foot\"\n\
             default_layout = \"tiling\" # comment\n\
             backend = \"udev\"\n\
             unknown_key = \"whatever\"\n\
             backend = \"bogus\"\n",
        );
        assert_eq!(config.terminal.as_deref(), Some("foot"));
        assert_eq!(config.default_layout, LayoutMode::Tiling);
        // The invalid later value must not clobber the valid one.
        assert_eq!(config.backend, BackendChoice::Udev);
    }
}
