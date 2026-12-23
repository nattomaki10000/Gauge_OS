//! Compositor ⇄ shell handoff via JSON files.
//!
//! The shell （発車標バー / ランチャー / 編成表オーバービュー） is a
//! separate process. Until a proper protocol exists (a future
//! `gauge-shell` protocol / foreign-toplevel + custom events), the
//! two sides talk through small JSON files in
//! `$XDG_RUNTIME_DIR/gauge/`:
//!
//! - `state.json` (compositor → shell): current 番線 (workspace),
//!   each 番線's layout mode and window list （編成表用）, and toggle
//!   counters for Super+D / Super+O. The compositor rewrites it
//!   whenever the serialized state changes (checked every frame, so
//!   window title changes are picked up without a dedicated hook);
//!   the shell polls it a few times a second.
//! - `command.json` (shell → compositor): one-shot commands such as
//!   "focus this window" from the overview. Each command carries a
//!   strictly increasing `seq`; the compositor records the seq it
//!   last executed (and, at startup, the seq already on disk) so a
//!   stale command file is never re-executed after a restart.
//!
//! ```json
//! {"current":0,"launcher_toggle":0,"overview_toggle":0,"settings_toggle":0,"workspaces":[
//!   {"occupied":true,"layout":"floating","windows":[
//!     {"id":1,"title":"foot","app_id":"foot","focused":true}]}, ...]}
//! {"seq":123,"action":"focus_window","workspace":1,"window_id":5}
//! {"seq":124,"action":"switch_workspace","workspace":2}
//! ```
//!
//! `current` / `workspace` are 0-based workspace indices.
//! `launcher_toggle` / `overview_toggle` / `settings_toggle` are
//! counters the compositor increments on every Super+D / Super+O /
//! Super+, press; the shell opens/closes the launcher （発車） /
//! overview （編成表） / settings （運転台） whenever the
//! value changes. Window `id`s are compositor-assigned and stable
//! for the window's lifetime within one compositor run, so the
//! shell can refer to a window in a command.
//!
//! The format is hand-rolled (no serde dependency yet) but the
//! writer escapes strings properly (`"`, `\`, control characters)
//! and the reader is a small general JSON parser, so titles with
//! quotes, newlines or Japanese survive the round trip. Older
//! state files without `overview_toggle` / `settings_toggle` /
//! `windows` still parse.

use std::path::PathBuf;

use crate::config::LayoutMode;

/// One window （車両） in the state file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowState {
    /// Compositor-assigned ID, stable while the window lives.
    pub id: u64,
    /// Window title; may be empty (the shell falls back to app_id).
    pub title: String,
    /// xdg-shell app_id, or the X11 window class; may be empty.
    pub app_id: String,
    /// Whether this window currently has keyboard focus.
    pub focused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceState {
    pub occupied: bool,
    pub layout: LayoutMode,
    /// Windows on this 番線 in arrival order （号車順）.
    pub windows: Vec<WindowState>,
}

impl WorkspaceState {
    pub fn empty(layout: LayoutMode) -> Self {
        Self {
            occupied: false,
            layout,
            windows: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellState {
    /// 0-based index of the current workspace （番線）.
    pub current: usize,
    /// Incremented by the compositor on each Super+D press; the shell
    /// toggles the launcher when it changes.
    pub launcher_toggle: u64,
    /// Incremented by the compositor on each Super+O press; the shell
    /// toggles the overview （編成表） when it changes.
    pub overview_toggle: u64,
    /// Incremented by the compositor on each Super+, press; the shell
    /// toggles the settings overlay （運転台） when it changes.
    pub settings_toggle: u64,
    pub workspaces: Vec<WorkspaceState>,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            current: 0,
            launcher_toggle: 0,
            overview_toggle: 0,
            settings_toggle: 0,
            workspaces: (0..crate::config::DEFAULT_WORKSPACES)
                .map(|_| WorkspaceState::empty(LayoutMode::Floating))
                .collect(),
        }
    }
}

impl ShellState {
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"current\":");
        out.push_str(&self.current.to_string());
        out.push_str(",\"launcher_toggle\":");
        out.push_str(&self.launcher_toggle.to_string());
        out.push_str(",\"overview_toggle\":");
        out.push_str(&self.overview_toggle.to_string());
        out.push_str(",\"settings_toggle\":");
        out.push_str(&self.settings_toggle.to_string());
        out.push_str(",\"workspaces\":[");
        for (i, ws) in self.workspaces.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"occupied\":");
            out.push_str(if ws.occupied { "true" } else { "false" });
            out.push_str(",\"layout\":");
            escape_json_string(ws.layout.name(), &mut out);
            out.push_str(",\"windows\":[");
            for (j, window) in ws.windows.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                out.push_str("{\"id\":");
                out.push_str(&window.id.to_string());
                out.push_str(",\"title\":");
                escape_json_string(&window.title, &mut out);
                out.push_str(",\"app_id\":");
                escape_json_string(&window.app_id, &mut out);
                out.push_str(",\"focused\":");
                out.push_str(if window.focused { "true" } else { "false" });
                out.push('}');
            }
            out.push_str("]}");
        }
        out.push_str("]}");
        out
    }

    /// Parse the format produced by [`ShellState::to_json`].
    /// Tolerant of whitespace and of missing optional fields (older
    /// state files); returns `None` on anything malformed so the
    /// shell can keep showing the previous state.
    pub fn from_json(text: &str) -> Option<Self> {
        let value = json::parse(text)?;
        let current = value.get("current")?.as_usize()?;
        // Optional for backward compatibility with older state files.
        let launcher_toggle = value
            .get("launcher_toggle")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let overview_toggle = value
            .get("overview_toggle")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let settings_toggle = value
            .get("settings_toggle")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let mut workspaces = Vec::new();
        for ws in value.get("workspaces")?.as_array()? {
            let layout = match ws.get("layout")?.as_str()? {
                "floating" => LayoutMode::Floating,
                "tiling" => LayoutMode::Tiling,
                "formation" => LayoutMode::Formation,
                "fullscreen" => LayoutMode::Fullscreen,
                _ => return None,
            };
            let mut windows = Vec::new();
            if let Some(list) = ws.get("windows") {
                for window in list.as_array()? {
                    windows.push(WindowState {
                        id: window.get("id")?.as_u64()?,
                        title: window
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        app_id: window
                            .get("app_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        focused: window
                            .get("focused")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                    });
                }
            }
            let occupied = ws
                .get("occupied")
                .and_then(|v| v.as_bool())
                .unwrap_or(!windows.is_empty());
            workspaces.push(WorkspaceState {
                occupied,
                layout,
                windows,
            });
        }
        if workspaces.is_empty() {
            return None;
        }
        Some(Self {
            current: current.min(workspaces.len() - 1),
            launcher_toggle,
            overview_toggle,
            settings_toggle,
            workspaces,
        })
    }
}

/// Append `text` to `out` as a quoted, escaped JSON string.
/// Non-ASCII (Japanese titles etc.) is written as raw UTF-8, which
/// JSON allows; only `"`, `\` and control characters are escaped.
fn escape_json_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

/// Path of the state file: `$GAUGE_STATE_FILE` if set (the compositor
/// passes it to the shell it spawns), else
/// `$XDG_RUNTIME_DIR/gauge/state.json`, else `/tmp/gauge-state.json`.
pub fn state_file_path() -> PathBuf {
    if let Ok(path) = std::env::var("GAUGE_STATE_FILE")
        && !path.is_empty()
    {
        return PathBuf::from(path);
    }
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir).join("gauge").join("state.json");
    }
    PathBuf::from("/tmp/gauge-state.json")
}

/// Write JSON text atomically (tmp file + rename) so the reader
/// never sees a half-written file.
fn write_json_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Include the pid so the compositor and the shell writing
    // different files in the same directory never share a tmp name.
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

pub fn write_state(path: &std::path::Path, state: &ShellState) -> std::io::Result<()> {
    write_json_atomic(path, &state.to_json())
}

pub fn read_state(path: &std::path::Path) -> Option<ShellState> {
    let text = std::fs::read_to_string(path).ok()?;
    ShellState::from_json(&text)
}

// ---------------------------------------------------------------------
// Shell → compositor commands (command.json)
// ---------------------------------------------------------------------

/// A one-shot command from the shell to the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellCommand {
    /// Strictly increasing sequence number; the compositor executes
    /// a command only if its seq is newer than the last one seen.
    pub seq: u64,
    pub action: ShellAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellAction {
    /// 転線 to `workspace` (0-based) and focus the window with this
    /// ID. The compositor looks the window up by ID across all
    /// 番線， so a stale `workspace` hint does not matter.
    FocusWindow { workspace: usize, window_id: u64 },
    /// 転線 to `workspace` (0-based) only (empty 番線 chosen in the
    /// overview).
    SwitchWorkspace { workspace: usize },
}

impl ShellCommand {
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"seq\":");
        out.push_str(&self.seq.to_string());
        match self.action {
            ShellAction::FocusWindow {
                workspace,
                window_id,
            } => {
                out.push_str(",\"action\":\"focus_window\",\"workspace\":");
                out.push_str(&workspace.to_string());
                out.push_str(",\"window_id\":");
                out.push_str(&window_id.to_string());
            }
            ShellAction::SwitchWorkspace { workspace } => {
                out.push_str(",\"action\":\"switch_workspace\",\"workspace\":");
                out.push_str(&workspace.to_string());
            }
        }
        out.push('}');
        out
    }

    pub fn from_json(text: &str) -> Option<Self> {
        let value = json::parse(text)?;
        let seq = value.get("seq")?.as_u64()?;
        let workspace = value.get("workspace")?.as_usize()?;
        let action = match value.get("action")?.as_str()? {
            "focus_window" => ShellAction::FocusWindow {
                workspace,
                window_id: value.get("window_id")?.as_u64()?,
            },
            "switch_workspace" => ShellAction::SwitchWorkspace { workspace },
            _ => return None,
        };
        Some(Self { seq, action })
    }
}

/// Path of the command file: `$GAUGE_COMMAND_FILE` if set, else
/// `command.json` next to the state file (so the compositor and the
/// shell it spawned always agree, including the `/tmp` fallback).
pub fn command_file_path() -> PathBuf {
    if let Ok(path) = std::env::var("GAUGE_COMMAND_FILE")
        && !path.is_empty()
    {
        return PathBuf::from(path);
    }
    let state = state_file_path();
    match state.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("command.json"),
        _ => PathBuf::from("command.json"),
    }
}

pub fn write_command(path: &std::path::Path, command: &ShellCommand) -> std::io::Result<()> {
    write_json_atomic(path, &command.to_json())
}

pub fn read_command(path: &std::path::Path) -> Option<ShellCommand> {
    let text = std::fs::read_to_string(path).ok()?;
    ShellCommand::from_json(&text)
}

/// Next command seq for the shell: nanoseconds since the Unix epoch,
/// bumped past `last` if the clock has not advanced (or went
/// backwards), so seqs from one shell process strictly increase and
/// a restarted shell still produces newer seqs than its predecessor.
pub fn next_command_seq(last: u64) -> u64 {
    let now_nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    now_nanos.max(last.saturating_add(1)).max(1)
}

// ---------------------------------------------------------------------
// Minimal JSON parser (objects, arrays, strings, numbers, literals)
// ---------------------------------------------------------------------

mod json {
    #[derive(Debug, Clone, PartialEq)]
    pub enum Value {
        Null,
        Bool(bool),
        /// Numbers are kept as text; our fields are all unsigned
        /// integers, parsed on demand.
        Number(String),
        String(String),
        Array(Vec<Value>),
        Object(Vec<(String, Value)>),
    }

    impl Value {
        pub fn get(&self, key: &str) -> Option<&Value> {
            match self {
                Value::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
                _ => None,
            }
        }

        pub fn as_array(&self) -> Option<&[Value]> {
            match self {
                Value::Array(items) => Some(items),
                _ => None,
            }
        }

        pub fn as_str(&self) -> Option<&str> {
            match self {
                Value::String(text) => Some(text),
                _ => None,
            }
        }

        pub fn as_bool(&self) -> Option<bool> {
            match self {
                Value::Bool(value) => Some(*value),
                _ => None,
            }
        }

        pub fn as_u64(&self) -> Option<u64> {
            match self {
                Value::Number(text) => text.parse().ok(),
                _ => None,
            }
        }

        pub fn as_usize(&self) -> Option<usize> {
            self.as_u64().and_then(|n| usize::try_from(n).ok())
        }
    }

    /// Parse a complete JSON document; trailing garbage is an error.
    pub fn parse(text: &str) -> Option<Value> {
        let mut parser = Parser {
            chars: text.chars().collect(),
            pos: 0,
        };
        let value = parser.value(0)?;
        parser.skip_ws();
        (parser.pos == parser.chars.len()).then_some(value)
    }

    struct Parser {
        chars: Vec<char>,
        pos: usize,
    }

    /// Nesting cap so a hostile/corrupt file cannot overflow the stack.
    const MAX_DEPTH: usize = 32;

    impl Parser {
        fn skip_ws(&mut self) {
            while self
                .chars
                .get(self.pos)
                .is_some_and(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
            {
                self.pos += 1;
            }
        }

        fn peek(&mut self) -> Option<char> {
            self.skip_ws();
            self.chars.get(self.pos).copied()
        }

        fn expect(&mut self, ch: char) -> Option<()> {
            if self.peek() == Some(ch) {
                self.pos += 1;
                Some(())
            } else {
                None
            }
        }

        fn literal(&mut self, word: &str) -> Option<()> {
            for ch in word.chars() {
                if self.chars.get(self.pos) != Some(&ch) {
                    return None;
                }
                self.pos += 1;
            }
            Some(())
        }

        fn value(&mut self, depth: usize) -> Option<Value> {
            if depth > MAX_DEPTH {
                return None;
            }
            match self.peek()? {
                '{' => {
                    self.pos += 1;
                    let mut entries = Vec::new();
                    if self.expect('}').is_some() {
                        return Some(Value::Object(entries));
                    }
                    loop {
                        let key = match self.value(depth + 1)? {
                            Value::String(key) => key,
                            _ => return None,
                        };
                        self.expect(':')?;
                        let value = self.value(depth + 1)?;
                        entries.push((key, value));
                        if self.expect('}').is_some() {
                            return Some(Value::Object(entries));
                        }
                        self.expect(',')?;
                    }
                }
                '[' => {
                    self.pos += 1;
                    let mut items = Vec::new();
                    if self.expect(']').is_some() {
                        return Some(Value::Array(items));
                    }
                    loop {
                        items.push(self.value(depth + 1)?);
                        if self.expect(']').is_some() {
                            return Some(Value::Array(items));
                        }
                        self.expect(',')?;
                    }
                }
                '"' => self.string().map(Value::String),
                't' => {
                    self.literal("true")?;
                    Some(Value::Bool(true))
                }
                'f' => {
                    self.literal("false")?;
                    Some(Value::Bool(false))
                }
                'n' => {
                    self.literal("null")?;
                    Some(Value::Null)
                }
                '-' | '0'..='9' => self.number(),
                _ => None,
            }
        }

        fn number(&mut self) -> Option<Value> {
            let start = self.pos;
            while self
                .chars
                .get(self.pos)
                .is_some_and(|c| matches!(c, '-' | '+' | '.' | 'e' | 'E' | '0'..='9'))
            {
                self.pos += 1;
            }
            if self.pos == start {
                return None;
            }
            Some(Value::Number(self.chars[start..self.pos].iter().collect()))
        }

        fn string(&mut self) -> Option<String> {
            self.expect('"')?;
            let mut out = String::new();
            loop {
                let ch = *self.chars.get(self.pos)?;
                self.pos += 1;
                match ch {
                    '"' => return Some(out),
                    '\\' => {
                        let esc = *self.chars.get(self.pos)?;
                        self.pos += 1;
                        match esc {
                            '"' => out.push('"'),
                            '\\' => out.push('\\'),
                            '/' => out.push('/'),
                            'b' => out.push('\u{0008}'),
                            'f' => out.push('\u{000C}'),
                            'n' => out.push('\n'),
                            'r' => out.push('\r'),
                            't' => out.push('\t'),
                            'u' => out.push(self.unicode_escape()?),
                            _ => return None,
                        }
                    }
                    // Raw control characters are invalid in JSON strings.
                    ch if (ch as u32) < 0x20 => return None,
                    ch => out.push(ch),
                }
            }
        }

        fn hex4(&mut self) -> Option<u32> {
            let mut value = 0u32;
            for _ in 0..4 {
                let digit = self.chars.get(self.pos)?.to_digit(16)?;
                self.pos += 1;
                value = value * 16 + digit;
            }
            Some(value)
        }

        fn unicode_escape(&mut self) -> Option<char> {
            let first = self.hex4()?;
            if (0xD800..0xDC00).contains(&first) {
                // High surrogate: a "\uDC00..DFFF" must follow.
                if self.chars.get(self.pos) == Some(&'\\')
                    && self.chars.get(self.pos + 1) == Some(&'u')
                {
                    self.pos += 2;
                    let second = self.hex4()?;
                    if (0xDC00..0xE000).contains(&second) {
                        let code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                        return char::from_u32(code);
                    }
                }
                return None;
            }
            char::from_u32(first)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ShellState {
        ShellState {
            current: 2,
            launcher_toggle: 7,
            overview_toggle: 3,
            settings_toggle: 5,
            workspaces: vec![
                WorkspaceState {
                    occupied: true,
                    layout: LayoutMode::Floating,
                    windows: vec![WindowState {
                        id: 1,
                        title: "foot".to_string(),
                        app_id: "foot".to_string(),
                        focused: false,
                    }],
                },
                WorkspaceState::empty(LayoutMode::Tiling),
                WorkspaceState {
                    occupied: true,
                    layout: LayoutMode::Fullscreen,
                    windows: vec![
                        WindowState {
                            id: 2,
                            title: "xterm".to_string(),
                            app_id: "XTerm".to_string(),
                            focused: true,
                        },
                        WindowState {
                            id: 5,
                            title: String::new(),
                            app_id: String::new(),
                            focused: false,
                        },
                    ],
                },
            ],
        }
    }

    #[test]
    fn json_round_trip() {
        let state = sample();
        let json = state.to_json();
        assert_eq!(
            json,
            "{\"current\":2,\"launcher_toggle\":7,\"overview_toggle\":3,\"settings_toggle\":5,\"workspaces\":[\
             {\"occupied\":true,\"layout\":\"floating\",\"windows\":[\
             {\"id\":1,\"title\":\"foot\",\"app_id\":\"foot\",\"focused\":false}]},\
             {\"occupied\":false,\"layout\":\"tiling\",\"windows\":[]},\
             {\"occupied\":true,\"layout\":\"fullscreen\",\"windows\":[\
             {\"id\":2,\"title\":\"xterm\",\"app_id\":\"XTerm\",\"focused\":true},\
             {\"id\":5,\"title\":\"\",\"app_id\":\"\",\"focused\":false}]}]}"
        );
        assert_eq!(ShellState::from_json(&json), Some(state));
    }

    #[test]
    fn titles_with_quotes_newlines_and_japanese_round_trip() {
        // Titles that would break a naive substring parser: embedded
        // quotes, backslashes, newlines, control chars, Japanese,
        // and text that looks like state-file keys.
        let nasty = "a\"b\\c\nd\te\rf\u{0001}g 日本語 \"occupied\":true \"layout\":\"tiling\"";
        let mut state = sample();
        state.workspaces[0].windows[0].title = nasty.to_string();
        state.workspaces[0].windows[0].app_id = "アプリ\"\\".to_string();
        let json = state.to_json();
        // No raw newline/control char may leak into the file.
        assert!(!json.contains('\n'));
        assert!(json.contains("\\\"occupied\\\""));
        let parsed = ShellState::from_json(&json).unwrap();
        assert_eq!(parsed, state);
        assert_eq!(parsed.workspaces[0].windows[0].title, nasty);
        // The fake keys inside the title must not create workspaces.
        assert_eq!(parsed.workspaces.len(), 3);
    }

    #[test]
    fn parse_tolerates_whitespace_and_clamps_current() {
        let text = "{ \"current\" : 99, \"workspaces\" : \
                    [ { \"occupied\" : true, \"layout\" : \"tiling\" } ] }";
        let state = ShellState::from_json(text).unwrap();
        assert_eq!(state.current, 0);
        assert_eq!(state.launcher_toggle, 0);
        assert_eq!(state.overview_toggle, 0);
        assert_eq!(state.workspaces.len(), 1);
        assert!(state.workspaces[0].occupied);
        assert!(state.workspaces[0].windows.is_empty());
        assert_eq!(state.workspaces[0].layout, LayoutMode::Tiling);
    }

    #[test]
    fn parse_old_format_without_windows_or_overview() {
        // State file written before the overview existed.
        let text = "{\"current\":1,\"launcher_toggle\":4,\"workspaces\":[\
                    {\"occupied\":true,\"layout\":\"floating\"},\
                    {\"occupied\":false,\"layout\":\"tiling\"}]}";
        let state = ShellState::from_json(text).unwrap();
        assert_eq!(state.current, 1);
        assert_eq!(state.launcher_toggle, 4);
        assert_eq!(state.overview_toggle, 0);
        assert!(state.workspaces[0].occupied);
        assert!(state.workspaces[0].windows.is_empty());
    }

    #[test]
    fn parse_unicode_escapes() {
        let text = "{\"current\":0,\"workspaces\":[{\"layout\":\"floating\",\"windows\":[\
                    {\"id\":1,\"title\":\"\\u65e5\\u672c\\ud83d\\ude83\",\"app_id\":\"x\"}]}]}";
        let state = ShellState::from_json(text).unwrap();
        assert_eq!(state.workspaces[0].windows[0].title, "日本🚃");
        // occupied derived from the window list when absent.
        assert!(state.workspaces[0].occupied);
    }

    #[test]
    fn parse_rejects_garbage() {
        assert_eq!(ShellState::from_json(""), None);
        assert_eq!(ShellState::from_json("{\"current\":0}"), None);
        assert_eq!(
            ShellState::from_json(
                "{\"current\":0,\"workspaces\":[{\"occupied\":yes,\"layout\":\"floating\"}]}"
            ),
            None
        );
        // Trailing garbage, unterminated string, bad escape, raw
        // control character inside a string.
        assert_eq!(
            ShellState::from_json("{\"current\":0,\"workspaces\":[]} extra"),
            None
        );
        assert_eq!(
            ShellState::from_json("{\"current\":0,\"workspaces\":["),
            None
        );
        assert_eq!(
            ShellState::from_json(
                "{\"current\":0,\"workspaces\":[{\"layout\":\"floating\",\"windows\":[\
                 {\"id\":1,\"title\":\"bad\\q\"}]}]}"
            ),
            None
        );
        // Unknown layout name.
        assert_eq!(
            ShellState::from_json(
                "{\"current\":0,\"workspaces\":[{\"occupied\":false,\"layout\":\"bogus\"}]}"
            ),
            None
        );
    }

    #[test]
    fn write_and_read_file() {
        let dir = std::env::temp_dir().join(format!("gauge-state-test-{}", std::process::id()));
        let path = dir.join("gauge").join("state.json");
        let state = sample();
        write_state(&path, &state).unwrap();
        assert_eq!(read_state(&path), Some(state));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn command_round_trip() {
        let focus = ShellCommand {
            seq: 42,
            action: ShellAction::FocusWindow {
                workspace: 1,
                window_id: 5,
            },
        };
        assert_eq!(
            focus.to_json(),
            "{\"seq\":42,\"action\":\"focus_window\",\"workspace\":1,\"window_id\":5}"
        );
        assert_eq!(ShellCommand::from_json(&focus.to_json()), Some(focus));
        let switch = ShellCommand {
            seq: 43,
            action: ShellAction::SwitchWorkspace { workspace: 2 },
        };
        assert_eq!(ShellCommand::from_json(&switch.to_json()), Some(switch));
        // Unknown actions and missing fields are rejected.
        assert_eq!(
            ShellCommand::from_json("{\"seq\":1,\"action\":\"quit\",\"workspace\":0}"),
            None
        );
        assert_eq!(
            ShellCommand::from_json("{\"action\":\"switch_workspace\",\"workspace\":0}"),
            None
        );
        assert_eq!(
            ShellCommand::from_json("{\"seq\":1,\"action\":\"focus_window\",\"workspace\":0}"),
            None
        );
    }

    #[test]
    fn command_seq_strictly_increases() {
        let a = next_command_seq(0);
        let b = next_command_seq(a);
        assert!(b > a);
        // Even with a last seq from the future (clock went back).
        let c = next_command_seq(u64::MAX - 1);
        assert_eq!(c, u64::MAX);
    }

    #[test]
    fn write_and_read_command_file() {
        let dir = std::env::temp_dir().join(format!("gauge-command-test-{}", std::process::id()));
        let path = dir.join("gauge").join("command.json");
        let command = ShellCommand {
            seq: 9,
            action: ShellAction::SwitchWorkspace { workspace: 3 },
        };
        write_command(&path, &command).unwrap();
        assert_eq!(read_command(&path), Some(command));
        assert_eq!(read_command(&dir.join("missing.json")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
