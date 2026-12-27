//! 運転台 (settings overlay) logic: the Super+, settings screen.
//!
//! The UI lives in the shell process (see `crate::shell`); this
//! module is the pure logic behind it, kept separate so it can be
//! unit-tested without a Wayland connection, like `crate::launcher`
//! and `crate::overview`:
//!
//! - the list of safely editable items (choices, numbers and
//!   ON/OFF switches). Command / path string keys (`terminal`,
//!   `shell_command`, `input_method_command`, `screenshot_dir`,
//!   `lock_command`) are deliberately not editable here — they
//!   stay hand-edited in the config file,
//! - selection movement and value cycling / stepping,
//! - saving one changed key back to `~/.config/gauge/config.toml`,
//!   replacing the existing line (keeping its trailing comment)
//!   or appending a new one, and preserving every other line.
//!
//! Changes are written to the file immediately. The shell applies
//! a theme change to itself right away; everything else takes
//! effect on the next gauge-comp restart (the overlay says so).

use std::path::{Path, PathBuf};

use crate::config::{
    BarPosition, Config, LayoutMode, Theme, clamp_animation_ms, clamp_bar_height,
    clamp_formation_width_ratio, clamp_workspaces,
};

/// One editable row in the 運転台.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingItem {
    Theme,
    BarPosition,
    BarHeight,
    BarIndicators,
    Notifications,
    Workspaces,
    DefaultLayout,
    LayoutCycleKey,
    LauncherKey,
    OverviewKey,
    SettingsKey,
    ScreenshotKey,
    LockKey,
    MediaKeys,
    InputMethod,
    Xwayland,
    Xresources,
    Autostart,
    Portal,
    Shell,
    Backend,
    FormationWidthRatio,
    FormationInCycle,
    FormationFocusKey,
    Animations,
    AnimationMs,
}

/// Every row, in display order: appearance first, then the
/// keybind / feature switches, then session-wide choices.
pub const SETTING_ITEMS: &[SettingItem] = &[
    SettingItem::Theme,
    SettingItem::BarPosition,
    SettingItem::BarHeight,
    SettingItem::BarIndicators,
    SettingItem::Notifications,
    SettingItem::Workspaces,
    SettingItem::DefaultLayout,
    SettingItem::LayoutCycleKey,
    SettingItem::LauncherKey,
    SettingItem::OverviewKey,
    SettingItem::SettingsKey,
    SettingItem::ScreenshotKey,
    SettingItem::LockKey,
    SettingItem::MediaKeys,
    SettingItem::InputMethod,
    SettingItem::Xwayland,
    SettingItem::Xresources,
    SettingItem::Autostart,
    SettingItem::Portal,
    SettingItem::Shell,
    SettingItem::Backend,
    SettingItem::FormationWidthRatio,
    SettingItem::FormationInCycle,
    SettingItem::FormationFocusKey,
    SettingItem::Animations,
    SettingItem::AnimationMs,
];

impl SettingItem {
    /// Config key this row edits.
    pub fn key(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::BarPosition => "bar_position",
            Self::BarHeight => "bar_height",
            Self::BarIndicators => "bar_indicators",
            Self::Notifications => "notifications",
            Self::Workspaces => "workspaces",
            Self::DefaultLayout => "default_layout",
            Self::LayoutCycleKey => "layout_cycle_key",
            Self::LauncherKey => "launcher_key",
            Self::OverviewKey => "overview_key",
            Self::SettingsKey => "settings_key",
            Self::ScreenshotKey => "screenshot_key",
            Self::LockKey => "lock_key",
            Self::MediaKeys => "media_keys",
            Self::InputMethod => "input_method",
            Self::Xwayland => "xwayland",
            Self::Xresources => "xresources",
            Self::Autostart => "autostart",
            Self::Portal => "portal",
            Self::Shell => "shell",
            Self::Backend => "backend",
            Self::FormationWidthRatio => "formation_width_ratio",
            Self::FormationInCycle => "formation_in_cycle",
            Self::FormationFocusKey => "formation_focus_key",
            Self::Animations => "animations",
            Self::AnimationMs => "animation_ms",
        }
    }

    /// Japanese label shown in the overlay.
    pub fn label(self) -> &'static str {
        match self {
            Self::Theme => "塗装テーマ",
            Self::BarPosition => "発車標バーの位置",
            Self::BarHeight => "発車標バーの高さ",
            Self::BarIndicators => "バーの音量・輝度・ネット表示",
            Self::Notifications => "車内放送（通知）",
            Self::Workspaces => "番線の数",
            Self::DefaultLayout => "新しい番線の初期レイアウト",
            Self::LayoutCycleKey => "Super+T レイアウト切替",
            Self::LauncherKey => "Super+D 発車（ランチャー）",
            Self::OverviewKey => "Super+O 編成表",
            Self::SettingsKey => "Super+, 運転台（この画面）",
            Self::ScreenshotKey => "スクリーンショットキー",
            Self::LockKey => "Super+L 入庫（ロック）",
            Self::MediaKeys => "音量・輝度キー",
            Self::InputMethod => "日本語入力（fcitx5）自動起動",
            Self::Xwayland => "XWayland（X11アプリ互換）",
            Self::Xresources => "xrdb 自動読み込み",
            Self::Autostart => "出庫（XDG autostart）",
            Self::Portal => "画面共有（portal）連携",
            Self::Shell => "発車標バー自動起動",
            Self::Backend => "バックエンド",
            Self::FormationWidthRatio => "連結の1車両の幅",
            Self::FormationInCycle => "Super+T 循環に連結を含める",
            Self::FormationFocusKey => "Super+←→ 車両フォーカス移動",
            Self::Animations => "動き（スクロール・転線・切替）",
            Self::AnimationMs => "動きの長さ",
        }
    }

    /// Current value as shown in the overlay.
    pub fn value_label(self, config: &Config) -> String {
        match self {
            Self::Theme => match config.theme {
                Theme::Led => "発車標LED (led)".to_string(),
                Theme::Tokkyu => "国鉄特急色 (tokkyu)".to_string(),
                Theme::Kamotsu => "貨物更新色 (kamotsu)".to_string(),
                Theme::Sl => "蒸気機関車 (sl)".to_string(),
                Theme::Shinkansen => "新幹線 (shinkansen)".to_string(),
                Theme::Christmas => "クリスマス特急 (christmas)".to_string(),
                Theme::Shogatsu => "初日の出特急 (shogatsu)".to_string(),
            },
            Self::BarPosition => match config.bar_position {
                BarPosition::Top => "上 (top)".to_string(),
                BarPosition::Bottom => "下 (bottom)".to_string(),
            },
            Self::BarHeight => format!("{} px", config.bar_height),
            Self::Workspaces => format!("{} 番線", config.workspaces),
            Self::DefaultLayout => match config.default_layout {
                LayoutMode::Floating => "普通 (floating)".to_string(),
                LayoutMode::Tiling => "編成 (tiling)".to_string(),
                LayoutMode::Formation => "連結 (formation)".to_string(),
                LayoutMode::Fullscreen => "特急 (fullscreen)".to_string(),
            },
            Self::Backend => config.backend.name().to_string(),
            Self::FormationWidthRatio => {
                format!(
                    "画面幅の{}%",
                    (config.formation_width_ratio * 100.0).round() as i32
                )
            }
            Self::AnimationMs => format!("{} ms", config.animation_ms),
            _ => {
                if self.bool_value(config).unwrap_or(false) {
                    "ON".to_string()
                } else {
                    "OFF".to_string()
                }
            }
        }
    }

    fn bool_value(self, config: &Config) -> Option<bool> {
        Some(match self {
            Self::BarIndicators => config.bar_indicators,
            Self::Notifications => config.notifications,
            Self::LayoutCycleKey => config.layout_cycle_key,
            Self::LauncherKey => config.launcher_key,
            Self::OverviewKey => config.overview_key,
            Self::SettingsKey => config.settings_key,
            Self::ScreenshotKey => config.screenshot_key,
            Self::LockKey => config.lock_key,
            Self::MediaKeys => config.media_keys,
            Self::InputMethod => config.input_method,
            Self::Xwayland => config.xwayland,
            Self::Xresources => config.xresources,
            Self::Autostart => config.autostart,
            Self::Portal => config.portal,
            Self::Shell => config.shell,
            Self::FormationInCycle => config.formation_in_cycle,
            Self::FormationFocusKey => config.formation_focus_key,
            Self::Animations => config.animations,
            _ => return None,
        })
    }

    fn set_bool(self, config: &mut Config, value: bool) {
        match self {
            Self::BarIndicators => config.bar_indicators = value,
            Self::Notifications => config.notifications = value,
            Self::LayoutCycleKey => config.layout_cycle_key = value,
            Self::LauncherKey => config.launcher_key = value,
            Self::OverviewKey => config.overview_key = value,
            Self::SettingsKey => config.settings_key = value,
            Self::ScreenshotKey => config.screenshot_key = value,
            Self::LockKey => config.lock_key = value,
            Self::MediaKeys => config.media_keys = value,
            Self::InputMethod => config.input_method = value,
            Self::Xwayland => config.xwayland = value,
            Self::Xresources => config.xresources = value,
            Self::Autostart => config.autostart = value,
            Self::Portal => config.portal = value,
            Self::Shell => config.shell = value,
            Self::FormationInCycle => config.formation_in_cycle = value,
            Self::FormationFocusKey => config.formation_focus_key = value,
            Self::Animations => config.animations = value,
            _ => {}
        }
    }

    /// Value as written to the config file (right-hand side).
    pub fn rendered_value(self, config: &Config) -> String {
        match self {
            Self::Theme => format!("{:?}", config.theme.name()),
            Self::BarPosition => format!("{:?}", config.bar_position.name()),
            Self::BarHeight => config.bar_height.to_string(),
            Self::Workspaces => config.workspaces.to_string(),
            Self::DefaultLayout => format!("{:?}", config.default_layout.name()),
            Self::Backend => format!("{:?}", config.backend.name()),
            Self::FormationWidthRatio => format!("{}", config.formation_width_ratio),
            Self::AnimationMs => config.animation_ms.to_string(),
            _ => self.bool_value(config).unwrap_or(false).to_string(),
        }
    }

    /// Move this setting one step in `direction` (+1 / -1):
    /// choices cycle, numbers step (bar height by 4 px, 番線 by 1,
    /// both clamped to the config ranges), switches toggle either
    /// way. Returns true when the value actually changed.
    pub fn adjust(self, config: &mut Config, direction: i32) -> bool {
        let before = self.rendered_value(config);
        match self {
            Self::Theme => {
                config.theme = cycle(&Theme::ALL, config.theme, direction);
            }
            Self::BarPosition => {
                config.bar_position = cycle(&BarPosition::ALL, config.bar_position, direction);
            }
            Self::BarHeight => {
                let next = config.bar_height as i32 + direction.signum() * 4;
                config.bar_height = clamp_bar_height(next.max(0) as u32);
            }
            Self::Workspaces => {
                let next = config.workspaces as i32 + direction.signum();
                config.workspaces = clamp_workspaces(next.max(0) as usize);
            }
            Self::DefaultLayout => {
                config.default_layout = cycle(&LayoutMode::ALL, config.default_layout, direction);
            }
            Self::Backend => {
                config.backend = cycle(
                    &crate::config::BackendChoice::ALL,
                    config.backend,
                    direction,
                );
            }
            Self::FormationWidthRatio => {
                // 5% steps, rounded to avoid float drift in the file.
                let next = config.formation_width_ratio + direction.signum() as f64 * 0.05;
                config.formation_width_ratio =
                    clamp_formation_width_ratio((next * 100.0).round() / 100.0);
            }
            Self::AnimationMs => {
                // 20 ms steps, clamped to 0..=1000.
                let next = config.animation_ms as i32 + direction.signum() * 20;
                config.animation_ms = clamp_animation_ms(next.max(0) as u32);
            }
            _ => {
                if let Some(value) = self.bool_value(config) {
                    self.set_bool(config, !value);
                }
            }
        }
        self.rendered_value(config) != before
    }
}

fn cycle<T: Copy + PartialEq>(all: &[T], current: T, direction: i32) -> T {
    let index = all.iter().position(|item| *item == current).unwrap_or(0) as i32;
    let next = (index + direction.signum()).rem_euclid(all.len() as i32);
    all[next as usize]
}

/// Overlay state: the working copy of the config plus selection.
/// The working copy starts from the config file as it is when the
/// overlay opens (reloaded then, so hand edits are honoured).
#[derive(Debug, Clone)]
pub struct SettingsState {
    pub config: Config,
    pub selected: usize,
    /// Status line: last save result / restart note.
    pub status: String,
}

impl SettingsState {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            selected: 0,
            status: "変更は保存され、塗装以外は再起動後に反映されます".to_string(),
        }
    }

    pub fn move_selection(&mut self, delta: i32) {
        let len = SETTING_ITEMS.len() as i32;
        self.selected = (self.selected as i32 + delta).rem_euclid(len) as usize;
    }

    pub fn select(&mut self, index: usize) {
        if index < SETTING_ITEMS.len() {
            self.selected = index;
        }
    }

    pub fn selected_item(&self) -> SettingItem {
        SETTING_ITEMS[self.selected]
    }

    /// Visible window `(start, items)` keeping the selection in
    /// view, like the launcher / overview.
    pub fn visible(&self, max_rows: usize) -> (usize, &[SettingItem]) {
        let max_rows = max_rows.max(1);
        let start = if self.selected >= max_rows {
            self.selected + 1 - max_rows
        } else {
            0
        }
        .min(SETTING_ITEMS.len().saturating_sub(max_rows));
        let end = (start + max_rows).min(SETTING_ITEMS.len());
        (start, &SETTING_ITEMS[start..end])
    }

    /// Adjust the selected item and save it. Returns the item when
    /// the value changed (so the shell can apply a theme change
    /// immediately), whether or not the save succeeded; the
    /// outcome is in `status`.
    pub fn adjust_selected(&mut self, direction: i32, path: Option<&Path>) -> Option<SettingItem> {
        let item = self.selected_item();
        if !item.adjust(&mut self.config, direction) {
            return None;
        }
        match path {
            Some(path) => {
                match save_setting(path, item.key(), &item.rendered_value(&self.config)) {
                    Ok(()) => {
                        self.status = if item == SettingItem::Theme {
                            "保存しました（塗装はすぐ反映されます）".to_string()
                        } else {
                            "保存しました（再起動後に反映されます）".to_string()
                        };
                    }
                    Err(err) => {
                        self.status = format!("保存できませんでした: {err}");
                    }
                }
            }
            None => {
                self.status =
                    "保存できませんでした: 設定ファイルの場所を特定できません".to_string();
            }
        }
        Some(item)
    }
}

/// Rewrite `text` so `key` has `rendered` as its value: every
/// uncommented `key = ...` line is replaced (keeping a trailing
/// `# comment`), or a new line is appended when the key is absent.
/// All other lines are preserved verbatim.
pub fn update_config_text(text: &str, key: &str, rendered: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in text.lines() {
        let trimmed = line.trim();
        let is_key_line = !trimmed.starts_with('#')
            && trimmed
                .split_once('=')
                .is_some_and(|(name, _)| name.trim() == key);
        if is_key_line {
            // Keep a trailing comment, if the old line had one.
            // (Values written by the 運転台 never contain '#'.)
            let comment = line
                .split_once('#')
                .map(|(_, comment)| format!(" #{}", comment.trim_end()))
                .unwrap_or_default();
            out.push(format!("{key} = {rendered}{comment}"));
            replaced = true;
        } else {
            out.push(line.to_string());
        }
    }
    if !replaced {
        out.push(format!("{key} = {rendered}"));
    }
    let mut result = out.join("\n");
    result.push('\n');
    result
}

/// Save one key to the config file at `path`, creating parent
/// directories and the file when needed. The write goes through a
/// sibling temp file + rename so a crash cannot truncate the
/// config.
pub fn save_setting(path: &Path, key: &str, rendered: &str) -> std::io::Result<()> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err),
    };
    let updated = update_config_text(&text, key, rendered);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp: PathBuf = path.with_extension("toml.tmp-gauge");
    std::fs::write(&tmp, updated)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_cover_safe_keys_only() {
        // Command / path strings stay hand-edited.
        for key in [
            "terminal",
            "shell_command",
            "input_method_command",
            "screenshot_dir",
            "lock_command",
        ] {
            assert!(
                !SETTING_ITEMS.iter().any(|item| item.key() == key),
                "{key} must not be editable in the 運転台"
            );
        }
        // Every other config key is editable, including settings_key
        // itself (the file stays editable if it is switched off).
        for key in crate::config::CONFIG_KEYS {
            let editable = SETTING_ITEMS.iter().any(|item| item.key() == *key);
            let string_key = matches!(
                *key,
                "terminal"
                    | "shell_command"
                    | "input_method_command"
                    | "screenshot_dir"
                    | "lock_command"
            );
            assert_eq!(editable, !string_key, "key {key}");
        }
    }

    #[test]
    fn adjust_cycles_choices_and_toggles_switches() {
        let mut config = Config::default();
        assert!(SettingItem::Theme.adjust(&mut config, 1));
        assert_eq!(config.theme, Theme::Tokkyu);
        assert!(SettingItem::Theme.adjust(&mut config, -1));
        assert_eq!(config.theme, Theme::Led);
        // Cycling wraps around.
        assert!(SettingItem::Theme.adjust(&mut config, -1));
        assert_eq!(config.theme, Theme::Shogatsu);

        assert!(SettingItem::Notifications.adjust(&mut config, 1));
        assert!(!config.notifications);
        assert!(SettingItem::Notifications.adjust(&mut config, -1));
        assert!(config.notifications);
    }

    #[test]
    fn adjust_steps_numbers_with_clamping() {
        let mut config = Config::default();
        assert!(SettingItem::BarHeight.adjust(&mut config, 1));
        assert_eq!(config.bar_height, 36);
        assert!(SettingItem::Workspaces.adjust(&mut config, -1));
        assert_eq!(config.workspaces, 8);
        config.bar_height = 128;
        assert!(!SettingItem::BarHeight.adjust(&mut config, 1));
        assert_eq!(config.bar_height, 128);
        assert!(SettingItem::FormationWidthRatio.adjust(&mut config, 1));
        assert_eq!(config.formation_width_ratio, 0.55);
        config.formation_width_ratio = 1.0;
        assert!(!SettingItem::FormationWidthRatio.adjust(&mut config, 1));
        config.workspaces = 1;
        assert!(!SettingItem::Workspaces.adjust(&mut config, -1));
        assert_eq!(config.workspaces, 1);
        // Animations: toggle + 20 ms steps with clamping.
        assert!(SettingItem::Animations.adjust(&mut config, 1));
        assert!(!config.animations);
        assert_eq!(SettingItem::Animations.value_label(&config), "OFF");
        assert!(SettingItem::AnimationMs.adjust(&mut config, 1));
        assert_eq!(config.animation_ms, 240);
        assert_eq!(SettingItem::AnimationMs.value_label(&config), "240 ms");
        config.animation_ms = 1000;
        assert!(!SettingItem::AnimationMs.adjust(&mut config, 1));
        config.animation_ms = 0;
        assert!(!SettingItem::AnimationMs.adjust(&mut config, -1));
    }

    #[test]
    fn rendered_values_parse_back() {
        // Everything the 運転台 writes must be accepted by the
        // config parser without warnings.
        let mut config = Config::default();
        for item in SETTING_ITEMS {
            item.adjust(&mut config, 1);
        }
        let text: String = SETTING_ITEMS
            .iter()
            .map(|item| format!("{} = {}\n", item.key(), item.rendered_value(&config)))
            .collect();
        let (parsed, warnings) = {
            // parse_with_warnings is private; go through a temp file
            // via save + load_detailed instead.
            let dir =
                std::env::temp_dir().join(format!("gauge-settings-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("config.toml");
            std::fs::write(&path, &text).unwrap();
            let loaded = Config::load_from_path(Some(path.clone()));
            let warnings = loaded.warnings;
            std::fs::remove_dir_all(&dir).ok();
            (loaded.config, warnings)
        };
        assert!(warnings.is_empty(), "{warnings:?}\n{text}");
        assert_eq!(parsed.theme, config.theme);
        assert_eq!(parsed.workspaces, config.workspaces);
        assert_eq!(parsed.bar_height, config.bar_height);
        assert_eq!(parsed.settings_key, config.settings_key);
    }

    #[test]
    fn update_replaces_existing_line_and_keeps_the_rest() {
        let text = "# comment\ntheme = \"led\" # my theme\nworkspaces = 9\n# theme = \"sl\"\n";
        let updated = update_config_text(text, "theme", "\"tokkyu\"");
        assert_eq!(
            updated,
            "# comment\ntheme = \"tokkyu\" # my theme\nworkspaces = 9\n# theme = \"sl\"\n"
        );
    }

    #[test]
    fn update_appends_missing_key_and_handles_duplicates() {
        let updated = update_config_text("workspaces = 9\n", "theme", "\"sl\"");
        assert_eq!(updated, "workspaces = 9\ntheme = \"sl\"\n");
        // Duplicates: all lines get the new value, so the parser's
        // "later wins" cannot resurrect the old one.
        let updated =
            update_config_text("theme = \"led\"\ntheme = \"sl\"\n", "theme", "\"kamotsu\"");
        assert_eq!(updated, "theme = \"kamotsu\"\ntheme = \"kamotsu\"\n");
        // Empty file.
        assert_eq!(
            update_config_text("", "portal", "false"),
            "portal = false\n"
        );
    }

    #[test]
    fn save_creates_file_and_preserves_other_lines() {
        let dir = std::env::temp_dir().join(format!("gauge-settings-save-{}", std::process::id()));
        let path = dir.join("gauge").join("config.toml");
        save_setting(&path, "theme", "\"tokkyu\"").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "theme = \"tokkyu\"\n"
        );
        save_setting(&path, "workspaces", "4").unwrap();
        save_setting(&path, "theme", "\"led\"").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "theme = \"led\"\nworkspaces = 4\n"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn selection_wraps_and_visible_keeps_it_in_view() {
        let mut state = SettingsState::new(Config::default());
        state.move_selection(-1);
        assert_eq!(state.selected, SETTING_ITEMS.len() - 1);
        let (start, visible) = state.visible(5);
        assert!(start + visible.len() == SETTING_ITEMS.len());
        assert!(state.selected >= start);
        state.move_selection(1);
        assert_eq!(state.selected, 0);
        let (start, _) = state.visible(5);
        assert_eq!(start, 0);
    }
}
