//! XDG autostart （出庫）: launch `.desktop` entries at session start.
//!
//! Follows the freedesktop.org Desktop Application Autostart
//! Specification, the same mechanism GNOME/KDE/Xfce use:
//!
//! - scan `$XDG_CONFIG_HOME/autostart` (default `~/.config/autostart`)
//!   first, then each `$XDG_CONFIG_DIRS/autostart` (default
//!   `/etc/xdg/autostart`),
//! - a file in a higher-priority directory masks a file with the
//!   same name in a lower one — including when the higher one says
//!   `Hidden=true`, which is how a user disables a system entry,
//! - honour `Hidden`, `OnlyShowIn` / `NotShowIn` (our desktop name
//!   is `Gauge`), `TryExec`, `Terminal`, and the widely used
//!   `X-GNOME-Autostart-enabled` / `X-GNOME-Autostart-Delay` keys.
//!
//! `NoDisplay=true` does *not* suppress autostart (it only hides an
//! entry from menus; most autostart entries set it), so unlike the
//! launcher this module ignores it. Entries are launched through
//! the launcher's Exec handling (field codes stripped, detached
//! into their own session), after the shell and the input method
//! are up, so autostarted apps inherit `WAYLAND_DISPLAY`, `DISPLAY`
//! and `XMODIFIERS` and find the notification service already
//! claimed by the shell.
//!
//! The compositor already starts the input method itself, so an
//! autostart entry for the same program (fcitx5 ships one) is
//! skipped instead of starting a second copy. Disable the whole
//! mechanism with `autostart = false` in the config.

use std::{collections::HashSet, path::PathBuf, time::Duration};

use crate::launcher::{self, AppEntry};

/// One autostart entry that should be launched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutostartEntry {
    /// Display name for logs (`Name`, falling back to the file ID).
    pub name: String,
    /// Raw `Exec` line (field codes are stripped at launch time).
    pub exec: String,
    /// `Terminal=true`: run inside a terminal emulator.
    pub terminal: bool,
    /// Desktop file name (e.g. `fcitx5.desktop`), for masking/logs.
    pub id: String,
    /// `X-GNOME-Autostart-Delay` in seconds (0 = launch at once).
    pub delay_secs: u64,
}

/// Upper bound for `X-GNOME-Autostart-Delay`, so a bogus value does
/// not park an entry for hours.
pub const MAX_DELAY_SECS: u64 = 600;

/// Parse one autostart `.desktop` file's text. Returns `None` for
/// entries that must not be launched (`Hidden=true`,
/// `X-GNOME-Autostart-enabled=false`, non-`Application` type,
/// missing `Exec`, `OnlyShowIn`/`NotShowIn` excluding Gauge, or a
/// `TryExec` program that does not exist).
pub fn parse_autostart_entry(id: &str, text: &str) -> Option<AutostartEntry> {
    let mut in_entry_group = false;
    let mut name: Option<String> = None;
    let mut name_ja: Option<String> = None;
    let mut exec: Option<String> = None;
    let mut type_: Option<String> = None;
    let mut hidden = false;
    let mut terminal = false;
    let mut try_exec: Option<String> = None;
    let mut only_show_in: Option<String> = None;
    let mut not_show_in: Option<String> = None;
    let mut gnome_enabled: Option<bool> = None;
    let mut delay_secs: u64 = 0;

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
            "Exec" => exec = Some(value),
            "Type" => type_ = Some(value),
            "Hidden" => hidden = value == "true",
            "Terminal" => terminal = value == "true",
            "TryExec" => try_exec = Some(value),
            "OnlyShowIn" => only_show_in = Some(value),
            "NotShowIn" => not_show_in = Some(value),
            "X-GNOME-Autostart-enabled" => gnome_enabled = Some(value == "true"),
            "X-GNOME-Autostart-Delay" => {
                if let Ok(secs) = value.parse::<u64>() {
                    delay_secs = secs.min(MAX_DELAY_SECS);
                }
            }
            // NoDisplay is deliberately ignored: it hides menu
            // entries, it does not stop autostart.
            _ => {}
        }
    }

    // A missing Type is tolerated (hand-written entries often omit
    // it); an explicit non-Application type is not an autostart app.
    if hidden
        || gnome_enabled == Some(false)
        || type_.as_deref().is_some_and(|t| t != "Application")
    {
        return None;
    }
    if let Some(list) = &only_show_in
        && !list.split(';').any(|env| env.trim() == "Gauge")
    {
        return None;
    }
    if let Some(list) = &not_show_in
        && list.split(';').any(|env| env.trim() == "Gauge")
    {
        return None;
    }
    if let Some(try_exec) = &try_exec
        && !launcher::program_exists(try_exec)
    {
        return None;
    }
    Some(AutostartEntry {
        name: name_ja
            .or(name)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.to_string()),
        exec: exec.filter(|e| !e.is_empty())?,
        terminal,
        id: id.to_string(),
        delay_secs,
    })
}

/// Directories scanned for `autostart/*.desktop`, highest priority
/// first (XDG base directory specification).
pub fn autostart_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    if let Some(home) = config_home {
        dirs.push(home.join("autostart"));
    }
    let config_dirs = std::env::var("XDG_CONFIG_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/etc/xdg".to_string());
    for dir in config_dirs.split(':').filter(|d| !d.is_empty()) {
        dirs.push(PathBuf::from(dir).join("autostart"));
    }
    dirs
}

/// Scan the given `autostart` directories (priority order) for
/// entries to launch. Only files directly inside each directory
/// count (the specification has no subdirectories). A file name
/// seen in a higher-priority directory masks the same name below
/// it, even when the higher file itself must not be launched —
/// that is how `Hidden=true` in `~/.config/autostart` disables a
/// system entry. Result is sorted by file name so launch order is
/// deterministic.
pub fn scan_autostart(dirs: &[PathBuf]) -> Vec<AutostartEntry> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut entries = Vec::new();
    for dir in dirs {
        let Ok(read_dir) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = read_dir
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "desktop"))
            .collect();
        files.sort();
        for path in files {
            let Some(id) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path)
                && let Some(entry) = parse_autostart_entry(&id, &text)
            {
                entries.push(entry);
            }
        }
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    entries
}

/// Basename of the program an `Exec` line runs, skipping a leading
/// `env VAR=value ...` wrapper. `None` when the line is empty.
fn exec_program(exec: &str) -> Option<String> {
    let argv = launcher::parse_exec(exec);
    let mut parts = argv.iter();
    let mut program = parts.next()?;
    if program == "env" {
        for part in parts.by_ref() {
            if !part.contains('=') && !part.starts_with('-') {
                program = part;
                break;
            }
        }
    }
    Some(program.rsplit('/').next().unwrap_or(program).to_string())
}

/// Whether `entry` would start the same program the compositor
/// already started itself (`skip_program`, e.g. the input method
/// command's program). Comparison is by basename, so
/// `/usr/bin/fcitx5` and `fcitx5` match.
pub fn is_already_started(entry: &AutostartEntry, skip_program: Option<&str>) -> bool {
    let Some(skip) = skip_program else {
        return false;
    };
    let skip = skip.rsplit('/').next().unwrap_or(skip);
    !skip.is_empty() && exec_program(&entry.exec).as_deref() == Some(skip)
}

fn launch_entry(entry: &AutostartEntry, configured_terminal: Option<&str>) {
    let app = AppEntry {
        name: entry.name.clone(),
        comment: String::new(),
        exec: entry.exec.clone(),
        terminal: entry.terminal,
        id: entry.id.clone(),
    };
    match launcher::launch(&app, configured_terminal) {
        Ok(()) => eprintln!(
            "gauge-comp: autostart （出庫）: {} ({})",
            entry.name, entry.id
        ),
        Err(err) => eprintln!("gauge-comp: autostart （出庫） failed: {err}"),
    }
}

/// Launch every autostart entry once. `skip_program` is the input
/// method program the compositor already started (when enabled),
/// so its autostart entry is not started twice. Delayed entries
/// (`X-GNOME-Autostart-Delay`) launch from a sleeper thread.
/// Returns how many entries were launched or scheduled.
pub fn spawn_autostart(configured_terminal: Option<&str>, skip_program: Option<&str>) -> usize {
    let entries = scan_autostart(&autostart_dirs());
    let mut launched = 0;
    for entry in entries {
        if is_already_started(&entry, skip_program) {
            eprintln!(
                "gauge-comp: autostart （出庫）: skipping {} ({}): already started by the compositor",
                entry.name, entry.id
            );
            continue;
        }
        launched += 1;
        if entry.delay_secs > 0 {
            eprintln!(
                "gauge-comp: autostart （出庫）: {} ({}) in {}s",
                entry.name, entry.id, entry.delay_secs
            );
            let terminal = configured_terminal.map(str::to_string);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(entry.delay_secs));
                launch_entry(&entry, terminal.as_deref());
            });
        } else {
            launch_entry(&entry, configured_terminal);
        }
    }
    launched
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_text(extra: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName=Test App\nExec=test-app\n{extra}")
    }

    #[test]
    fn parses_basic_entry_and_ignores_no_display() {
        // NoDisplay=true is the norm for autostart entries and must
        // not suppress launching (unlike the launcher menu).
        let parsed =
            parse_autostart_entry("test.desktop", &entry_text("NoDisplay=true\n")).unwrap();
        assert_eq!(parsed.name, "Test App");
        assert_eq!(parsed.exec, "test-app");
        assert!(!parsed.terminal);
        assert_eq!(parsed.delay_secs, 0);
    }

    #[test]
    fn hidden_and_gnome_disabled_do_not_launch() {
        assert!(parse_autostart_entry("t.desktop", &entry_text("Hidden=true\n")).is_none());
        assert!(
            parse_autostart_entry(
                "t.desktop",
                &entry_text("X-GNOME-Autostart-enabled=false\n")
            )
            .is_none()
        );
        assert!(
            parse_autostart_entry("t.desktop", &entry_text("X-GNOME-Autostart-enabled=true\n"))
                .is_some()
        );
    }

    #[test]
    fn only_show_in_and_not_show_in_use_gauge() {
        assert!(parse_autostart_entry("t.desktop", &entry_text("OnlyShowIn=GNOME;\n")).is_none());
        assert!(
            parse_autostart_entry("t.desktop", &entry_text("OnlyShowIn=GNOME;Gauge;\n")).is_some()
        );
        assert!(parse_autostart_entry("t.desktop", &entry_text("NotShowIn=Gauge;\n")).is_none());
        assert!(parse_autostart_entry("t.desktop", &entry_text("NotShowIn=KDE;\n")).is_some());
    }

    #[test]
    fn type_exec_and_try_exec_rules() {
        // Missing Type is tolerated, wrong Type is not.
        let no_type = "[Desktop Entry]\nName=X\nExec=x\n";
        assert!(parse_autostart_entry("x.desktop", no_type).is_some());
        let link = "[Desktop Entry]\nType=Link\nName=X\nExec=x\n";
        assert!(parse_autostart_entry("x.desktop", link).is_none());
        // Missing Exec cannot launch.
        let no_exec = "[Desktop Entry]\nType=Application\nName=X\n";
        assert!(parse_autostart_entry("x.desktop", no_exec).is_none());
        // TryExec pointing nowhere hides the entry.
        assert!(
            parse_autostart_entry(
                "x.desktop",
                &entry_text("TryExec=/nonexistent/gauge-test-binary\n")
            )
            .is_none()
        );
        // Keys outside [Desktop Entry] are ignored.
        let action = "[Desktop Action new]\nName=X\nExec=x\n";
        assert!(parse_autostart_entry("x.desktop", action).is_none());
    }

    #[test]
    fn name_fallback_and_delay_clamp() {
        let text = "[Desktop Entry]\nType=Application\nExec=x\nX-GNOME-Autostart-Delay=99999\n";
        let parsed = parse_autostart_entry("x.desktop", text).unwrap();
        assert_eq!(parsed.name, "x.desktop");
        assert_eq!(parsed.delay_secs, MAX_DELAY_SECS);
        let text = entry_text("X-GNOME-Autostart-Delay=soon\nTerminal=true\n");
        let parsed = parse_autostart_entry("t.desktop", &text).unwrap();
        assert_eq!(parsed.delay_secs, 0);
        assert!(parsed.terminal);
    }

    #[test]
    fn scan_masks_lower_priority_files() {
        let root =
            std::env::temp_dir().join(format!("gauge-autostart-test-{}", std::process::id()));
        let high = root.join("high").join("autostart");
        let low = root.join("low").join("autostart");
        std::fs::create_dir_all(&high).unwrap();
        std::fs::create_dir_all(low.join("sub")).unwrap();
        let write = |path: &std::path::Path, text: &str| std::fs::write(path, text).unwrap();
        // User copy wins over the system one.
        write(
            &high.join("app.desktop"),
            &entry_text("").replace("test-app", "user-app"),
        );
        write(&low.join("app.desktop"), &entry_text(""));
        // Hidden=true in the user dir disables the system entry.
        write(
            &high.join("off.desktop"),
            "[Desktop Entry]\nType=Application\nName=Off\nExec=off\nHidden=true\n",
        );
        write(&low.join("off.desktop"), &entry_text(""));
        // System-only entry still launches; subdirectories and
        // non-.desktop files are ignored.
        write(&low.join("sys.desktop"), &entry_text(""));
        write(&low.join("sub").join("nested.desktop"), &entry_text(""));
        write(&low.join("notes.txt"), &entry_text(""));

        let entries = scan_autostart(&[high, low]);
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["app.desktop", "sys.desktop"]);
        assert_eq!(entries[0].exec, "user-app");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn already_started_matches_by_basename() {
        let mut entry = parse_autostart_entry(
            "fcitx5.desktop",
            "[Desktop Entry]\nType=Application\nName=Fcitx 5\nExec=/usr/bin/fcitx5 -d\n",
        )
        .unwrap();
        assert!(is_already_started(&entry, Some("fcitx5")));
        assert!(is_already_started(&entry, Some("/usr/bin/fcitx5")));
        assert!(!is_already_started(&entry, Some("ibus-daemon")));
        assert!(!is_already_started(&entry, None));
        // env wrapper is seen through.
        entry.exec = "env FOO=bar fcitx5".to_string();
        assert!(is_already_started(&entry, Some("fcitx5")));
        entry.exec = "foot".to_string();
        assert!(!is_already_started(&entry, Some("fcitx5")));
    }
}
