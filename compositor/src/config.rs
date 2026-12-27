//! Minimal configuration stub.
//!
//! Gauge OS design principle: window management is *mixed* — floating,
//! tiling, fullscreen/focus, background and minimized are per-window /
//! per-workspace choices, not a global assumption — and new features should
//! generally be selectable via settings instead of forced. Configuration
//! lives in `~/.config/gauge/config.toml`; the compositor must run with
//! sensible defaults when the file does not exist.
//!
//! This stub intentionally parses the keys below with a tiny hand-rolled
//! parser (no extra dependency yet). Unknown keys and invalid values
//! never prevent startup: the offending line is ignored (the previous
//! value is kept) and collected as a [`ConfigWarning`] with its line
//! number. Normal startup logs those warnings, and
//! `gauge-comp --check-config` （設定点検） prints the config file
//! location, the effective settings and every warning, exiting
//! non-zero when there is at least one. A commented sample covering
//! every key lives in `session/config.toml.example` at the repository
//! root; a test parses it and requires zero warnings, so the sample
//! cannot drift from the parser.
//!
//! ```toml
//! # ~/.config/gauge/config.toml
//! terminal = "foot"          # terminal launched by Super+Return
//! default_layout = "floating" # "floating" | "tiling" | "formation" | "fullscreen"
//! formation_width_ratio = 0.5 # 連結レイアウトの1車両の幅（画面幅比 0.2..=1.0）
//! formation_in_cycle = true  # Super+T 循環に連結を含めるか
//! formation_focus_key = true # Super+←→ で前後の車両へフォーカス
//! animations = true          # 連結スクロール・転線・レイアウト切替の動き
//! animation_ms = 220         # 動きの長さ ms (0..=1000 にクランプ、0で即時)
//! backend = "auto"           # "auto" | "winit" | "udev"
//! workspaces = 9             # 番線の数 (1..=16 にクランプ)
//! layout_cycle_key = true    # Super+T でレイアウト循環切替を有効にするか
//! shell = true               # 発車標バーの自動起動
//! shell_command = "my-shell" # 外部シェル（未指定は内蔵 gauge-comp shell）
//! bar_height = 32            # 発車標バーの高さ px (16..=128 にクランプ)
//! bar_position = "top"       # "top" | "bottom"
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
//! theme = "led"              # 塗装テーマ（下記 Theme 参照）
//! settings_key = true        # Super+, で運転台（設定画面）を開閉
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
    /// 連結: windows coupled in one horizontal row （編成レイアウト）,
    /// scrolling sideways when the row exceeds the output width.
    Formation,
    /// 特急: fullscreen / focus.
    Fullscreen,
}

impl LayoutMode {
    pub const ALL: [Self; 4] = [
        Self::Floating,
        Self::Tiling,
        Self::Formation,
        Self::Fullscreen,
    ];
    pub(crate) fn from_str(s: &str) -> Option<Self> {
        match s {
            "floating" => Some(Self::Floating),
            "tiling" => Some(Self::Tiling),
            "formation" => Some(Self::Formation),
            "fullscreen" => Some(Self::Fullscreen),
            _ => None,
        }
    }

    /// Next mode in the Super+T cycle:
    /// Floating （普通） → Tiling （編成） → Formation （連結） →
    /// Fullscreen （特急） → Floating. With `formation_in_cycle`
    /// false the 連結 step is skipped (leaving 連結 still works).
    pub fn next(self) -> Self {
        self.next_in_cycle(true)
    }

    pub fn next_in_cycle(self, formation_in_cycle: bool) -> Self {
        match self {
            Self::Floating => Self::Tiling,
            Self::Tiling if formation_in_cycle => Self::Formation,
            Self::Tiling | Self::Formation => Self::Fullscreen,
            Self::Fullscreen => Self::Floating,
        }
    }

    /// Config / log name of the mode.
    pub fn name(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::Tiling => "tiling",
            Self::Formation => "formation",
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
    pub const ALL: [Self; 3] = [Self::Auto, Self::Winit, Self::Udev];
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "winit" => Some(Self::Winit),
            "udev" => Some(Self::Udev),
            _ => None,
        }
    }

    /// Config / log name of the backend choice.
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Winit => "winit",
            Self::Udev => "udev",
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
    pub const ALL: [Self; 2] = [Self::Top, Self::Bottom];
    pub(crate) fn from_str(s: &str) -> Option<Self> {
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

/// 塗装テーマ: colour scheme of the built-in shell （発車標バー /
/// ランチャー / 編成表 / 車内放送）. The actual colours live in
/// `crate::shell::Palette` (`Theme::palette`); this enum is only
/// the config-facing name. `Led` is the original departure-board
/// look and the default, so existing configs see no change.
/// An external `shell_command` replaces the built-in shell and is
/// unaffected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    /// 発車標LED: black + LED orange (the original look).
    #[default]
    Led,
    /// 国鉄特急色: cream + vermilion.
    Tokkyu,
    /// 貨物更新色: light grey + blue.
    Kamotsu,
    /// 蒸気機関車: near-black + brass gold.
    Sl,
    /// 新幹線: white + blue.
    Shinkansen,
    /// クリスマス特急: deep green + gold, with red alerts.
    Christmas,
    /// 初日の出特急: pre-dawn indigo + sunrise vermilion-orange.
    Shogatsu,
}

impl Theme {
    pub const ALL: [Self; 7] = [
        Self::Led,
        Self::Tokkyu,
        Self::Kamotsu,
        Self::Sl,
        Self::Shinkansen,
        Self::Christmas,
        Self::Shogatsu,
    ];
    pub(crate) fn from_str(s: &str) -> Option<Self> {
        match s {
            "led" => Some(Self::Led),
            "tokkyu" => Some(Self::Tokkyu),
            "kamotsu" => Some(Self::Kamotsu),
            "sl" => Some(Self::Sl),
            "shinkansen" => Some(Self::Shinkansen),
            "christmas" => Some(Self::Christmas),
            "shogatsu" => Some(Self::Shogatsu),
            _ => None,
        }
    }

    /// Config / log name of the theme.
    pub fn name(self) -> &'static str {
        match self {
            Self::Led => "led",
            Self::Tokkyu => "tokkyu",
            Self::Kamotsu => "kamotsu",
            Self::Sl => "sl",
            Self::Shinkansen => "shinkansen",
            Self::Christmas => "christmas",
            Self::Shogatsu => "shogatsu",
        }
    }
}

/// Default bar height in logical pixels.
pub const DEFAULT_BAR_HEIGHT: u32 = 32;

pub fn clamp_bar_height(n: u32) -> u32 {
    n.clamp(16, 128)
}

/// Default 連結 (formation) car width as a fraction of output width.
pub const DEFAULT_FORMATION_WIDTH_RATIO: f64 = 0.5;

pub fn clamp_formation_width_ratio(ratio: f64) -> f64 {
    if ratio.is_finite() {
        ratio.clamp(0.2, 1.0)
    } else {
        DEFAULT_FORMATION_WIDTH_RATIO
    }
}

/// Default animation duration in milliseconds （動きの長さ）.
/// Short enough to feel responsive, long enough to read as a
/// train settling into place.
pub const DEFAULT_ANIMATION_MS: u32 = 220;

pub fn clamp_animation_ms(n: u32) -> u32 {
    n.min(1000)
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
    /// 塗装テーマ (colour scheme) of the built-in shell. See
    /// [`Theme`]; only the built-in shell is affected — an
    /// external `shell_command` replaces it entirely.
    pub theme: Theme,
    /// Whether Super+, toggles the settings overlay （運転台）.
    /// The UI lives in the shell process; disabling this only
    /// removes the keybind (the config file stays editable).
    pub settings_key: bool,
    /// 連結 layout: width of one car as a fraction of the usable
    /// width, clamped to 0.2..=1.0.
    pub formation_width_ratio: f64,
    /// Whether Super+T cycle includes 連結 (formation).
    pub formation_in_cycle: bool,
    /// Whether Super+Left/Right moves focus to the previous/next
    /// window (scrolling 連結 to follow).
    pub formation_focus_key: bool,
    /// Whether window motion is animated: 連結 scrolling, 転線
    /// (workspace switch) slide-in, and window position
    /// interpolation on layout switches / window open-close.
    /// Only positions move; sizes apply immediately. See
    /// `crate::animation`.
    pub animations: bool,
    /// Animation duration in milliseconds, clamped to 0..=1000.
    /// 0 means instant even when `animations` is on.
    pub animation_ms: u32,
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
            theme: Theme::default(),
            settings_key: true,
            formation_width_ratio: DEFAULT_FORMATION_WIDTH_RATIO,
            formation_in_cycle: true,
            formation_focus_key: true,
            animations: true,
            animation_ms: DEFAULT_ANIMATION_MS,
        }
    }
}

/// Every key the parser understands, in the order used by the sample
/// config (`session/config.toml.example`) and by
/// [`Config::summary_lines`]. A test checks that the sample covers
/// exactly these keys, so adding a field means adding it here, to the
/// sample and to the summary.
pub const CONFIG_KEYS: &[&str] = &[
    "terminal",
    "default_layout",
    "backend",
    "workspaces",
    "layout_cycle_key",
    "shell",
    "shell_command",
    "bar_height",
    "bar_position",
    "input_method",
    "input_method_command",
    "xwayland",
    "launcher_key",
    "overview_key",
    "screenshot_key",
    "screenshot_dir",
    "xresources",
    "notifications",
    "lock_key",
    "lock_command",
    "autostart",
    "bar_indicators",
    "media_keys",
    "portal",
    "theme",
    "settings_key",
    "formation_width_ratio",
    "formation_in_cycle",
    "formation_focus_key",
    "animations",
    "animation_ms",
];

/// One problem found while reading the config file: an unknown key,
/// an invalid value, an empty string where a command/path is needed,
/// a malformed line, and so on. Warnings never prevent startup; the
/// offending line is ignored and the previous value is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigWarning {
    /// 1-based line number in the config file, or 0 for a problem
    /// with the file as a whole (unreadable, location unknown).
    pub line: usize,
    /// Human-readable explanation (Japanese, like the sample config).
    pub message: String,
}

impl ConfigWarning {
    fn new(line: usize, message: String) -> Self {
        Self { line, message }
    }

    fn file_level(message: String) -> Self {
        Self { line: 0, message }
    }
}

impl std::fmt::Display for ConfigWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line == 0 {
            write!(f, "{}", self.message)
        } else {
            write!(f, "{}行目: {}", self.line, self.message)
        }
    }
}

/// Result of loading the config file: the effective settings plus
/// everything `gauge-comp --check-config` needs to report.
#[derive(Debug, Clone)]
pub struct ConfigLoad {
    /// Effective settings (defaults merged with the file).
    pub config: Config,
    /// Where the config file was looked for; `None` when neither
    /// `XDG_CONFIG_HOME` nor `HOME` gave a usable location.
    pub path: Option<PathBuf>,
    /// Whether a file was actually there (and read, or attempted).
    pub file_exists: bool,
    /// Problems found, in file order. Empty means a clean config.
    pub warnings: Vec<ConfigWarning>,
}

impl ConfigLoad {
    /// Process exit code for `--check-config`: 0 when clean, 1 when
    /// there is at least one warning.
    pub fn exit_code(&self) -> i32 {
        if self.warnings.is_empty() { 0 } else { 1 }
    }

    /// The `--check-config` report （設定点検）: file location, the
    /// effective settings and every warning.
    pub fn report(&self) -> String {
        let mut out = String::from("Gauge OS 設定点検（--check-config）\n");
        match &self.path {
            Some(path) => out.push_str(&format!("設定ファイル: {}\n", path.display())),
            None => out.push_str(
                "設定ファイル: 場所を特定できません\
                 （HOME / XDG_CONFIG_HOME を確認してください）\n",
            ),
        }
        if self.file_exists {
            out.push_str("状態: ファイルが見つかりました\n");
        } else if self.path.is_some() {
            out.push_str("状態: ファイルがありません（既定値で起動します）\n");
        } else {
            out.push_str("状態: 既定値で起動します\n");
        }
        out.push_str("実効設定:\n");
        for line in self.config.summary_lines() {
            out.push_str(&format!("  {line}\n"));
        }
        if self.warnings.is_empty() {
            out.push_str("警告: なし\n");
            out.push_str("結果: OK（警告なし）");
        } else {
            out.push_str(&format!("警告: {}件\n", self.warnings.len()));
            for warning in &self.warnings {
                out.push_str(&format!("  {warning}\n"));
            }
            out.push_str(&format!(
                "結果: NG（警告{}件。起動はできますが、\
                 該当行は無視されるか前の値のままです）",
                self.warnings.len()
            ));
        }
        out
    }
}

impl Config {
    /// Load `~/.config/gauge/config.toml` if present; defaults otherwise.
    /// Parse errors never prevent startup — unknown/invalid lines are
    /// ignored. Use [`Config::load_detailed`] to also get the warnings.
    pub fn load() -> Self {
        Self::load_detailed().config
    }

    /// Like [`Config::load`], but also returns where the file was
    /// looked for, whether it existed, and every warning collected
    /// while parsing it. This is what `--check-config` reports and
    /// what normal startup logs.
    pub fn load_detailed() -> ConfigLoad {
        Self::load_from_path(config_path())
    }

    pub(crate) fn load_from_path(path: Option<PathBuf>) -> ConfigLoad {
        let Some(path) = path else {
            return ConfigLoad {
                config: Config::default(),
                path: None,
                file_exists: false,
                warnings: vec![ConfigWarning::file_level(
                    "設定ファイルの場所を特定できません\
                     （HOME / XDG_CONFIG_HOME を確認してください）。\
                     既定値を使います"
                        .to_string(),
                )],
            };
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let mut config = Config::default();
                let warnings = config.parse_with_warnings(&text);
                ConfigLoad {
                    config,
                    path: Some(path),
                    file_exists: true,
                    warnings,
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => ConfigLoad {
                config: Config::default(),
                path: Some(path),
                file_exists: false,
                warnings: Vec::new(),
            },
            Err(err) => ConfigLoad {
                config: Config::default(),
                file_exists: path.exists(),
                path: Some(path),
                warnings: vec![ConfigWarning::file_level(format!(
                    "設定ファイルを読めませんでした（{err}）。既定値を使います"
                ))],
            },
        }
    }

    /// Effective settings as `key = value` lines, one per key in
    /// [`CONFIG_KEYS`] order. Unset optional keys say what happens
    /// instead, so the summary stands on its own.
    pub fn summary_lines(&self) -> Vec<String> {
        vec![
            match &self.terminal {
                Some(value) => format!("terminal = {value:?}"),
                None => "terminal = (未設定: $TERMINAL → foot → weston-terminal)".to_string(),
            },
            format!("default_layout = {}", self.default_layout.name()),
            format!("backend = {}", self.backend.name()),
            format!("workspaces = {}", self.workspaces),
            format!("layout_cycle_key = {}", self.layout_cycle_key),
            format!("shell = {}", self.shell),
            match &self.shell_command {
                Some(value) => format!("shell_command = {value:?}"),
                None => "shell_command = (未設定: 内蔵シェル gauge-comp shell)".to_string(),
            },
            format!("bar_height = {}", self.bar_height),
            format!("bar_position = {}", self.bar_position.name()),
            format!("input_method = {}", self.input_method),
            format!("input_method_command = {:?}", self.input_method_command),
            format!("xwayland = {}", self.xwayland),
            format!("launcher_key = {}", self.launcher_key),
            format!("overview_key = {}", self.overview_key),
            format!("screenshot_key = {}", self.screenshot_key),
            match &self.screenshot_dir {
                Some(value) => format!("screenshot_dir = {value:?}"),
                None => "screenshot_dir = (未設定: ~/Pictures)".to_string(),
            },
            format!("xresources = {}", self.xresources),
            format!("notifications = {}", self.notifications),
            format!("lock_key = {}", self.lock_key),
            format!("lock_command = {:?}", self.lock_command),
            format!("autostart = {}", self.autostart),
            format!("bar_indicators = {}", self.bar_indicators),
            format!("media_keys = {}", self.media_keys),
            format!("portal = {}", self.portal),
            format!("theme = {}", self.theme.name()),
            format!("settings_key = {}", self.settings_key),
            format!("formation_width_ratio = {}", self.formation_width_ratio),
            format!("formation_in_cycle = {}", self.formation_in_cycle),
            format!("formation_focus_key = {}", self.formation_focus_key),
            format!("animations = {}", self.animations),
            format!("animation_ms = {}", self.animation_ms),
        ]
    }

    /// Warning-discarding wrapper kept for the older unit tests.
    #[cfg(test)]
    fn parse(&mut self, text: &str) {
        let _ = self.parse_with_warnings(text);
    }

    /// Parse config text, applying every valid line and collecting a
    /// warning (with line number) for each unknown key, invalid or
    /// empty value, malformed line, duplicate key and clamped number.
    /// Invalid lines never clobber the previous value.
    fn parse_with_warnings(&mut self, text: &str) -> Vec<ConfigWarning> {
        let mut warnings = Vec::new();
        let mut seen: Vec<&str> = Vec::new();
        for (index, raw_line) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                warnings.push(ConfigWarning::new(
                    line_no,
                    format!(
                        "セクション見出し {line:?} は未対応です\
                         （キーは見出しなしで並べてください）。この行は無視します"
                    ),
                ));
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                warnings.push(ConfigWarning::new(
                    line_no,
                    format!(
                        "設定行として読めません\
                         （key = value の形にしてください）: {line:?}"
                    ),
                ));
                continue;
            };
            let key = key.trim();
            // Strip a trailing comment and surrounding quotes.
            let value = value
                .split('#')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"');
            if !CONFIG_KEYS.contains(&key) {
                warnings.push(ConfigWarning::new(
                    line_no,
                    format!(
                        "未知のキー {key:?} は無視します\
                         （使えるキーは session/config.toml.example を参照）"
                    ),
                ));
                continue;
            }
            if seen.contains(&key) {
                warnings.push(ConfigWarning::new(
                    line_no,
                    format!(
                        "キー {key:?} が重複しています\
                         （有効な後続の値が優先されます）"
                    ),
                ));
            } else {
                seen.push(key);
            }
            match key {
                "terminal" => {
                    set_optional_string(&mut self.terminal, &mut warnings, line_no, key, value)
                }
                "default_layout" => match LayoutMode::from_str(value) {
                    Some(mode) => self.default_layout = mode,
                    None => warnings.push(invalid_value(
                        line_no,
                        key,
                        value,
                        "floating / tiling / formation / fullscreen",
                    )),
                },
                "backend" => match BackendChoice::from_str(value) {
                    Some(backend) => self.backend = backend,
                    None => {
                        warnings.push(invalid_value(line_no, key, value, "auto / winit / udev"))
                    }
                },
                "workspaces" => match value.parse::<usize>() {
                    Ok(n) => {
                        let clamped = clamp_workspaces(n);
                        if clamped != n {
                            warnings.push(ConfigWarning::new(
                                line_no,
                                format!(
                                    "workspaces の値 {n} は範囲外のため {clamped} \
                                     にクランプします（1..={MAX_WORKSPACES}）"
                                ),
                            ));
                        }
                        self.workspaces = clamped;
                    }
                    Err(_) => warnings.push(invalid_value(line_no, key, value, "整数")),
                },
                "layout_cycle_key" => set_bool(
                    &mut self.layout_cycle_key,
                    &mut warnings,
                    line_no,
                    key,
                    value,
                ),
                "shell" => set_bool(&mut self.shell, &mut warnings, line_no, key, value),
                "shell_command" => {
                    set_optional_string(&mut self.shell_command, &mut warnings, line_no, key, value)
                }
                "bar_height" => match value.parse::<u32>() {
                    Ok(n) => {
                        let clamped = clamp_bar_height(n);
                        if clamped != n {
                            warnings.push(ConfigWarning::new(
                                line_no,
                                format!(
                                    "bar_height の値 {n} は範囲外のため {clamped} \
                                     にクランプします（16..=128）"
                                ),
                            ));
                        }
                        self.bar_height = clamped;
                    }
                    Err(_) => warnings.push(invalid_value(line_no, key, value, "整数")),
                },
                "bar_position" => match BarPosition::from_str(value) {
                    Some(position) => self.bar_position = position,
                    None => warnings.push(invalid_value(line_no, key, value, "top / bottom")),
                },
                "input_method" => {
                    set_bool(&mut self.input_method, &mut warnings, line_no, key, value)
                }
                "input_method_command" => set_required_string(
                    &mut self.input_method_command,
                    &mut warnings,
                    line_no,
                    key,
                    value,
                ),
                "xwayland" => set_bool(&mut self.xwayland, &mut warnings, line_no, key, value),
                "launcher_key" => {
                    set_bool(&mut self.launcher_key, &mut warnings, line_no, key, value)
                }
                "overview_key" => {
                    set_bool(&mut self.overview_key, &mut warnings, line_no, key, value)
                }
                "screenshot_key" => {
                    set_bool(&mut self.screenshot_key, &mut warnings, line_no, key, value)
                }
                "screenshot_dir" => set_optional_string(
                    &mut self.screenshot_dir,
                    &mut warnings,
                    line_no,
                    key,
                    value,
                ),
                "xresources" => set_bool(&mut self.xresources, &mut warnings, line_no, key, value),
                "notifications" => {
                    set_bool(&mut self.notifications, &mut warnings, line_no, key, value)
                }
                "lock_key" => set_bool(&mut self.lock_key, &mut warnings, line_no, key, value),
                "lock_command" => {
                    set_required_string(&mut self.lock_command, &mut warnings, line_no, key, value)
                }
                "autostart" => set_bool(&mut self.autostart, &mut warnings, line_no, key, value),
                "bar_indicators" => {
                    set_bool(&mut self.bar_indicators, &mut warnings, line_no, key, value)
                }
                "media_keys" => set_bool(&mut self.media_keys, &mut warnings, line_no, key, value),
                "portal" => set_bool(&mut self.portal, &mut warnings, line_no, key, value),
                "theme" => match Theme::from_str(value) {
                    Some(theme) => self.theme = theme,
                    None => warnings.push(invalid_value(
                        line_no,
                        key,
                        value,
                        "led / tokkyu / kamotsu / sl / shinkansen / christmas / shogatsu",
                    )),
                },
                "settings_key" => {
                    set_bool(&mut self.settings_key, &mut warnings, line_no, key, value)
                }
                "formation_width_ratio" => match value.parse::<f64>() {
                    Ok(ratio) if ratio.is_finite() => {
                        let clamped = clamp_formation_width_ratio(ratio);
                        if clamped != ratio {
                            warnings.push(ConfigWarning::new(
                                line_no,
                                format!(
                                    "formation_width_ratio の値 {ratio} は範囲外のため {clamped} \
                                     にクランプします（0.2..=1.0）"
                                ),
                            ));
                        }
                        self.formation_width_ratio = clamped;
                    }
                    _ => warnings.push(invalid_value(line_no, key, value, "0.2..=1.0 の数値")),
                },
                "formation_in_cycle" => set_bool(
                    &mut self.formation_in_cycle,
                    &mut warnings,
                    line_no,
                    key,
                    value,
                ),
                "formation_focus_key" => set_bool(
                    &mut self.formation_focus_key,
                    &mut warnings,
                    line_no,
                    key,
                    value,
                ),
                "animations" => set_bool(&mut self.animations, &mut warnings, line_no, key, value),
                "animation_ms" => match value.parse::<u32>() {
                    Ok(n) => {
                        let clamped = clamp_animation_ms(n);
                        if clamped != n {
                            warnings.push(ConfigWarning::new(
                                line_no,
                                format!(
                                    "animation_ms の値 {n} は範囲外のため {clamped} \
                                     にクランプします（0..=1000）"
                                ),
                            ));
                        }
                        self.animation_ms = clamped;
                    }
                    _ => warnings.push(invalid_value(line_no, key, value, "0..=1000 の整数")),
                },
                // CONFIG_KEYS was checked above, so this is unreachable;
                // keep a warning instead of panicking if the two drift.
                _ => warnings.push(ConfigWarning::new(
                    line_no,
                    format!("未知のキー {key:?} は無視します"),
                )),
            }
        }
        warnings
    }
}

fn invalid_value(line: usize, key: &str, value: &str, expected: &str) -> ConfigWarning {
    ConfigWarning::new(
        line,
        format!("{key} の値 {value:?} は不正です（{expected}）。前の値を維持します"),
    )
}

fn set_bool(
    slot: &mut bool,
    warnings: &mut Vec<ConfigWarning>,
    line: usize,
    key: &str,
    value: &str,
) {
    match value {
        "true" => *slot = true,
        "false" => *slot = false,
        _ => warnings.push(invalid_value(line, key, value, "true / false")),
    }
}

fn set_optional_string(
    slot: &mut Option<String>,
    warnings: &mut Vec<ConfigWarning>,
    line: usize,
    key: &str,
    value: &str,
) {
    if value.trim().is_empty() {
        warnings.push(ConfigWarning::new(
            line,
            format!("{key} が空です。前の値を維持します"),
        ));
    } else {
        *slot = Some(value.to_string());
    }
}

fn set_required_string(
    slot: &mut String,
    warnings: &mut Vec<ConfigWarning>,
    line: usize,
    key: &str,
    value: &str,
) {
    if value.trim().is_empty() {
        warnings.push(ConfigWarning::new(
            line,
            format!("{key} が空です。前の値を維持します"),
        ));
    } else {
        *slot = value.to_string();
    }
}

pub(crate) fn config_path() -> Option<PathBuf> {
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
        assert_eq!(config.theme, Theme::Led);
        assert!(config.settings_key);
        assert_eq!(config.formation_width_ratio, DEFAULT_FORMATION_WIDTH_RATIO);
        assert!(config.formation_in_cycle);
        assert!(config.formation_focus_key);
        assert!(config.animations);
        assert_eq!(config.animation_ms, DEFAULT_ANIMATION_MS);
        assert!(config.autostart);
        assert!(config.bar_indicators);
        assert!(config.media_keys);
        assert!(config.portal);
        assert_eq!(config.theme, Theme::Led);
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
    fn parses_settings_key() {
        let mut config = Config::default();
        config.parse("settings_key = false\n");
        assert!(!config.settings_key);
        config.parse("settings_key = yes\n");
        assert!(!config.settings_key);
        config.parse("settings_key = true\n");
        assert!(config.settings_key);
    }

    #[test]
    fn parses_formation_keys_and_cycle() {
        let mut config = Config::default();
        config.parse(
            "default_layout = \"formation\"\nformation_width_ratio = 0.75\nformation_in_cycle = false\nformation_focus_key = false\n",
        );
        assert_eq!(config.default_layout, LayoutMode::Formation);
        assert_eq!(config.formation_width_ratio, 0.75);
        assert!(!config.formation_in_cycle);
        assert!(!config.formation_focus_key);
        config.parse("formation_width_ratio = 9\n");
        assert_eq!(config.formation_width_ratio, 1.0);
        config.parse("formation_width_ratio = wide\n");
        assert_eq!(config.formation_width_ratio, 1.0);
        assert_eq!(LayoutMode::Tiling.next(), LayoutMode::Formation);
        assert_eq!(LayoutMode::Formation.next(), LayoutMode::Fullscreen);
        assert_eq!(
            LayoutMode::Tiling.next_in_cycle(false),
            LayoutMode::Fullscreen
        );
        assert_eq!(
            LayoutMode::Formation.next_in_cycle(false),
            LayoutMode::Fullscreen
        );
    }

    #[test]
    fn parses_animation_keys() {
        let mut config = Config::default();
        config.parse("animations = false\nanimation_ms = 350\n");
        assert!(!config.animations);
        assert_eq!(config.animation_ms, 350);
        // Out of range clamps; invalid values keep the previous one.
        config.parse("animation_ms = 99999\n");
        assert_eq!(config.animation_ms, 1000);
        config.parse("animations = yes\nanimation_ms = fast\n");
        assert!(!config.animations);
        assert_eq!(config.animation_ms, 1000);
        config.parse("animations = true\nanimation_ms = 0\n");
        assert!(config.animations);
        assert_eq!(config.animation_ms, 0);
        assert_eq!(clamp_animation_ms(220), 220);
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
    fn warnings_collect_unknown_and_invalid_with_line_numbers() {
        let mut config = Config::default();
        config.parse("backend = \"udev\"\nworkspaces = 4\n");
        let warnings = config.parse_with_warnings(
            "# comment\n\
             unknown_key = \"whatever\"\n\
             backend = \"bogus\"\n\
             workspaces = not-a-number\n\
             portal = yes\n\
             bar_position = \"left\"\n",
        );
        let lines: Vec<usize> = warnings.iter().map(|w| w.line).collect();
        assert_eq!(lines, vec![2, 3, 4, 5, 6]);
        assert!(warnings[0].message.contains("unknown_key"), "{warnings:?}");
        assert!(warnings[1].message.contains("backend"), "{warnings:?}");
        assert!(warnings[2].message.contains("workspaces"), "{warnings:?}");
        assert!(warnings[3].message.contains("portal"), "{warnings:?}");
        assert!(warnings[4].message.contains("bar_position"), "{warnings:?}");
        // Display carries the line number for logs and --check-config.
        assert!(warnings[0].to_string().starts_with("2行目: "));
        // Invalid values must not clobber the previous ones.
        assert_eq!(config.backend, BackendChoice::Udev);
        assert_eq!(config.workspaces, 4);
        assert!(config.portal);
        assert_eq!(config.bar_position, BarPosition::Top);
    }

    #[test]
    fn warnings_cover_empty_malformed_section_duplicate_and_clamp() {
        let mut config = Config::default();
        config.parse("terminal = \"foot\"\nlock_command = \"swaylock\"\n");
        let warnings = config.parse_with_warnings(
            "terminal = \"\"\n\
             lock_command = \"   \"\n\
             this is not a setting\n\
             [section]\n\
             workspaces = 100\n\
             workspaces = 3\n\
             bar_height = 1\n",
        );
        let lines: Vec<usize> = warnings.iter().map(|w| w.line).collect();
        assert_eq!(lines, vec![1, 2, 3, 4, 5, 6, 7], "{warnings:?}");
        assert!(warnings[0].message.contains("terminal"), "{warnings:?}");
        assert!(warnings[1].message.contains("lock_command"), "{warnings:?}");
        assert!(warnings[4].message.contains("クランプ"), "{warnings:?}");
        assert!(warnings[5].message.contains("重複"), "{warnings:?}");
        // Empty strings keep the previous value; the later valid
        // duplicate wins; clamped numbers still apply.
        assert_eq!(config.terminal.as_deref(), Some("foot"));
        assert_eq!(config.lock_command, "swaylock");
        assert_eq!(config.workspaces, 3);
        assert_eq!(config.bar_height, 16);
    }

    #[test]
    fn valid_config_produces_no_warnings() {
        let mut config = Config::default();
        let warnings = config.parse_with_warnings(
            "terminal = \"foot\"\n\
             default_layout = \"tiling\"\n\
             backend = \"winit\"\n\
             workspaces = 9\n\
             bar_height = 32\n\
             bar_position = \"bottom\"\n\
             portal = false\n",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn sample_config_parses_without_warnings_and_covers_all_keys() {
        // The shipped sample must stay in sync with the parser: every
        // known key appears in it (active or commented out when the
        // default is "unset"), it parses with zero warnings, and
        // copying it verbatim keeps the defaults.
        let sample = include_str!("../../session/config.toml.example");
        for key in CONFIG_KEYS {
            let present = sample.lines().any(|line| {
                let line = line.trim().trim_start_matches('#').trim();
                line.split_once('=')
                    .is_some_and(|(name, _)| name.trim() == *key)
            });
            assert!(present, "sample is missing key {key}");
        }
        let mut config = Config::default();
        let warnings = config.parse_with_warnings(sample);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(config.terminal.is_none());
        assert!(config.shell_command.is_none());
        assert!(config.screenshot_dir.is_none());
        assert_eq!(config.lock_command, DEFAULT_LOCK_COMMAND);
        assert_eq!(config.summary_lines(), Config::default().summary_lines());
    }

    #[test]
    fn summary_lines_cover_all_keys_in_order() {
        let lines = Config::default().summary_lines();
        assert_eq!(lines.len(), CONFIG_KEYS.len());
        for (line, key) in lines.iter().zip(CONFIG_KEYS) {
            assert!(
                line.starts_with(&format!("{key} = ")),
                "summary line {line:?} should start with {key}"
            );
        }
    }

    #[test]
    fn check_report_and_exit_code_reflect_warnings() {
        let clean = ConfigLoad {
            config: Config::default(),
            path: Some(PathBuf::from("/tmp/gauge/config.toml")),
            file_exists: false,
            warnings: Vec::new(),
        };
        assert_eq!(clean.exit_code(), 0);
        let report = clean.report();
        assert!(report.contains("/tmp/gauge/config.toml"), "{report}");
        assert!(report.contains("ファイルがありません"), "{report}");
        assert!(report.contains("bar_indicators = true"), "{report}");
        assert!(report.contains("警告: なし"), "{report}");
        assert!(report.contains("結果: OK"), "{report}");

        let mut config = Config::default();
        let warnings = config.parse_with_warnings("bogus_key = 1\nportal = yes\n");
        let dirty = ConfigLoad {
            config,
            path: Some(PathBuf::from("/tmp/gauge/config.toml")),
            file_exists: true,
            warnings,
        };
        assert_eq!(dirty.exit_code(), 1);
        let report = dirty.report();
        assert!(report.contains("ファイルが見つかりました"), "{report}");
        assert!(report.contains("警告: 2件"), "{report}");
        assert!(report.contains("1行目: "), "{report}");
        assert!(report.contains("2行目: "), "{report}");
        assert!(report.contains("結果: NG"), "{report}");
    }

    #[test]
    fn load_from_path_handles_missing_and_present_files() {
        let missing = Config::load_from_path(Some(PathBuf::from(
            "/nonexistent-gauge-test-dir/config.toml",
        )));
        assert!(!missing.file_exists);
        assert!(missing.warnings.is_empty(), "{:?}", missing.warnings);
        assert_eq!(missing.exit_code(), 0);

        let path =
            std::env::temp_dir().join(format!("gauge-config-test-{}.toml", std::process::id()));
        std::fs::write(&path, "workspaces = 5\nbogus_key = 1\n").unwrap();
        let loaded = Config::load_from_path(Some(path.clone()));
        let _ = std::fs::remove_file(&path);
        assert!(loaded.file_exists);
        assert_eq!(loaded.config.workspaces, 5);
        assert_eq!(loaded.warnings.len(), 1);
        assert_eq!(loaded.warnings[0].line, 2);
        assert_eq!(loaded.exit_code(), 1);

        let unknown = Config::load_from_path(None);
        assert!(unknown.path.is_none());
        assert_eq!(unknown.exit_code(), 1);
        assert!(unknown.report().contains("場所を特定できません"));
    }

    #[test]
    fn parses_theme_key() {
        let mut config = Config::default();
        assert_eq!(config.theme, Theme::Led);
        for (value, theme) in [
            ("led", Theme::Led),
            ("tokkyu", Theme::Tokkyu),
            ("kamotsu", Theme::Kamotsu),
            ("sl", Theme::Sl),
            ("shinkansen", Theme::Shinkansen),
            ("christmas", Theme::Christmas),
            ("shogatsu", Theme::Shogatsu),
        ] {
            let warnings = config.parse_with_warnings(&format!("theme = \"{value}\"\n"));
            assert!(warnings.is_empty(), "{value}: {warnings:?}");
            assert_eq!(config.theme, theme);
            assert_eq!(config.theme.name(), value);
        }
        // Invalid values warn (naming the valid ones) and must not
        // clobber the previous theme.
        let warnings = config.parse_with_warnings("theme = \"yamanote\"\n");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].line, 1);
        assert!(warnings[0].message.contains("theme"), "{warnings:?}");
        assert!(
            warnings[0]
                .message
                .contains("led / tokkyu / kamotsu / sl / shinkansen / christmas / shogatsu"),
            "{warnings:?}"
        );
        assert_eq!(config.theme, Theme::Christmas);
        // Summary (and thus --check-config) shows the theme.
        assert!(
            config
                .summary_lines()
                .iter()
                .any(|line| line == "theme = christmas")
        );
    }

    #[test]
    fn layout_mode_cycles() {
        assert_eq!(LayoutMode::Floating.next(), LayoutMode::Tiling);
        assert_eq!(LayoutMode::Tiling.next(), LayoutMode::Formation);
        assert_eq!(LayoutMode::Formation.next(), LayoutMode::Fullscreen);
        assert_eq!(LayoutMode::Fullscreen.next(), LayoutMode::Floating);
    }
}
