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
//! workspaces = 9             # 番線の数 (1..=16 にクランプ)
//! layout_cycle_key = true    # Super+T でレイアウト循環切替を有効にするか
//! shell = true               # 発車標バーの自動起動
//! input_method = true        # fcitx5（日本語入力）の自動起動
//! input_method_command = "fcitx5"  # 入力メソッドのコマンド（差し替え可）
//! xwayland = true            # XWayland（X11アプリ互換）の自動起動
//! launcher_key = true        # Super+D でランチャー（発車）を開閉
//! overview_key = true        # Super+O でオーバービュー（編成表）を開閉
//! screenshot_key = true      # PrintScreen / Super+Shift+S で撮影
//! screenshot_dir = "~/Pictures"  # 撮影PNGの保存先（未指定は ~/Pictures）
//! xresources = true          # XWayland起動後に xrdb -merge ~/.Xresources
//! notifications = true       # 通知（車内放送）D-Busサービスをシェルで受けるか
//! lock_key = true            # Super+L でロック（入庫）
//! lock_command = "swaylock"  # ロックコマンド（差し替え可。既定は黒地・LED橙）
//!                            # ext-session-lock 対応クライアントであること
//! autostart = true           # XDG autostart（出庫）: ~/.config/autostart 等
//! bar_indicators = true      # 発車標バーに音量・輝度・ネットワーク表示
//! media_keys = true          # 音量・輝度キー（XF86Audio*/XF86MonBrightness*）
//! portal = true              # 画面共有（xdg-desktop-portal）連携
//! ```
//!
//! A later phase will replace this with a real TOML parser, keybind
//! settings, and per-workspace (番線) layout state. `LayoutMode` already
//! exists as an enum so layout is a property, not a global assumption.

use std::path::PathBuf;

/// How windows on a workspace （番線） are arranged. Each workspace carries
/// its own mode; `default_layout` in the config is the initial value.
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

    /// Next mode in the Super+T cycle:
    /// Floating （普通） → Tiling （編成） → Fullscreen （特急） → Floating.
    pub fn next(self) -> Self {
        match self {
            Self::Floating => Self::Tiling,
            Self::Tiling => Self::Fullscreen,
            Self::Fullscreen => Self::Floating,
        }
    }

    /// Config / log name of the mode.
    pub fn name(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::Tiling => "tiling",
            Self::Fullscreen => "fullscreen",
        }
    }
}

/// Default number of workspaces （番線）.
pub const DEFAULT_WORKSPACES: usize = 9;
/// Workspace count is clamped to this range.
pub const MAX_WORKSPACES: usize = 16;

pub fn clamp_workspaces(n: usize) -> usize {
    n.clamp(1, MAX_WORKSPACES)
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

/// Where the 発車標 bar sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BarPosition {
    #[default]
    Top,
    Bottom,
}

impl BarPosition {
    fn from_str(s: &str) -> Option<Self> {
        match s {
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

/// Default bar height in logical pixels.
pub const DEFAULT_BAR_HEIGHT: u32 = 32;

pub fn clamp_bar_height(n: u32) -> u32 {
    n.clamp(16, 128)
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Terminal command for Super+Return. `None` = $TERMINAL, then foot,
    /// then weston-terminal.
    pub terminal: Option<String>,
    /// Layout applied to new workspaces.
    pub default_layout: LayoutMode,
    /// Backend selection; the `--backend` CLI flag overrides this.
    pub backend: BackendChoice,
    /// Number of workspaces （番線）, clamped to 1..=16.
    pub workspaces: usize,
    /// Whether Super+T cycles the current workspace's layout mode.
    pub layout_cycle_key: bool,
    /// Whether to auto-start the shell （発車標バー） as a child process.
    pub shell: bool,
    /// External shell command (split on whitespace) replacing the
    /// built-in `gauge-comp shell`. `None` = built-in.
    pub shell_command: Option<String>,
    /// Bar height in logical pixels, clamped to 16..=128.
    pub bar_height: u32,
    /// Bar position: top or bottom edge.
    pub bar_position: BarPosition,
    /// Whether to auto-start the input method (fcitx5) as a child
    /// process. Japanese input is a hard requirement, so this defaults
    /// to on; if the command is not installed the compositor just logs
    /// a warning and keeps running.
    pub input_method: bool,
    /// Input method command (split on whitespace; no shell quoting).
    pub input_method_command: String,
    /// Whether to start XWayland for X11 applications. Defaults to on;
    /// if the `Xwayland` binary is not installed the compositor just
    /// logs a warning, clears `DISPLAY`, and keeps running.
    pub xwayland: bool,
    /// Whether Super+D toggles the launcher （発車）. The launcher UI
    /// lives in the shell process; the compositor only forwards the
    /// toggle through the state file (see `crate::state_file`).
    pub launcher_key: bool,
    /// Whether Super+O toggles the overview （編成表）. Like the
    /// launcher, the UI lives in the shell process; the compositor
    /// only forwards the toggle through the state file.
    pub overview_key: bool,
    /// Whether PrintScreen / Super+Shift+S take a screenshot
    /// (full output, PNG). See `crate::screenshot`.
    pub screenshot_key: bool,
    /// Directory screenshots are saved to. `None` = `~/Pictures`.
    /// A leading `~/` is expanded.
    pub screenshot_dir: Option<String>,
    /// Whether to run `xrdb -merge ~/.Xresources` once XWayland is
    /// ready (only when both the file and `xrdb` exist), so X11 apps
    /// pick up font settings (e.g. xterm's double-size font for
    /// Japanese) without manual intervention.
    pub xresources: bool,
    /// Whether the shell serves `org.freedesktop.Notifications`
    /// （車内放送） and shows notification cards. Defaults to on;
    /// if another daemon already owns the bus name the shell logs
    /// a warning and runs without notifications. Only the built-in
    /// shell provides this — an external `shell_command` replaces
    /// it entirely.
    pub notifications: bool,
    /// Whether Super+L starts the lock client （入庫）. Disabling
    /// this only removes the keybind; an ext-session-lock client
    /// started some other way can still lock the session.
    pub lock_key: bool,
    /// Lock command (split on whitespace; no shell quoting) run
    /// by Super+L. Must be an ext-session-lock client; the
    /// default is swaylock with a black / LED-orange indicator
    /// (see [`DEFAULT_LOCK_COMMAND`]).
    pub lock_command: String,
    /// Whether to launch XDG autostart entries （出庫） from
    /// `$XDG_CONFIG_HOME/autostart` and `$XDG_CONFIG_DIRS/autostart`
    /// at session start. See `crate::autostart`.
    pub autostart: bool,
    /// Whether the bar shows volume / brightness / network
    /// indicators left of the clock. Each indicator hides itself
    /// when unavailable (no audio server, no backlight, ...).
    /// See `crate::indicators`. Only the built-in shell shows
    /// them — an external `shell_command` replaces it entirely.
    pub bar_indicators: bool,
    /// Whether the compositor handles volume/brightness media
    /// keys (XF86AudioRaiseVolume etc.) itself, via wpctl/pactl
    /// and brightnessctl/sysfs. When false the keys go to the
    /// focused client like any other key. Media keys also work
    /// while locked （入庫中） when enabled.
    pub media_keys: bool,
    /// Whether to wire up screen sharing via xdg-desktop-portal:
    /// export the session environment to systemd --user / D-Bus
    /// activation (udev backend only) and offer dmabuf buffers
    /// from wlr-screencopy for xdg-desktop-portal-wlr. When
    /// false, neither happens; grim-style shm screencopy and
    /// client dmabuf buffers still work. See `crate::portal`.
    pub portal: bool,
}

/// Default lock command: swaylock in Gauge colours (black
/// background, LED-orange ring/text, red on wrong password,
/// green while verifying). Every flag here is a documented
/// swaylock(1) option; colours are `rrggbb` without `#` (the
/// config parser treats `#` as a comment start, and swaylock
/// accepts the bare form).
pub const DEFAULT_LOCK_COMMAND: &str = "swaylock --color 000000 \
    --inside-color 0a0a0a --ring-color ff8c00 --text-color ff8c00 \
    --key-hl-color ffd23f --bs-hl-color ff3333 --separator-color 000000 \
    --line-color 000000 --inside-ver-color 0a0a0a \
    --ring-ver-color 2ecc71 --text-ver-color 2ecc71 --line-ver-color 000000 \
    --inside-wrong-color 1a0000 --ring-wrong-color ff3333 \
    --text-wrong-color ff3333 --line-wrong-color 000000 \
    --inside-clear-color 0a0a0a --ring-clear-color ff8c00 \
    --text-clear-color ff8c00 --line-clear-color 000000 \
    --indicator-radius 90 --indicator-thickness 8 --show-failed-attempts";

/// Default input method command.
pub const DEFAULT_INPUT_METHOD_COMMAND: &str = "fcitx5";

/// Environment variables handed to child processes (terminal, shell,
/// input method) so input methods work.
///
/// Wayland-native clients (foot, GTK4, Qt) talk to fcitx5 through
/// text-input-v3 / input-method-v2 directly and need no environment
/// variables; in particular `GTK_IM_MODULE` / `QT_IM_MODULE` must *not*
/// be forced, as that would route them through the legacy IM modules
/// instead of the Wayland protocol. `XMODIFIERS` is for X11/XWayland
/// clients, which reach fcitx5 through XIM.
pub fn input_method_env() -> [(&'static str, &'static str); 1] {
    [("XMODIFIERS", "@im=fcitx")]
}

impl Default for Config {
    fn default() -> Self {
        Self {
            terminal: None,
            default_layout: LayoutMode::default(),
            backend: BackendChoice::default(),
            workspaces: DEFAULT_WORKSPACES,
            layout_cycle_key: true,
            shell: true,
            shell_command: None,
            bar_height: DEFAULT_BAR_HEIGHT,
            bar_position: BarPosition::default(),
            input_method: true,
            input_method_command: DEFAULT_INPUT_METHOD_COMMAND.to_string(),
            xwayland: true,
            launcher_key: true,
            overview_key: true,
            screenshot_key: true,
            screenshot_dir: None,
            xresources: true,
            notifications: true,
            lock_key: true,
            lock_command: DEFAULT_LOCK_COMMAND.to_string(),
            autostart: true,
            bar_indicators: true,
            media_keys: true,
            portal: true,
        }
    }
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
                "workspaces" => {
                    if let Ok(n) = value.parse::<usize>() {
                        self.workspaces = clamp_workspaces(n);
                    }
                }
                "layout_cycle_key" => match value {
                    "true" => self.layout_cycle_key = true,
                    "false" => self.layout_cycle_key = false,
                    _ => {}
                },
                "shell" => match value {
                    "true" => self.shell = true,
                    "false" => self.shell = false,
                    _ => {}
                },
                "shell_command" if !value.is_empty() => {
                    self.shell_command = Some(value.to_string())
                }
                "bar_height" => {
                    if let Ok(n) = value.parse::<u32>() {
                        self.bar_height = clamp_bar_height(n);
                    }
                }
                "bar_position" => {
                    if let Some(position) = BarPosition::from_str(value) {
                        self.bar_position = position;
                    }
                }
                "input_method" => match value {
                    "true" => self.input_method = true,
                    "false" => self.input_method = false,
                    _ => {}
                },
                "input_method_command" if !value.is_empty() => {
                    self.input_method_command = value.to_string()
                }
                "xwayland" => match value {
                    "true" => self.xwayland = true,
                    "false" => self.xwayland = false,
                    _ => {}
                },
                "launcher_key" => match value {
                    "true" => self.launcher_key = true,
                    "false" => self.launcher_key = false,
                    _ => {}
                },
                "overview_key" => match value {
                    "true" => self.overview_key = true,
                    "false" => self.overview_key = false,
                    _ => {}
                },
                "screenshot_key" => match value {
                    "true" => self.screenshot_key = true,
                    "false" => self.screenshot_key = false,
                    _ => {}
                },
                "screenshot_dir" if !value.is_empty() => {
                    self.screenshot_dir = Some(value.to_string())
                }
                "xresources" => match value {
                    "true" => self.xresources = true,
                    "false" => self.xresources = false,
                    _ => {}
                },
                "notifications" => match value {
                    "true" => self.notifications = true,
                    "false" => self.notifications = false,
                    _ => {}
                },
                "lock_key" => match value {
                    "true" => self.lock_key = true,
                    "false" => self.lock_key = false,
                    _ => {}
                },
                "lock_command" if !value.is_empty() => self.lock_command = value.to_string(),
                "autostart" => match value {
                    "true" => self.autostart = true,
                    "false" => self.autostart = false,
                    _ => {}
                },
                "bar_indicators" => match value {
                    "true" => self.bar_indicators = true,
                    "false" => self.bar_indicators = false,
                    _ => {}
                },
                "media_keys" => match value {
                    "true" => self.media_keys = true,
                    "false" => self.media_keys = false,
                    _ => {}
                },
                "portal" => match value {
                    "true" => self.portal = true,
                    "false" => self.portal = false,
                    _ => {}
                },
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
        assert_eq!(config.workspaces, DEFAULT_WORKSPACES);
        assert!(config.layout_cycle_key);
        assert!(config.shell);
        assert!(config.shell_command.is_none());
        assert_eq!(config.bar_height, DEFAULT_BAR_HEIGHT);
        assert_eq!(config.bar_position, BarPosition::Top);
        assert!(config.input_method);
        assert_eq!(config.input_method_command, DEFAULT_INPUT_METHOD_COMMAND);
        assert!(config.xwayland);
        assert!(config.launcher_key);
        assert!(config.overview_key);
        assert!(config.screenshot_key);
        assert!(config.screenshot_dir.is_none());
        assert!(config.xresources);
        assert!(config.notifications);
        assert!(config.lock_key);
        assert_eq!(config.lock_command, DEFAULT_LOCK_COMMAND);
        assert!(config.autostart);
        assert!(config.bar_indicators);
        assert!(config.media_keys);
        assert!(config.portal);
    }

    #[test]
    fn parses_autostart_key() {
        let mut config = Config::default();
        config.parse("autostart = false\n");
        assert!(!config.autostart);
        // Invalid values must not clobber the previous one.
        config.parse("autostart = yes\n");
        assert!(!config.autostart);
        config.parse("autostart = true\n");
        assert!(config.autostart);
        assert!(config.bar_indicators);
        assert!(config.media_keys);
        assert!(config.lock_key);
    }

    #[test]
    fn parses_indicator_and_media_keys() {
        let mut config = Config::default();
        config.parse("bar_indicators = false\nmedia_keys = false\n");
        assert!(!config.bar_indicators);
        assert!(!config.media_keys);
        // Invalid values must not clobber the previous ones.
        config.parse("bar_indicators = yes\nmedia_keys = yes\n");
        assert!(!config.bar_indicators);
        assert!(!config.media_keys);
        config.parse("bar_indicators = true\nmedia_keys = true\n");
        assert!(config.bar_indicators);
        assert!(config.media_keys);
        assert!(config.autostart);
    }

    #[test]
    fn parses_portal_key() {
        let mut config = Config::default();
        config.parse("portal = false\n");
        assert!(!config.portal);
        // Invalid values must not clobber the previous one.
        config.parse("portal = yes\n");
        assert!(!config.portal);
        config.parse("portal = true\n");
        assert!(config.portal);
        assert!(config.media_keys);
    }

    #[test]
    fn parses_lock_keys() {
        let mut config = Config::default();
        config.parse("lock_key = false\nlock_command = \"swaylock -c 000000\"\n");
        assert!(!config.lock_key);
        assert_eq!(config.lock_command, "swaylock -c 000000");
        // Invalid / empty values must not clobber the previous ones.
        config.parse("lock_key = yes\nlock_command = \"\"\n");
        assert!(!config.lock_key);
        assert_eq!(config.lock_command, "swaylock -c 000000");
        config.parse("lock_key = true\n");
        assert!(config.lock_key);
        assert!(config.notifications);
    }

    #[test]
    fn default_lock_command_is_swaylock_with_documented_flags() {
        // Only swaylock(1) options may appear here; an unknown flag
        // makes swaylock exit immediately and the session never
        // locks. Colours carry no '#' (config comment character).
        let mut parts = DEFAULT_LOCK_COMMAND.split_whitespace();
        assert_eq!(parts.next(), Some("swaylock"));
        assert!(!DEFAULT_LOCK_COMMAND.contains('#'));
        for flag in [
            "--color",
            "--inside-color",
            "--ring-color",
            "--text-color",
            "--key-hl-color",
            "--bs-hl-color",
            "--separator-color",
            "--line-color",
            "--ring-ver-color",
            "--ring-wrong-color",
            "--indicator-radius",
            "--indicator-thickness",
            "--show-failed-attempts",
        ] {
            assert!(
                DEFAULT_LOCK_COMMAND.split_whitespace().any(|p| p == flag),
                "missing {flag}"
            );
        }
    }

    #[test]
    fn parses_notifications_key() {
        let mut config = Config::default();
        config.parse("notifications = false\n");
        assert!(!config.notifications);
        // Invalid values must not clobber the previous one.
        config.parse("notifications = yes\n");
        assert!(!config.notifications);
        config.parse("notifications = true\n");
        assert!(config.notifications);
        assert!(config.overview_key);
    }

    #[test]
    fn parses_xwayland_key() {
        let mut config = Config::default();
        config.parse("xwayland = false\n");
        assert!(!config.xwayland);
        // Invalid values must not clobber the previous one.
        config.parse("xwayland = yes\n");
        assert!(!config.xwayland);
        config.parse("xwayland = true\n");
        assert!(config.xwayland);
        assert!(config.launcher_key);
    }

    #[test]
    fn parses_launcher_key() {
        let mut config = Config::default();
        config.parse("launcher_key = false\n");
        assert!(!config.launcher_key);
        // Invalid values must not clobber the previous one.
        config.parse("launcher_key = yes\n");
        assert!(!config.launcher_key);
        config.parse("launcher_key = true\n");
        assert!(config.launcher_key);
    }

    #[test]
    fn parses_overview_key() {
        let mut config = Config::default();
        config.parse("overview_key = false\n");
        assert!(!config.overview_key);
        // Invalid values must not clobber the previous one.
        config.parse("overview_key = yes\n");
        assert!(!config.overview_key);
        config.parse("overview_key = true\n");
        assert!(config.overview_key);
        assert!(config.launcher_key);
    }

    #[test]
    fn parses_screenshot_and_xresources_keys() {
        let mut config = Config::default();
        config.parse(
            "screenshot_key = false\n\
             screenshot_dir = \"~/shots\"\n\
             xresources = false\n",
        );
        assert!(!config.screenshot_key);
        assert_eq!(config.screenshot_dir.as_deref(), Some("~/shots"));
        assert!(!config.xresources);
        // Invalid / empty values must not clobber the previous ones.
        config.parse("screenshot_key = yes\nscreenshot_dir = \"\"\nxresources = yes\n");
        assert!(!config.screenshot_key);
        assert_eq!(config.screenshot_dir.as_deref(), Some("~/shots"));
        assert!(!config.xresources);
    }

    #[test]
    fn parses_input_method_keys() {
        let mut config = Config::default();
        config.parse(
            "input_method = false\n\
             input_method_command = \"fcitx5 --verbose\"\n",
        );
        assert!(!config.input_method);
        assert_eq!(config.input_method_command, "fcitx5 --verbose");
        // Invalid / empty values must not clobber the previous ones.
        config.parse("input_method = yes\ninput_method_command = \"\"\n");
        assert!(!config.input_method);
        assert_eq!(config.input_method_command, "fcitx5 --verbose");
        config.parse("input_method = true\n");
        assert!(config.input_method);
    }

    #[test]
    fn input_method_env_is_xmodifiers_only() {
        // Wayland-native clients use text-input-v3 and need nothing;
        // GTK_IM_MODULE / QT_IM_MODULE must not be forced.
        assert_eq!(input_method_env(), [("XMODIFIERS", "@im=fcitx")]);
    }

    #[test]
    fn parses_known_keys_and_ignores_the_rest() {
        let mut config = Config::default();
        config.parse(
            "terminal = \"foot\"\n\
             default_layout = \"tiling\" # comment\n\
             backend = \"udev\"\n\
             unknown_key = \"whatever\"\n\
             backend = \"bogus\"\n\
             workspaces = 4\n\
             layout_cycle_key = false\n",
        );
        assert_eq!(config.terminal.as_deref(), Some("foot"));
        assert_eq!(config.default_layout, LayoutMode::Tiling);
        // The invalid later value must not clobber the valid one.
        assert_eq!(config.backend, BackendChoice::Udev);
        assert_eq!(config.workspaces, 4);
        assert!(!config.layout_cycle_key);
    }

    #[test]
    fn workspaces_are_clamped() {
        assert_eq!(clamp_workspaces(0), 1);
        assert_eq!(clamp_workspaces(9), 9);
        assert_eq!(clamp_workspaces(100), MAX_WORKSPACES);
        let mut config = Config::default();
        config.parse("workspaces = 0\n");
        assert_eq!(config.workspaces, 1);
        config.parse("workspaces = not-a-number\n");
        assert_eq!(config.workspaces, 1);
    }

    #[test]
    fn parses_shell_and_bar_keys() {
        let mut config = Config::default();
        config.parse(
            "shell = false\n\
             shell_command = \"my-shell --flag\"\n\
             bar_height = 999\n\
             bar_position = \"bottom\"\n",
        );
        assert!(!config.shell);
        assert_eq!(config.shell_command.as_deref(), Some("my-shell --flag"));
        assert_eq!(config.bar_height, 128);
        assert_eq!(config.bar_position, BarPosition::Bottom);
        config.parse("bar_height = 1\nbar_position = \"left\"\n");
        assert_eq!(config.bar_height, 16);
        assert_eq!(config.bar_position, BarPosition::Bottom);
    }

    #[test]
    fn layout_mode_cycles() {
        assert_eq!(LayoutMode::Floating.next(), LayoutMode::Tiling);
        assert_eq!(LayoutMode::Tiling.next(), LayoutMode::Fullscreen);
        assert_eq!(LayoutMode::Fullscreen.next(), LayoutMode::Floating);
    }
}
