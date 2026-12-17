//! gauge-comp — the Gauge OS compositor (Phase 0 spike).
//!
//! Gauge OS is a railway-themed original desktop environment; see
//! `../CONCEPT.md` for the naming map (session "Gauge OS", config dir
//! `~/.config/gauge/`, `XDG_CURRENT_DESKTOP=Gauge`).
//!
//! Based on Smithay's `smallvil` example compositor (MIT License,
//! Copyright (c) 2017 Victor Berger and Victoria Brekenfeld; see
//! `LICENSE-smithay.txt`).
//!
//! Current state: nested winit backend only (runs as a window inside an
//! existing Wayland/X11 session). A udev/DRM backend for running on a TTY
//! is the next step; see `src/backend/mod.rs`.

#![allow(irrefutable_let_patterns)]

mod backend;
mod config;
mod grabs;
mod handlers;
mod input;
mod state;

use smithay::reexports::{calloop::EventLoop, wayland_server::Display};
pub use state::Compositor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();

    let mut event_loop: EventLoop<Compositor> = EventLoop::try_new()?;

    let display: Display<Compositor> = Display::new()?;

    let mut state = Compositor::new(&mut event_loop, display);

    // Open a Wayland/X11 window for our nested compositor
    crate::backend::winit::init_winit(&mut event_loop, &mut state)?;

    // Set WAYLAND_DISPLAY to our socket name, so child processes connect to
    // this compositor rather than the host compositor
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &state.socket_name) };

    eprintln!(
        "gauge-comp: nested compositor on WAYLAND_DISPLAY={:?}",
        state.socket_name
    );
    eprintln!("  Super+Return: launch terminal   Super+Shift+Q: quit");

    // Spawn an initial client, that will run under this compositor
    spawn_initial_client(state.config.terminal.as_deref());

    event_loop.run(None, &mut state, move |_| {
        // Compositor is running
    })?;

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
fn spawn_initial_client(configured_terminal: Option<&str>) {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("-c") | Some("--command") => {
            if let Some(command) = args.next() {
                let rest: Vec<String> = args.collect();
                if let Err(err) = std::process::Command::new(&command).args(&rest).spawn() {
                    eprintln!("failed to spawn {command:?}: {err}");
                }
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
