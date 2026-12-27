//! The Gauge OS shell: 発車標 (departure-board) bar, launcher （発車）,
//! overview （編成表）, notifications （車内放送） and settings （運転台）.
//!
//! Runs as a separate process (`gauge-comp shell`, spawned by the
//! compositor) so a shell crash never takes windows down. It is a
//! plain wlr-layer-shell client with two surfaces:
//!
//! - the bar: anchored to the top (or bottom) edge, exclusive zone =
//!   bar height, keyboard interactivity `none` (never steals focus).
//!   Shows 番線 numbers 1..N (current highlighted, occupied marked
//!   with a dot), the current 番線's layout mode as a symbol
//!   (□ floating / 田 tiling / ■ fullscreen), and a HH:MM clock.
//! - the launcher （発車）: a full-output overlay opened with Super+D,
//!   exclusive keyboard focus, search + application list from
//!   `.desktop` files (see `crate::launcher`). Enter launches, Esc
//!   closes. Search input is ASCII for now; IME search is future
//!   work.
//! - the overview （編成表）: a full-output overlay opened with
//!   Super+O, exclusive keyboard focus, listing every 番線 and its
//!   windows （号車） from the state file (empty 番線 included).
//!   Up/down/Tab select, left/right jump between 番線， Enter
//!   転線s to the chosen window's 番線 and focuses it (via
//!   `command.json`, see `crate::state_file`), Esc closes. The
//!   launcher and the overview are never open at the same time.
//! - the settings （運転台）: a full-output overlay opened with
//!   Super+,, exclusive keyboard focus, listing the safely
//!   editable config items (see `crate::settings`). Left/right
//!   (or Enter) changes a value and saves it to the config file
//!   immediately; a theme change recolours the shell at once,
//!   everything else applies on the next restart. Esc closes.
//!   Never open together with the launcher / overview.
//! - notifications （車内放送）: an `org.freedesktop.Notifications`
//!   D-Bus service (see `crate::notifications`) whose cards stack
//!   at the top-right in an overlay surface sized to the stack.
//!   Keyboard interactivity `none`, so a card never steals focus
//!   from the launcher/overview or the focused window; clicking a
//!   card dismisses it. Created on demand, destroyed when the
//!   stack empties. Setting `notifications = false` disables the
//!   service entirely.
//!
//! Colours come from the 塗装テーマ (`theme` in the config, see
//! [`Palette`]); the default `led` theme is black background, LED
//! orange foreground. The bar is drawn with a
//! built-in bitmap font; the launcher uses a system font (IPAexGothic
//! / Noto CJK / DejaVu) via fontdue when one is found, falling back
//! to the bitmap font.
//!
//! State comes from the compositor via
//! `$XDG_RUNTIME_DIR/gauge/state.json` (see `crate::state_file`),
//! polled a few times a second; Super+D / Super+O / Super+, arrive as counters
//! in that file, and overview choices go back through
//! `command.json` next to it. This is a stopgap until a real shell
//! protocol exists.

use std::{
    io::Write,
    os::unix::io::AsFd,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use smithay::reexports::rustix;
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_registry,
        wl_seat, wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

use crate::{
    config::{BarPosition, Config, LayoutMode, Theme},
    indicators::{Indicators, fit_segments, spawn_poller},
    launcher::LauncherState,
    notifications::{
        Notification, NotificationService, NotificationStore, Urgency, close_reason, start_service,
    },
    overview::{OverviewRow, OverviewState, layout_label},
    settings::{SETTING_ITEMS, SettingItem, SettingsState},
    state_file::{
        ShellCommand, ShellState, command_file_path, next_command_seq, read_state, state_file_path,
        write_command,
    },
};

// ---------------------------------------------------------------------
// Drawing (pure, unit-tested)
// ---------------------------------------------------------------------

/// Colour palette of one 塗装テーマ (see [`Theme`]). All values
/// are ARGB8888; every field is opaque (`alpha = 0xFF`) except
/// `overlay`, the translucent wash outside the launcher /
/// overview panels. Drawing functions take a `&Palette`, built
/// once at shell startup from `config.theme` — there is no
/// global colour state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Panel / bar background.
    pub bg: u32,
    /// Main foreground: borders, highlights, clock, headings.
    pub accent: u32,
    /// Dimmed foreground: inactive 番線, comments, hints.
    pub dim: u32,
    /// Text / marks drawn on top of an `accent` highlight.
    pub on_accent: u32,
    /// Notification body text.
    pub text: u32,
    /// Critical-notification border / header.
    pub alert: u32,
    /// Critical-notification summary text.
    pub alert_text: u32,
    /// Critical-notification card background.
    pub critical_bg: u32,
    /// Translucent wash outside the launcher / overview panel.
    pub overlay: u32,
    /// Low-urgency notification summary text.
    pub summary_low: u32,
}

impl Theme {
    /// The colours of this theme. `Led` reproduces the original
    /// hard-coded departure-board colours exactly.
    pub fn palette(self) -> Palette {
        match self {
            // 発車標LED (default; the pre-theme colours verbatim).
            Self::Led => Palette {
                bg: 0xFF00_0000,
                accent: 0xFFFF_8000,
                dim: 0xFF7A_3D00,
                on_accent: 0xFF1A_0D00,
                text: 0xFFFF_C98A,
                alert: 0xFFFF_4040,
                alert_text: 0xFFFF_FFFF,
                critical_bg: 0xFF1A_0505,
                overlay: 0x9900_0000,
                summary_low: 0xFFCC_7000,
            },
            // 国鉄特急色: cream + vermilion.
            Self::Tokkyu => Palette {
                bg: 0xFFF3_E5C3,
                accent: 0xFFC7_3E2C,
                dim: 0xFFA6_8B5B,
                on_accent: 0xFFFF_F8E7,
                text: 0xFF40_2E1E,
                alert: 0xFFB0_0020,
                alert_text: 0xFFFF_FFFF,
                critical_bg: 0xFFF7_DAD2,
                overlay: 0x99F3_E5C3,
                summary_low: 0xFF8A_6D3B,
            },
            // 貨物更新色: light grey + blue.
            Self::Kamotsu => Palette {
                bg: 0xFFD9_DEE3,
                accent: 0xFF2E_6DA4,
                dim: 0xFF7C_8DA0,
                on_accent: 0xFFFF_FFFF,
                text: 0xFF1C_2B3A,
                alert: 0xFFC6_2828,
                alert_text: 0xFFFF_FFFF,
                critical_bg: 0xFFF6_DEDC,
                overlay: 0x99D9_DEE3,
                summary_low: 0xFF4A_6478,
            },
            // 蒸気機関車: near-black + brass gold.
            Self::Sl => Palette {
                bg: 0xFF0A_0A0A,
                accent: 0xFFC9_A227,
                dim: 0xFF5C_4D1F,
                on_accent: 0xFF14_1005,
                text: 0xFFE8_DCC0,
                alert: 0xFFFF_5040,
                alert_text: 0xFFFF_FFFF,
                critical_bg: 0xFF1A_0505,
                overlay: 0x9900_0000,
                summary_low: 0xFFA8_842C,
            },
            // クリスマス特急: deep green + gold, red for alerts.
            Self::Christmas => Palette {
                bg: 0xFF0B_2E1F,
                accent: 0xFFE3_B505,
                dim: 0xFF6E_8B6F,
                on_accent: 0xFF2A_1A00,
                text: 0xFFFF_F3D6,
                alert: 0xFFE0_3A3A,
                alert_text: 0xFFFF_FFFF,
                critical_bg: 0xFF3D_0D12,
                overlay: 0x990B_2E1F,
                summary_low: 0xFFC9_8A3D,
            },
            // 初日の出特急: pre-dawn indigo + sunrise orange, red alerts.
            Self::Shogatsu => Palette {
                bg: 0xFF14_2138,
                accent: 0xFFFF_7A33,
                dim: 0xFF6B_7FA3,
                on_accent: 0xFF2B_1200,
                text: 0xFFFF_F3E0,
                alert: 0xFFE6_3B4E,
                alert_text: 0xFFFF_FFFF,
                critical_bg: 0xFF3A_1220,
                overlay: 0x9914_2138,
                summary_low: 0xFFD9_9A4E,
            },
            // 新幹線: white + blue.
            Self::Shinkansen => Palette {
                bg: 0xFFF7_F9FA,
                accent: 0xFF00_5BAC,
                dim: 0xFF8A_A5B8,
                on_accent: 0xFFFF_FFFF,
                text: 0xFF14_324F,
                alert: 0xFFD3_2F2F,
                alert_text: 0xFFFF_FFFF,
                critical_bg: 0xFFFD_ECEA,
                overlay: 0x99F7_F9FA,
                summary_low: 0xFF4A_708C,
            },
        }
    }
}

/// 5x7 bitmap glyphs (digits, colon, ASCII capitals/symbols for
/// the launcher's no-system-font fallback). Rows top to bottom,
/// bit 4 = leftmost pixel.
fn glyph(ch: char) -> Option<[u8; 7]> {
    Some(match ch {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        ':' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x0A, 0x04, 0x04, 0x04, 0x0A, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '>' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        _ => return None,
    })
}

/// Glyph scale for a bar of `height` px (glyph cell is 5x7 + spacing).
pub fn glyph_scale(height: u32) -> u32 {
    // Leave room for the occupied dot under the number.
    ((height.saturating_sub(10)) / 7).clamp(1, 4)
}

/// Width of one 番線 cell (number + padding) at this scale. Two-digit
/// numbers (10..16) get a wider cell.
pub fn cell_width(scale: u32, two_digit: bool) -> u32 {
    let digits = if two_digit { 2 } else { 1 };
    (digits * 6 + 4) * scale
}

/// X offset of workspace `index`'s cell.
pub fn cell_x(index: usize, scale: u32, workspace_count: usize) -> u32 {
    let two_digit = workspace_count > 9;
    8 + index as u32 * cell_width(scale, two_digit)
}

/// Layout of the bar contents, computed before drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarLayout {
    pub scale: u32,
    /// X of the layout-mode symbol.
    pub mode_x: u32,
    /// X of the clock text (right-aligned).
    pub clock_x: u32,
}

pub fn bar_layout(width: u32, height: u32, workspace_count: usize) -> BarLayout {
    let scale = glyph_scale(height);
    let cells_end = cell_x(workspace_count, scale, workspace_count);
    let clock_width = 5 * 6 * scale; // "HH:MM"
    BarLayout {
        scale,
        mode_x: cells_end + 12,
        clock_x: width.saturating_sub(clock_width + 8),
    }
}

struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
}

impl Canvas {
    fn fill_rect(&mut self, x: u32, y: u32, w: u32, h: u32, color: u32) {
        for row in y..(y + h).min(self.height) {
            for col in x..(x + w).min(self.width) {
                self.pixels[(row * self.width + col) as usize] = color;
            }
        }
    }

    fn draw_text(&mut self, mut x: u32, y: u32, scale: u32, text: &str, color: u32) {
        for ch in text.chars() {
            if let Some(rows) = glyph(ch) {
                for (row, bits) in rows.iter().enumerate() {
                    for col in 0..5 {
                        if bits & (1 << (4 - col)) != 0 {
                            self.fill_rect(
                                x + col * scale,
                                y + row as u32 * scale,
                                scale,
                                scale,
                                color,
                            );
                        }
                    }
                }
            }
            x += 6 * scale;
        }
    }
}

/// Render the bar without indicators (tests / previews).
#[cfg(test)]
pub fn draw_bar(
    width: u32,
    height: u32,
    state: &ShellState,
    clock: &str,
    palette: &Palette,
) -> Vec<u32> {
    draw_bar_with_indicators(width, height, state, clock, &Indicators::default(), palette)
}

/// Like [`draw_bar`], with volume / brightness / network
/// indicators right-aligned just left of the clock. Segments
/// shrink/drop (see `indicators::fit_segments`) rather than
/// overlapping the 番線 cells on narrow outputs.
pub fn draw_bar_with_indicators(
    width: u32,
    height: u32,
    state: &ShellState,
    clock: &str,
    indicators: &Indicators,
    palette: &Palette,
) -> Vec<u32> {
    let mut canvas = Canvas::with_background(width, height, palette.bg);
    if width == 0 || height == 0 {
        return canvas.pixels;
    }
    let layout = bar_layout(width, height, state.workspaces.len());
    let scale = layout.scale;
    let text_y = (height.saturating_sub(7 * scale + 4 * scale)) / 2;
    let two_digit = state.workspaces.len() > 9;

    // 番線 numbers.
    for (index, ws) in state.workspaces.iter().enumerate() {
        let x = cell_x(index, scale, state.workspaces.len());
        let cell_w = cell_width(scale, two_digit);
        let is_current = index == state.current;
        if is_current {
            // Highlight: LED-orange block, dark number.
            canvas.fill_rect(x, 2, cell_w, height - 4, palette.accent);
        }
        let color = if is_current {
            palette.on_accent
        } else if ws.occupied {
            palette.accent
        } else {
            palette.dim
        };
        let label = (index + 1).to_string();
        let label_w = label.len() as u32 * 6 * scale - scale;
        let label_x = x + (cell_w - label_w) / 2;
        canvas.draw_text(label_x, text_y, scale, &label, color);
        if ws.occupied {
            // Occupied dot under the number.
            let dot = 2 * scale;
            canvas.fill_rect(
                x + (cell_w - dot) / 2,
                text_y + 8 * scale,
                dot,
                dot,
                if is_current {
                    palette.on_accent
                } else {
                    palette.accent
                },
            );
        }
    }

    // Layout-mode symbol for the current 番線.
    let mode = state
        .workspaces
        .get(state.current)
        .map(|ws| ws.layout)
        .unwrap_or(LayoutMode::Floating);
    draw_mode_symbol(&mut canvas, layout.mode_x, text_y, scale, mode, palette);

    // Indicators, right-aligned just left of the clock.
    let segments = indicators.segments();
    if !segments.is_empty() {
        // Characters that fit between the layout symbol and clock.
        let left_limit = layout.mode_x + 7 * scale + 12;
        let available = layout.clock_x.saturating_sub(left_limit + 12);
        let max_chars = (available / (6 * scale)) as usize;
        let fitted = fit_segments(&segments, max_chars);
        if !fitted.is_empty() {
            let text: Vec<&str> = fitted.iter().map(|(text, _)| text.as_str()).collect();
            let total_chars: usize =
                text.iter().map(|t| t.chars().count()).sum::<usize>() + 2 * (text.len() - 1);
            let mut x = layout
                .clock_x
                .saturating_sub(12 + total_chars as u32 * 6 * scale);
            for (segment, dim) in &fitted {
                let color = if *dim { palette.dim } else { palette.accent };
                canvas.draw_text(x, text_y, scale, segment, color);
                x += (segment.chars().count() as u32 + 2) * 6 * scale;
            }
        }
    }

    // Clock, right-aligned.
    canvas.draw_text(layout.clock_x, text_y, scale, clock, palette.accent);

    canvas.pixels
}

fn draw_mode_symbol(
    canvas: &mut Canvas,
    x: u32,
    y: u32,
    scale: u32,
    mode: LayoutMode,
    palette: &Palette,
) {
    let size = 7 * scale;
    match mode {
        LayoutMode::Floating => {
            // □ hollow square
            canvas.fill_rect(x, y, size, scale, palette.accent);
            canvas.fill_rect(x, y + size - scale, size, scale, palette.accent);
            canvas.fill_rect(x, y, scale, size, palette.accent);
            canvas.fill_rect(x + size - scale, y, scale, size, palette.accent);
        }
        LayoutMode::Tiling => {
            // 田 2x2 grid
            let half = size / 2;
            canvas.fill_rect(x, y, size, scale, palette.accent);
            canvas.fill_rect(x, y + size - scale, size, scale, palette.accent);
            canvas.fill_rect(x, y + half, size, scale, palette.accent);
            canvas.fill_rect(x, y, scale, size, palette.accent);
            canvas.fill_rect(x + size - scale, y, scale, size, palette.accent);
            canvas.fill_rect(x + half, y, scale, size, palette.accent);
        }
        LayoutMode::Formation => {
            // ▭▭ two coupled cars: outline with a centre coupling bar
            canvas.fill_rect(x, y, size, scale, palette.accent);
            canvas.fill_rect(x, y + size - scale, size, scale, palette.accent);
            canvas.fill_rect(x, y, scale, size, palette.accent);
            canvas.fill_rect(x + size - scale, y, scale, size, palette.accent);
            canvas.fill_rect(x + size / 2, y, scale, size, palette.accent);
        }
        LayoutMode::Fullscreen => {
            // ■ filled square
            canvas.fill_rect(x, y, size, size, palette.accent);
        }
    }
}

/// Current local time as "HH:MM".
pub fn clock_string() -> String {
    // SAFETY: localtime_r with a valid tm buffer; single-threaded here.
    unsafe {
        let mut time: libc::time_t = 0;
        libc::time(&mut time);
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&time, &mut tm).is_null() {
            return "--:--".to_string();
        }
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

// ---------------------------------------------------------------------
// Text rendering for the launcher (system font, bitmap fallback)
// ---------------------------------------------------------------------

/// Font files tried, in order, for launcher text. Japanese fonts
/// first (app names may be Japanese), then common Latin fonts.
/// `$GAUGE_FONT` overrides the search.
const FONT_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/opentype/ipaexfont-gothic/ipaexg.ttf",
    "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansJP-Regular.otf",
    "/usr/share/fonts/truetype/noto/NotoSansJP-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
];

/// File names searched for under `/usr/share/fonts` when none of the
/// known paths exist (distribution layouts vary).
const FONT_FILE_NAMES: &[&str] = &[
    "ipaexg.ttf",
    "fonts-japanese-gothic.ttf",
    "NotoSansCJK-Regular.ttc",
    "NotoSansJP-Regular.otf",
    "DejaVuSans.ttf",
    "LiberationSans-Regular.ttf",
];

/// Load a system font for the launcher, or `None` to use the
/// built-in bitmap font.
pub fn load_font() -> Option<fontdue::Font> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(path) = std::env::var("GAUGE_FONT")
        && !path.is_empty()
    {
        candidates.push(path.into());
    }
    candidates.extend(FONT_CANDIDATES.iter().map(std::path::PathBuf::from));
    for path in &candidates {
        if let Some(font) = load_font_file(path) {
            eprintln!("gauge-shell: launcher font {}", path.display());
            return Some(font);
        }
    }
    // Fall back to searching the font tree by file name.
    for name in FONT_FILE_NAMES {
        if let Some(path) = find_font_file(std::path::Path::new("/usr/share/fonts"), name, 4)
            && let Some(font) = load_font_file(&path)
        {
            eprintln!("gauge-shell: launcher font {}", path.display());
            return Some(font);
        }
    }
    None
}

fn load_font_file(path: &std::path::Path) -> Option<fontdue::Font> {
    let bytes = std::fs::read(path).ok()?;
    fontdue::Font::from_bytes(
        bytes,
        fontdue::FontSettings {
            collection_index: 0,
            scale: 40.0,
            ..Default::default()
        },
    )
    .ok()
}

fn find_font_file(dir: &std::path::Path, name: &str, depth: u32) -> Option<std::path::PathBuf> {
    if depth == 0 {
        return None;
    }
    let mut subdirs = Vec::new();
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            subdirs.push(path);
        } else if path.file_name().is_some_and(|file| file == name) {
            return Some(path);
        }
    }
    subdirs
        .iter()
        .find_map(|subdir| find_font_file(subdir, name, depth - 1))
}

/// Width of `text` at `px`, with the system font or the bitmap font.
pub fn text_width(font: Option<&fontdue::Font>, text: &str, px: f32) -> u32 {
    match font {
        Some(font) => text
            .chars()
            .map(|ch| font.metrics(ch, px).advance_width)
            .sum::<f32>()
            .ceil() as u32,
        None => text.chars().count() as u32 * 6 * bitmap_scale(px),
    }
}

fn bitmap_scale(px: f32) -> u32 {
    ((px / 7.0).round() as u32).clamp(1, 3)
}

impl Canvas {
    fn with_background(width: u32, height: u32, background: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![background; (width * height) as usize],
        }
    }

    /// Alpha-blend `color` over the pixel at (x, y) with `coverage`
    /// 0..=255 (font rasterization output).
    fn blend_pixel(&mut self, x: i32, y: i32, color: u32, coverage: u8) {
        if coverage == 0 || x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let index = (y as u32 * self.width + x as u32) as usize;
        let bg = self.pixels[index];
        let blend = |fg: u32, bg: u32| -> u32 {
            (fg * coverage as u32 + bg * (255 - coverage as u32)) / 255
        };
        let r = blend((color >> 16) & 0xFF, (bg >> 16) & 0xFF);
        let g = blend((color >> 8) & 0xFF, (bg >> 8) & 0xFF);
        let b = blend(color & 0xFF, bg & 0xFF);
        let a = ((color >> 24) & 0xFF).max((bg >> 24) & 0xFF);
        self.pixels[index] = (a << 24) | (r << 16) | (g << 8) | b;
    }

    /// Draw text with its baseline at `baseline`, truncating with an
    /// ellipsis to `max_width`. Returns the width used.
    #[allow(clippy::too_many_arguments)]
    fn draw_text_any(
        &mut self,
        font: Option<&fontdue::Font>,
        x: u32,
        baseline: u32,
        px: f32,
        text: &str,
        color: u32,
        max_width: u32,
    ) -> u32 {
        if max_width == 0 || text.is_empty() {
            return 0;
        }
        let mut display = text.to_string();
        if text_width(font, &display, px) > max_width {
            let ellipsis = "…";
            while !display.is_empty()
                && text_width(font, &format!("{display}{ellipsis}"), px) > max_width
            {
                display.pop();
            }
            display.push_str(ellipsis);
        }
        match font {
            Some(font) => {
                let mut pen_x = x as f32;
                for ch in display.chars() {
                    let (metrics, coverage) = font.rasterize(ch, px);
                    let left = pen_x as i32 + metrics.xmin;
                    let top = baseline as i32 - metrics.height as i32 - metrics.ymin;
                    for row in 0..metrics.height {
                        for col in 0..metrics.width {
                            self.blend_pixel(
                                left + col as i32,
                                top + row as i32,
                                color,
                                coverage[row * metrics.width + col],
                            );
                        }
                    }
                    pen_x += metrics.advance_width;
                }
                (pen_x - x as f32).ceil() as u32
            }
            None => {
                let scale = bitmap_scale(px);
                let top = baseline.saturating_sub(7 * scale);
                let mut pen_x = x;
                for ch in display.chars() {
                    if ch == ' ' {
                        // blank cell
                    } else if let Some(rows) = glyph(ch.to_ascii_uppercase()) {
                        for (row, bits) in rows.iter().enumerate() {
                            for col in 0..5 {
                                if bits & (1 << (4 - col)) != 0 {
                                    self.fill_rect(
                                        pen_x + col * scale,
                                        top + row as u32 * scale,
                                        scale,
                                        scale,
                                        color,
                                    );
                                }
                            }
                        }
                    } else {
                        // Unknown glyph (e.g. Japanese without a
                        // system font): hollow box.
                        let size = 7 * scale;
                        self.fill_rect(pen_x, top, 5 * scale, scale, color);
                        self.fill_rect(pen_x, top + size - scale, 5 * scale, scale, color);
                        self.fill_rect(pen_x, top, scale, size, color);
                        self.fill_rect(pen_x + 4 * scale, top, scale, size, color);
                    }
                    pen_x += 6 * scale;
                }
                pen_x - x
            }
        }
    }
}

// ---------------------------------------------------------------------
// Launcher （発車） drawing
// ---------------------------------------------------------------------

/// Rows shown at once in the launcher list.
pub const LAUNCHER_MAX_ROWS: usize = 10;
const LAUNCHER_ROW_HEIGHT: u32 = 36;
const LAUNCHER_HEADER_HEIGHT: u32 = 46;
const LAUNCHER_SEARCH_HEIGHT: u32 = 48;
const LAUNCHER_FOOTER_HEIGHT: u32 = 30;
const LAUNCHER_PADDING: u32 = 20;

/// Geometry of the launcher panel, shared by drawing and click
/// hit-testing. All values are in surface (full-output) coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LauncherLayout {
    pub panel_x: u32,
    pub panel_y: u32,
    pub panel_width: u32,
    pub panel_height: u32,
    pub rows_y: u32,
    pub rows_visible: usize,
}

pub fn launcher_layout(width: u32, height: u32) -> LauncherLayout {
    let panel_width = 680.min(width.saturating_sub(32)).max(200.min(width));
    let fixed =
        LAUNCHER_HEADER_HEIGHT + LAUNCHER_SEARCH_HEIGHT + LAUNCHER_FOOTER_HEIGHT + LAUNCHER_PADDING;
    let rows_visible = ((height.saturating_sub(fixed + 32)) / LAUNCHER_ROW_HEIGHT)
        .clamp(1, LAUNCHER_MAX_ROWS as u32) as usize;
    let panel_height = fixed + rows_visible as u32 * LAUNCHER_ROW_HEIGHT;
    LauncherLayout {
        panel_x: width.saturating_sub(panel_width) / 2,
        panel_y: height.saturating_sub(panel_height) / 3,
        panel_width,
        panel_height,
        rows_y: height.saturating_sub(panel_height) / 3
            + LAUNCHER_HEADER_HEIGHT
            + LAUNCHER_SEARCH_HEIGHT,
        rows_visible,
    }
}

impl LauncherLayout {
    /// Row position (within the visible window) at `y`, if any.
    pub fn row_at(&self, x: f64, y: f64) -> Option<usize> {
        if x < self.panel_x as f64 || x >= (self.panel_x + self.panel_width) as f64 {
            return None;
        }
        if y < self.rows_y as f64 {
            return None;
        }
        let row = ((y - self.rows_y as f64) / LAUNCHER_ROW_HEIGHT as f64) as usize;
        (row < self.rows_visible).then_some(row)
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.panel_x as f64
            && x < (self.panel_x + self.panel_width) as f64
            && y >= self.panel_y as f64
            && y < (self.panel_y + self.panel_height) as f64
    }
}

/// Render the launcher overlay into an ARGB8888 pixel buffer.
/// The area outside the panel is the palette's translucent overlay.
pub fn draw_launcher(
    width: u32,
    height: u32,
    state: &LauncherState,
    font: Option<&fontdue::Font>,
    clock: &str,
    palette: &Palette,
) -> Vec<u32> {
    let mut canvas = Canvas::with_background(width, height, palette.overlay);
    if width == 0 || height == 0 {
        return canvas.pixels;
    }
    let layout = launcher_layout(width, height);
    let (px, py, pw, ph) = (
        layout.panel_x,
        layout.panel_y,
        layout.panel_width,
        layout.panel_height,
    );

    // Panel: palette background with an accent border.
    canvas.fill_rect(px, py, pw, ph, palette.bg);
    canvas.fill_rect(px, py, pw, 2, palette.accent);
    canvas.fill_rect(px, py + ph - 2, pw, 2, palette.accent);
    canvas.fill_rect(px, py, 2, ph, palette.accent);
    canvas.fill_rect(px + pw - 2, py, 2, ph, palette.accent);

    let inner_x = px + LAUNCHER_PADDING;
    let inner_width = pw - LAUNCHER_PADDING * 2;

    // Header: 発車標 + clock.
    canvas.draw_text_any(
        font,
        inner_x,
        py + 32,
        22.0,
        "発車標 DEPARTURES",
        palette.accent,
        inner_width,
    );
    let clock_width = text_width(font, clock, 20.0);
    canvas.draw_text_any(
        font,
        px + pw - LAUNCHER_PADDING - clock_width,
        py + 32,
        20.0,
        clock,
        palette.accent,
        clock_width,
    );
    canvas.fill_rect(
        inner_x,
        py + LAUNCHER_HEADER_HEIGHT - 6,
        inner_width,
        1,
        palette.dim,
    );

    // Search box: "> query" with a block cursor.
    let search_y = py + LAUNCHER_HEADER_HEIGHT;
    let search_baseline = search_y + 34;
    let prompt = "> ";
    let prompt_width = canvas.draw_text_any(
        font,
        inner_x,
        search_baseline,
        22.0,
        prompt,
        palette.accent,
        inner_width,
    );
    let query_width = canvas.draw_text_any(
        font,
        inner_x + prompt_width,
        search_baseline,
        22.0,
        &state.query,
        palette.accent,
        inner_width.saturating_sub(prompt_width + 14),
    );
    canvas.fill_rect(
        inner_x + prompt_width + query_width + 2,
        search_baseline - 18,
        10,
        22,
        palette.accent,
    );
    canvas.fill_rect(
        inner_x,
        search_y + LAUNCHER_SEARCH_HEIGHT - 6,
        inner_width,
        1,
        palette.dim,
    );

    // Application rows.
    let (_start, visible) = state.visible(layout.rows_visible);
    if visible.is_empty() {
        canvas.draw_text_any(
            font,
            inner_x,
            layout.rows_y + 26,
            18.0,
            "該当なし NO MATCH",
            palette.dim,
            inner_width,
        );
    }
    for (row, (position, entry)) in visible.iter().enumerate() {
        let row_y = layout.rows_y + row as u32 * LAUNCHER_ROW_HEIGHT;
        let selected = *position == state.selected;
        if selected {
            canvas.fill_rect(px + 2, row_y, pw - 4, LAUNCHER_ROW_HEIGHT, palette.accent);
        }
        let name_color = if selected {
            palette.on_accent
        } else {
            palette.accent
        };
        let comment_color = if selected {
            palette.on_accent
        } else {
            palette.dim
        };
        let baseline = row_y + 25;
        // Comment on the right, truncated; name gets the rest.
        let comment_max = inner_width / 2;
        let comment_width = if entry.comment.is_empty() {
            0
        } else {
            text_width(font, &entry.comment, 15.0).min(comment_max)
        };
        let name_max = inner_width.saturating_sub(comment_width + 16);
        canvas.draw_text_any(
            font,
            inner_x,
            baseline,
            19.0,
            &entry.name,
            name_color,
            name_max,
        );
        if comment_width > 0 {
            canvas.draw_text_any(
                font,
                px + pw - LAUNCHER_PADDING - comment_width,
                baseline,
                15.0,
                &entry.comment,
                comment_color,
                comment_max,
            );
        }
    }

    // Footer hints.
    canvas.draw_text_any(
        font,
        inner_x,
        py + ph - 10,
        14.0,
        "Enter: 発車    Esc: 閉じる    ↑↓: 選択",
        palette.dim,
        inner_width,
    );

    canvas.pixels
}

// ---------------------------------------------------------------------
// Overview （編成表） drawing
// ---------------------------------------------------------------------

const OVERVIEW_ROW_HEIGHT: u32 = 34;
const OVERVIEW_HEADER_HEIGHT: u32 = 46;
const OVERVIEW_FOOTER_HEIGHT: u32 = 30;
const OVERVIEW_PADDING: u32 = 20;
/// Rows shown at once at most (the list scrolls beyond this).
pub const OVERVIEW_MAX_ROWS: usize = 20;

/// Geometry of the overview panel, shared by drawing and click
/// hit-testing. `row_count` is the total number of rows (headers +
/// windows + empty rows); the panel shrinks when there are few.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverviewLayout {
    pub panel_x: u32,
    pub panel_y: u32,
    pub panel_width: u32,
    pub panel_height: u32,
    pub rows_y: u32,
    pub rows_visible: usize,
}

pub fn overview_layout(width: u32, height: u32, row_count: usize) -> OverviewLayout {
    let panel_width = 760.min(width.saturating_sub(32)).max(200.min(width));
    let fixed = OVERVIEW_HEADER_HEIGHT + OVERVIEW_FOOTER_HEIGHT + OVERVIEW_PADDING;
    let max_rows = ((height.saturating_sub(fixed + 32)) / OVERVIEW_ROW_HEIGHT)
        .clamp(1, OVERVIEW_MAX_ROWS as u32) as usize;
    let rows_visible = row_count.clamp(1, max_rows);
    let panel_height = fixed + rows_visible as u32 * OVERVIEW_ROW_HEIGHT;
    let panel_y = height.saturating_sub(panel_height) / 3;
    OverviewLayout {
        panel_x: width.saturating_sub(panel_width) / 2,
        panel_y,
        panel_width,
        panel_height,
        rows_y: panel_y + OVERVIEW_HEADER_HEIGHT,
        rows_visible,
    }
}

impl OverviewLayout {
    /// Row position (within the visible window) at `y`, if any.
    pub fn row_at(&self, x: f64, y: f64) -> Option<usize> {
        if x < self.panel_x as f64 || x >= (self.panel_x + self.panel_width) as f64 {
            return None;
        }
        if y < self.rows_y as f64 {
            return None;
        }
        let row = ((y - self.rows_y as f64) / OVERVIEW_ROW_HEIGHT as f64) as usize;
        (row < self.rows_visible).then_some(row)
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.panel_x as f64
            && x < (self.panel_x + self.panel_width) as f64
            && y >= self.panel_y as f64
            && y < (self.panel_y + self.panel_height) as f64
    }
}

/// Render the overview overlay into an ARGB8888 pixel buffer.
/// The area outside the panel is the palette's translucent overlay.
pub fn draw_overview(
    width: u32,
    height: u32,
    state: &OverviewState,
    font: Option<&fontdue::Font>,
    clock: &str,
    palette: &Palette,
) -> Vec<u32> {
    let mut canvas = Canvas::with_background(width, height, palette.overlay);
    if width == 0 || height == 0 {
        return canvas.pixels;
    }
    let layout = overview_layout(width, height, state.rows.len());
    let (px, py, pw, ph) = (
        layout.panel_x,
        layout.panel_y,
        layout.panel_width,
        layout.panel_height,
    );

    // Panel: palette background with an accent border.
    canvas.fill_rect(px, py, pw, ph, palette.bg);
    canvas.fill_rect(px, py, pw, 2, palette.accent);
    canvas.fill_rect(px, py + ph - 2, pw, 2, palette.accent);
    canvas.fill_rect(px, py, 2, ph, palette.accent);
    canvas.fill_rect(px + pw - 2, py, 2, ph, palette.accent);

    let inner_x = px + OVERVIEW_PADDING;
    let inner_width = pw - OVERVIEW_PADDING * 2;

    // Header: 編成表 + clock.
    canvas.draw_text_any(
        font,
        inner_x,
        py + 32,
        22.0,
        "編成表 OVERVIEW",
        palette.accent,
        inner_width,
    );
    let clock_width = text_width(font, clock, 20.0);
    canvas.draw_text_any(
        font,
        px + pw - OVERVIEW_PADDING - clock_width,
        py + 32,
        20.0,
        clock,
        palette.accent,
        clock_width,
    );
    canvas.fill_rect(
        inner_x,
        py + OVERVIEW_HEADER_HEIGHT - 6,
        inner_width,
        1,
        palette.dim,
    );

    // Rows: 番線 headers, windows （号車）, empty-番線 rows.
    let (_start, visible) = state.visible(layout.rows_visible);
    for (position, (index, row)) in visible.iter().enumerate() {
        let row_y = layout.rows_y + position as u32 * OVERVIEW_ROW_HEIGHT;
        let baseline = row_y + 24;
        let selected = *index == state.selected && row.is_selectable();
        if selected {
            canvas.fill_rect(px + 2, row_y, pw - 4, OVERVIEW_ROW_HEIGHT, palette.accent);
        }
        let main_color = if selected {
            palette.on_accent
        } else {
            palette.accent
        };
        let sub_color = if selected {
            palette.on_accent
        } else {
            palette.dim
        };
        match row {
            OverviewRow::Header {
                workspace,
                layout: mode,
                current,
                window_count,
            } => {
                if !selected {
                    canvas.fill_rect(
                        px + 2,
                        row_y,
                        pw - 4,
                        OVERVIEW_ROW_HEIGHT,
                        palette.on_accent,
                    );
                }
                let label = format!(
                    "{}番線  {}  {}両",
                    workspace + 1,
                    layout_label(*mode),
                    window_count
                );
                let color = if *current {
                    palette.accent
                } else {
                    palette.dim
                };
                let label_width =
                    canvas.draw_text_any(font, inner_x, baseline, 18.0, &label, color, inner_width);
                if *current {
                    canvas.draw_text_any(
                        font,
                        inner_x + label_width + 16,
                        baseline,
                        16.0,
                        "▶ 現在",
                        palette.accent,
                        inner_width.saturating_sub(label_width + 16),
                    );
                }
            }
            OverviewRow::Window {
                index: car,
                title,
                app_id,
                focused,
                ..
            } => {
                // Right side: focus marker, else app_id.
                let right = if *focused {
                    "● フォーカス中".to_string()
                } else if !app_id.is_empty() && app_id != title {
                    app_id.clone()
                } else {
                    String::new()
                };
                let right_max = inner_width / 3;
                let right_width = if right.is_empty() {
                    0
                } else {
                    text_width(font, &right, 15.0).min(right_max)
                };
                let label = format!("{}号車  ", car + 1);
                let label_width = canvas.draw_text_any(
                    font,
                    inner_x + 12,
                    baseline,
                    16.0,
                    &label,
                    sub_color,
                    inner_width,
                );
                let title_max = inner_width.saturating_sub(12 + label_width + right_width + 16);
                canvas.draw_text_any(
                    font,
                    inner_x + 12 + label_width,
                    baseline,
                    18.0,
                    row.display_title().unwrap_or(""),
                    main_color,
                    title_max,
                );
                if right_width > 0 {
                    canvas.draw_text_any(
                        font,
                        px + pw - OVERVIEW_PADDING - right_width,
                        baseline,
                        15.0,
                        &right,
                        sub_color,
                        right_max,
                    );
                }
            }
            OverviewRow::Empty { .. } => {
                canvas.draw_text_any(
                    font,
                    inner_x + 12,
                    baseline,
                    16.0,
                    "（空車） Enterでこの番線へ転線",
                    sub_color,
                    inner_width.saturating_sub(12),
                );
            }
        }
    }

    // Footer hints.
    canvas.draw_text_any(
        font,
        inner_x,
        py + ph - 10,
        14.0,
        "Enter: 転線・フォーカス    Esc: 閉じる    ↑↓/Tab: 選択    ←→: 番線",
        palette.dim,
        inner_width,
    );

    canvas.pixels
}

// ---------------------------------------------------------------------
// Settings （運転台） drawing
// ---------------------------------------------------------------------

const SETTINGS_ROW_HEIGHT: u32 = 34;
const SETTINGS_HEADER_HEIGHT: u32 = 46;
const SETTINGS_FOOTER_HEIGHT: u32 = 56;
const SETTINGS_PADDING: u32 = 20;
/// Rows shown at once at most (the list scrolls beyond this).
pub const SETTINGS_MAX_ROWS: usize = 18;

/// Geometry of the settings panel, shared by drawing and click
/// hit-testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsLayout {
    pub panel_x: u32,
    pub panel_y: u32,
    pub panel_width: u32,
    pub panel_height: u32,
    pub rows_y: u32,
    pub rows_visible: usize,
}

pub fn settings_layout(width: u32, height: u32, row_count: usize) -> SettingsLayout {
    let panel_width = 760.min(width.saturating_sub(32)).max(200.min(width));
    let fixed = SETTINGS_HEADER_HEIGHT + SETTINGS_FOOTER_HEIGHT + SETTINGS_PADDING;
    let max_rows = ((height.saturating_sub(fixed + 32)) / SETTINGS_ROW_HEIGHT)
        .clamp(1, SETTINGS_MAX_ROWS as u32) as usize;
    let rows_visible = row_count.clamp(1, max_rows);
    let panel_height = fixed + rows_visible as u32 * SETTINGS_ROW_HEIGHT;
    let panel_y = height.saturating_sub(panel_height) / 3;
    SettingsLayout {
        panel_x: width.saturating_sub(panel_width) / 2,
        panel_y,
        panel_width,
        panel_height,
        rows_y: panel_y + SETTINGS_HEADER_HEIGHT,
        rows_visible,
    }
}

impl SettingsLayout {
    pub fn row_at(&self, x: f64, y: f64) -> Option<usize> {
        if x < self.panel_x as f64 || x >= (self.panel_x + self.panel_width) as f64 {
            return None;
        }
        if y < self.rows_y as f64 {
            return None;
        }
        let row = ((y - self.rows_y as f64) / SETTINGS_ROW_HEIGHT as f64) as usize;
        (row < self.rows_visible).then_some(row)
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.panel_x as f64
            && x < (self.panel_x + self.panel_width) as f64
            && y >= self.panel_y as f64
            && y < (self.panel_y + self.panel_height) as f64
    }

    /// True when `x` is in the right-hand value area of a row
    /// (clicking there changes the value; clicking the label only
    /// selects).
    pub fn in_value_area(&self, x: f64) -> bool {
        x >= (self.panel_x + self.panel_width * 3 / 5) as f64
    }
}

/// Render the settings overlay into an ARGB8888 pixel buffer.
/// The area outside the panel is the palette's translucent overlay.
pub fn draw_settings(
    width: u32,
    height: u32,
    state: &SettingsState,
    font: Option<&fontdue::Font>,
    clock: &str,
    palette: &Palette,
) -> Vec<u32> {
    let mut canvas = Canvas::with_background(width, height, palette.overlay);
    if width == 0 || height == 0 {
        return canvas.pixels;
    }
    let layout = settings_layout(width, height, SETTING_ITEMS.len());
    let (px, py, pw, ph) = (
        layout.panel_x,
        layout.panel_y,
        layout.panel_width,
        layout.panel_height,
    );

    canvas.fill_rect(px, py, pw, ph, palette.bg);
    canvas.fill_rect(px, py, pw, 2, palette.accent);
    canvas.fill_rect(px, py + ph - 2, pw, 2, palette.accent);
    canvas.fill_rect(px, py, 2, ph, palette.accent);
    canvas.fill_rect(px + pw - 2, py, 2, ph, palette.accent);

    let inner_x = px + SETTINGS_PADDING;
    let inner_width = pw - SETTINGS_PADDING * 2;

    canvas.draw_text_any(
        font,
        inner_x,
        py + 32,
        22.0,
        "運転台 SETTINGS",
        palette.accent,
        inner_width,
    );
    let clock_width = text_width(font, clock, 20.0);
    canvas.draw_text_any(
        font,
        px + pw - SETTINGS_PADDING - clock_width,
        py + 32,
        20.0,
        clock,
        palette.accent,
        clock_width,
    );
    canvas.fill_rect(
        inner_x,
        py + SETTINGS_HEADER_HEIGHT - 6,
        inner_width,
        1,
        palette.dim,
    );

    let (start, visible) = state.visible(layout.rows_visible);
    for (position, item) in visible.iter().enumerate() {
        let index = start + position;
        let row_y = layout.rows_y + position as u32 * SETTINGS_ROW_HEIGHT;
        let baseline = row_y + 24;
        let selected = index == state.selected;
        if selected {
            canvas.fill_rect(px + 2, row_y, pw - 4, SETTINGS_ROW_HEIGHT, palette.accent);
        }
        let main_color = if selected {
            palette.on_accent
        } else {
            palette.accent
        };
        let sub_color = if selected {
            palette.on_accent
        } else {
            palette.dim
        };
        // Value on the right, with ◀ ▶ affordance on the selected row.
        let value = if selected {
            format!("◀ {} ▶", item.value_label(&state.config))
        } else {
            item.value_label(&state.config)
        };
        let value_max = inner_width * 2 / 5;
        let value_width = text_width(font, &value, 17.0).min(value_max);
        canvas.draw_text_any(
            font,
            inner_x,
            baseline,
            18.0,
            item.label(),
            main_color,
            inner_width.saturating_sub(value_width + 24),
        );
        // Config key name after the label, dimmed.
        let label_width = text_width(font, item.label(), 18.0);
        canvas.draw_text_any(
            font,
            inner_x + label_width + 12,
            baseline,
            14.0,
            item.key(),
            sub_color,
            inner_width.saturating_sub(label_width + value_width + 36),
        );
        canvas.draw_text_any(
            font,
            px + pw - SETTINGS_PADDING - value_width,
            baseline,
            17.0,
            &value,
            main_color,
            value_max,
        );
    }

    // Footer: status (save result / restart note) + key hints.
    canvas.draw_text_any(
        font,
        inner_x,
        py + ph - 34,
        15.0,
        &state.status,
        palette.accent,
        inner_width,
    );
    canvas.draw_text_any(
        font,
        inner_x,
        py + ph - 10,
        14.0,
        "←→/Enter: 変更して保存    ↑↓/Tab: 選択    Esc: 閉じる",
        palette.dim,
        inner_width,
    );

    canvas.pixels
}

// ---------------------------------------------------------------------
// Notifications （車内放送） drawing
// ---------------------------------------------------------------------

/// Card stack width in logical pixels (clamped to the output).
pub const NOTIFICATION_WIDTH: u32 = 380;
const NOTIF_PADDING: u32 = 14;
const NOTIF_HEADER_HEIGHT: u32 = 20;
const NOTIF_SUMMARY_LINE: u32 = 24;
const NOTIF_BODY_LINE: u32 = 20;
const NOTIF_CARD_GAP: u32 = 8;
const NOTIF_QUEUED_HEIGHT: u32 = 22;
/// Summary / body lines shown at most (the rest is ellipsized).
const NOTIF_SUMMARY_MAX_LINES: usize = 2;
const NOTIF_BODY_MAX_LINES: usize = 4;

/// Wrap `text` to `max_width` (character-wise, so Japanese without
/// spaces wraps too), honouring explicit newlines and capping at
/// `max_lines` with an ellipsis on the last line.
pub fn wrap_text(
    font: Option<&fontdue::Font>,
    text: &str,
    px: f32,
    max_width: u32,
    max_lines: usize,
) -> Vec<String> {
    if max_lines == 0 {
        return Vec::new();
    }
    let mut lines: Vec<String> = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for ch in paragraph.chars() {
            if ch == ' ' && line.is_empty() {
                continue; // no leading space on a fresh line
            }
            let candidate = format!("{line}{ch}");
            if !line.is_empty() && text_width(font, &candidate, px) > max_width {
                lines.push(std::mem::take(&mut line));
                if ch != ' ' {
                    line.push(ch);
                }
            } else {
                line = candidate;
            }
        }
        lines.push(line);
    }
    // Trailing empty paragraphs (from a final newline) add nothing.
    while lines.len() > 1 && lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            while !last.is_empty() && text_width(font, &format!("{last}…"), px) > max_width {
                last.pop();
            }
            last.push('…');
        }
    }
    lines
}

/// Wrapped summary/body lines for one card at this inner width.
fn notification_lines(
    notification: &Notification,
    font: Option<&fontdue::Font>,
    inner_width: u32,
) -> (Vec<String>, Vec<String>) {
    let summary = wrap_text(
        font,
        &notification.summary,
        19.0,
        inner_width,
        NOTIF_SUMMARY_MAX_LINES,
    );
    let body = if notification.body.is_empty() {
        Vec::new()
    } else {
        wrap_text(
            font,
            &notification.body,
            15.0,
            inner_width,
            NOTIF_BODY_MAX_LINES,
        )
    };
    (summary, body)
}

fn notification_card_height(
    notification: &Notification,
    font: Option<&fontdue::Font>,
    inner_width: u32,
) -> u32 {
    let (summary, body) = notification_lines(notification, font, inner_width);
    let mut height = 10 + NOTIF_HEADER_HEIGHT + summary.len() as u32 * NOTIF_SUMMARY_LINE;
    if !body.is_empty() {
        height += 2 + body.len() as u32 * NOTIF_BODY_LINE;
    }
    height + 12 // bottom padding, incl. the progress bar
}

/// Geometry of the card stack, shared by surface sizing, drawing
/// and click hit-testing. Coordinates are surface-local; the
/// surface itself is anchored top-right by the layer-shell setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationLayout {
    /// (y, height) per visible card, oldest first.
    pub cards: Vec<(u32, u32)>,
    /// Total stack height (cards + gaps + queued strip).
    pub total_height: u32,
}

pub fn notification_layout(
    notifications: &[Notification],
    queued: usize,
    font: Option<&fontdue::Font>,
    width: u32,
) -> NotificationLayout {
    let inner_width = width.saturating_sub(NOTIF_PADDING * 2).max(40);
    let mut cards = Vec::with_capacity(notifications.len());
    let mut y = 0;
    for notification in notifications {
        let height = notification_card_height(notification, font, inner_width);
        cards.push((y, height));
        y += height + NOTIF_CARD_GAP;
    }
    let mut total_height = y.saturating_sub(NOTIF_CARD_GAP);
    if queued > 0 && !notifications.is_empty() {
        total_height += NOTIF_CARD_GAP + NOTIF_QUEUED_HEIGHT;
    }
    NotificationLayout {
        cards,
        total_height,
    }
}

impl NotificationLayout {
    /// Card index at surface-local `y`, if any.
    pub fn card_at(&self, y: f64) -> Option<usize> {
        if y < 0.0 {
            return None;
        }
        let y = y as u32;
        self.cards
            .iter()
            .position(|&(card_y, height)| y >= card_y && y < card_y + height)
    }
}

/// (border, header, summary, body, background) per urgency.
fn notification_colors(urgency: Urgency, palette: &Palette) -> (u32, u32, u32, u32, u32) {
    match urgency {
        Urgency::Low => (
            palette.dim,
            palette.dim,
            palette.summary_low,
            palette.dim,
            palette.bg,
        ),
        Urgency::Normal => (
            palette.accent,
            palette.dim,
            palette.accent,
            palette.text,
            palette.bg,
        ),
        Urgency::Critical => (
            palette.alert,
            palette.alert,
            palette.alert_text,
            palette.text,
            palette.critical_bg,
        ),
    }
}

/// Render the notification stack into an ARGB8888 pixel buffer.
/// Outside the cards the buffer is fully transparent, so only the
/// cards themselves catch pointer input.
pub fn draw_notifications(
    width: u32,
    height: u32,
    notifications: &[Notification],
    queued: usize,
    font: Option<&fontdue::Font>,
    now: Instant,
    palette: &Palette,
) -> Vec<u32> {
    let mut canvas = Canvas::with_background(width, height, 0x0000_0000);
    if width == 0 || height == 0 {
        return canvas.pixels;
    }
    let layout = notification_layout(notifications, queued, font, width);
    let inner_width = width.saturating_sub(NOTIF_PADDING * 2).max(40);

    for (notification, &(card_y, card_height)) in notifications.iter().zip(&layout.cards) {
        let (border, header_color, summary_color, body_color, background) =
            notification_colors(notification.urgency, palette);
        // Card: dark panel, urgency-coloured border (2px; critical
        // gets a thicker 3px frame).
        canvas.fill_rect(0, card_y, width, card_height, background);
        let frame = if notification.urgency == Urgency::Critical {
            3
        } else {
            2
        };
        canvas.fill_rect(0, card_y, width, frame, border);
        canvas.fill_rect(0, card_y + card_height - frame, width, frame, border);
        canvas.fill_rect(0, card_y, frame, card_height, border);
        canvas.fill_rect(width - frame, card_y, frame, card_height, border);

        let inner_x = NOTIF_PADDING;
        // Header: 車内放送 (+ 緊急 / 常時 markers), app name right.
        let mut header = "車内放送".to_string();
        if notification.urgency == Urgency::Critical {
            header.push_str(" 緊急");
        }
        if notification.timeout.is_none() {
            header.push_str(" ・常時");
        }
        let header_baseline = card_y + 10 + 15;
        let header_width = canvas.draw_text_any(
            font,
            inner_x,
            header_baseline,
            14.0,
            &header,
            header_color,
            inner_width,
        );
        if !notification.app_name.is_empty() {
            let app_max = inner_width.saturating_sub(header_width + 12);
            if app_max > 30 {
                let app_width = text_width(font, &notification.app_name, 13.0).min(app_max);
                canvas.draw_text_any(
                    font,
                    width - NOTIF_PADDING - app_width,
                    header_baseline,
                    13.0,
                    &notification.app_name,
                    palette.dim,
                    app_max,
                );
            }
        }

        // Summary, then body.
        let (summary_lines, body_lines) = notification_lines(notification, font, inner_width);
        let mut baseline = card_y + 10 + NOTIF_HEADER_HEIGHT + 19;
        for line in &summary_lines {
            canvas.draw_text_any(
                font,
                inner_x,
                baseline,
                19.0,
                line,
                summary_color,
                inner_width,
            );
            baseline += NOTIF_SUMMARY_LINE;
        }
        if !body_lines.is_empty() {
            // Summary lines advance 24px, body lines 20px; pull
            // the first body baseline up by the difference, less
            // the 2px gap after the summary.
            baseline -= NOTIF_SUMMARY_LINE - NOTIF_BODY_LINE - 2;
            for line in &body_lines {
                canvas.draw_text_any(font, inner_x, baseline, 15.0, line, body_color, inner_width);
                baseline += NOTIF_BODY_LINE;
            }
        }

        // Remaining-time bar along the bottom edge (full and dim
        // for persistent cards).
        let bar_y = card_y + card_height - frame - 3;
        canvas.fill_rect(inner_x, bar_y, inner_width, 3, palette.on_accent);
        match notification.remaining_fraction(now) {
            Some(fraction) => {
                let filled = (inner_width as f32 * fraction) as u32;
                canvas.fill_rect(inner_x, bar_y, filled, 3, border);
            }
            None => canvas.fill_rect(inner_x, bar_y, inner_width, 3, palette.dim),
        }
    }

    // Queued strip: ほか N件 待機中.
    if queued > 0 && !notifications.is_empty() {
        let strip_y = layout.total_height - NOTIF_QUEUED_HEIGHT;
        canvas.fill_rect(0, strip_y, width, NOTIF_QUEUED_HEIGHT, palette.bg);
        canvas.fill_rect(0, strip_y, width, 1, palette.dim);
        canvas.draw_text_any(
            font,
            NOTIF_PADDING,
            strip_y + 16,
            13.0,
            &format!("ほか {queued}件 待機中"),
            palette.dim,
            inner_width,
        );
    }

    canvas.pixels
}

// ---------------------------------------------------------------------
// Wayland client
// ---------------------------------------------------------------------

/// Which layer surface an event belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowKind {
    Bar,
    Launcher,
    Overview,
    Settings,
    Notifications,
}

struct BufferSlot {
    buffer: Option<wl_buffer::WlBuffer>,
    busy: bool,
    width: u32,
    height: u32,
}

impl BufferSlot {
    fn new() -> Self {
        Self {
            buffer: None,
            busy: false,
            width: 0,
            height: 0,
        }
    }
}

/// One layer surface (bar or launcher) with its shm buffers.
struct LayerWindow {
    surface: wl_surface::WlSurface,
    layer_surface: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    width: u32,
    height: u32,
    configured: bool,
    closed: bool,
    frame_pending: bool,
    dirty: bool,
    buffers: [BufferSlot; 2],
    /// Temp files backing the shm pools (one per buffer slot, so
    /// rewriting one never disturbs a buffer the compositor is
    /// still reading).
    backing: [Option<std::fs::File>; 2],
}

impl LayerWindow {
    fn new(
        surface: wl_surface::WlSurface,
        layer_surface: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        height: u32,
    ) -> Self {
        Self {
            surface,
            layer_surface,
            width: 0,
            height,
            configured: false,
            closed: false,
            frame_pending: false,
            dirty: true,
            buffers: [BufferSlot::new(), BufferSlot::new()],
            backing: [None, None],
        }
    }

    fn destroy(&mut self) {
        self.layer_surface.destroy();
        self.surface.destroy();
        for slot in &mut self.buffers {
            if let Some(buffer) = slot.buffer.take() {
                buffer.destroy();
            }
        }
    }

    /// Write `pixels` into a free shm buffer and commit.
    fn present(
        &mut self,
        kind: WindowKind,
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<Shell>,
        pixels: &[u32],
    ) {
        if !self.configured || self.width == 0 || self.height == 0 {
            return;
        }
        let (width, height) = (self.width, self.height);
        let Some(slot_index) = self.buffers.iter().position(|slot| !slot.busy) else {
            return; // both busy; next frame callback will retry
        };

        let stride = width * 4;
        let size = (stride * height) as usize;
        let mut bytes = Vec::with_capacity(size);
        for pixel in pixels.iter().take((width * height) as usize) {
            bytes.extend_from_slice(&pixel.to_le_bytes());
        }
        bytes.resize(size, 0);

        if self.backing[slot_index].is_none() {
            let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
            let name = match kind {
                WindowKind::Bar => "bar",
                WindowKind::Launcher => "launcher",
                WindowKind::Overview => "overview",
                WindowKind::Settings => "settings",
                WindowKind::Notifications => "notifications",
            };
            let path = format!("{dir}/gauge-{name}-{}-{slot_index}.shm", std::process::id());
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(&path)
            {
                Ok(file) => {
                    let _ = std::fs::remove_file(&path);
                    self.backing[slot_index] = Some(file);
                }
                Err(err) => {
                    eprintln!("gauge-shell: cannot create shm backing file: {err}");
                    return;
                }
            }
        }
        let file = self.backing[slot_index].as_mut().unwrap();
        use std::io::{Seek, SeekFrom};
        if file.set_len(size as u64).is_err()
            || file.seek(SeekFrom::Start(0)).is_err()
            || file.write_all(&bytes).is_err()
        {
            eprintln!("gauge-shell: failed to write shm buffer");
            return;
        }

        let slot = &mut self.buffers[slot_index];
        if slot.buffer.is_none() || slot.width != width || slot.height != height {
            if let Some(old) = slot.buffer.take() {
                old.destroy();
            }
            let pool = shm.create_pool(file.as_fd(), size as i32, qh, ());
            let buffer = pool.create_buffer(
                0,
                width as i32,
                height as i32,
                stride as i32,
                wl_shm::Format::Argb8888,
                qh,
                (kind, slot_index),
            );
            pool.destroy();
            slot.buffer = Some(buffer);
            slot.width = width;
            slot.height = height;
        }
        slot.busy = true;
        let buffer = slot.buffer.clone().unwrap();

        self.surface.attach(Some(&buffer), 0, 0);
        self.surface
            .damage_buffer(0, 0, width as i32, height as i32);
        self.surface.frame(qh, kind);
        self.frame_pending = true;
        self.dirty = false;
        self.surface.commit();
    }
}

struct Shell {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    bar: Option<LayerWindow>,
    launcher: Option<LayerWindow>,
    launcher_state: Option<LauncherState>,
    overview: Option<LayerWindow>,
    overview_state: Option<OverviewState>,
    settings: Option<LayerWindow>,
    settings_state: Option<SettingsState>,
    /// Notification card stack surface (created on demand).
    notifications: Option<LayerWindow>,
    /// Shared with the D-Bus service thread.
    notification_store: Arc<Mutex<NotificationStore>>,
    /// Running D-Bus service; `None` when disabled by config or
    /// the bus name could not be claimed (shell runs on regardless).
    notification_service: Option<NotificationService>,
    /// Last store version the surface was synced to.
    notification_version: u64,
    /// Last size requested from the compositor for the stack.
    notification_size: (u32, u32),
    /// Snapshot the surface currently shows (for draw + hit-test
    /// without holding the store lock).
    notification_visible: Vec<Notification>,
    notification_queued: usize,
    /// Throttles remaining-time bar redraws to the poll cadence.
    notification_last_draw: Instant,
    /// System font for the launcher; `None` = bitmap fallback.
    font: Option<fontdue::Font>,
    /// Terminal command from the config, for `Terminal=true` apps.
    terminal: Option<String>,
    /// xkb modifier mask from the last wl_keyboard modifiers event.
    modifiers: u32,
    pointer_pos: (f64, f64),
    pointer_on_launcher: bool,
    pointer_on_overview: bool,
    pointer_on_settings: bool,
    pointer_on_notifications: bool,
    /// Key currently held for auto-repeat, and when it next repeats.
    repeat: Option<(u32, Instant)>,
    /// Set by input handlers; acted on in the main loop (launching /
    /// closing needs the queue handle).
    pending_launch: bool,
    pending_close_launcher: bool,
    pending_overview_activate: bool,
    pending_close_overview: bool,
    pending_close_settings: bool,
    /// Set when the theme changed in the 運転台, so the main loop
    /// can recolour the shell immediately.
    pending_theme: Option<Theme>,
    /// Seq of the last command written to command.json.
    command_seq: u64,
}

impl Shell {
    fn new(terminal: Option<String>) -> Self {
        Self {
            compositor: None,
            shm: None,
            layer_shell: None,
            seat: None,
            keyboard: None,
            pointer: None,
            bar: None,
            launcher: None,
            launcher_state: None,
            overview: None,
            overview_state: None,
            settings: None,
            settings_state: None,
            notifications: None,
            notification_store: Arc::new(Mutex::new(NotificationStore::new())),
            notification_service: None,
            notification_version: 0,
            notification_size: (0, 0),
            notification_visible: Vec::new(),
            notification_queued: 0,
            notification_last_draw: Instant::now(),
            font: None,
            terminal,
            modifiers: 0,
            pointer_pos: (0.0, 0.0),
            pointer_on_launcher: false,
            pointer_on_overview: false,
            pointer_on_settings: false,
            pointer_on_notifications: false,
            repeat: None,
            pending_launch: false,
            pending_close_launcher: false,
            pending_overview_activate: false,
            pending_close_overview: false,
            pending_close_settings: false,
            pending_theme: None,
            command_seq: 0,
        }
    }

    fn window_mut(&mut self, kind: WindowKind) -> Option<&mut LayerWindow> {
        match kind {
            WindowKind::Bar => self.bar.as_mut(),
            WindowKind::Launcher => self.launcher.as_mut(),
            WindowKind::Overview => self.overview.as_mut(),
            WindowKind::Settings => self.settings.as_mut(),
            WindowKind::Notifications => self.notifications.as_mut(),
        }
    }

    fn mark_launcher_dirty(&mut self) {
        if let Some(window) = &mut self.launcher {
            window.dirty = true;
        }
    }

    fn mark_overview_dirty(&mut self) {
        if let Some(window) = &mut self.overview {
            window.dirty = true;
        }
    }

    fn mark_settings_dirty(&mut self) {
        if let Some(window) = &mut self.settings {
            window.dirty = true;
        }
    }

    fn mark_notifications_dirty(&mut self) {
        if let Some(window) = &mut self.notifications {
            window.dirty = true;
        }
    }

    /// Handle one key press while the overview is open.
    /// Returns true if the key is repeatable (arrows, Tab).
    fn overview_key(&mut self, keycode: u32) -> bool {
        let shift = self.modifiers & MOD_SHIFT != 0;
        let ctrl = self.modifiers & MOD_CTRL != 0;
        let move_selection = |shell: &mut Self, delta: i32| {
            if let Some(state) = &mut shell.overview_state {
                state.move_selection(delta);
            }
            shell.mark_overview_dirty();
        };
        match keycode {
            KEY_ESC => {
                self.pending_close_overview = true;
                false
            }
            KEY_ENTER | KEY_KP_ENTER => {
                self.pending_overview_activate = true;
                false
            }
            KEY_UP => {
                move_selection(self, -1);
                true
            }
            KEY_DOWN => {
                move_selection(self, 1);
                true
            }
            KEY_TAB => {
                move_selection(self, if shift { -1 } else { 1 });
                true
            }
            KEY_LEFT => {
                if let Some(state) = &mut self.overview_state {
                    state.move_workspace(-1);
                }
                self.mark_overview_dirty();
                true
            }
            KEY_RIGHT => {
                if let Some(state) = &mut self.overview_state {
                    state.move_workspace(1);
                }
                self.mark_overview_dirty();
                true
            }
            _ if ctrl => match keycode_to_char(keycode, false) {
                Some('n') => {
                    move_selection(self, 1);
                    true
                }
                Some('p') => {
                    move_selection(self, -1);
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Handle one key press while the settings overlay is open.
    /// Returns true if the key is repeatable (arrows, Tab).
    fn settings_key(&mut self, keycode: u32) -> bool {
        let shift = self.modifiers & MOD_SHIFT != 0;
        let ctrl = self.modifiers & MOD_CTRL != 0;
        match keycode {
            KEY_ESC => {
                self.pending_close_settings = true;
                false
            }
            KEY_UP => {
                if let Some(state) = &mut self.settings_state {
                    state.move_selection(-1);
                }
                self.mark_settings_dirty();
                true
            }
            KEY_DOWN | KEY_TAB => {
                if let Some(state) = &mut self.settings_state {
                    state.move_selection(if shift && keycode == KEY_TAB { -1 } else { 1 });
                }
                self.mark_settings_dirty();
                true
            }
            KEY_LEFT => {
                self.adjust_settings(-1);
                true
            }
            KEY_RIGHT | KEY_ENTER | KEY_KP_ENTER => {
                self.adjust_settings(1);
                keycode == KEY_RIGHT
            }
            _ if ctrl => match keycode_to_char(keycode, false) {
                Some('n') => {
                    if let Some(state) = &mut self.settings_state {
                        state.move_selection(1);
                    }
                    self.mark_settings_dirty();
                    true
                }
                Some('p') => {
                    if let Some(state) = &mut self.settings_state {
                        state.move_selection(-1);
                    }
                    self.mark_settings_dirty();
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Change the selected setting and save it to the config file.
    fn adjust_settings(&mut self, direction: i32) {
        let path = crate::config::config_path();
        let changed = self
            .settings_state
            .as_mut()
            .and_then(|state| state.adjust_selected(direction, path.as_deref()));
        if changed == Some(SettingItem::Theme)
            && let Some(state) = &self.settings_state
        {
            self.pending_theme = Some(state.config.theme);
        }
        self.mark_settings_dirty();
    }

    /// Handle one key press while the launcher is open.
    /// Returns true if the key is repeatable (chars, Backspace, arrows).
    fn launcher_key(&mut self, keycode: u32) -> bool {
        let shift = self.modifiers & MOD_SHIFT != 0;
        let ctrl = self.modifiers & MOD_CTRL != 0;
        match keycode {
            KEY_ESC => {
                self.pending_close_launcher = true;
                false
            }
            KEY_ENTER | KEY_KP_ENTER => {
                self.pending_launch = true;
                false
            }
            KEY_BACKSPACE => {
                if let Some(state) = &mut self.launcher_state {
                    state.backspace();
                }
                self.mark_launcher_dirty();
                true
            }
            KEY_UP => {
                if let Some(state) = &mut self.launcher_state {
                    state.move_selection(-1);
                }
                self.mark_launcher_dirty();
                true
            }
            KEY_DOWN | KEY_TAB => {
                if let Some(state) = &mut self.launcher_state {
                    state.move_selection(1);
                }
                self.mark_launcher_dirty();
                true
            }
            _ if ctrl => {
                // Ctrl+N / Ctrl+P move, Ctrl+U clears the query.
                match keycode_to_char(keycode, false) {
                    Some('n') => {
                        if let Some(state) = &mut self.launcher_state {
                            state.move_selection(1);
                        }
                        self.mark_launcher_dirty();
                        true
                    }
                    Some('p') => {
                        if let Some(state) = &mut self.launcher_state {
                            state.move_selection(-1);
                        }
                        self.mark_launcher_dirty();
                        true
                    }
                    Some('u') => {
                        if let Some(state) = &mut self.launcher_state {
                            state.clear_query();
                        }
                        self.mark_launcher_dirty();
                        false
                    }
                    _ => false,
                }
            }
            _ => match keycode_to_char(keycode, shift) {
                Some(ch) => {
                    if let Some(state) = &mut self.launcher_state {
                        state.push_char(ch);
                    }
                    self.mark_launcher_dirty();
                    true
                }
                None => false,
            },
        }
    }
}

// xkb modifier bits in the wl_keyboard modifiers event (standard
// xkbcommon modifier indices: Shift, Lock, Control, Mod1, ...).
const MOD_SHIFT: u32 = 1 << 0;
const MOD_CTRL: u32 = 1 << 2;

// evdev keycodes (wl_keyboard key events carry these directly).
const KEY_ESC: u32 = 1;
const KEY_BACKSPACE: u32 = 14;
const KEY_TAB: u32 = 15;
const KEY_ENTER: u32 = 28;
const KEY_KP_ENTER: u32 = 96;
const KEY_UP: u32 = 103;
const KEY_LEFT: u32 = 105;
const KEY_RIGHT: u32 = 106;
const KEY_DOWN: u32 = 108;

/// Map an evdev keycode to a character (US layout; letters and digits
/// sit in the same positions on a Japanese layout). Japanese IME
/// search is future work — the launcher search is ASCII for now.
pub fn keycode_to_char(keycode: u32, shift: bool) -> Option<char> {
    let (plain, shifted) = match keycode {
        2 => ('1', '!'),
        3 => ('2', '@'),
        4 => ('3', '#'),
        5 => ('4', '$'),
        6 => ('5', '%'),
        7 => ('6', '^'),
        8 => ('7', '&'),
        9 => ('8', '*'),
        10 => ('9', '('),
        11 => ('0', ')'),
        12 => ('-', '_'),
        13 => ('=', '+'),
        16 => ('q', 'Q'),
        17 => ('w', 'W'),
        18 => ('e', 'E'),
        19 => ('r', 'R'),
        20 => ('t', 'T'),
        21 => ('y', 'Y'),
        22 => ('u', 'U'),
        23 => ('i', 'I'),
        24 => ('o', 'O'),
        25 => ('p', 'P'),
        26 => ('[', '{'),
        27 => (']', '}'),
        30 => ('a', 'A'),
        31 => ('s', 'S'),
        32 => ('d', 'D'),
        33 => ('f', 'F'),
        34 => ('g', 'G'),
        35 => ('h', 'H'),
        36 => ('j', 'J'),
        37 => ('k', 'K'),
        38 => ('l', 'L'),
        39 => (';', ':'),
        40 => ('\'', '"'),
        41 => ('`', '~'),
        43 => ('\\', '|'),
        44 => ('z', 'Z'),
        45 => ('x', 'X'),
        46 => ('c', 'C'),
        47 => ('v', 'V'),
        48 => ('b', 'B'),
        49 => ('n', 'N'),
        50 => ('m', 'M'),
        51 => (',', '<'),
        52 => ('.', '>'),
        53 => ('/', '?'),
        57 => (' ', ' '),
        _ => return None,
    };
    Some(if shift { shifted } else { plain })
}

impl Dispatch<wl_registry::WlRegistry, ()> for Shell {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor = Some(registry.bind(name, version.min(6), qh, ()));
                }
                "wl_shm" => {
                    state.shm = Some(registry.bind(name, 1, qh, ()));
                }
                "zwlr_layer_shell_v1" => {
                    state.layer_shell = Some(registry.bind(name, version.min(5), qh, ()));
                }
                "wl_seat" => {
                    state.seat = Some(registry.bind(name, version.min(7), qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Shell {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            use wayland_client::WEnum;
            if let WEnum::Value(capabilities) = capabilities {
                if capabilities.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none()
                {
                    state.keyboard = Some(seat.get_keyboard(qh, ()));
                }
                if capabilities.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                    state.pointer = Some(seat.get_pointer(qh, ()));
                }
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Shell {
    fn event(
        state: &mut Self,
        _keyboard: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Key {
                key,
                state: key_state,
                ..
            } => {
                use wayland_client::WEnum;
                if state.launcher.is_none() && state.overview.is_none() && state.settings.is_none()
                {
                    return;
                }
                match key_state {
                    WEnum::Value(wl_keyboard::KeyState::Pressed) => {
                        // Launcher and overview are never open at
                        // the same time.
                        let repeatable = if state.launcher.is_some() {
                            state.launcher_key(key)
                        } else if state.settings.is_some() {
                            state.settings_key(key)
                        } else {
                            state.overview_key(key)
                        };
                        if repeatable {
                            state.repeat = Some((key, Instant::now() + Duration::from_millis(400)));
                        } else {
                            state.repeat = None;
                        }
                    }
                    WEnum::Value(wl_keyboard::KeyState::Released)
                        if state.repeat.is_some_and(|(held, _)| held == key) =>
                    {
                        state.repeat = None;
                    }
                    _ => {}
                }
            }
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                state.modifiers = mods_depressed;
            }
            wl_keyboard::Event::Leave { .. } => {
                state.repeat = None;
                state.modifiers = 0;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Shell {
    fn event(
        state: &mut Self,
        _pointer: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_on_launcher = state
                    .launcher
                    .as_ref()
                    .is_some_and(|window| window.surface == surface);
                state.pointer_on_overview = state
                    .overview
                    .as_ref()
                    .is_some_and(|window| window.surface == surface);
                state.pointer_on_settings = state
                    .settings
                    .as_ref()
                    .is_some_and(|window| window.surface == surface);
                state.pointer_on_notifications = state
                    .notifications
                    .as_ref()
                    .is_some_and(|window| window.surface == surface);
                state.pointer_pos = (surface_x, surface_y);
            }
            wl_pointer::Event::Leave { .. } => {
                state.pointer_on_launcher = false;
                state.pointer_on_overview = false;
                state.pointer_on_settings = false;
                state.pointer_on_notifications = false;
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_pos = (surface_x, surface_y);
                // Hover selects the row under the pointer (overview).
                if state.pointer_on_overview
                    && let Some(window) = &state.overview
                    && let Some(overview_state) = &mut state.overview_state
                {
                    let layout =
                        overview_layout(window.width, window.height, overview_state.rows.len());
                    if let Some(row) = layout.row_at(surface_x, surface_y) {
                        let (start, _) = overview_state.visible(layout.rows_visible);
                        let index = start + row;
                        if index != overview_state.selected {
                            overview_state.select(index);
                            state.mark_overview_dirty();
                        }
                    }
                }
                // Hover selects the row under the pointer (settings).
                if state.pointer_on_settings
                    && let Some(window) = &state.settings
                    && let Some(settings_state) = &mut state.settings_state
                {
                    let layout = settings_layout(window.width, window.height, SETTING_ITEMS.len());
                    if let Some(row) = layout.row_at(surface_x, surface_y) {
                        let (start, _) = settings_state.visible(layout.rows_visible);
                        let index = start + row;
                        if index != settings_state.selected {
                            settings_state.select(index);
                            state.mark_settings_dirty();
                        }
                    }
                }
                // Hover selects the row under the pointer (launcher).
                if state.pointer_on_launcher
                    && let Some(window) = &state.launcher
                    && let Some(launcher_state) = &mut state.launcher_state
                {
                    let layout = launcher_layout(window.width, window.height);
                    if let Some(row) = layout.row_at(surface_x, surface_y) {
                        let (start, _) = launcher_state.visible(layout.rows_visible);
                        let position = start + row;
                        if position != launcher_state.selected
                            && position < launcher_state.filtered.len()
                        {
                            launcher_state.select(position);
                            state.mark_launcher_dirty();
                        }
                    }
                }
            }
            wl_pointer::Event::Button {
                button,
                state: button_state,
                ..
            } => {
                use wayland_client::WEnum;
                const BTN_LEFT: u32 = 0x110;
                if button != BTN_LEFT
                    || button_state != WEnum::Value(wl_pointer::ButtonState::Pressed)
                    || (!state.pointer_on_launcher
                        && !state.pointer_on_overview
                        && !state.pointer_on_settings
                        && !state.pointer_on_notifications)
                {
                    return;
                }
                let (x, y) = state.pointer_pos;
                if state.pointer_on_notifications {
                    // Click dismisses the card under the pointer.
                    // The stack surface is only as big as the cards,
                    // so clicks elsewhere still reach whatever is
                    // underneath (launcher/overview included).
                    let width = state
                        .notifications
                        .as_ref()
                        .map(|window| window.width)
                        .unwrap_or(NOTIFICATION_WIDTH);
                    let layout = notification_layout(
                        &state.notification_visible,
                        state.notification_queued,
                        state.font.as_ref(),
                        width,
                    );
                    if let Some(index) = layout.card_at(y)
                        && let Some(notification) = state.notification_visible.get(index)
                    {
                        let id = notification.id;
                        state.notification_store.lock().unwrap().close(
                            id,
                            close_reason::DISMISSED,
                            Instant::now(),
                        );
                    }
                    return;
                }
                if state.pointer_on_overview {
                    let Some(window) = &state.overview else {
                        return;
                    };
                    let Some(overview_state) = &mut state.overview_state else {
                        return;
                    };
                    let layout =
                        overview_layout(window.width, window.height, overview_state.rows.len());
                    if !layout.contains(x, y) {
                        state.pending_close_overview = true;
                        return;
                    }
                    if let Some(row) = layout.row_at(x, y) {
                        let (start, _) = overview_state.visible(layout.rows_visible);
                        let index = start + row;
                        if overview_state
                            .rows
                            .get(index)
                            .is_some_and(|row| row.is_selectable())
                        {
                            overview_state.select(index);
                            state.pending_overview_activate = true;
                        }
                    }
                    return;
                }
                if state.pointer_on_settings {
                    let Some(window) = &state.settings else {
                        return;
                    };
                    let layout = settings_layout(window.width, window.height, SETTING_ITEMS.len());
                    if !layout.contains(x, y) {
                        state.pending_close_settings = true;
                        return;
                    }
                    if let Some(row) = layout.row_at(x, y) {
                        let start = state
                            .settings_state
                            .as_ref()
                            .map(|settings_state| settings_state.visible(layout.rows_visible).0)
                            .unwrap_or(0);
                        if let Some(settings_state) = &mut state.settings_state {
                            settings_state.select(start + row);
                        }
                        // Clicking the value area changes the value
                        // (left half = previous, right half = next);
                        // clicking the label only selects.
                        if layout.in_value_area(x) {
                            let direction =
                                if x < (layout.panel_x + layout.panel_width * 4 / 5) as f64 {
                                    -1
                                } else {
                                    1
                                };
                            state.adjust_settings(direction);
                        } else {
                            state.mark_settings_dirty();
                        }
                    }
                    return;
                }
                let Some(window) = &state.launcher else {
                    return;
                };
                let layout = launcher_layout(window.width, window.height);
                if !layout.contains(x, y) {
                    state.pending_close_launcher = true;
                    return;
                }
                if let Some(row) = layout.row_at(x, y)
                    && let Some(launcher_state) = &mut state.launcher_state
                {
                    let (start, _) = launcher_state.visible(layout.rows_visible);
                    let position = start + row;
                    if position < launcher_state.filtered.len() {
                        launcher_state.select(position);
                        state.pending_launch = true;
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, WindowKind> for Shell {
    fn event(
        state: &mut Self,
        layer_surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        kind: &WindowKind,
        _: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                if let Some(window) = state.window_mut(*kind) {
                    if width > 0 {
                        window.width = width;
                    }
                    if height > 0 {
                        window.height = height;
                    }
                    window.configured = true;
                    window.dirty = true;
                }
                layer_surface.ack_configure(serial);
            }
            zwlr_layer_surface_v1::Event::Closed => {
                if let Some(window) = state.window_mut(*kind) {
                    window.closed = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, (WindowKind, usize)> for Shell {
    fn event(
        state: &mut Self,
        _buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        (kind, slot_index): &(WindowKind, usize),
        _: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event
            && let Some(window) = state.window_mut(*kind)
            && let Some(slot) = window.buffers.get_mut(*slot_index)
        {
            slot.busy = false;
            // A dirty window may have been waiting for a free buffer.
            if window.dirty {
                window.frame_pending = false;
            }
        }
    }
}

impl Dispatch<wl_callback::WlCallback, WindowKind> for Shell {
    fn event(
        state: &mut Self,
        _callback: &wl_callback::WlCallback,
        event: wl_callback::Event,
        kind: &WindowKind,
        _: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event
            && let Some(window) = state.window_mut(*kind)
        {
            window.frame_pending = false;
        }
    }
}

delegate_noop!(Shell: ignore wl_compositor::WlCompositor);
delegate_noop!(Shell: ignore wl_shm::WlShm);
delegate_noop!(Shell: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Shell: ignore wl_surface::WlSurface);
delegate_noop!(Shell: ignore wl_output::WlOutput);
delegate_noop!(Shell: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);

/// Create a full-output overlay layer surface with exclusive
/// keyboard focus (launcher / overview).
fn create_overlay(
    shell: &Shell,
    qh: &QueueHandle<Shell>,
    kind: WindowKind,
    namespace: &str,
) -> Option<LayerWindow> {
    let (Some(compositor), Some(layer_shell)) =
        (shell.compositor.clone(), shell.layer_shell.clone())
    else {
        eprintln!("gauge-shell: cannot open {namespace} (missing globals)");
        return None;
    };
    let surface = compositor.create_surface(qh, ());
    let layer_surface = layer_shell.get_layer_surface(
        &surface,
        None,
        zwlr_layer_shell_v1::Layer::Overlay,
        namespace.to_string(),
        qh,
        kind,
    );
    layer_surface.set_anchor(
        zwlr_layer_surface_v1::Anchor::Top
            | zwlr_layer_surface_v1::Anchor::Bottom
            | zwlr_layer_surface_v1::Anchor::Left
            | zwlr_layer_surface_v1::Anchor::Right,
    );
    layer_surface.set_size(0, 0);
    // Ignore other surfaces' exclusive zones (cover the bar too).
    layer_surface.set_exclusive_zone(-1);
    layer_surface
        .set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive);
    layer_surface.set_margin(0, 0, 0, 0);
    surface.commit();
    Some(LayerWindow::new(surface, layer_surface, 0))
}

/// Open the launcher overlay: reload the application list (so newly
/// installed apps appear), reset the search, and create an
/// overlay-layer surface covering the output with exclusive keyboard
/// focus. Closes the overview first (never both at once).
fn open_launcher(shell: &mut Shell, qh: &QueueHandle<Shell>) {
    close_overview(shell);
    close_settings(shell);
    let Some(window) = create_overlay(shell, qh, WindowKind::Launcher, "gauge-launcher") else {
        return;
    };
    let entries = crate::launcher::load_applications();
    eprintln!("gauge-shell: launcher open ({} apps)", entries.len());
    shell.launcher_state = Some(LauncherState::new(entries));
    shell.repeat = None;
    shell.pending_launch = false;
    shell.pending_close_launcher = false;
    shell.launcher = Some(window);
}

fn close_launcher(shell: &mut Shell) {
    if let Some(mut window) = shell.launcher.take() {
        window.destroy();
    }
    shell.launcher_state = None;
    shell.repeat = None;
    shell.pending_launch = false;
    shell.pending_close_launcher = false;
    shell.pointer_on_launcher = false;
}

/// Open the overview （編成表） overlay from the latest state
/// snapshot. Closes the launcher first (never both at once).
fn open_overview(shell: &mut Shell, qh: &QueueHandle<Shell>, state: &ShellState) {
    close_launcher(shell);
    close_settings(shell);
    let Some(window) = create_overlay(shell, qh, WindowKind::Overview, "gauge-overview") else {
        return;
    };
    let windows: usize = state.workspaces.iter().map(|ws| ws.windows.len()).sum();
    eprintln!(
        "gauge-shell: overview open ({}番線, {}両)",
        state.workspaces.len(),
        windows
    );
    shell.overview_state = Some(OverviewState::new(state));
    shell.repeat = None;
    shell.pending_overview_activate = false;
    shell.pending_close_overview = false;
    shell.overview = Some(window);
}

fn close_overview(shell: &mut Shell) {
    if let Some(mut window) = shell.overview.take() {
        window.destroy();
    }
    shell.overview_state = None;
    shell.repeat = None;
    shell.pending_overview_activate = false;
    shell.pending_close_overview = false;
    shell.pointer_on_overview = false;
}

/// Open the settings overlay （運転台）: reload the config file
/// (so hand edits since startup are honoured) and create an
/// overlay-layer surface. Closes the launcher / overview first
/// (never more than one overlay at once).
fn open_settings(shell: &mut Shell, qh: &QueueHandle<Shell>) {
    close_launcher(shell);
    close_overview(shell);
    let Some(window) = create_overlay(shell, qh, WindowKind::Settings, "gauge-settings") else {
        return;
    };
    eprintln!("gauge-shell: settings open （運転台）");
    shell.settings_state = Some(SettingsState::new(Config::load()));
    shell.repeat = None;
    shell.pending_close_settings = false;
    shell.settings = Some(window);
}

fn close_settings(shell: &mut Shell) {
    if let Some(mut window) = shell.settings.take() {
        window.destroy();
    }
    shell.settings_state = None;
    shell.repeat = None;
    shell.pending_close_settings = false;
    shell.pointer_on_settings = false;
}

/// Create the notification stack surface: overlay layer (visible
/// over fullscreen windows too), anchored top-right below the bar,
/// keyboard interactivity `none` so it never steals focus from
/// the launcher/overview or the focused window. Exclusive zone
/// -1: placement is by margin from the output edge, unaffected by
/// the bar's exclusive zone (the top margin accounts for the bar).
fn create_notifications(
    shell: &Shell,
    qh: &QueueHandle<Shell>,
    width: u32,
    height: u32,
    top_margin: i32,
) -> Option<LayerWindow> {
    let (Some(compositor), Some(layer_shell)) =
        (shell.compositor.clone(), shell.layer_shell.clone())
    else {
        eprintln!("gauge-shell: cannot show notifications (missing globals)");
        return None;
    };
    let surface = compositor.create_surface(qh, ());
    let layer_surface = layer_shell.get_layer_surface(
        &surface,
        None,
        zwlr_layer_shell_v1::Layer::Overlay,
        "gauge-notifications".to_string(),
        qh,
        WindowKind::Notifications,
    );
    layer_surface
        .set_anchor(zwlr_layer_surface_v1::Anchor::Top | zwlr_layer_surface_v1::Anchor::Right);
    layer_surface.set_size(width, height);
    layer_surface.set_exclusive_zone(-1);
    layer_surface.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
    // (top, right, bottom, left)
    layer_surface.set_margin(top_margin, 12, 0, 0);
    surface.commit();
    Some(LayerWindow::new(surface, layer_surface, height))
}

fn close_notifications(shell: &mut Shell) {
    if let Some(mut window) = shell.notifications.take() {
        window.destroy();
    }
    shell.pointer_on_notifications = false;
    shell.notification_size = (0, 0);
}

/// Sync the notification surface with the store: expire cards,
/// emit `NotificationClosed` signals, create/resize/destroy the
/// stack surface, and mark it dirty on change. Called every main
/// loop iteration; the store lock is only held for the snapshot.
fn sync_notifications(
    shell: &mut Shell,
    qh: &QueueHandle<Shell>,
    bar_height: u32,
    position: BarPosition,
) {
    let now = Instant::now();
    let (visible, queued, version, closed) = {
        let mut store = shell.notification_store.lock().unwrap();
        store.expire(now);
        (
            store.visible().to_vec(),
            store.queued_len(),
            store.version(),
            store.take_pending_closed(),
        )
    };
    if let Some(service) = &shell.notification_service {
        service.emit_closed(&closed);
    }

    if version == shell.notification_version {
        // No change; still redraw periodically so the
        // remaining-time bars move.
        if shell.notifications.is_some()
            && visible.iter().any(|n| n.deadline.is_some())
            && shell.notification_last_draw.elapsed() >= Duration::from_millis(200)
        {
            shell.notification_last_draw = now;
            shell.mark_notifications_dirty();
        }
        return;
    }
    shell.notification_version = version;
    shell.notification_visible = visible;
    shell.notification_queued = queued;

    if shell.notification_visible.is_empty() {
        close_notifications(shell);
        return;
    }

    // Clamp the stack width to the output (the bar spans it).
    let output_width = shell.bar.as_ref().map(|bar| bar.width).unwrap_or(0);
    let width = if output_width > 0 {
        NOTIFICATION_WIDTH.min(output_width.saturating_sub(24).max(200))
    } else {
        NOTIFICATION_WIDTH
    };
    let layout = notification_layout(
        &shell.notification_visible,
        shell.notification_queued,
        shell.font.as_ref(),
        width,
    );
    let size = (width, layout.total_height.max(1));

    match &mut shell.notifications {
        None => {
            let top_margin = match position {
                BarPosition::Top => bar_height as i32 + 10,
                BarPosition::Bottom => 10,
            };
            shell.notifications = create_notifications(shell, qh, size.0, size.1, top_margin);
            shell.notification_size = size;
        }
        Some(window) => {
            if shell.notification_size != size {
                window.layer_surface.set_size(size.0, size.1);
                window.surface.commit();
                shell.notification_size = size;
            }
            window.dirty = true;
        }
    }
}

/// Entry point for `gauge-comp shell`.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::load();
    let bar_height = config.bar_height;
    let position = config.bar_position;
    // 塗装テーマ: built once from the config and passed to every
    // draw call below (no global colour state).
    let mut palette = config.theme.palette();

    let connection = Connection::connect_to_env()
        .map_err(|e| format!("gauge-shell: cannot connect to compositor: {e}"))?;
    let mut event_queue: EventQueue<Shell> = connection.new_event_queue();
    let qh = event_queue.handle();
    let display = connection.display();
    display.get_registry(&qh, ());

    let mut shell = Shell::new(config.terminal.clone());
    // 車内放送: claim org.freedesktop.Notifications unless disabled.
    // Failure (no session bus, another daemon already owns the
    // name) is logged and the shell runs on without notifications.
    if config.notifications {
        match start_service(shell.notification_store.clone()) {
            Ok(service) => {
                eprintln!("gauge-shell: 車内放送 (org.freedesktop.Notifications) ready");
                shell.notification_service = Some(service);
            }
            Err(err) => {
                eprintln!(
                    "gauge-shell: notifications unavailable ({err});                      continuing without 車内放送                      (set notifications = false to silence this)"
                );
            }
        }
    } else {
        eprintln!("gauge-shell: notifications disabled by config");
    }
    shell.font = load_font();
    if shell.font.is_none() {
        eprintln!(
            "gauge-shell: no system font found; launcher uses the bitmap font \
             (install fonts-ipaexfont-gothic for Japanese app names)"
        );
    }
    // Roundtrip to collect globals.
    event_queue.roundtrip(&mut shell)?;
    // Second roundtrip so seat capabilities arrive and keyboard /
    // pointer objects exist before the launcher can open.
    event_queue.roundtrip(&mut shell)?;

    let compositor = shell
        .compositor
        .clone()
        .ok_or("gauge-shell: no wl_compositor global")?;
    let layer_shell = shell
        .layer_shell
        .clone()
        .ok_or("gauge-shell: compositor has no zwlr_layer_shell_v1")?;
    let shm = shell.shm.clone().ok_or("gauge-shell: no wl_shm global")?;

    let surface = compositor.create_surface(&qh, ());
    let layer_surface = layer_shell.get_layer_surface(
        &surface,
        None,
        zwlr_layer_shell_v1::Layer::Top,
        "gauge-bar".to_string(),
        &qh,
        WindowKind::Bar,
    );
    let anchor = match position {
        BarPosition::Top => {
            zwlr_layer_surface_v1::Anchor::Top
                | zwlr_layer_surface_v1::Anchor::Left
                | zwlr_layer_surface_v1::Anchor::Right
        }
        BarPosition::Bottom => {
            zwlr_layer_surface_v1::Anchor::Bottom
                | zwlr_layer_surface_v1::Anchor::Left
                | zwlr_layer_surface_v1::Anchor::Right
        }
    };
    layer_surface.set_anchor(anchor);
    layer_surface.set_size(0, bar_height);
    layer_surface.set_exclusive_zone(bar_height as i32);
    layer_surface.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
    layer_surface.set_margin(0, 0, 0, 0);
    surface.commit();
    shell.bar = Some(LayerWindow::new(surface, layer_surface, bar_height));

    // Volume / brightness / network indicators, polled on a
    // background thread so a slow audio tool never stalls the bar.
    let indicator_rx = if config.bar_indicators {
        Some(spawn_poller())
    } else {
        eprintln!("gauge-shell: bar indicators disabled by config");
        None
    };
    let mut current_indicators = Indicators::default();

    let state_path = state_file_path();
    let mut current_state = read_state(&state_path).unwrap_or_default();
    let mut seen_launcher_toggle = current_state.launcher_toggle;
    let mut seen_overview_toggle = current_state.overview_toggle;
    let mut seen_settings_toggle = current_state.settings_toggle;
    let mut current_clock = clock_string();
    let mut last_poll = Instant::now() - Duration::from_secs(1);

    eprintln!(
        "gauge-shell: 発車標バー (height={bar_height}, position={}, theme={})",
        position.name(),
        config.theme.name()
    );

    loop {
        // Dispatch pending events, then poll the connection fd with a
        // timeout so state-file / clock changes are picked up.
        if event_queue.dispatch_pending(&mut shell).is_err() {
            break; // compositor went away
        }
        if shell.bar.as_ref().is_some_and(|bar| bar.closed) {
            break;
        }
        if shell.launcher.as_ref().is_some_and(|window| window.closed) {
            close_launcher(&mut shell);
        }
        if shell.overview.as_ref().is_some_and(|window| window.closed) {
            close_overview(&mut shell);
        }
        if shell.settings.as_ref().is_some_and(|window| window.closed) {
            close_settings(&mut shell);
        }
        if shell
            .notifications
            .as_ref()
            .is_some_and(|window| window.closed)
        {
            // Compositor closed the stack; forget it and do not
            // recreate until the store next changes (expiry of a
            // remaining card counts), so we never fight the
            // compositor in a create/close loop.
            close_notifications(&mut shell);
            shell.notification_version = shell.notification_store.lock().unwrap().version();
        }
        sync_notifications(&mut shell, &qh, bar_height, position);
        // Latest indicator snapshot, if the poller sent one.
        if let Some(rx) = &indicator_rx {
            let mut latest = None;
            while let Ok(snapshot) = rx.try_recv() {
                latest = Some(snapshot);
            }
            if let Some(snapshot) = latest
                && snapshot != current_indicators
            {
                current_indicators = snapshot;
                if let Some(bar) = &mut shell.bar {
                    bar.dirty = true;
                }
            }
        }
        connection.flush()?;

        // Launcher actions requested by input handlers.
        if shell.pending_launch {
            shell.pending_launch = false;
            let entry = shell
                .launcher_state
                .as_ref()
                .and_then(|state| state.selected_entry().cloned());
            match entry {
                Some(entry) => {
                    match crate::launcher::launch(&entry, shell.terminal.as_deref()) {
                        Ok(()) => eprintln!("gauge-shell: 発車 {}", entry.name),
                        Err(err) => eprintln!("gauge-shell: {err}"),
                    }
                    close_launcher(&mut shell);
                }
                None => {
                    // Nothing selected (no matches): stay open.
                }
            }
        }
        if shell.pending_close_launcher {
            close_launcher(&mut shell);
        }
        if shell.pending_overview_activate {
            shell.pending_overview_activate = false;
            let action = shell
                .overview_state
                .as_ref()
                .and_then(|state| state.activate());
            match action {
                Some(action) => {
                    let seq = next_command_seq(shell.command_seq);
                    let command = ShellCommand { seq, action };
                    let path = command_file_path();
                    match write_command(&path, &command) {
                        Ok(()) => {
                            shell.command_seq = seq;
                            eprintln!("gauge-shell: overview command {command:?}");
                            close_overview(&mut shell);
                        }
                        Err(err) => {
                            // Stay open so the user can retry / Esc.
                            eprintln!("gauge-shell: cannot write {}: {err}", path.display());
                        }
                    }
                }
                None => {
                    // Nothing selectable: stay open.
                }
            }
        }
        if shell.pending_close_overview {
            close_overview(&mut shell);
        }
        if shell.pending_close_settings {
            close_settings(&mut shell);
        }
        // A theme change in the 運転台 recolours the shell at once
        // (the saved value also applies on the next restart).
        if let Some(theme) = shell.pending_theme.take() {
            palette = theme.palette();
            if let Some(bar) = &mut shell.bar {
                bar.dirty = true;
            }
            shell.mark_launcher_dirty();
            shell.mark_overview_dirty();
            shell.mark_settings_dirty();
            shell.mark_notifications_dirty();
        }

        // Key auto-repeat while the launcher / overview is open.
        if (shell.launcher.is_some() || shell.overview.is_some() || shell.settings.is_some())
            && let Some((keycode, next)) = shell.repeat
            && Instant::now() >= next
        {
            if shell.launcher.is_some() {
                shell.launcher_key(keycode);
            } else if shell.settings.is_some() {
                shell.settings_key(keycode);
            } else {
                shell.overview_key(keycode);
            }
            if shell.repeat.is_some() {
                shell.repeat = Some((keycode, Instant::now() + Duration::from_millis(50)));
            }
        }

        if last_poll.elapsed() >= Duration::from_millis(200) {
            last_poll = Instant::now();
            if let Some(state) = read_state(&state_path)
                && state != current_state
            {
                let workspace_changed = state.current != current_state.current;
                let launcher_toggled = state.launcher_toggle != seen_launcher_toggle;
                let overview_toggled = state.overview_toggle != seen_overview_toggle;
                let settings_toggled = state.settings_toggle != seen_settings_toggle;
                seen_launcher_toggle = state.launcher_toggle;
                seen_overview_toggle = state.overview_toggle;
                seen_settings_toggle = state.settings_toggle;
                current_state = state;
                if let Some(bar) = &mut shell.bar {
                    bar.dirty = true;
                }
                // Opening one overlay closes the other (handled in
                // open_launcher / open_overview), so Super+D while
                // the overview is open switches straight to the
                // launcher and vice versa.
                if launcher_toggled {
                    if shell.launcher.is_some() {
                        close_launcher(&mut shell);
                    } else {
                        open_launcher(&mut shell, &qh);
                    }
                }
                if overview_toggled {
                    if shell.overview.is_some() {
                        close_overview(&mut shell);
                    } else {
                        open_overview(&mut shell, &qh, &current_state);
                    }
                }
                if settings_toggled {
                    if shell.settings.is_some() {
                        close_settings(&mut shell);
                    } else {
                        open_settings(&mut shell, &qh);
                    }
                } else if workspace_changed
                    && !launcher_toggled
                    && !overview_toggled
                    && (shell.launcher.is_some()
                        || shell.overview.is_some()
                        || shell.settings.is_some())
                {
                    // 転線 (Super+digit) while an overlay is open:
                    // close it so focus lands on the new 番線.
                    close_launcher(&mut shell);
                    close_overview(&mut shell);
                    close_settings(&mut shell);
                }
                // Live-refresh the overview (titles, windows
                // opening/closing) while it stays open.
                if shell.overview.is_some()
                    && let Some(overview_state) = &mut shell.overview_state
                {
                    overview_state.update(&current_state);
                    shell.mark_overview_dirty();
                }
            }
            let clock = clock_string();
            if clock != current_clock {
                current_clock = clock;
                if let Some(bar) = &mut shell.bar {
                    bar.dirty = true;
                }
                shell.mark_launcher_dirty();
                shell.mark_overview_dirty();
                shell.mark_settings_dirty();
            }
        }

        // Redraw dirty windows.
        if let Some(bar) = &mut shell.bar
            && bar.dirty
            && !bar.frame_pending
        {
            let pixels = draw_bar_with_indicators(
                bar.width,
                bar.height,
                &current_state,
                &current_clock,
                &current_indicators,
                &palette,
            );
            bar.present(WindowKind::Bar, &shm, &qh, &pixels);
        }
        if let Some(window) = &mut shell.launcher
            && window.dirty
            && !window.frame_pending
            && let Some(launcher_state) = &shell.launcher_state
        {
            let pixels = draw_launcher(
                window.width,
                window.height,
                launcher_state,
                shell.font.as_ref(),
                &current_clock,
                &palette,
            );
            window.present(WindowKind::Launcher, &shm, &qh, &pixels);
        }
        if let Some(window) = &mut shell.overview
            && window.dirty
            && !window.frame_pending
            && let Some(overview_state) = &shell.overview_state
        {
            let pixels = draw_overview(
                window.width,
                window.height,
                overview_state,
                shell.font.as_ref(),
                &current_clock,
                &palette,
            );
            window.present(WindowKind::Overview, &shm, &qh, &pixels);
        }
        if let Some(window) = &mut shell.settings
            && window.dirty
            && !window.frame_pending
            && let Some(settings_state) = &shell.settings_state
        {
            let pixels = draw_settings(
                window.width,
                window.height,
                settings_state,
                shell.font.as_ref(),
                &current_clock,
                &palette,
            );
            window.present(WindowKind::Settings, &shm, &qh, &pixels);
        }
        if let Some(window) = &mut shell.notifications
            && window.dirty
            && !window.frame_pending
            && !shell.notification_visible.is_empty()
        {
            let pixels = draw_notifications(
                window.width,
                window.height,
                &shell.notification_visible,
                shell.notification_queued,
                shell.font.as_ref(),
                Instant::now(),
                &palette,
            );
            window.present(WindowKind::Notifications, &shm, &qh, &pixels);
        }
        connection.flush()?;

        // Wait for events (or timeout to re-poll the state file).
        // While a key is repeating, wake up sooner.
        let timeout_ms = if shell.repeat.is_some() { 50 } else { 200 };
        let read_guard = event_queue.prepare_read();
        match read_guard {
            Some(guard) => {
                let backend = connection.backend();
                let fd = backend.poll_fd();
                let mut poll_fds = [rustix::event::PollFd::new(
                    &fd,
                    rustix::event::PollFlags::IN,
                )];
                let timeout = rustix::time::Timespec {
                    tv_sec: 0,
                    tv_nsec: timeout_ms * 1_000_000,
                };
                match rustix::event::poll(&mut poll_fds, Some(&timeout)) {
                    Ok(_) => {
                        if poll_fds[0].revents().contains(rustix::event::PollFlags::IN)
                            && guard.read().is_err()
                        {
                            break; // compositor went away
                        }
                    }
                    Err(rustix::io::Errno::INTR) => {}
                    Err(err) => return Err(format!("gauge-shell: poll failed: {err}").into()),
                }
            }
            None => {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_file::WorkspaceState;

    /// The default theme's palette; existing drawing tests pin
    /// their expectations to it (led = the pre-theme colours).
    fn led() -> Palette {
        Theme::Led.palette()
    }

    fn state(current: usize, occupied: &[bool], layout: LayoutMode) -> ShellState {
        ShellState {
            current,
            launcher_toggle: 0,
            overview_toggle: 0,
            settings_toggle: 0,
            workspaces: occupied
                .iter()
                .map(|&occupied| WorkspaceState {
                    occupied,
                    layout,
                    windows: Vec::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn layout_positions() {
        let layout = bar_layout(1280, 32, 9);
        assert_eq!(layout.scale, 3);
        // Cells start at x=8, each (6+4)*3=30 wide.
        assert_eq!(cell_x(0, 3, 9), 8);
        assert_eq!(cell_x(1, 3, 9), 38);
        assert_eq!(cell_x(9, 3, 9), 278);
        assert_eq!(layout.mode_x, 290);
        // Clock "HH:MM" = 5 chars * 6 * 3 = 90 wide, right margin 8.
        assert_eq!(layout.clock_x, 1280 - 90 - 8);
    }

    #[test]
    fn two_digit_cells_are_wider() {
        assert_eq!(cell_width(2, false), 20);
        assert_eq!(cell_width(2, true), 32);
        assert_eq!(cell_x(10, 2, 16), 8 + 10 * 32);
    }

    #[test]
    fn draw_highlights_current_and_marks_occupied() {
        let state = state(1, &[true, false, false], LayoutMode::Tiling);
        let pixels = draw_bar(640, 32, &state, "12:34", &led());
        let at = |x: u32, y: u32| pixels[(y * 640 + x) as usize];
        // Background is black.
        assert_eq!(at(0, 0), led().bg);
        // Current cell (index 1) highlight block is LED orange at its
        // top-left corner area.
        let scale = glyph_scale(32);
        let x1 = cell_x(1, scale, 3);
        assert_eq!(at(x1 + 1, 3), led().accent);
        // Occupied dot under workspace 1 (index 0): scan the dot row
        // for an LED pixel.
        let text_y = 32u32.saturating_sub(7 * scale + 4 * scale) / 2;
        let dot_y = text_y + 8 * scale;
        let row_has_led = (0..cell_width(scale, false))
            .any(|dx| at(cell_x(0, scale, 3) + dx, dot_y) == led().accent);
        assert!(row_has_led, "occupied dot missing");
        // Unoccupied workspace 3 has no dot.
        let row_has_led = (0..cell_width(scale, false))
            .any(|dx| at(cell_x(2, scale, 3) + dx, dot_y) == led().accent);
        assert!(!row_has_led, "unexpected occupied dot");
        // Clock area has LED pixels.
        let layout = bar_layout(640, 32, 3);
        let clock_has_led =
            (0..32).any(|y| (layout.clock_x..640).any(|x| at(x, y) == led().accent));
        assert!(clock_has_led);
    }

    #[test]
    fn mode_symbols_differ() {
        let draw = |mode| draw_bar(640, 32, &state(0, &[false], mode), "00:00", &led());
        let floating = draw(LayoutMode::Floating);
        let tiling = draw(LayoutMode::Tiling);
        let fullscreen = draw(LayoutMode::Fullscreen);
        assert_ne!(floating, tiling);
        assert_ne!(tiling, fullscreen);
        // Fullscreen symbol is filled: center pixel is LED.
        let layout = bar_layout(640, 32, 1);
        let scale = layout.scale;
        let text_y = 32u32.saturating_sub(7 * scale + 4 * scale) / 2;
        let center = (text_y + 3 * scale) * 640 + layout.mode_x + 3 * scale;
        assert_eq!(fullscreen[center as usize], led().accent);
        assert_eq!(floating[center as usize], led().bg);
    }

    #[test]
    fn launcher_layout_centers_panel_and_hit_tests_rows() {
        let layout = launcher_layout(1280, 720);
        assert_eq!(layout.panel_width, 680);
        assert_eq!(layout.panel_x, 300);
        assert_eq!(layout.rows_visible, LAUNCHER_MAX_ROWS);
        assert!(layout.contains(640.0, layout.panel_y as f64 + 10.0));
        assert!(!layout.contains(10.0, 10.0));
        let row0_y = layout.rows_y as f64 + 5.0;
        assert_eq!(layout.row_at(640.0, row0_y), Some(0));
        assert_eq!(
            layout.row_at(640.0, row0_y + LAUNCHER_ROW_HEIGHT as f64),
            Some(1)
        );
        assert_eq!(layout.row_at(10.0, row0_y), None);
        // Small output: fewer rows, panel still fits.
        let small = launcher_layout(800, 480);
        assert!(small.rows_visible < LAUNCHER_MAX_ROWS);
        assert!(small.panel_y + small.panel_height <= 480);
    }

    #[test]
    fn launcher_draws_panel_rows_and_selection() {
        use crate::launcher::AppEntry;
        let entries = vec![
            AppEntry {
                name: "foot".to_string(),
                comment: "terminal".to_string(),
                exec: "foot".to_string(),
                terminal: false,
                id: "foot.desktop".to_string(),
            },
            AppEntry {
                name: "xclock".to_string(),
                comment: String::new(),
                exec: "xclock".to_string(),
                terminal: false,
                id: "xclock.desktop".to_string(),
            },
        ];
        let mut state = LauncherState::new(entries);
        state.push_char('f');
        // Bitmap fallback path (no system font).
        let pixels = draw_launcher(1280, 720, &state, None, "12:34", &led());
        let at = |x: u32, y: u32| pixels[(y * 1280 + x) as usize];
        // Outside the panel: translucent dim.
        assert_eq!(at(0, 0), led().overlay);
        let layout = launcher_layout(1280, 720);
        // Panel border is LED orange; interior is black.
        assert_eq!(at(layout.panel_x, layout.panel_y), led().accent);
        // Selected row (foot, only match) is highlighted.
        assert_eq!(at(layout.panel_x + 4, layout.rows_y + 4), led().accent);
        // Optional visual check: GAUGE_RENDER_DUMP=/tmp/launcher.ppm
        // cargo test launcher_draws -- --nocapture
        if let Ok(path) = std::env::var("GAUGE_RENDER_DUMP") {
            let font = load_font();
            let mut dump_state = LauncherState::new(vec![
                AppEntry {
                    name: "foot".to_string(),
                    comment: "ターミナル".to_string(),
                    exec: "foot".to_string(),
                    terminal: false,
                    id: "foot.desktop".to_string(),
                },
                AppEntry {
                    name: "テキストエディタ".to_string(),
                    comment: "テキストファイルを編集".to_string(),
                    exec: "gedit".to_string(),
                    terminal: false,
                    id: "gedit.desktop".to_string(),
                },
                AppEntry {
                    name: "xterm".to_string(),
                    comment: "X11 terminal".to_string(),
                    exec: "xterm".to_string(),
                    terminal: false,
                    id: "xterm.desktop".to_string(),
                },
            ]);
            dump_state.push_char('t');
            dump_state.push_char('e');
            dump_state.move_selection(1);
            let pixels = draw_launcher(1280, 720, &dump_state, font.as_ref(), "18:42", &led());
            let mut ppm = b"P6\n1280 720\n255\n".to_vec();
            for pixel in &pixels {
                // Composite over black for viewing.
                let a = (pixel >> 24) & 0xFF;
                for shift in [16, 8, 0] {
                    ppm.push((((pixel >> shift) & 0xFF) * a / 255) as u8);
                }
            }
            std::fs::write(&path, ppm).unwrap();
        }
        // Empty result still draws without panicking.
        state.push_char('z');
        state.push_char('z');
        let pixels = draw_launcher(1280, 720, &state, None, "12:34", &led());
        assert_eq!(pixels.len(), 1280 * 720);
    }

    #[test]
    fn overview_layout_and_draw() {
        use crate::state_file::WindowState;
        let shell_state = ShellState {
            current: 1,
            launcher_toggle: 0,
            overview_toggle: 1,
            settings_toggle: 0,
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
                WorkspaceState {
                    occupied: true,
                    layout: LayoutMode::Tiling,
                    windows: vec![
                        WindowState {
                            id: 2,
                            title: "xterm 日本語".to_string(),
                            app_id: "XTerm".to_string(),
                            focused: true,
                        },
                        WindowState {
                            id: 3,
                            title: String::new(),
                            app_id: String::new(),
                            focused: false,
                        },
                    ],
                },
                WorkspaceState {
                    occupied: false,
                    layout: LayoutMode::Floating,
                    windows: Vec::new(),
                },
            ],
        };
        let overview = OverviewState::new(&shell_state);
        // header+1, header+2, header+empty = 7 rows; focused selected.
        assert_eq!(overview.rows.len(), 7);
        assert_eq!(overview.selected, 3);

        let layout = overview_layout(1280, 720, overview.rows.len());
        assert_eq!(layout.panel_width, 760);
        assert_eq!(layout.rows_visible, 7);
        assert!(layout.contains(640.0, layout.panel_y as f64 + 10.0));
        assert!(!layout.contains(10.0, 10.0));
        assert_eq!(layout.row_at(640.0, layout.rows_y as f64 + 5.0), Some(0));
        assert_eq!(
            layout.row_at(
                640.0,
                layout.rows_y as f64 + OVERVIEW_ROW_HEIGHT as f64 + 5.0
            ),
            Some(1)
        );
        assert_eq!(layout.row_at(10.0, layout.rows_y as f64 + 5.0), None);
        // Small output: fewer rows visible, panel still fits.
        let small = overview_layout(800, 480, 18);
        assert!(small.rows_visible < 18);
        assert!(small.panel_y + small.panel_height <= 480);

        // Bitmap fallback path (no system font).
        let pixels = draw_overview(1280, 720, &overview, None, "12:34", &led());
        let at = |x: u32, y: u32| pixels[(y * 1280 + x) as usize];
        assert_eq!(at(0, 0), led().overlay);
        assert_eq!(at(layout.panel_x, layout.panel_y), led().accent);
        // Selected row (index 3, xterm) is highlighted.
        let selected_y = layout.rows_y + 3 * OVERVIEW_ROW_HEIGHT;
        assert_eq!(at(layout.panel_x + 4, selected_y + 4), led().accent);
        // Header row (index 0) has the dark strip.
        assert_eq!(at(layout.panel_x + 4, layout.rows_y + 4), led().on_accent);
        // Optional visual check: GAUGE_RENDER_DUMP_OVERVIEW=/tmp/overview.ppm
        // cargo test overview_layout_and_draw -- --nocapture
        if let Ok(path) = std::env::var("GAUGE_RENDER_DUMP_OVERVIEW") {
            let font = load_font();
            let pixels = draw_overview(1280, 720, &overview, font.as_ref(), "18:42", &led());
            let mut ppm = b"P6\n1280 720\n255\n".to_vec();
            for pixel in &pixels {
                let a = (pixel >> 24) & 0xFF;
                for shift in [16, 8, 0] {
                    ppm.push((((pixel >> shift) & 0xFF) * a / 255) as u8);
                }
            }
            std::fs::write(&path, ppm).unwrap();
        }
    }

    #[test]
    fn settings_layout_and_draw() {
        let mut settings = SettingsState::new(Config::default());
        let layout = settings_layout(1280, 720, SETTING_ITEMS.len());
        assert_eq!(layout.panel_width, 760);
        assert!(layout.rows_visible < SETTING_ITEMS.len());
        assert!(layout.contains(640.0, layout.panel_y as f64 + 10.0));
        assert!(!layout.contains(10.0, 10.0));
        assert_eq!(layout.row_at(640.0, layout.rows_y as f64 + 5.0), Some(0));
        assert!(layout.in_value_area((layout.panel_x + layout.panel_width - 10) as f64));
        assert!(!layout.in_value_area((layout.panel_x + 10) as f64));

        let pixels = draw_settings(1280, 720, &settings, None, "12:34", &led());
        assert_eq!(pixels.len(), 1280 * 720);
        // Selected row is filled with the accent colour.
        let row_y = layout.rows_y as usize + 2;
        assert_eq!(pixels[row_y * 1280 + 640], led().accent);
        // A bright theme recolours the panel background.
        settings.config.theme = Theme::Tokkyu;
        let palette = Theme::Tokkyu.palette();
        let pixels = draw_settings(1280, 720, &settings, None, "12:34", &palette);
        let panel_y = layout.panel_y as usize + 4;
        assert_eq!(
            pixels[panel_y * 1280 + layout.panel_x as usize + 4],
            palette.bg
        );
    }

    #[test]
    fn wrap_text_wraps_caps_and_keeps_newlines() {
        // Bitmap fallback: 15px -> scale 2 -> 12px per char cell.
        let lines = wrap_text(None, "ABCDEFGHIJ", 15.0, 60, 4);
        assert_eq!(lines, vec!["ABCDE", "FGHIJ"]);
        // Explicit newlines are kept.
        let lines = wrap_text(None, "AB\nCD", 15.0, 600, 4);
        assert_eq!(lines, vec!["AB", "CD"]);
        // Over the line cap: truncated with an ellipsis.
        let lines = wrap_text(None, "ABCDEFGHIJKLMNOP", 15.0, 60, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'), "last line: {:?}", lines[1]);
        // Empty text is one empty line (summary may be empty).
        assert_eq!(wrap_text(None, "", 15.0, 60, 2), vec![""]);
    }

    fn dummy_notifications(now: Instant) -> Vec<Notification> {
        vec![
            Notification {
                id: 1,
                app_name: "notify-send".to_string(),
                summary: "まもなく発車します".to_string(),
                body: "3番線から特急「がうじ」号が発車します。駆け込み乗車はおやめください。"
                    .to_string(),
                urgency: Urgency::Normal,
                timeout: Some(Duration::from_secs(5)),
                deadline: Some(now + Duration::from_secs(3)),
            },
            Notification {
                id: 2,
                app_name: "gauge-system".to_string(),
                summary: "緊急停止".to_string(),
                body: "安全確認のため運転を見合わせています。".to_string(),
                urgency: Urgency::Critical,
                timeout: None,
                deadline: None,
            },
            Notification {
                id: 3,
                app_name: "mail".to_string(),
                summary: "新着メール 1件".to_string(),
                body: String::new(),
                urgency: Urgency::Low,
                timeout: Some(Duration::from_secs(5)),
                deadline: Some(now + Duration::from_secs(5)),
            },
        ]
    }

    #[test]
    fn notifications_layout_and_draw() {
        let now = Instant::now();
        let notifications = dummy_notifications(now);
        let layout = notification_layout(&notifications, 2, None, NOTIFICATION_WIDTH);
        assert_eq!(layout.cards.len(), 3);
        // Cards stack with gaps; total includes the queued strip.
        assert_eq!(layout.cards[0].0, 0);
        assert_eq!(layout.cards[1].0, layout.cards[0].1 + NOTIF_CARD_GAP);
        let last_end = layout.cards[2].0 + layout.cards[2].1;
        assert_eq!(
            layout.total_height,
            last_end + NOTIF_CARD_GAP + NOTIF_QUEUED_HEIGHT
        );
        // Hit-testing: inside first card, in the gap, in second.
        assert_eq!(layout.card_at(5.0), Some(0));
        assert_eq!(layout.card_at(layout.cards[0].1 as f64 + 2.0), None);
        assert_eq!(layout.card_at(layout.cards[1].0 as f64 + 5.0), Some(1));
        assert_eq!(layout.card_at(-1.0), None);

        // Bitmap fallback path (no system font).
        let pixels = draw_notifications(
            NOTIFICATION_WIDTH,
            layout.total_height,
            &notifications,
            2,
            None,
            now,
            &led(),
        );
        let at = |x: u32, y: u32| pixels[(y * NOTIFICATION_WIDTH + x) as usize];
        // Borders carry the urgency colour.
        assert_eq!(at(0, 0), led().accent);
        assert_eq!(at(0, layout.cards[1].0), led().alert);
        assert_eq!(at(0, layout.cards[2].0), led().dim);
        // The gap between cards is transparent (clicks pass through).
        assert_eq!(at(100, layout.cards[0].1 + 2), 0x0000_0000);
        // Queued strip is drawn.
        assert_eq!(at(0, layout.total_height - NOTIF_QUEUED_HEIGHT), led().dim);

        // Optional visual check:
        // GAUGE_RENDER_DUMP_NOTIFICATIONS=/tmp/notifications.ppm
        // cargo test notifications_layout_and_draw -- --nocapture
        // Composes a 1280x720 scene: bar on top, card stack at the
        // top-right below it, as the shell would place it.
        if let Ok(path) = std::env::var("GAUGE_RENDER_DUMP_NOTIFICATIONS") {
            let font = load_font();
            let (scene_w, scene_h) = (1280u32, 720u32);
            let mut scene = vec![0xFF2A_3138u32; (scene_w * scene_h) as usize];
            // A dummy window behind the cards.
            for y in 120..620 {
                for x in 80..980 {
                    scene[(y * scene_w + x) as usize] = 0xFF14_181D;
                }
            }
            let bar_state = state(0, &[true, false, true], LayoutMode::Floating);
            let bar = draw_bar(scene_w, 32, &bar_state, "18:52", &led());
            scene[..(scene_w * 32) as usize].copy_from_slice(&bar);
            let stack_layout =
                notification_layout(&notifications, 2, font.as_ref(), NOTIFICATION_WIDTH);
            let stack = draw_notifications(
                NOTIFICATION_WIDTH,
                stack_layout.total_height,
                &notifications,
                2,
                font.as_ref(),
                now,
                &led(),
            );
            let (origin_x, origin_y) = (scene_w - 12 - NOTIFICATION_WIDTH, 32 + 10);
            for y in 0..stack_layout.total_height {
                for x in 0..NOTIFICATION_WIDTH {
                    let pixel = stack[(y * NOTIFICATION_WIDTH + x) as usize];
                    if pixel >> 24 != 0 {
                        scene[((origin_y + y) * scene_w + origin_x + x) as usize] = pixel;
                    }
                }
            }
            let mut ppm = format!("P6\n{scene_w} {scene_h}\n255\n").into_bytes();
            for pixel in &scene {
                for shift in [16, 8, 0] {
                    ppm.push(((pixel >> shift) & 0xFF) as u8);
                }
            }
            std::fs::write(&path, ppm).unwrap();
        }
    }

    #[test]
    fn keycode_mapping() {
        assert_eq!(keycode_to_char(33, false), Some('f'));
        assert_eq!(keycode_to_char(33, true), Some('F'));
        assert_eq!(keycode_to_char(2, true), Some('!'));
        assert_eq!(keycode_to_char(57, false), Some(' '));
        assert_eq!(keycode_to_char(1, false), None); // Esc
        assert_eq!(keycode_to_char(103, false), None); // Up
    }

    #[test]
    fn draw_bar_shows_indicators_left_of_clock() {
        use crate::indicators::{Network, Volume};
        let state = state(0, &[true, false, false], LayoutMode::Floating);
        let indicators = Indicators {
            volume: Some(Volume {
                percent: 65,
                muted: false,
            }),
            brightness: Some(80),
            network: Some(Network {
                iface: "enp1s0".into(),
                up: true,
                ip: Some("192.168.122.26".into()),
            }),
        };
        let with = draw_bar_with_indicators(1280, 32, &state, "12:34", &indicators, &led());
        let without = draw_bar(1280, 32, &state, "12:34", &led());
        assert_ne!(with, without);
        let layout = bar_layout(1280, 32, 3);
        let at = |pixels: &[u32], x: u32, y: u32| pixels[(y * 1280 + x) as usize];
        // Indicator area (left of the clock) has LED pixels only
        // in the indicator version; clock area is unchanged.
        let indicator_led = (0..32)
            .any(|y| (layout.mode_x + 40..layout.clock_x).any(|x| at(&with, x, y) == led().accent));
        assert!(indicator_led);
        for y in 0..32 {
            for x in layout.clock_x..1280 {
                assert_eq!(at(&with, x, y), at(&without, x, y));
            }
        }
        // Narrow bar: indicators shrink/drop, never panic or
        // paint over the 番線 cells (first cell highlight intact).
        let narrow = draw_bar_with_indicators(320, 32, &state, "12:34", &indicators, &led());
        assert_eq!(narrow.len(), 320 * 32);
        // Optional visual check:
        // GAUGE_RENDER_DUMP_INDICATORS=/tmp/indicators.ppm cargo test
        //   draw_bar_shows_indicators -- --nocapture
        if let Ok(path) = std::env::var("GAUGE_RENDER_DUMP_INDICATORS") {
            let scene_w = 1280u32;
            let scene_h = 96u32;
            let mut scene = vec![0xFF2A_3138u32; (scene_w * scene_h) as usize];
            scene[..(scene_w * 32) as usize].copy_from_slice(&with);
            // Second row: muted / disconnected (dim) variant.
            let dim = Indicators {
                volume: Some(Volume {
                    percent: 40,
                    muted: true,
                }),
                brightness: None,
                network: Some(Network {
                    iface: "wlan0".into(),
                    up: false,
                    ip: None,
                }),
            };
            let dim_bar = draw_bar_with_indicators(1280, 32, &state, "12:34", &dim, &led());
            scene[(scene_w * 40) as usize..(scene_w * 72) as usize].copy_from_slice(&dim_bar);
            let mut ppm = format!("P6\n{scene_w} {scene_h}\n255\n").into_bytes();
            for pixel in &scene {
                for shift in [16, 8, 0] {
                    ppm.push(((pixel >> shift) & 0xFF) as u8);
                }
            }
            std::fs::write(&path, ppm).unwrap();
        }
    }

    #[test]
    fn theme_palettes_distinct_and_led_matches_legacy_colours() {
        // led must reproduce the pre-theme hard-coded colours
        // exactly, so the default look does not change.
        assert_eq!(
            led(),
            Palette {
                bg: 0xFF00_0000,
                accent: 0xFFFF_8000,
                dim: 0xFF7A_3D00,
                on_accent: 0xFF1A_0D00,
                text: 0xFFFF_C98A,
                alert: 0xFFFF_4040,
                alert_text: 0xFFFF_FFFF,
                critical_bg: 0xFF1A_0505,
                overlay: 0x9900_0000,
                summary_low: 0xFFCC_7000,
            }
        );
        // Every theme has its own background and accent (no two
        // liveries accidentally share the colours that carry the
        // look), and everything but the overlay is opaque.
        let themes = [
            Theme::Led,
            Theme::Tokkyu,
            Theme::Kamotsu,
            Theme::Sl,
            Theme::Shinkansen,
            Theme::Christmas,
            Theme::Shogatsu,
        ];
        for (i, theme) in themes.iter().enumerate() {
            let palette = theme.palette();
            for other in &themes[i + 1..] {
                let other = other.palette();
                assert_ne!(palette.bg, other.bg, "{theme:?} vs {other:?} bg");
                assert_ne!(
                    palette.accent, other.accent,
                    "{theme:?} vs {other:?} accent"
                );
            }
            for colour in [
                palette.bg,
                palette.accent,
                palette.dim,
                palette.on_accent,
                palette.text,
                palette.alert,
                palette.alert_text,
                palette.critical_bg,
                palette.summary_low,
            ] {
                assert_eq!(colour >> 24, 0xFF, "{theme:?} {colour:#010x}");
            }
            assert_eq!(palette.overlay >> 24, 0x99, "{theme:?} overlay");
        }
    }

    #[test]
    fn draw_bar_uses_theme_palette() {
        // A non-default theme recolours the bar: background and
        // the current-番線 highlight take the palette colours.
        let palette = Theme::Tokkyu.palette();
        let state = state(1, &[true, false, false], LayoutMode::Tiling);
        let pixels = draw_bar(640, 32, &state, "12:34", &palette);
        let at = |x: u32, y: u32| pixels[(y * 640 + x) as usize];
        assert_eq!(at(0, 0), palette.bg);
        assert_eq!(at(0, 0), 0xFFF3_E5C3);
        let scale = glyph_scale(32);
        let x1 = cell_x(1, scale, 3);
        assert_eq!(at(x1 + 1, 3), palette.accent);
        assert_eq!(at(x1 + 1, 3), 0xFFC7_3E2C);
        // No led colours leak into a tokkyu bar.
        assert!(!pixels.contains(&led().bg));
        assert!(!pixels.contains(&led().accent));
        // The same state in led is the old black/orange bar.
        let led_pixels = draw_bar(640, 32, &state, "12:34", &led());
        assert_ne!(pixels, led_pixels);
        assert_eq!(led_pixels[0], led().bg);
    }

    #[test]
    fn glyphs_exist_for_clock() {
        for ch in "0123456789:%".chars() {
            assert!(glyph(ch).is_some(), "missing glyph {ch}");
        }
    }
}
