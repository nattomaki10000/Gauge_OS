//! Bar indicators: volume, brightness and network status, plus the
//! media keys that change volume/brightness.
//!
//! Deliberately dependency-free and best-effort, matching the guest
//! reality (a minimized Ubuntu Server VM may have no audio server
//! and no backlight at all):
//!
//! - Volume is read with `wpctl get-volume @DEFAULT_AUDIO_SINK@`
//!   (WirePlumber/PipeWire), falling back to `pactl` (PulseAudio /
//!   pipewire-pulse). If neither tool exists or no server answers,
//!   the indicator is simply hidden.
//! - Brightness is read from `/sys/class/backlight/*`
//!   (`brightness` / `max_brightness`). No backlight device (the
//!   usual VM case) hides the indicator.
//! - Network state comes from `/sys/class/net/*` (`operstate`,
//!   loopback excluded). The IPv4 address, when connected, is the
//!   local address of a UDP socket "connected" to a public address
//!   (no packet is sent; this only asks the kernel which source
//!   address it would use).
//!
//! The shell polls [`poll`] on a background thread every
//! [`POLL_INTERVAL`] so a slow/hung audio tool can never stall the
//! bar. Media keys are handled by the compositor (see
//! `crate::input`) and applied here on a detached thread for the
//! same reason.

use std::{
    net::UdpSocket,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

/// How often the shell re-reads volume/brightness/network.
pub const POLL_INTERVAL: Duration = Duration::from_millis(1500);

/// Volume step for the media keys, in percent.
const VOLUME_STEP: u32 = 5;
/// Brightness step for the media keys, in percent of maximum.
const BRIGHTNESS_STEP: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    /// 0..=100+ (PipeWire allows over-amplification; shown as-is,
    /// capped for display sanity).
    pub percent: u32,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub iface: String,
    pub up: bool,
    pub ip: Option<String>,
}

/// One snapshot of everything the bar can show. `None` fields are
/// hidden, so a VM without audio/backlight just shows less.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Indicators {
    pub volume: Option<Volume>,
    pub brightness: Option<u32>,
    pub network: Option<Network>,
}

impl Indicators {
    /// Display segments for the bar, left to right:
    /// `VOL 65%`, `BRI 80%`, `NET 192.168.1.2` (or `NET --`).
    /// The `bool` marks dim segments (muted / disconnected).
    pub fn segments(&self) -> Vec<(String, bool)> {
        let mut segments = Vec::new();
        if let Some(volume) = self.volume {
            if volume.muted {
                segments.push(("VOL MUTE".to_string(), true));
            } else {
                segments.push((format!("VOL {}%", volume.percent.min(150)), false));
            }
        }
        if let Some(brightness) = self.brightness {
            segments.push((format!("BRI {brightness}%"), false));
        }
        if let Some(network) = &self.network {
            if network.up {
                let label = match &network.ip {
                    Some(ip) => format!("NET {ip}"),
                    None => format!("NET {}", network.iface.to_uppercase()),
                };
                segments.push((label, false));
            } else {
                segments.push(("NET --".to_string(), true));
            }
        }
        segments
    }
}

/// Shorten segments to fit `max_chars` bitmap-font characters
/// (segments joined with two spaces). Degradation order: drop the
/// IP address (`NET 192.168.1.2` -> `NET`), then drop network,
/// then brightness. Volume is kept longest; if even that does not
/// fit, nothing is shown rather than overlapping the 番線 cells.
pub fn fit_segments(segments: &[(String, bool)], max_chars: usize) -> Vec<(String, bool)> {
    let width = |segs: &[(String, bool)]| -> usize {
        if segs.is_empty() {
            0
        } else {
            segs.iter()
                .map(|(text, _)| text.chars().count())
                .sum::<usize>()
                + 2 * (segs.len() - 1)
        }
    };
    if width(segments) <= max_chars {
        return segments.to_vec();
    }
    // Drop the network detail (IP / iface) first.
    let mut shortened: Vec<(String, bool)> = segments
        .iter()
        .map(|(text, dim)| {
            if text.starts_with("NET ") && text != "NET --" {
                ("NET".to_string(), *dim)
            } else {
                (text.clone(), *dim)
            }
        })
        .collect();
    if width(&shortened) <= max_chars {
        return shortened;
    }
    // Then drop whole segments from the right (network, brightness),
    // keeping volume if it fits on its own.
    while shortened.len() > 1 && width(&shortened) > max_chars {
        shortened.pop();
    }
    if width(&shortened) <= max_chars {
        shortened
    } else {
        Vec::new()
    }
}

// ---------------------------------------------------------------------
// Reading (shell side)
// ---------------------------------------------------------------------

/// Read one snapshot. Cheap: two sysfs scans and at most one
/// short-lived `wpctl`/`pactl` process.
pub fn poll() -> Indicators {
    Indicators {
        volume: read_volume(),
        brightness: read_brightness(),
        network: read_network(),
    }
}

/// Start the background poller used by the shell. Sends a snapshot
/// immediately, then every [`POLL_INTERVAL`]; stops when the
/// receiver is dropped.
pub fn spawn_poller() -> Receiver<Indicators> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        loop {
            if tx.send(poll()).is_err() {
                return;
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    });
    rx
}

fn run_output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn read_volume() -> Option<Volume> {
    if let Some(text) = run_output("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
        && let Some(volume) = parse_wpctl_volume(&text)
    {
        return Some(volume);
    }
    let text = run_output("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])?;
    let percent = parse_pactl_volume(&text)?;
    let muted = run_output("pactl", &["get-sink-mute", "@DEFAULT_SINK@"])
        .is_some_and(|text| parse_pactl_mute(&text));
    Some(Volume { percent, muted })
}

/// `wpctl get-volume` prints e.g. `Volume: 0.65` or
/// `Volume: 0.65 [MUTED]`.
pub fn parse_wpctl_volume(text: &str) -> Option<Volume> {
    let muted = text.contains("[MUTED]");
    let value: f64 = text
        .split_whitespace()
        .find_map(|word| word.parse::<f64>().ok())?;
    if !(0.0..=2.0).contains(&value) {
        return None;
    }
    Some(Volume {
        percent: (value * 100.0).round() as u32,
        muted,
    })
}

/// `pactl get-sink-volume` prints e.g.
/// `Volume: front-left: 42598 /  65% / -11.22 dB,   front-right: ...`
/// The first percentage is the (first channel's) volume.
pub fn parse_pactl_volume(text: &str) -> Option<u32> {
    let percent_at = text.find('%')?;
    let digits: String = text[..percent_at]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits.parse().ok()
}

/// `pactl get-sink-mute` prints `Mute: yes` / `Mute: no`.
pub fn parse_pactl_mute(text: &str) -> bool {
    text.split_whitespace()
        .last()
        .is_some_and(|word| word.eq_ignore_ascii_case("yes"))
}

fn read_brightness() -> Option<u32> {
    read_brightness_in(Path::new("/sys/class/backlight"))
}

fn read_brightness_in(dir: &Path) -> Option<u32> {
    let device = backlight_device(dir)?;
    let current: u32 = std::fs::read_to_string(device.join("brightness"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let max: u32 = std::fs::read_to_string(device.join("max_brightness"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    brightness_percent(current, max)
}

/// First backlight device (sorted by name, so `intel_backlight`
/// wins over `acpi_video0` only alphabetically — good enough; a
/// machine with several panels is future work).
fn backlight_device(dir: &Path) -> Option<PathBuf> {
    let mut devices: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.join("max_brightness").exists())
        .collect();
    devices.sort();
    devices.into_iter().next()
}

pub fn brightness_percent(current: u32, max: u32) -> Option<u32> {
    if max == 0 {
        return None;
    }
    Some((current as u64 * 100 / max as u64) as u32)
}

fn read_network() -> Option<Network> {
    let mut entries: Vec<(String, String)> = Vec::new();
    for entry in std::fs::read_dir("/sys/class/net").ok()? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        let state = std::fs::read_to_string(entry.path().join("operstate"))
            .unwrap_or_default()
            .trim()
            .to_string();
        entries.push((name, state));
    }
    let (iface, up) = choose_network(&entries)?;
    let ip = if up { local_ipv4() } else { None };
    Some(Network { iface, up, ip })
}

/// Pick the interface to report: first non-loopback `up` device
/// (sorted by name), else the first non-loopback device as
/// disconnected. `None` when only loopback exists.
pub fn choose_network(entries: &[(String, String)]) -> Option<(String, bool)> {
    let mut candidates: Vec<&(String, String)> =
        entries.iter().filter(|(name, _)| name != "lo").collect();
    candidates.sort();
    if let Some((name, _)) = candidates.iter().find(|(_, state)| state == "up") {
        return Some((name.clone(), true));
    }
    candidates.first().map(|(name, _)| (name.clone(), false))
}

/// Local IPv4 address the kernel would use for outbound traffic.
/// The UDP "connect" sends nothing; it only resolves the route.
fn local_ipv4() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let addr = socket.local_addr().ok()?;
    if addr.ip().is_unspecified() {
        None
    } else {
        Some(addr.ip().to_string())
    }
}

// ---------------------------------------------------------------------
// Media keys (compositor side)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    VolumeUp,
    VolumeDown,
    VolumeMute,
    BrightnessUp,
    BrightnessDown,
}

/// Apply a media-key action on a detached thread (the tools may
/// take a moment; the compositor must not block on them).
/// Failures are logged only — a missing audio server or backlight
/// makes the key a no-op, never an error dialog.
pub fn apply_media(action: MediaAction) {
    std::thread::spawn(move || {
        let ok = match action {
            MediaAction::VolumeUp => set_volume(true),
            MediaAction::VolumeDown => set_volume(false),
            MediaAction::VolumeMute => toggle_mute(),
            MediaAction::BrightnessUp => set_brightness(true),
            MediaAction::BrightnessDown => set_brightness(false),
        };
        if !ok {
            eprintln!(
                "gauge-comp: media key {action:?} had no effect \
                 (install wireplumber/pulseaudio-utils for volume, \
                 brightnessctl for brightness)"
            );
        }
    });
}

fn run_ok(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn set_volume(up: bool) -> bool {
    let wpctl_arg = format!("{VOLUME_STEP}%{}", if up { "+" } else { "-" });
    if run_ok("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &wpctl_arg]) {
        return true;
    }
    let pactl_arg = format!("{}{VOLUME_STEP}%", if up { "+" } else { "-" });
    run_ok("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &pactl_arg])
}

fn toggle_mute() -> bool {
    run_ok("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
        || run_ok("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "toggle"])
}

fn set_brightness(up: bool) -> bool {
    let arg = format!("{BRIGHTNESS_STEP}%{}", if up { "+" } else { "-" });
    if run_ok("brightnessctl", &["set", &arg]) {
        return true;
    }
    // Fallback: write sysfs directly. Usually needs root or a udev
    // rule (brightnessctl's logind path avoids that), so this is
    // best-effort.
    let Some(device) = backlight_device(Path::new("/sys/class/backlight")) else {
        return false;
    };
    let read = |name: &str| -> Option<u32> {
        std::fs::read_to_string(device.join(name))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    let (Some(current), Some(max)) = (read("brightness"), read("max_brightness")) else {
        return false;
    };
    let target = brightness_target(current, max, up);
    std::fs::write(device.join("brightness"), target.to_string()).is_ok()
}

/// Raw brightness value one step up/down from `current`, clamped
/// to `1..=max` so the panel never goes fully black from the key.
pub fn brightness_target(current: u32, max: u32, up: bool) -> u32 {
    if max == 0 {
        return 0;
    }
    let step = (max * BRIGHTNESS_STEP / 100).max(1);
    if up {
        current.saturating_add(step).min(max)
    } else {
        current.saturating_sub(step).max(1).min(max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wpctl_volume() {
        assert_eq!(
            parse_wpctl_volume("Volume: 0.65\n"),
            Some(Volume {
                percent: 65,
                muted: false
            })
        );
        assert_eq!(
            parse_wpctl_volume("Volume: 0.40 [MUTED]\n"),
            Some(Volume {
                percent: 40,
                muted: true
            })
        );
        assert_eq!(
            parse_wpctl_volume("Volume: 1.00"),
            Some(Volume {
                percent: 100,
                muted: false
            })
        );
        assert_eq!(parse_wpctl_volume(""), None);
        assert_eq!(parse_wpctl_volume("Volume: loud"), None);
    }

    #[test]
    fn parses_pactl_volume_and_mute() {
        let text = "Volume: front-left: 42598 /  65% / -11.22 dB,   \
                    front-right: 42598 /  65% / -11.22 dB\n\
                    balance 0.00";
        assert_eq!(parse_pactl_volume(text), Some(65));
        assert_eq!(parse_pactl_volume("Volume: 0 / 0%"), Some(0));
        assert_eq!(parse_pactl_volume("no percent here"), None);
        assert!(parse_pactl_mute("Mute: yes\n"));
        assert!(!parse_pactl_mute("Mute: no\n"));
        assert!(!parse_pactl_mute(""));
    }

    #[test]
    fn brightness_percent_and_target() {
        assert_eq!(brightness_percent(50, 100), Some(50));
        assert_eq!(brightness_percent(1, 3), Some(33));
        assert_eq!(brightness_percent(10, 0), None);
        // 5% steps, clamped, never fully black.
        assert_eq!(brightness_target(50, 100, true), 55);
        assert_eq!(brightness_target(50, 100, false), 45);
        assert_eq!(brightness_target(98, 100, true), 100);
        assert_eq!(brightness_target(2, 100, false), 1);
        assert_eq!(brightness_target(0, 255, true), 12);
    }

    #[test]
    fn chooses_network_interface() {
        let entries = vec![
            ("lo".to_string(), "unknown".to_string()),
            ("enp1s0".to_string(), "up".to_string()),
            ("wlan0".to_string(), "down".to_string()),
        ];
        assert_eq!(choose_network(&entries), Some(("enp1s0".to_string(), true)));
        // Nothing up: report the first real interface as down.
        let entries = vec![
            ("lo".to_string(), "unknown".to_string()),
            ("enp1s0".to_string(), "down".to_string()),
        ];
        assert_eq!(
            choose_network(&entries),
            Some(("enp1s0".to_string(), false))
        );
        // Loopback only: hide the indicator.
        assert_eq!(
            choose_network(&[("lo".to_string(), "unknown".to_string())]),
            None
        );
        assert_eq!(choose_network(&[]), None);
    }

    #[test]
    fn segments_hide_unavailable_and_dim_inactive() {
        // VM-like: no audio, no backlight, network up with IP.
        let indicators = Indicators {
            volume: None,
            brightness: None,
            network: Some(Network {
                iface: "enp1s0".into(),
                up: true,
                ip: Some("192.168.122.26".into()),
            }),
        };
        assert_eq!(
            indicators.segments(),
            vec![("NET 192.168.122.26".to_string(), false)]
        );
        // Full set, muted + disconnected are dim.
        let indicators = Indicators {
            volume: Some(Volume {
                percent: 65,
                muted: true,
            }),
            brightness: Some(80),
            network: Some(Network {
                iface: "wlan0".into(),
                up: false,
                ip: None,
            }),
        };
        assert_eq!(
            indicators.segments(),
            vec![
                ("VOL MUTE".to_string(), true),
                ("BRI 80%".to_string(), false),
                ("NET --".to_string(), true),
            ]
        );
        assert!(Indicators::default().segments().is_empty());
    }

    #[test]
    fn fit_segments_degrades_gracefully() {
        let segments = vec![
            ("VOL 65%".to_string(), false),
            ("BRI 80%".to_string(), false),
            ("NET 192.168.122.26".to_string(), false),
        ];
        // Full width: 7 + 2 + 7 + 2 + 18 = 36 chars.
        assert_eq!(fit_segments(&segments, 36).len(), 3);
        // Narrower: IP dropped, still three segments.
        let fitted = fit_segments(&segments, 25);
        assert_eq!(fitted.len(), 3);
        assert_eq!(fitted[2].0, "NET");
        // Narrower still: network, then brightness dropped.
        assert_eq!(fit_segments(&segments, 16).len(), 2);
        assert_eq!(fit_segments(&segments, 7).len(), 1);
        // No room at all: show nothing instead of overlapping.
        assert!(fit_segments(&segments, 6).is_empty());
    }

    #[test]
    fn brightness_from_sysfs_layout() {
        let dir = std::env::temp_dir().join(format!("gauge-backlight-{}", std::process::id()));
        let device = dir.join("intel_backlight");
        std::fs::create_dir_all(&device).unwrap();
        std::fs::write(device.join("brightness"), "400\n").unwrap();
        std::fs::write(device.join("max_brightness"), "1000\n").unwrap();
        assert_eq!(read_brightness_in(&dir), Some(40));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(read_brightness_in(&dir), None);
    }
}
