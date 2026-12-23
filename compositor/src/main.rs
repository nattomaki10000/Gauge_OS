//! gauge-comp — the Gauge OS compositor.
//!
//! Gauge OS is a railway-themed original desktop environment; see
//! `../CONCEPT.md` for the naming map (session "Gauge OS", config dir
//! `~/.config/gauge/`, `XDG_CURRENT_DESKTOP=Gauge`).
//!
//! Based on Smithay's `smallvil` and `anvil` example compositors (MIT
//! License, Copyright (c) 2017 Victor Berger and Victoria Brekenfeld; see
//! `LICENSE-smithay.txt`).
//!
//! Backends: nested `winit` (inside an existing Wayland/X11 session) and
//! `udev`/DRM (directly on a TTY). `--backend auto|winit|udev` selects;
//! `auto` (the default) uses winit when a host session is present and
//! udev otherwise. See `src/backend/mod.rs`.

#![allow(irrefutable_let_patterns)]

mod animation;
mod autostart;
mod backend;
mod config;
mod grabs;
mod handlers;
mod indicators;
mod input;
mod launcher;
mod lock;
mod notifications;
mod overview;
mod portal;
mod screenshot;
mod settings;
mod shell;
mod state;
mod state_file;
mod workspace;

use smithay::reexports::{calloop::EventLoop, wayland_server::Display};
pub use state::Compositor;

use backend::SelectedBackend;
use config::BackendChoice;

const USAGE: &str = "\
gauge-comp — Gauge OS compositor

Usage: gauge-comp [--backend auto|winit|udev] [-c <cmd> [args...]]
       gauge-comp --check-config
       gauge-comp shell   run the shell （発車標バー/発車/編成表/車内放送/運転台;
                          spawned by the compositor)

  --backend <name>  auto (default): winit inside a host session
                    (WAYLAND_DISPLAY/DISPLAY set), udev/DRM on a TTY.
                    Overrides `backend` in ~/.config/gauge/config.toml.
  --check-config    設定点検: print the config file location
                    (~/.config/gauge/config.toml), the effective
                    settings and any warnings (unknown keys, invalid
                    values; with line numbers), then exit without
                    starting the compositor. Exit status is 0 when
                    there are no warnings, 1 otherwise.
                    Sample: session/config.toml.example
  -c, --command     initial client to launch (default: a terminal)
  -h, --help        show this help

Keybinds: Super+Return launch terminal, Super+Shift+Q quit,
Super+1..9 switch workspace (番線), Super+Shift+1..9 move window there,
Super+T cycle layout floating/tiling/formation/fullscreen
(config: layout_cycle_key, formation_in_cycle),
Super+Left/Right focus previous/next window, scrolling 連結
(config: formation_focus_key, formation_width_ratio),
window motion: 連結 scroll / workspace slide / layout glide
(config: animations, animation_ms),
Super+D toggle launcher (config: launcher_key),
Super+O toggle overview (config: overview_key),
Super+, toggle settings / 運転台 (config: settings_key),
Super+L lock session / 入庫 (config: lock_key, lock_command; swaylock),
PrintScreen / Super+Shift+S screenshot to ~/Pictures
(config: screenshot_key, screenshot_dir),
XDG autostart entries (~/.config/autostart, /etc/xdg/autostart)
launch at start (config: autostart),
volume/brightness media keys (config: media_keys; bar shows
volume/brightness/network, config: bar_indicators),
screen sharing via xdg-desktop-portal + xdg-desktop-portal-wlr
(config: portal; guest setup: guest-portal-setup.sh),
Ctrl+Alt+F1..F12 switch VT (udev backend).";

struct Args {
    backend: Option<BackendChoice>,
    command: Option<Vec<String>>,
    check_config: bool,
}

fn parse_args() -> Result<Args, String> {
    parse_args_from(std::env::args().skip(1))
}

fn parse_args_from<I: IntoIterator<Item = String>>(args: I) -> Result<Args, String> {
    let mut backend = None;
    let mut command = None;
    let mut check_config = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "--check-config" => {
                check_config = true;
            }
            "--backend" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--backend requires a value (auto|winit|udev)".to_string())?;
                backend = Some(BackendChoice::from_str(&value).ok_or_else(|| {
                    format!("invalid --backend value {value:?} (auto|winit|udev)")
                })?);
            }
            _ if arg.starts_with("--backend=") => {
                let value = &arg["--backend=".len()..];
                backend = Some(BackendChoice::from_str(value).ok_or_else(|| {
                    format!("invalid --backend value {value:?} (auto|winit|udev)")
                })?);
            }
            "-c" | "--command" => {
                let rest: Vec<String> = args.by_ref().collect();
                if rest.is_empty() {
                    return Err("-c requires a command".to_string());
                }
                command = Some(rest);
                break;
            }
            other => return Err(format!("unknown argument {other:?}\n\n{USAGE}")),
        }
    }
    if check_config && command.is_some() {
        return Err("--check-config cannot be combined with -c/--command".to_string());
    }
    Ok(Args {
        backend,
        command,
        check_config,
    })
}

/// `gauge-comp --check-config` （設定点検）: report the config file
/// location, the effective settings and every warning, without
/// starting the compositor. Returns the process exit code
/// (0 = no warnings, 1 = warnings present). A `--backend` given
/// alongside is reflected in the effective settings.
fn run_check_config(backend_override: Option<BackendChoice>) -> i32 {
    let mut loaded = config::Config::load_detailed();
    if let Some(backend) = backend_override {
        loaded.config.backend = backend;
        println!("注: backend は --backend で上書きされています");
    }
    println!("{}", loaded.report());
    loaded.exit_code()
}

/// Log config warnings at normal startup, in the same style as the
/// other `gauge-comp:` startup lines. The compositor itself loads
/// the config again in `Compositor::new`; this pass only surfaces
/// the warnings once, before anything else starts.
fn log_config_warnings() {
    let loaded = config::Config::load_detailed();
    let path = loaded
        .path
        .as_deref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "(config path unknown)".to_string());
    for warning in &loaded.warnings {
        eprintln!("gauge-comp: config warning: {path}: {warning}");
    }
    if !loaded.warnings.is_empty() {
        eprintln!(
            "gauge-comp: {} config warning(s); run `gauge-comp --check-config` for details",
            loaded.warnings.len()
        );
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();

    // Shell subcommand: same binary, separate process (see src/shell.rs).
    if std::env::args().nth(1).as_deref() == Some("shell") {
        return shell::run();
    }

    let args = parse_args().map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;

    // 設定点検: report and exit without starting the compositor.
    if args.check_config {
        std::process::exit(run_check_config(args.backend));
    }

    log_config_warnings();

    let mut event_loop: EventLoop<Compositor> = EventLoop::try_new()?;
    let display: Display<Compositor> = Display::new()?;
    let mut state = Compositor::new(&mut event_loop, display);

    let selected = backend::resolve(
        args.backend,
        state.config.backend,
        backend::host_session_present(),
    );
    eprintln!("gauge-comp: backend = {}", selected.name());

    match selected {
        SelectedBackend::Winit => {
            // Open a Wayland/X11 window for our nested compositor
            backend::winit::init_winit(&mut event_loop, &mut state)?;
        }
        SelectedBackend::Udev => {
            backend::udev::init_udev(&mut event_loop, &mut state)?;
            // We are the session now: drop any stale host-session
            // DISPLAY inherited from the TTY login (XWayland sets
            // our own below).
            unsafe { std::env::remove_var("DISPLAY") };
        }
    }

    // Session identity for children, both backends: apps launched
    // from here run in Gauge, nested or not.
    // XDG_CURRENT_DESKTOP=Gauge is what makes xdg-desktop-portal
    // read gauge-portals.conf (ScreenCast -> wlr backend).
    for (key, value) in portal::session_env() {
        unsafe { std::env::set_var(key, value) };
    }

    // Set WAYLAND_DISPLAY to our socket name, so child processes connect to
    // this compositor rather than the host compositor
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &state.socket_name) };

    eprintln!(
        "gauge-comp: compositor on WAYLAND_DISPLAY={:?}",
        state.socket_name
    );
    eprintln!(
        "  Super+Return: terminal   Super+1..9: 番線   Super+T: layout   Super+D: launcher   Super+O: overview   Super+L: lock （入庫）   Print: screenshot   Super+Shift+Q: quit"
    );

    // Input method environment for child processes (terminal, shell,
    // fcitx5 itself). Wayland-native clients need nothing (they use
    // text-input-v3); XMODIFIERS is for X11/XWayland clients. Respect
    // a value the user already set.
    if state.config.input_method {
        for (key, value) in config::input_method_env() {
            if std::env::var_os(key).is_none() {
                unsafe { std::env::set_var(key, value) };
            }
        }
    }

    // XWayland for X11 applications. This sets DISPLAY in our
    // environment (or clears it when disabled/unavailable) before
    // any child process is spawned, so the shell, fcitx5 and the
    // terminal all inherit the right value. In nested mode this
    // also keeps children away from the host session's X server.
    if state.config.xwayland {
        state.start_xwayland();
    } else {
        unsafe { std::env::remove_var("DISPLAY") };
        eprintln!("gauge-comp: XWayland disabled by config");
    }

    // Screen sharing (portal): portal backends are D-Bus/systemd
    // activated, so they need our WAYLAND_DISPLAY etc. in the
    // activation environment. Udev only — nested mode must not
    // overwrite the host session's environment. See
    // crate::portal.
    let portal_exported = state.config.portal && matches!(selected, SelectedBackend::Udev);
    if portal_exported {
        portal::export_activation_environment();
    } else if state.config.portal {
        eprintln!(
            "gauge-comp: portal environment not exported (nested backend); \
             screen sharing needs the TTY session or manual env export"
        );
    }

    // Publish the initial state for the shell, then start it (unless
    // disabled). The shell is a separate process; if it dies the
    // compositor keeps running and does not restart it.
    state.publish_state();
    if state.config.shell {
        spawn_shell(state.config.shell_command.as_deref());
    }

    // Start the input method (fcitx5) before the initial client so it
    // is ready when the terminal enables text input. Separate process;
    // if it is not installed or dies, the compositor keeps running.
    let input_method_pid = if state.config.input_method {
        spawn_input_method(&state.config.input_method_command)
    } else {
        None
    };

    // XDG autostart （出庫）: launch ~/.config/autostart and
    // /etc/xdg/autostart entries now that WAYLAND_DISPLAY, DISPLAY
    // and the input method are ready. The input method's own
    // autostart entry (fcitx5 ships one) is skipped when we
    // already started it above, so it never runs twice.
    if state.config.autostart {
        let skip_program = if state.config.input_method {
            state.config.input_method_command.split_whitespace().next()
        } else {
            None
        };
        let launched = autostart::spawn_autostart(state.config.terminal.as_deref(), skip_program);
        eprintln!("gauge-comp: autostart （出庫）: {launched} entr(ies) launched");
    } else {
        eprintln!("gauge-comp: autostart （出庫） disabled by config");
    }

    // Spawn an initial client, that will run under this compositor
    spawn_initial_client(args.command.as_deref(), state.config.terminal.as_deref());

    event_loop.run(None, &mut state, move |_| {
        // Compositor is running
    })?;

    // Stop the input method we started: unlike the shell it may keep
    // running after losing its Wayland connection (it holds a D-Bus
    // name), which would block the next session's fcitx5.
    if let Some(pid) = input_method_pid {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }

    if portal_exported {
        portal::clear_activation_environment();
    }

    // Restore the TTY/DRM state before exiting (udev backend only).
    state.udev_shutdown();

    Ok(())
}

fn init_logging() {
    if let Ok(env_filter) = tracing_subscriber::EnvFilter::try_from_default_env() {
        tracing_subscriber::fmt().with_env_filter(env_filter).init();
    } else {
        tracing_subscriber::fmt().init();
    }
}

/// `-c/--command <cmd> [args...]` runs a specific client; without it a
/// terminal is launched (see [`spawn_terminal`]).
fn spawn_initial_client(command: Option<&[String]>, configured_terminal: Option<&str>) {
    match command {
        Some([program, rest @ ..]) => {
            if let Err(err) = std::process::Command::new(program).args(rest).spawn() {
                eprintln!("failed to spawn {program:?}: {err}");
            }
        }
        _ => spawn_terminal(configured_terminal),
    }
}

/// Launch a terminal client inside this compositor.
///
/// Priority: `terminal` from `~/.config/gauge/config.toml`, then
/// `$TERMINAL`, then `foot`, then `weston-terminal`.
pub(crate) fn spawn_terminal(configured: Option<&str>) {
    let candidates: Vec<String> = match configured {
        Some(term) if !term.is_empty() => vec![term.to_string()],
        _ => match std::env::var("TERMINAL") {
            Ok(term) if !term.is_empty() => vec![term],
            _ => vec!["foot".to_string(), "weston-terminal".to_string()],
        },
    };

    for candidate in &candidates {
        match std::process::Command::new(candidate).spawn() {
            Ok(_) => return,
            Err(err) => eprintln!("failed to spawn terminal {candidate:?}: {err}"),
        }
    }
    eprintln!("no terminal found; install foot (sudo apt install foot) or set $TERMINAL");
}

/// Spawn the shell （発車標バー） as a child process.
///
/// Default is this same binary with the `shell` subcommand;
/// `shell_command` in the config replaces it with an external command
/// (split on whitespace; no shell quoting). A watcher thread logs if
/// the shell exits — it is not restarted.
fn spawn_shell(shell_command: Option<&str>) {
    let mut command = match shell_command {
        Some(cmd) if !cmd.trim().is_empty() => {
            let mut parts = cmd.split_whitespace();
            let Some(program) = parts.next() else {
                return;
            };
            let mut command = std::process::Command::new(program);
            command.args(parts);
            command
        }
        _ => match std::env::current_exe() {
            Ok(exe) => {
                let mut command = std::process::Command::new(exe);
                command.arg("shell");
                command
            }
            Err(err) => {
                eprintln!("gauge-comp: cannot find own executable for shell: {err}");
                return;
            }
        },
    };
    command.env("GAUGE_STATE_FILE", state_file::state_file_path());
    match command.spawn() {
        Ok(mut child) => {
            eprintln!("gauge-comp: shell started (pid {})", child.id());
            std::thread::spawn(move || match child.wait() {
                Ok(status) => {
                    eprintln!("gauge-comp: shell exited ({status}); not restarting");
                }
                Err(err) => eprintln!("gauge-comp: shell wait failed: {err}"),
            });
        }
        Err(err) => eprintln!("gauge-comp: failed to spawn shell: {err}"),
    }
}

/// Spawn the input method (default `fcitx5`) as a child process.
///
/// The command is split on whitespace (no shell quoting), like
/// `shell_command`. A missing binary is only a warning: Japanese
/// input is unavailable but the compositor runs normally. If the
/// input method exits it is not restarted (log only).
fn spawn_input_method(input_method_command: &str) -> Option<u32> {
    let mut parts = input_method_command.split_whitespace();
    let Some(program) = parts.next() else {
        eprintln!("gauge-comp: input_method_command is empty; not starting input method");
        return None;
    };
    match std::process::Command::new(program).args(parts).spawn() {
        Ok(mut child) => {
            let pid = child.id();
            eprintln!("gauge-comp: input method started: {input_method_command:?} (pid {pid})");
            std::thread::spawn(move || match child.wait() {
                Ok(status) => {
                    eprintln!("gauge-comp: input method exited ({status}); not restarting");
                }
                Err(err) => eprintln!("gauge-comp: input method wait failed: {err}"),
            });
            Some(pid)
        }
        Err(err) => {
            eprintln!(
                "gauge-comp: could not start input method {program:?}: {err} \
                 (Japanese input unavailable; install fcitx5 + fcitx5-mozc, \
                 or set input_method = false in ~/.config/gauge/config.toml)"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(argv: &[&str]) -> Result<Args, String> {
        parse_args_from(argv.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn check_config_flag_is_parsed() {
        let args = parse(&["--check-config"]).unwrap();
        assert!(args.check_config);
        assert!(args.backend.is_none());
        assert!(args.command.is_none());

        let args = parse(&["--backend", "udev", "--check-config"]).unwrap();
        assert!(args.check_config);
        assert_eq!(args.backend, Some(BackendChoice::Udev));
    }

    #[test]
    fn check_config_rejects_command_and_unknown_args() {
        assert!(parse(&["--check-config", "-c", "foot"]).is_err());
        assert!(parse(&["--check-conf"]).is_err());
        assert!(parse(&["--backend", "bogus", "--check-config"]).is_err());
    }

    #[test]
    fn normal_args_still_parse() {
        let args = parse(&[]).unwrap();
        assert!(!args.check_config);
        let args = parse(&["--backend=winit", "-c", "foot", "--flag"]).unwrap();
        assert_eq!(args.backend, Some(BackendChoice::Winit));
        assert_eq!(
            args.command.as_deref(),
            Some(["foot".to_string(), "--flag".to_string()].as_slice())
        );
    }
}
