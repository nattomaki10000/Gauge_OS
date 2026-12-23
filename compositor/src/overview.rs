//! Overview （編成表） logic: the all-番線 window list shown by Super+O.
//!
//! The UI itself lives in the shell process (see `crate::shell`);
//! this module is the pure logic behind it, kept separate so it can
//! be unit-tested without a Wayland connection, like
//! `crate::launcher`:
//!
//! - build display rows from a [`ShellState`] snapshot: one header
//!   row per 番線 (number, layout, 現在 marker), then one row per
//!   window （号車）, or a single selectable "empty" row for a 番線
//!   with no windows,
//! - selection movement: up/down (wrapping, skipping headers),
//!   left/right to jump between 番線， Tab = down,
//! - live update from a newer snapshot while the overview is open,
//!   keeping the selection on the same window when possible.
//!
//! Activating a row produces a [`ShellAction`] for the shell to
//! send to the compositor via `command.json`
//! (see `crate::state_file`).

use crate::{
    config::LayoutMode,
    state_file::{ShellAction, ShellState},
};

/// One display row in the overview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverviewRow {
    /// 番線 header (not selectable).
    Header {
        /// 0-based workspace index.
        workspace: usize,
        layout: LayoutMode,
        /// This is the current 番線.
        current: bool,
        /// Number of windows on this 番線.
        window_count: usize,
    },
    /// A window （車両）; selectable.
    Window {
        workspace: usize,
        /// 0-based position within the 番線 （号車 = index + 1).
        index: usize,
        window_id: u64,
        title: String,
        app_id: String,
        focused: bool,
    },
    /// A 番線 with no windows; selectable (Enter just 転線s there).
    Empty { workspace: usize },
}

impl OverviewRow {
    pub fn is_selectable(&self) -> bool {
        !matches!(self, OverviewRow::Header { .. })
    }

    pub fn workspace(&self) -> usize {
        match self {
            OverviewRow::Header { workspace, .. }
            | OverviewRow::Window { workspace, .. }
            | OverviewRow::Empty { workspace } => *workspace,
        }
    }

    /// Display title for a window row: title, else app_id, else a
    /// placeholder. `None` for non-window rows.
    pub fn display_title(&self) -> Option<&str> {
        match self {
            OverviewRow::Window { title, app_id, .. } => {
                if !title.is_empty() {
                    Some(title)
                } else if !app_id.is_empty() {
                    Some(app_id)
                } else {
                    Some("（無題の車両）")
                }
            }
            _ => None,
        }
    }
}

/// Overview interaction state: rows plus the selected row index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewState {
    pub rows: Vec<OverviewRow>,
    /// Index into `rows`; always a selectable row when one exists.
    pub selected: usize,
}

impl OverviewState {
    /// Build from a state snapshot. Initial selection: the focused
    /// window, else the first window of the current 番線， else the
    /// first selectable row.
    pub fn new(state: &ShellState) -> Self {
        let rows = build_rows(state);
        let selected = initial_selection(&rows, state.current);
        Self { rows, selected }
    }

    /// Refresh from a newer snapshot (titles changed, windows
    /// opened/closed, focus moved while the overview is open).
    /// The selection stays on the same window ID if it still
    /// exists, else on the same empty 番線， else moves to the
    /// nearest selectable row at or after the old position
    /// (wrapping to the first selectable row).
    pub fn update(&mut self, state: &ShellState) {
        let previous = self.rows.get(self.selected).cloned();
        let previous_index = self.selected;
        self.rows = build_rows(state);
        self.selected = match &previous {
            Some(OverviewRow::Window { window_id, .. }) => self
                .rows
                .iter()
                .position(|row| {
                    matches!(row, OverviewRow::Window { window_id: id, .. } if id == window_id)
                })
                .unwrap_or_else(|| self.nearest_selectable(previous_index)),
            Some(OverviewRow::Empty { workspace }) => self
                .rows
                .iter()
                .position(|row| {
                    matches!(row, OverviewRow::Empty { workspace: ws } if ws == workspace)
                })
                .unwrap_or_else(|| self.nearest_selectable(previous_index)),
            _ => self.nearest_selectable(previous_index),
        };
    }

    fn nearest_selectable(&self, from: usize) -> usize {
        let selectable: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.is_selectable())
            .map(|(index, _)| index)
            .collect();
        selectable
            .iter()
            .copied()
            .find(|&index| index >= from)
            .or_else(|| selectable.first().copied())
            .unwrap_or(0)
    }

    pub fn selected_row(&self) -> Option<&OverviewRow> {
        self.rows.get(self.selected)
    }

    /// Move the selection by `delta` selectable rows, wrapping
    /// around and skipping headers.
    pub fn move_selection(&mut self, delta: i32) {
        let selectable: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.is_selectable())
            .map(|(index, _)| index)
            .collect();
        if selectable.is_empty() {
            return;
        }
        let position = selectable
            .iter()
            .position(|&index| index == self.selected)
            .unwrap_or(0) as i32;
        let next = (position + delta).rem_euclid(selectable.len() as i32) as usize;
        self.selected = selectable[next];
    }

    /// Jump to the first selectable row of the previous/next 番線
    /// (left/right keys), wrapping around the 番線 list.
    pub fn move_workspace(&mut self, delta: i32) {
        let Some(current) = self.selected_row().map(|row| row.workspace()) else {
            return;
        };
        let workspace_count = self
            .rows
            .iter()
            .map(|row| row.workspace() + 1)
            .max()
            .unwrap_or(0);
        if workspace_count == 0 {
            return;
        }
        let target = (current as i32 + delta).rem_euclid(workspace_count as i32) as usize;
        if let Some(index) = self
            .rows
            .iter()
            .position(|row| row.workspace() == target && row.is_selectable())
        {
            self.selected = index;
        }
    }

    /// Select row `index` if it is selectable (pointer hover/click).
    pub fn select(&mut self, index: usize) {
        if self.rows.get(index).is_some_and(|row| row.is_selectable()) {
            self.selected = index;
        }
    }

    /// The command to send when the selected row is activated
    /// (Enter / click), if any.
    pub fn activate(&self) -> Option<ShellAction> {
        match self.selected_row()? {
            OverviewRow::Window {
                workspace,
                window_id,
                ..
            } => Some(ShellAction::FocusWindow {
                workspace: *workspace,
                window_id: *window_id,
            }),
            OverviewRow::Empty { workspace } => Some(ShellAction::SwitchWorkspace {
                workspace: *workspace,
            }),
            OverviewRow::Header { .. } => None,
        }
    }

    /// Rows to display: at most `max`, windowed so the selection
    /// stays visible. Returns (first row index, rows with their
    /// index in `rows`).
    pub fn visible(&self, max: usize) -> (usize, Vec<(usize, &OverviewRow)>) {
        if max == 0 || self.rows.len() <= max {
            let all = self.rows.iter().enumerate().collect();
            return (0, all);
        }
        let start = self
            .selected
            .saturating_sub(max / 2)
            .min(self.rows.len() - max);
        let window = self.rows[start..start + max]
            .iter()
            .enumerate()
            .map(|(offset, row)| (start + offset, row))
            .collect();
        (start, window)
    }
}

fn build_rows(state: &ShellState) -> Vec<OverviewRow> {
    let mut rows = Vec::new();
    for (workspace, ws) in state.workspaces.iter().enumerate() {
        rows.push(OverviewRow::Header {
            workspace,
            layout: ws.layout,
            current: workspace == state.current,
            window_count: ws.windows.len(),
        });
        if ws.windows.is_empty() {
            rows.push(OverviewRow::Empty { workspace });
        } else {
            for (index, window) in ws.windows.iter().enumerate() {
                rows.push(OverviewRow::Window {
                    workspace,
                    index,
                    window_id: window.id,
                    title: window.title.clone(),
                    app_id: window.app_id.clone(),
                    focused: window.focused,
                });
            }
        }
    }
    rows
}

fn initial_selection(rows: &[OverviewRow], current_workspace: usize) -> usize {
    // Focused window first.
    if let Some(index) = rows
        .iter()
        .position(|row| matches!(row, OverviewRow::Window { focused: true, .. }))
    {
        return index;
    }
    // Then the first window of the current 番線.
    if let Some(index) = rows.iter().position(|row| {
        matches!(row, OverviewRow::Window { workspace, .. } if *workspace == current_workspace)
    }) {
        return index;
    }
    // Then the current 番線's empty row, else any selectable row.
    rows.iter()
        .position(|row| row.workspace() == current_workspace && row.is_selectable())
        .or_else(|| rows.iter().position(|row| row.is_selectable()))
        .unwrap_or(0)
}

/// Japanese layout name for headers （普通 / 編成 / 連結 / 特急）.
pub fn layout_label(layout: LayoutMode) -> &'static str {
    match layout {
        LayoutMode::Floating => "普通",
        LayoutMode::Tiling => "編成",
        LayoutMode::Formation => "連結",
        LayoutMode::Fullscreen => "特急",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_file::{WindowState, WorkspaceState};

    fn window(id: u64, title: &str, focused: bool) -> WindowState {
        WindowState {
            id,
            title: title.to_string(),
            app_id: format!("app{id}"),
            focused,
        }
    }

    /// 1番線: foot(focused), xterm / 2番線: empty / 3番線: editor.
    /// Current = 1番線 (index 0).
    fn sample_state() -> ShellState {
        ShellState {
            current: 0,
            launcher_toggle: 0,
            overview_toggle: 1,
            settings_toggle: 0,
            workspaces: vec![
                WorkspaceState {
                    occupied: true,
                    layout: LayoutMode::Floating,
                    windows: vec![window(1, "foot", true), window(2, "xterm", false)],
                },
                WorkspaceState::empty(LayoutMode::Tiling),
                WorkspaceState {
                    occupied: true,
                    layout: LayoutMode::Fullscreen,
                    windows: vec![window(3, "editor", false)],
                },
            ],
        }
    }

    #[test]
    fn rows_cover_all_workspaces_including_empty() {
        let overview = OverviewState::new(&sample_state());
        // header+2 windows, header+empty, header+1 window
        assert_eq!(overview.rows.len(), 7);
        assert!(matches!(
            overview.rows[0],
            OverviewRow::Header {
                workspace: 0,
                current: true,
                window_count: 2,
                ..
            }
        ));
        assert!(matches!(
            overview.rows[3],
            OverviewRow::Header {
                workspace: 1,
                current: false,
                window_count: 0,
                layout: LayoutMode::Tiling
            }
        ));
        assert_eq!(overview.rows[4], OverviewRow::Empty { workspace: 1 });
        // Initial selection is the focused window.
        assert_eq!(overview.selected, 1);
    }

    #[test]
    fn initial_selection_falls_back_to_current_workspace() {
        let mut state = sample_state();
        state.workspaces[0].windows[0].focused = false;
        state.current = 2;
        let overview = OverviewState::new(&state);
        // First window of 3番線 (row 6).
        assert_eq!(overview.selected, 6);
        // Current 番線 empty: its empty row is selected.
        state.current = 1;
        let overview = OverviewState::new(&state);
        assert_eq!(overview.selected, 4);
        // No windows anywhere: first empty row.
        let empty = ShellState {
            current: 1,
            ..ShellState::default()
        };
        let overview = OverviewState::new(&empty);
        assert_eq!(
            overview.selected_row(),
            Some(&OverviewRow::Empty { workspace: 1 })
        );
    }

    #[test]
    fn move_selection_skips_headers_and_wraps() {
        let mut overview = OverviewState::new(&sample_state());
        // Selectable rows: 1, 2, 4 (empty), 6.
        overview.move_selection(1);
        assert_eq!(overview.selected, 2);
        overview.move_selection(1);
        assert_eq!(overview.selected, 4);
        overview.move_selection(1);
        assert_eq!(overview.selected, 6);
        overview.move_selection(1); // wraps
        assert_eq!(overview.selected, 1);
        overview.move_selection(-1); // wraps backwards
        assert_eq!(overview.selected, 6);
    }

    #[test]
    fn move_workspace_jumps_between_bansen() {
        let mut overview = OverviewState::new(&sample_state());
        overview.select(2); // xterm on 1番線
        overview.move_workspace(1);
        assert_eq!(overview.selected, 4); // 2番線 empty row
        overview.move_workspace(1);
        assert_eq!(overview.selected, 6); // 3番線 editor
        overview.move_workspace(1); // wraps to 1番線 first window
        assert_eq!(overview.selected, 1);
        overview.move_workspace(-1); // wraps back to 3番線
        assert_eq!(overview.selected, 6);
    }

    #[test]
    fn activate_produces_commands() {
        let mut overview = OverviewState::new(&sample_state());
        assert_eq!(
            overview.activate(),
            Some(ShellAction::FocusWindow {
                workspace: 0,
                window_id: 1
            })
        );
        overview.select(4);
        assert_eq!(
            overview.activate(),
            Some(ShellAction::SwitchWorkspace { workspace: 1 })
        );
        // Headers are not selectable.
        overview.select(0);
        assert_eq!(overview.selected, 4);
        overview.select(99);
        assert_eq!(overview.selected, 4);
    }

    #[test]
    fn update_keeps_selection_on_same_window() {
        let mut overview = OverviewState::new(&sample_state());
        overview.select(2); // xterm, id 2
        // Title changed and a window opened on 2番線 meanwhile.
        let mut state = sample_state();
        state.workspaces[0].windows[1].title = "xterm - 日本語".to_string();
        state.workspaces[1] = WorkspaceState {
            occupied: true,
            layout: LayoutMode::Tiling,
            windows: vec![window(4, "clock", false)],
        };
        overview.update(&state);
        match overview.selected_row() {
            Some(OverviewRow::Window {
                window_id: 2,
                title,
                ..
            }) => assert_eq!(title, "xterm - 日本語"),
            other => panic!("unexpected selection {other:?}"),
        }
    }

    #[test]
    fn update_after_selected_window_closes() {
        let mut overview = OverviewState::new(&sample_state());
        overview.select(6); // editor, id 3 (last selectable)
        let mut state = sample_state();
        state.workspaces[2] = WorkspaceState::empty(LayoutMode::Fullscreen);
        overview.update(&state);
        // Editor gone; 3番線 now has an empty row at the same place.
        assert_eq!(
            overview.selected_row(),
            Some(&OverviewRow::Empty { workspace: 2 })
        );
        // Everything closes: selection lands on an empty row.
        overview.select(1);
        let empty = ShellState {
            current: 0,
            workspaces: vec![
                WorkspaceState::empty(LayoutMode::Floating),
                WorkspaceState::empty(LayoutMode::Tiling),
            ],
            ..ShellState::default()
        };
        overview.update(&empty);
        assert!(overview.selected_row().is_some_and(|r| r.is_selectable()));
    }

    #[test]
    fn display_title_fallbacks() {
        let row = OverviewRow::Window {
            workspace: 0,
            index: 0,
            window_id: 1,
            title: String::new(),
            app_id: "foot".to_string(),
            focused: false,
        };
        assert_eq!(row.display_title(), Some("foot"));
        let row = OverviewRow::Window {
            workspace: 0,
            index: 0,
            window_id: 1,
            title: String::new(),
            app_id: String::new(),
            focused: false,
        };
        assert_eq!(row.display_title(), Some("（無題の車両）"));
        assert_eq!(OverviewRow::Empty { workspace: 0 }.display_title(), None);
    }

    #[test]
    fn visible_window_keeps_selection() {
        // 9 empty 番線 = 18 rows.
        let overview = OverviewState::new(&ShellState::default());
        assert_eq!(overview.rows.len(), 18);
        let (start, window) = overview.visible(10);
        assert_eq!(start, 0);
        assert_eq!(window.len(), 10);
        let mut overview = overview;
        overview.select(17); // 9番線 empty row
        let (start, window) = overview.visible(10);
        assert_eq!(start, 8);
        assert_eq!(window.last().unwrap().0, 17);
        assert!(window.iter().any(|(index, _)| *index == 17));
    }
}
