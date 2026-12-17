//! Minimal configuration stub (Phase 0).
//!
//! Gauge OS design principle: window management is *mixed* — floating,
//! tiling, fullscreen/focus, background and minimized are per-window /
//! per-workspace choices, not a global assumption — and new features should
//! generally be selectable via settings instead of forced. Configuration
//! lives in `~/.config/gauge/config.toml`; the compositor must run with
//! sensible defaults when the file does not exist.
//!
//! This stub intentionally parses only two keys with a tiny hand-rolled
//! parser (no extra dependency yet):
//!
//! ```toml
//! # ~/.config/gauge/config.toml
//! terminal = "foot"          # terminal launched by Super+Return
//! default_layout = "floating" # "floating" | "tiling" | "fullscreen"
//! ```
//!
//! Phase 1 will replace this with a real TOML parser, keybind settings, and
//! per-workspace (番線) layout state. `LayoutMode` already exists as an
//! enum so layout is a property, not a global assumption.

use std::path::PathBuf;

/// How windows on a workspace are arranged. Per-workspace/per-window in the
/// full design; Phase 0 only carries the configured default.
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

#[derive(Debug, Clone, Default)]
pub struct Config {
    /// Terminal command for Super+Return. `None` = $TERMINAL, then foot,
    /// then weston-terminal.
    pub terminal: Option<String>,
    /// Layout applied to new workspaces.
    pub default_layout: LayoutMode,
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
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().trim_matches('"');
            match key.trim() {
                "terminal" if !value.is_empty() => config.terminal = Some(value.to_string()),
                "default_layout" => {
                    if let Some(mode) = LayoutMode::from_str(value) {
                        config.default_layout = mode;
                    }
                }
                _ => {}
            }
        }
        config
    }
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("gauge").join("config.toml"))
}
