//! Screen sharing (xdg-desktop-portal) session wiring.
//!
//! The actual capture path is:
//!
//! ```text
//! Firefox / Chromium / OBS
//!   -> xdg-desktop-portal (org.freedesktop.portal.ScreenCast)
//!   -> xdg-desktop-portal-wlr (wlr backend)
//!   -> wlr-screencopy-unstable-v1 (this compositor)
//!   -> PipeWire stream back to the app
//! ```
//!
//! What the compositor itself must provide for that chain:
//!
//! - wlr-screencopy (see `crate::handlers::screencopy`), including
//!   the v3 `linux_dmabuf` buffer offer, because
//!   xdg-desktop-portal-wlr prefers dmabuf buffers for its PipeWire
//!   stream and its shm path is known to break with some
//!   PipeWire/consumer combinations;
//! - a `zwp_linux_dmabuf_v1` global (see `crate::handlers::dmabuf`)
//!   so the portal can allocate those buffers and learn the render
//!   device + format/modifier pairs from dmabuf feedback;
//! - session environment (`XDG_CURRENT_DESKTOP=Gauge` so the portal
//!   picks `gauge-portals.conf`, `WAYLAND_DISPLAY`, `DISPLAY`, ...)
//!   exported to the systemd user manager and the D-Bus activation
//!   environment, because the portal backends are D-Bus/systemd
//!   activated services, not children of the compositor — they
//!   inherit the activation environment, not ours.
//!
//! Guest-side packages and config files (portal backends, PipeWire,
//! `gauge-portals.conf`, the wlr backend's chooser config) are
//! installed by `guest-portal-setup.sh` in the repository root;
//! see VM-CHECKLIST.md §17.
//!
//! Deliberate scope limits:
//! - Only *linear* dmabuf modifiers are advertised. Screencopy
//!   frames are written into the client's dmabuf from the CPU
//!   readback (same pixels as the shm path), which is only correct
//!   for a linear layout. Clients still get GPU buffers, just
//!   linear ones; direct scanout is not used anyway. Tiled
//!   modifiers would need GPU rendering into the client buffer
//!   (and care about row orientation) — future work.
//! - A fourcc the renderer reports only with `Modifier::Invalid`
//!   (implicit modifier — seen on virtio-gpu/Mesa, which may report
//!   no explicit linear entry at all) is advertised with the
//!   linear modifier synthesized. Without this there is no
//!   linux-dmabuf global at all, and xdg-desktop-portal-wlr then
//!   fails with the misleading "Compositor supports neither
//!   ext_image_copy_capture or wlr_screencopy!" even though
//!   screencopy is advertised. Explicit-linear allocation/import
//!   for such fourccs is still validated per buffer (import
//!   failures are reported to the client as usual).
//! - Monitor capture only (single output). Per-window capture
//!   needs ext-image-copy-capture + foreign-toplevel capture
//!   sources and a newer xdg-desktop-portal-wlr than Ubuntu
//!   24.04 ships; the wlr-screencopy path is what that version
//!   uses.
//! - No cursor in the cast (same as screenshots): the portal's
//!   cursor mode is accepted by screencopy's `overlay_cursor`
//!   flag but the cursor is not composited.

use smithay::backend::allocator::{Format, Fourcc, Modifier};

/// `~/.config/xdg-desktop-portal/gauge-portals.conf` content,
/// installed by `guest-portal-setup.sh` (kept here as the single
/// source the docs and the script mirror). The file name is
/// derived from `XDG_CURRENT_DESKTOP=Gauge` (lowercased) by
/// xdg-desktop-portal.
#[allow(dead_code)] // mirrored by guest-portal-setup.sh; tied by test
pub const PORTALS_CONF: &str = "\
[preferred]
default=gtk
org.freedesktop.impl.portal.Screenshot=wlr
org.freedesktop.impl.portal.ScreenCast=wlr
";

/// `~/.config/xdg-desktop-portal-wlr/config` content, installed by
/// `guest-portal-setup.sh`. `chooser_type=none`: Gauge OS has a
/// single output for now, so there is nothing to choose and no
/// chooser program (slurp etc.) is needed. When multi-output
/// lands this should become a real chooser.
#[allow(dead_code)] // mirrored by guest-portal-setup.sh; tied by test
pub const XDPW_CONFIG: &str = "\
[screencast]
max_fps=30
chooser_type=none
";

/// Environment variables exported to the systemd user manager /
/// D-Bus activation environment so portal backends (and other
/// D-Bus-activated services) connect to this compositor.
pub const ACTIVATION_ENV_VARS: &[&str] = &[
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_DESKTOP",
    "XDG_SESSION_TYPE",
    "XDG_RUNTIME_DIR",
];

/// Session identity handed to child processes. `XDG_CURRENT_DESKTOP`
/// is what makes xdg-desktop-portal read `gauge-portals.conf`;
/// autostart `OnlyShowIn`/`NotShowIn` matching uses it too.
pub fn session_env() -> [(&'static str, &'static str); 3] {
    [
        ("XDG_SESSION_TYPE", "wayland"),
        ("XDG_CURRENT_DESKTOP", "Gauge"),
        ("XDG_SESSION_DESKTOP", "gauge"),
    ]
}

/// Dmabuf formats to advertise in feedback: linear-modifier
/// formats only (see module docs), deduped, preserving the
/// renderer's order. A fourcc reported with `Modifier::Invalid`
/// (implicit modifier) gets a synthesized linear entry in its
/// place, so a renderer that reports no explicit linear formats
/// (virtio-gpu/Mesa) still yields a linux-dmabuf global — which
/// xdg-desktop-portal-wlr requires alongside screencopy.
/// Explicit linear reports are kept as-is; other (tiled)
/// modifiers are dropped.
pub fn advertised_dmabuf_formats(formats: impl IntoIterator<Item = Format>) -> Vec<Format> {
    let mut out: Vec<Format> = Vec::new();
    for format in formats {
        let format = match format.modifier {
            Modifier::Linear => format,
            Modifier::Invalid => Format {
                code: format.code,
                modifier: Modifier::Linear,
            },
            _ => continue,
        };
        if !out.contains(&format) {
            out.push(format);
        }
    }
    out
}

/// One-line startup-log summary of what the renderer reported
/// versus what dmabuf feedback advertises, for portal
/// troubleshooting (the full format list would flood the log).
/// Counts by modifier class plus the modifiers reported for the
/// two fourccs screen sharing cares about; the advertised list
/// is fourcc names, capped.
pub fn dmabuf_format_summary(reported: &[Format], advertised: &[Format]) -> String {
    let linear = reported
        .iter()
        .filter(|format| format.modifier == Modifier::Linear)
        .count();
    let implicit = reported
        .iter()
        .filter(|format| format.modifier == Modifier::Invalid)
        .count();
    let other = reported.len() - linear - implicit;
    let modifiers_for = |code: Fourcc| {
        let mut names: Vec<String> = Vec::new();
        for format in reported.iter().filter(|format| format.code == code) {
            let name = format!("{:?}", format.modifier);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        if names.is_empty() {
            "absent".to_string()
        } else {
            names.join(", ")
        }
    };
    const MAX_LISTED: usize = 12;
    let mut codes: Vec<String> = advertised
        .iter()
        .take(MAX_LISTED)
        .map(|format| fourcc_name(format.code))
        .collect();
    if advertised.len() > MAX_LISTED {
        codes.push(format!("+{} more", advertised.len() - MAX_LISTED));
    }
    format!(
        "renderer dmabuf formats: {} reported ({linear} linear, {implicit} implicit, \
         {other} other; Xrgb8888: {}; Argb8888: {}), {} linear advertised [{}]",
        reported.len(),
        modifiers_for(Fourcc::Xrgb8888),
        modifiers_for(Fourcc::Argb8888),
        advertised.len(),
        codes.join(" "),
    )
}

/// Wayland-style name for the fourccs that matter here
/// (`Fourcc`'s Debug prints the DRM spelling, e.g. `XR24`).
fn fourcc_name(code: Fourcc) -> String {
    match code {
        Fourcc::Xrgb8888 => "Xrgb8888".to_string(),
        Fourcc::Argb8888 => "Argb8888".to_string(),
        Fourcc::Xbgr8888 => "Xbgr8888".to_string(),
        Fourcc::Abgr8888 => "Abgr8888".to_string(),
        Fourcc::Rgbx8888 => "Rgbx8888".to_string(),
        Fourcc::Rgba8888 => "Rgba8888".to_string(),
        Fourcc::Bgrx8888 => "Bgrx8888".to_string(),
        Fourcc::Bgra8888 => "Bgra8888".to_string(),
        other => format!("{other:?}"),
    }
}

/// Whether screencopy may offer dmabuf buffers: the portal
/// allocates Xrgb8888, so that exact linear format must be
/// advertised in dmabuf feedback for it to pick the dmabuf path.
pub fn screencopy_dmabuf_supported(formats: &[Format]) -> bool {
    formats
        .iter()
        .any(|format| format.code == Fourcc::Xrgb8888 && format.modifier == Modifier::Linear)
}

/// Copy packed BGRA rows (`width * 4` bytes each, top-down) into a
/// mapped linear dmabuf plane with the given stride. `flip_y`
/// reverses the row order (for buffers created with the
/// linux-dmabuf Y_INVERT flag). Returns false without writing
/// (beyond possibly earlier rows) when anything does not fit.
pub fn write_bgra_rows(
    dst: &mut [u8],
    stride: usize,
    pixels: &[u8],
    width: u32,
    height: u32,
    flip_y: bool,
) -> bool {
    let row_bytes = width as usize * 4;
    if stride < row_bytes || pixels.len() < row_bytes * height as usize {
        return false;
    }
    if height > 0 {
        let needed = stride * (height as usize - 1) + row_bytes;
        if needed > dst.len() {
            return false;
        }
    }
    for row in 0..height as usize {
        let src_row = if flip_y {
            height as usize - 1 - row
        } else {
            row
        };
        let src = &pixels[src_row * row_bytes..(src_row + 1) * row_bytes];
        dst[row * stride..row * stride + row_bytes].copy_from_slice(src);
    }
    true
}

/// Portal units restarted after the environment export, backend
/// first: xdg-desktop-portal re-creates its ScreenCast proxy from
/// the wlr backend, so the backend must already be running with
/// the new environment when the frontend (re)starts.
pub const PORTAL_UNITS: [&str; 2] = [
    "xdg-desktop-portal-wlr.service",
    "xdg-desktop-portal.service",
];

/// `systemctl --user` argument lists that clear a stale/failed
/// portal state and restart both portal services. A portal that
/// started before this compositor (e.g. under a previous GNOME
/// session) holds the old WAYLAND_DISPLAY/XDG_CURRENT_DESKTOP,
/// and one that crash-looped against the wrong compositor sits
/// in `failed` (start-limit) state; exporting the environment
/// alone fixes neither. `reset-failed` first, then restart the
/// backend before the frontend (see [`PORTAL_UNITS`]).
fn portal_restart_commands() -> Vec<Vec<String>> {
    let mut commands = vec![
        std::iter::once("--user".to_string())
            .chain(std::iter::once("reset-failed".to_string()))
            .chain(PORTAL_UNITS.iter().map(|unit| unit.to_string()))
            .collect(),
    ];
    for unit in PORTAL_UNITS {
        commands.push(vec![
            "--user".to_string(),
            "restart".to_string(),
            unit.to_string(),
        ]);
    }
    commands
}

/// Export the session environment to systemd --user and the D-Bus
/// activation environment, start `graphical-session.target`
/// (portal services are bound to it on newer xdg-desktop-portal),
/// then reset-failed + restart the portal services so none is
/// left running with a previous session's environment or stuck
/// in `failed` state (see [`portal_restart_commands`]).
///
/// Only called on the udev backend with `portal` config on: in
/// nested (winit) mode this would overwrite the host session's
/// activation environment with pointers at the nested compositor
/// and restart the host's portals. Runs in a thread; every
/// failure is logged only — screen sharing then simply does not
/// work, the compositor is unaffected. `dbus-update-activation-
/// environment --systemd` updates both environments in one go;
/// `systemctl --user import-environment` is the fallback when the
/// dbus tool is missing.
pub fn export_activation_environment() {
    let vars: Vec<String> = ACTIVATION_ENV_VARS
        .iter()
        .filter(|name| std::env::var_os(name).is_some())
        .map(|name| name.to_string())
        .collect();
    std::thread::spawn(move || {
        let dbus_ok = run_logged(
            "dbus-update-activation-environment",
            &std::iter::once("--systemd".to_string())
                .chain(vars.iter().cloned())
                .collect::<Vec<_>>(),
        );
        if !dbus_ok {
            let mut args = vec!["--user".to_string(), "import-environment".to_string()];
            args.extend(vars.iter().cloned());
            run_logged("systemctl", &args);
        }
        run_logged(
            "systemctl",
            &[
                "--user".to_string(),
                "start".to_string(),
                "graphical-session.target".to_string(),
            ],
        );
        eprintln!(
            "gauge-comp: portal session environment exported ({})",
            vars.join(" ")
        );
        // Clear any portal left over from a previous session
        // (stale environment) or crash-looped into `failed`
        // state, and restart it against this compositor.
        for args in portal_restart_commands() {
            run_logged("systemctl", &args);
        }
        eprintln!(
            "gauge-comp: portal services restarted ({})",
            PORTAL_UNITS.join(" ")
        );
    });
}

/// Undo [`export_activation_environment`] on exit (udev backend
/// only): drop our variables from the systemd user environment so
/// a later session does not inherit a stale WAYLAND_DISPLAY.
/// Synchronous but best-effort; failures are logged only. The
/// graphical-session target is left alone — stopping it would
/// kill PipeWire etc. that other things may still use, and the
/// next login session manages it.
pub fn clear_activation_environment() {
    let mut args = vec!["--user".to_string(), "unset-environment".to_string()];
    args.extend(ACTIVATION_ENV_VARS.iter().map(|name| name.to_string()));
    run_logged("systemctl", &args);
}

fn run_logged(program: &str, args: &[String]) -> bool {
    match std::process::Command::new(program).args(args).status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("gauge-comp: {program} {} failed ({status})", args.join(" "));
            false
        }
        Err(err) => {
            eprintln!("gauge-comp: could not run {program}: {err}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(code: Fourcc, modifier: Modifier) -> Format {
        Format { code, modifier }
    }

    #[test]
    fn advertised_formats_keep_linear_and_drop_tiled() {
        let formats = vec![
            format(Fourcc::Xrgb8888, Modifier::Linear),
            format(Fourcc::Xrgb8888, Modifier::Linear),
            format(Fourcc::Argb8888, Modifier::I915_y_tiled),
            format(Fourcc::Argb8888, Modifier::Linear),
        ];
        assert_eq!(
            advertised_dmabuf_formats(formats),
            vec![
                format(Fourcc::Xrgb8888, Modifier::Linear),
                format(Fourcc::Argb8888, Modifier::Linear),
            ]
        );
        assert!(advertised_dmabuf_formats([]).is_empty());
        assert!(
            advertised_dmabuf_formats([format(Fourcc::Xrgb8888, Modifier::I915_y_tiled)])
                .is_empty()
        );
    }

    #[test]
    fn advertised_formats_synthesize_linear_from_implicit() {
        // virtio-gpu/Mesa shape: no explicit linear entries, only
        // implicit (Invalid) ones. The synthesized linear entries
        // keep the renderer's order and dedupe against explicit
        // linear reports of the same fourcc.
        let formats = vec![
            format(Fourcc::Xrgb8888, Modifier::Invalid),
            format(Fourcc::Argb8888, Modifier::Invalid),
            format(Fourcc::Xrgb8888, Modifier::Invalid),
            format(Fourcc::Abgr8888, Modifier::Linear),
            format(Fourcc::Abgr8888, Modifier::Invalid),
        ];
        let advertised = advertised_dmabuf_formats(formats);
        assert_eq!(
            advertised,
            vec![
                format(Fourcc::Xrgb8888, Modifier::Linear),
                format(Fourcc::Argb8888, Modifier::Linear),
                format(Fourcc::Abgr8888, Modifier::Linear),
            ]
        );
        // The portal path needs exactly this to offer dmabuf.
        assert!(screencopy_dmabuf_supported(&advertised));
    }

    #[test]
    fn dmabuf_format_summary_names_counts_and_key_fourccs() {
        let reported = vec![
            format(Fourcc::Xrgb8888, Modifier::Invalid),
            format(Fourcc::Argb8888, Modifier::I915_y_tiled),
            format(Fourcc::Abgr8888, Modifier::Linear),
        ];
        let advertised = advertised_dmabuf_formats(reported.clone());
        let summary = dmabuf_format_summary(&reported, &advertised);
        assert!(
            summary.contains("3 reported (1 linear, 1 implicit, 1 other"),
            "{summary}"
        );
        assert!(summary.contains("Xrgb8888: Invalid"), "{summary}");
        assert!(summary.contains("Argb8888: I915_y_tiled"), "{summary}");
        assert!(
            summary.contains("2 linear advertised [Xrgb8888 Abgr8888]"),
            "{summary}"
        );

        let empty = dmabuf_format_summary(&[], &[]);
        assert!(empty.contains("0 reported"), "{empty}");
        assert!(empty.contains("Xrgb8888: absent"), "{empty}");
        assert!(empty.contains("0 linear advertised []"), "{empty}");
    }

    #[test]
    fn portal_restart_resets_failed_then_restarts_backend_first() {
        assert_eq!(
            portal_restart_commands(),
            vec![
                vec![
                    "--user",
                    "reset-failed",
                    "xdg-desktop-portal-wlr.service",
                    "xdg-desktop-portal.service",
                ],
                vec!["--user", "restart", "xdg-desktop-portal-wlr.service"],
                vec!["--user", "restart", "xdg-desktop-portal.service"],
            ]
        );
    }

    #[test]
    fn screencopy_dmabuf_needs_linear_xrgb() {
        assert!(screencopy_dmabuf_supported(&[format(
            Fourcc::Xrgb8888,
            Modifier::Linear
        )]));
        assert!(!screencopy_dmabuf_supported(&[format(
            Fourcc::Argb8888,
            Modifier::Linear
        )]));
        assert!(!screencopy_dmabuf_supported(&[format(
            Fourcc::Xrgb8888,
            Modifier::I915_y_tiled
        )]));
        assert!(!screencopy_dmabuf_supported(&[]));
    }

    #[test]
    fn write_bgra_rows_respects_stride_and_flip() {
        // 2x2 packed pixels, stride with padding.
        let pixels: Vec<u8> = (0..16).collect();
        let mut dst = vec![0xff; 12 * 2];
        assert!(write_bgra_rows(&mut dst, 12, &pixels, 2, 2, false));
        assert_eq!(&dst[0..8], &pixels[0..8]);
        assert_eq!(&dst[8..12], &[0xff; 4]); // padding untouched
        assert_eq!(&dst[12..20], &pixels[8..16]);

        let mut flipped = vec![0xff; 12 * 2];
        assert!(write_bgra_rows(&mut flipped, 12, &pixels, 2, 2, true));
        assert_eq!(&flipped[0..8], &pixels[8..16]);
        assert_eq!(&flipped[12..20], &pixels[0..8]);
    }

    #[test]
    fn write_bgra_rows_rejects_bad_geometry() {
        let pixels = vec![0u8; 16];
        let mut dst = vec![0u8; 64];
        assert!(!write_bgra_rows(&mut dst, 4, &pixels, 2, 2, false)); // stride < row
        assert!(!write_bgra_rows(&mut dst, 8, &pixels[..8], 2, 2, false)); // short pixels
        let mut small = vec![0u8; 12];
        assert!(!write_bgra_rows(&mut small, 12, &pixels, 2, 2, false)); // dst too small
        assert!(write_bgra_rows(&mut dst, 8, &pixels, 2, 0, false)); // empty is fine
    }

    #[test]
    fn portal_config_contents_route_screencast_to_wlr() {
        assert!(PORTALS_CONF.contains("org.freedesktop.impl.portal.ScreenCast=wlr"));
        assert!(PORTALS_CONF.contains("org.freedesktop.impl.portal.Screenshot=wlr"));
        assert!(XDPW_CONFIG.contains("chooser_type=none"));
        assert!(ACTIVATION_ENV_VARS.contains(&"WAYLAND_DISPLAY"));
        assert!(ACTIVATION_ENV_VARS.contains(&"XDG_CURRENT_DESKTOP"));
        // The guest script and session templates must carry the
        // same contents, or the VM gets different config than
        // the docs describe.
        let script = include_str!("../../guest-portal-setup.sh");
        assert!(script.contains(PORTALS_CONF.trim()));
        assert!(script.contains(XDPW_CONFIG.trim()));
        assert_eq!(
            include_str!("../../session/gauge-portals.conf"),
            PORTALS_CONF
        );
        assert_eq!(
            include_str!("../../session/xdg-desktop-portal-wlr.config"),
            XDPW_CONFIG
        );
        assert_eq!(
            session_env(),
            [
                ("XDG_SESSION_TYPE", "wayland"),
                ("XDG_CURRENT_DESKTOP", "Gauge"),
                ("XDG_SESSION_DESKTOP", "gauge"),
            ]
        );
    }
}
