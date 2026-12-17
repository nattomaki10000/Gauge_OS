//! Launcher （発車） application list: `.desktop` scanning, filtering,
//! and launching.
//!
//! The launcher UI itself lives in the shell process (see
//! `crate::shell`); this module is the pure logic behind it, kept
//! separate so it can be unit-tested without a Wayland connection:
//!
//! - scan `$XDG_DATA_HOME/applications` and
//!   `$XDG_DATA_DIRS/applications` for `.desktop` files,
//! - parse the `[Desktop Entry]` group (`Name` / `Name[ja]`, `Exec`,
//!   `Comment`, `Type`, `NoDisplay`, `Hidden`, `Terminal`, `TryExec`,
//!   `OnlyShowIn` / `NotShowIn`),
//! - filter by a search query (substring, case-insensitive, prefix
//!   matches first),
//! - launch the chosen entry, stripping Exec field codes (`%f`, `%u`,
//!   ...) and routing `Terminal=true` entries through a terminal.
//!
//! When no `.desktop` files exist at all (a minimal guest), a small
//! set of well-known commands found on `PATH` is offered instead so
//! the launcher is never a dead end.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// One launchable application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    /// Display name (`Name[ja]` preferred).
    pub name: String,
    /// `Comment` (`Comment[ja]` preferred), may be empty.
    pub comment: String,
    /// Raw `Exec` line (field codes are stripped at launch time).
    pub exec: String,
    /// `Terminal=true`: run inside a terminal emulator.
    pub terminal: bool,
    /// Desktop file ID (relative path with `-`), for de-duplication.
    pub id: String,
}

// ---------------------------------------------------------------------
// .desktop parsing
// ---------------------------------------------------------------------

/// Parse one `.desktop` file's text. Returns `None` for entries that
/// should not be shown (not `Type=Application`, `NoDisplay`,
/// `Hidden`, missing `Name`/`Exec`, `OnlyShowIn`/`NotShowIn`
/// excluding Gauge).
pub fn parse_desktop_entry(id: &str, text: &str) -> Option<AppEntry> {
    let mut in_entry_group = false;
    let mut name: Option<String> = None;
    let mut name_ja: Option<String> = None;
    let mut comment: Option<String> = None;
    let mut comment_ja: Option<String> = None;
    let mut exec: Option<String> = None;
    let mut type_: Option<String> = None;
    let mut no_display = false;
    let mut hidden = false;
    let mut terminal = false;
    let mut try_exec: Option<String> = None;
    let mut only_show_in: Option<String> = None;
    let mut not_show_in: Option<String> = None;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_entry_group = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry_group {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim().to_string();
        match key {
            "Name" => name = Some(value),
            "Name[ja]" | "Name[ja_JP]" => name_ja = Some(value),
            "Comment" => comment = Some(value),
            "Comment[ja]" | "Comment[ja_JP]" => comment_ja = Some(value),
            "Exec" => exec = Some(value),
            "Type" => type_ = Some(value),
            "NoDisplay" => no_display = value == "true",
            "Hidden" => hidden = value == "true",
            "Terminal" => terminal = value == "true",
            "TryExec" => try_exec = Some(value),
            "OnlyShowIn" => only_show_in = Some(value),
            "NotShowIn" => not_show_in = Some(value),
            _ => {}
        }
    }

    if type_.as_deref() != Some("Application") || no_display || hidden {
        return None;
    }
    if let Some(list) = &only_show_in
        && !list.split(';').any(|env| env == "Gauge")
    {
        return None;
    }
    if let Some(list) = &not_show_in
        && list.split(';').any(|env| env == "Gauge")
    {
        return None;
    }
    if let Some(try_exec) = &try_exec
        && !program_exists(try_exec)
    {
        return None;
    }
    Some(AppEntry {
        name: name_ja.or(name).filter(|n| !n.is_empty())?,
        comment: comment_ja.or(comment).unwrap_or_default(),
        exec: exec.filter(|e| !e.is_empty())?,
        terminal,
        id: id.to_string(),
    })
}

/// Whether `program` (absolute path or PATH lookup) exists and is a file.
pub fn program_exists(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

/// Directories scanned for `applications/*.desktop`, highest priority
/// first (XDG base directory specification).
pub fn applications_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share"))
        });
    if let Some(home) = data_home {
        dirs.push(home.join("applications"));
    }
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    for dir in data_dirs.split(':').filter(|d| !d.is_empty()) {
        dirs.push(PathBuf::from(dir).join("applications"));
    }
    dirs
}

/// Scan the given `applications` directories (priority order) for
/// `.desktop` files, recursively. Earlier directories win on
/// duplicate desktop file IDs. Result is sorted by name.
pub fn scan_applications(dirs: &[PathBuf]) -> Vec<AppEntry> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut entries = Vec::new();
    for dir in dirs {
        let mut files = Vec::new();
        collect_desktop_files(dir, dir, &mut files);
        files.sort();
        for (id, path) in files {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path)
                && let Some(entry) = parse_desktop_entry(&id, &text)
            {
                entries.push(entry);
            }
        }
    }
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    entries
}

fn collect_desktop_files(base: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_desktop_files(base, &path, out);
        } else if path.extension().is_some_and(|ext| ext == "desktop")
            && let Ok(rel) = path.strip_prefix(base)
        {
            // Desktop file ID: relative path with '/' replaced by '-'.
            let id = rel.to_string_lossy().replace('/', "-");
            out.push((id, path));
        }
    }
}

/// Well-known commands offered when no `.desktop` files exist at all
/// (minimal guest), so the launcher still does something useful.
const FALLBACK_COMMANDS: &[(&str, &str)] = &[
    ("foot", "ターミナル"),
    ("xterm", "X11 ターミナル"),
    ("xclock", "時計"),
    ("weston-terminal", "ターミナル"),
];

/// Load the application list: `.desktop` scan, with a PATH-based
/// fallback when the scan finds nothing. Called every time the
/// launcher opens, so newly installed apps appear without a restart.
pub fn load_applications() -> Vec<AppEntry> {
    let entries = scan_applications(&applications_dirs());
    if !entries.is_empty() {
        return entries;
    }
    FALLBACK_COMMANDS
        .iter()
        .filter(|(program, _)| program_exists(program))
        .map(|(program, comment)| AppEntry {
            name: program.to_string(),
            comment: comment.to_string(),
            exec: program.to_string(),
            terminal: false,
            id: format!("fallback-{program}"),
        })
        .collect()
}

// ---------------------------------------------------------------------
// Filtering
// ---------------------------------------------------------------------

/// Indices of `entries` matching `query`, best matches first:
/// name prefix, then name substring, then Exec/Comment substring.
/// Case-insensitive; empty query matches everything in list order.
pub fn filter_entries(entries: &[AppEntry], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..entries.len()).collect();
    }
    let mut scored: Vec<(u8, usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let name = entry.name.to_lowercase();
            let score = if name.starts_with(&query) {
                0
            } else if name.contains(&query) {
                1
            } else if entry.exec.to_lowercase().contains(&query)
                || entry.comment.to_lowercase().contains(&query)
            {
                2
            } else {
                return None;
            };
            Some((score, index))
        })
        .collect();
    scored.sort_by_key(|&(score, index)| (score, index));
    scored.into_iter().map(|(_, index)| index).collect()
}

/// Launcher interaction state: query, filtered list, selection.
#[derive(Debug, Clone)]
pub struct LauncherState {
    pub entries: Vec<AppEntry>,
    pub query: String,
    /// Indices into `entries`, in display order.
    pub filtered: Vec<usize>,
    /// Selected position within `filtered`.
    pub selected: usize,
}

impl LauncherState {
    pub fn new(entries: Vec<AppEntry>) -> Self {
        let filtered = filter_entries(&entries, "");
        Self {
            entries,
            query: String::new(),
            filtered,
            selected: 0,
        }
    }

    fn refilter(&mut self) {
        self.filtered = filter_entries(&self.entries, &self.query);
        self.selected = 0;
    }

    pub fn push_char(&mut self, ch: char) {
        if !ch.is_control() {
            self.query.push(ch);
            self.refilter();
        }
    }

    pub fn clear_query(&mut self) {
        if !self.query.is_empty() {
            self.query.clear();
            self.refilter();
        }
    }

    pub fn backspace(&mut self) {
        if self.query.pop().is_some() {
            self.refilter();
        }
    }

    /// Move the selection by `delta`, wrapping around.
    pub fn move_selection(&mut self, delta: i32) {
        if self.filtered.is_empty() {
            self.selected = 0;
            return;
        }
        let len = self.filtered.len() as i32;
        self.selected = (self.selected as i32 + delta).rem_euclid(len) as usize;
    }

    pub fn select(&mut self, position: usize) {
        if position < self.filtered.len() {
            self.selected = position;
        }
    }

    pub fn selected_entry(&self) -> Option<&AppEntry> {
        self.filtered
            .get(self.selected)
            .map(|&index| &self.entries[index])
    }

    /// Entries to display: at most `max`, windowed so the selection
    /// stays visible. Returns (first position, entries with their
    /// position in `filtered`).
    pub fn visible(&self, max: usize) -> (usize, Vec<(usize, &AppEntry)>) {
        if self.filtered.len() <= max {
            let all = self
                .filtered
                .iter()
                .enumerate()
                .map(|(pos, &index)| (pos, &self.entries[index]))
                .collect();
            return (0, all);
        }
        let start = self
            .selected
            .saturating_sub(max / 2)
            .min(self.filtered.len() - max);
        let window = self.filtered[start..start + max]
            .iter()
            .enumerate()
            .map(|(offset, &index)| (start + offset, &self.entries[index]))
            .collect();
        (start, window)
    }
}

// ---------------------------------------------------------------------
// Launching
// ---------------------------------------------------------------------

/// Split an `Exec` line into argv, honoring double quotes and
/// backslash escapes, and removing field codes (`%f %F %u %U %d %D
/// %n %N %i %c %k %v %m`); `%%` becomes a literal `%`.
pub fn parse_exec(exec: &str) -> Vec<String> {
    let mut argv = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = exec.chars().peekable();
    let mut has_token = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            '\\' if in_quotes => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
                has_token = true;
            }
            ' ' | '\t' if !in_quotes => {
                if has_token {
                    argv.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            '%' => match chars.next() {
                Some('%') => {
                    current.push('%');
                    has_token = true;
                }
                // Field codes we do not expand (no files/URLs are
                // passed from the launcher): drop them.
                Some(_) => has_token = true,
                None => {}
            },
            _ => {
                current.push(ch);
                has_token = true;
            }
        }
    }
    if has_token {
        argv.push(current);
    }
    // Tokens that consisted only of a field code are now empty.
    argv.retain(|arg| !arg.is_empty());
    argv
}

/// Build the command for an entry. `terminal` is the terminal command
/// used for `Terminal=true` entries. Handles a leading
/// `env VAR=value ...` in Exec.
pub fn build_command(entry: &AppEntry, terminal: &str) -> Option<Command> {
    let argv = parse_exec(&entry.exec);
    let (program, args) = argv.split_first()?;
    let mut command = if entry.terminal {
        let mut command = Command::new(terminal);
        command.arg("-e").arg(program).args(args);
        command
    } else if program == "env" {
        let mut command = Command::new("env");
        command.args(args);
        command
    } else {
        let mut command = Command::new(program);
        command.args(args);
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Detach into its own session so the app survives the shell.
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    Some(command)
}

/// Launch an entry. `configured_terminal` is the config `terminal`
/// value; falls back to `$TERMINAL`, then `foot`.
pub fn launch(entry: &AppEntry, configured_terminal: Option<&str>) -> Result<(), String> {
    let terminal = configured_terminal
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .or_else(|| std::env::var("TERMINAL").ok().filter(|t| !t.is_empty()))
        .unwrap_or_else(|| "foot".to_string());
    let mut command =
        build_command(entry, &terminal).ok_or_else(|| format!("empty Exec for {}", entry.name))?;
    command
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("failed to launch {} ({:?}): {err}", entry.name, entry.exec))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, exec: &str, comment: &str) -> AppEntry {
        AppEntry {
            name: name.to_string(),
            comment: comment.to_string(),
            exec: exec.to_string(),
            terminal: false,
            id: format!("{name}.desktop"),
        }
    }

    #[test]
    fn parses_basic_entry_with_japanese_name() {
        let text = "\
[Desktop Entry]
Type=Application
Name=Text Editor
Name[ja]=テキストエディタ
Comment=Edit text files
Comment[ja]=テキストファイルを編集
Exec=gedit %U
Terminal=false
";
        let parsed = parse_desktop_entry("gedit.desktop", text).unwrap();
        assert_eq!(parsed.name, "テキストエディタ");
        assert_eq!(parsed.comment, "テキストファイルを編集");
        assert_eq!(parsed.exec, "gedit %U");
        assert!(!parsed.terminal);
    }

    #[test]
    fn skips_hidden_and_non_applications() {
        let base = "Type=Application\nName=X\nExec=x\n";
        assert!(parse_desktop_entry("x.desktop", &format!("[Desktop Entry]\n{base}")).is_some());
        assert!(
            parse_desktop_entry(
                "x.desktop",
                &format!("[Desktop Entry]\n{base}NoDisplay=true\n")
            )
            .is_none()
        );
        assert!(
            parse_desktop_entry(
                "x.desktop",
                &format!("[Desktop Entry]\n{base}Hidden=true\n")
            )
            .is_none()
        );
        assert!(
            parse_desktop_entry(
                "x.desktop",
                "[Desktop Entry]\nType=Link\nName=X\nURL=https://example.com\n"
            )
            .is_none()
        );
        // OnlyShowIn for another desktop hides it; Gauge shows it.
        assert!(
            parse_desktop_entry(
                "x.desktop",
                &format!("[Desktop Entry]\n{base}OnlyShowIn=GNOME;\n")
            )
            .is_none()
        );
        assert!(
            parse_desktop_entry(
                "x.desktop",
                &format!("[Desktop Entry]\n{base}OnlyShowIn=GNOME;Gauge;\n")
            )
            .is_some()
        );
        assert!(
            parse_desktop_entry(
                "x.desktop",
                &format!("[Desktop Entry]\n{base}NotShowIn=Gauge;\n")
            )
            .is_none()
        );
        // Keys outside [Desktop Entry] are ignored.
        assert!(
            parse_desktop_entry("x.desktop", "[Desktop Action new]\nName=X\nExec=x\n").is_none()
        );
        // Missing Exec / Name.
        assert!(
            parse_desktop_entry("x.desktop", "[Desktop Entry]\nType=Application\nName=X\n")
                .is_none()
        );
    }

    #[test]
    fn terminal_flag_and_try_exec() {
        let text = "[Desktop Entry]\nType=Application\nName=Top\nExec=top\nTerminal=true\n";
        assert!(parse_desktop_entry("top.desktop", text).unwrap().terminal);
        // TryExec pointing nowhere hides the entry.
        let text = "[Desktop Entry]\nType=Application\nName=X\nExec=x\n\
                    TryExec=/nonexistent/gauge-test-binary\n";
        assert!(parse_desktop_entry("x.desktop", text).is_none());
    }

    #[test]
    fn exec_field_codes_are_stripped() {
        assert_eq!(parse_exec("foot"), vec!["foot"]);
        assert_eq!(parse_exec("gedit %U"), vec!["gedit"]);
        assert_eq!(parse_exec("app --file=%f %i %c"), vec!["app", "--file="]);
        assert_eq!(parse_exec("app 100%%"), vec!["app", "100%"]);
        assert_eq!(
            parse_exec("app \"two words\" plain"),
            vec!["app", "two words", "plain"]
        );
        assert_eq!(
            parse_exec("env FOO=bar app %u"),
            vec!["env", "FOO=bar", "app"]
        );
        assert!(parse_exec("%U").is_empty());
    }

    #[test]
    fn filter_prefers_prefix_then_name_then_comment() {
        let entries = vec![
            entry("Text Editor", "gedit", "edit"),
            entry("Terminal", "foot", "shell"),
            entry("Files", "nautilus", "terminal-friendly file manager"),
            entry("Clock", "xclock", "time"),
        ];
        // "te": Terminal (prefix) before Text Editor (prefix, later in
        // list order is kept), Files matches via comment last.
        assert_eq!(filter_entries(&entries, "te"), vec![0, 1, 2]);
        assert_eq!(filter_entries(&entries, "TERM"), vec![1, 2]);
        assert_eq!(filter_entries(&entries, ""), vec![0, 1, 2, 3]);
        assert!(filter_entries(&entries, "zzz").is_empty());
        // Exec match.
        assert_eq!(filter_entries(&entries, "xclock"), vec![3]);
    }

    #[test]
    fn state_typing_and_selection_wrap() {
        let entries = vec![
            entry("Alpha", "alpha", ""),
            entry("Alpine", "alpine", ""),
            entry("Beta", "beta", ""),
        ];
        let mut state = LauncherState::new(entries);
        assert_eq!(state.selected_entry().unwrap().name, "Alpha");
        for ch in "alp".chars() {
            state.push_char(ch);
        }
        assert_eq!(state.filtered.len(), 2);
        state.move_selection(1);
        assert_eq!(state.selected_entry().unwrap().name, "Alpine");
        state.move_selection(1); // wraps
        assert_eq!(state.selected_entry().unwrap().name, "Alpha");
        state.move_selection(-1); // wraps backwards
        assert_eq!(state.selected_entry().unwrap().name, "Alpine");
        state.backspace();
        state.backspace();
        state.backspace();
        assert_eq!(state.query, "");
        assert_eq!(state.filtered.len(), 3);
        // No matches: selection is empty, moving does not panic.
        for ch in "zzz".chars() {
            state.push_char(ch);
        }
        assert!(state.selected_entry().is_none());
        state.move_selection(1);
        assert!(state.selected_entry().is_none());
    }

    #[test]
    fn visible_window_keeps_selection() {
        let entries: Vec<AppEntry> = (0..25)
            .map(|i| entry(&format!("App{i:02}"), "app", ""))
            .collect();
        let mut state = LauncherState::new(entries);
        let (start, window) = state.visible(10);
        assert_eq!(start, 0);
        assert_eq!(window.len(), 10);
        state.select(24);
        let (start, window) = state.visible(10);
        assert_eq!(start, 15);
        assert_eq!(window.last().unwrap().0, 24);
        state.select(12);
        let (start, window) = state.visible(10);
        assert!(window.iter().any(|(pos, _)| *pos == 12));
        assert_eq!(start, 7);
    }

    #[test]
    fn scan_dedupes_by_id_with_priority() {
        let root = std::env::temp_dir().join(format!("gauge-launcher-test-{}", std::process::id()));
        let high = root.join("high").join("applications");
        let low = root.join("low").join("applications");
        std::fs::create_dir_all(high.join("sub")).unwrap();
        std::fs::create_dir_all(&low).unwrap();
        let write = |path: &Path, name: &str| {
            std::fs::write(
                path,
                format!("[Desktop Entry]\nType=Application\nName={name}\nExec={name}\n"),
            )
            .unwrap();
        };
        write(&high.join("foot.desktop"), "foot-high");
        write(&low.join("foot.desktop"), "foot-low");
        write(&high.join("sub").join("xclock.desktop"), "xclock");
        write(&low.join("hidden.desktop"), "hidden");
        std::fs::write(
            low.join("hidden.desktop"),
            "[Desktop Entry]\nType=Application\nName=hidden\nExec=hidden\nNoDisplay=true\n",
        )
        .unwrap();

        let entries = scan_applications(&[high, low]);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["foot-high", "xclock"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
