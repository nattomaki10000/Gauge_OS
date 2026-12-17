//! Compositor → shell state handoff via a JSON file.
//!
//! The shell （発車標バー） is a separate process and needs to know the
//! current 番線 (workspace), which 番線 have windows, and each 番線's
//! layout mode. Until a proper protocol exists (a future
//! `gauge-shell` protocol / foreign-toplevel + custom events), the
//! compositor writes `$XDG_RUNTIME_DIR/gauge/state.json` whenever the
//! state changes and the shell polls it. The format is deliberately
//! tiny and hand-rolled (no serde dependency yet):
//!
//! ```json
//! {"current":0,"launcher_toggle":0,"workspaces":[{"occupied":true,"layout":"floating"},...]}
//! ```
//!
//! `current` is the 0-based index of the current workspace.
//! `launcher_toggle` is a counter the compositor increments on every
//! Super+D press; the shell opens/closes the launcher （発車） whenever
//! the value changes. It is a stopgap for a real shell protocol, like
//! the rest of this file.

use std::path::PathBuf;

use crate::config::LayoutMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceState {
    pub occupied: bool,
    pub layout: LayoutMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellState {
    /// 0-based index of the current workspace （番線）.
    pub current: usize,
    /// Incremented by the compositor on each Super+D press; the shell
    /// toggles the launcher when it changes.
    pub launcher_toggle: u64,
    pub workspaces: Vec<WorkspaceState>,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            current: 0,
            launcher_toggle: 0,
            workspaces: (0..crate::config::DEFAULT_WORKSPACES)
                .map(|_| WorkspaceState {
                    occupied: false,
                    layout: LayoutMode::Floating,
                })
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
        out.push_str(",\"workspaces\":[");
        for (i, ws) in self.workspaces.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"occupied\":");
            out.push_str(if ws.occupied { "true" } else { "false" });
            out.push_str(",\"layout\":\"");
            out.push_str(ws.layout.name());
            out.push_str("\"}");
        }
        out.push_str("]}");
        out
    }

    /// Parse the format produced by [`ShellState::to_json`]. Tolerant of
    /// whitespace; returns `None` on anything unexpected so the shell
    /// can keep showing the previous state.
    pub fn from_json(text: &str) -> Option<Self> {
        let current = extract_usize(text, "\"current\"")?;
        // Optional for backward compatibility with older state files.
        let launcher_toggle = extract_usize(text, "\"launcher_toggle\"").unwrap_or(0) as u64;
        let mut workspaces = Vec::new();
        // Each workspace object contains "occupied" then "layout".
        let mut rest = text;
        while let Some(pos) = rest.find("\"occupied\"") {
            rest = &rest[pos + "\"occupied\"".len()..];
            let after_colon = rest.split_once(':')?.1.trim_start();
            let occupied = if after_colon.starts_with("true") {
                true
            } else if after_colon.starts_with("false") {
                false
            } else {
                return None;
            };
            let layout_pos = after_colon.find("\"layout\"")?;
            let after_layout = &after_colon[layout_pos + "\"layout\"".len()..];
            let after_colon = after_layout.split_once(':')?.1.trim_start();
            let layout = if after_colon.starts_with("\"floating\"") {
                LayoutMode::Floating
            } else if after_colon.starts_with("\"tiling\"") {
                LayoutMode::Tiling
            } else if after_colon.starts_with("\"fullscreen\"") {
                LayoutMode::Fullscreen
            } else {
                return None;
            };
            workspaces.push(WorkspaceState { occupied, layout });
            rest = after_colon;
        }
        if workspaces.is_empty() {
            return None;
        }
        Some(Self {
            current: current.min(workspaces.len() - 1),
            launcher_toggle,
            workspaces,
        })
    }
}

fn extract_usize(text: &str, key: &str) -> Option<usize> {
    let pos = text.find(key)?;
    let after = text[pos + key.len()..].split_once(':')?.1.trim_start();
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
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

/// Write the state atomically (tmp file + rename) so the shell never
/// reads a half-written file.
pub fn write_state(path: &std::path::Path, state: &ShellState) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, state.to_json())?;
    std::fs::rename(&tmp, path)
}

pub fn read_state(path: &std::path::Path) -> Option<ShellState> {
    let text = std::fs::read_to_string(path).ok()?;
    ShellState::from_json(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ShellState {
        ShellState {
            current: 2,
            launcher_toggle: 7,
            workspaces: vec![
                WorkspaceState {
                    occupied: true,
                    layout: LayoutMode::Floating,
                },
                WorkspaceState {
                    occupied: false,
                    layout: LayoutMode::Tiling,
                },
                WorkspaceState {
                    occupied: true,
                    layout: LayoutMode::Fullscreen,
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
            "{\"current\":2,\"launcher_toggle\":7,\"workspaces\":[\
             {\"occupied\":true,\"layout\":\"floating\"},\
             {\"occupied\":false,\"layout\":\"tiling\"},\
             {\"occupied\":true,\"layout\":\"fullscreen\"}]}"
        );
        assert_eq!(ShellState::from_json(&json), Some(state));
    }

    #[test]
    fn parse_tolerates_whitespace_and_clamps_current() {
        let text = "{ \"current\" : 99, \"workspaces\" : \
                    [ { \"occupied\" : true, \"layout\" : \"tiling\" } ] }";
        let state = ShellState::from_json(text).unwrap();
        assert_eq!(state.current, 0);
        assert_eq!(state.workspaces.len(), 1);
        assert!(state.workspaces[0].occupied);
        assert_eq!(state.workspaces[0].layout, LayoutMode::Tiling);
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
}
