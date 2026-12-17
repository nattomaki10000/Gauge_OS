//! The Gauge OS shell: minimal 発車標 (departure-board) bar.
//!
//! Runs as a separate process (`gauge-comp shell`, spawned by the
//! compositor) so a shell crash never takes windows down. It is a
//! plain wlr-layer-shell client: anchored to the top (or bottom)
//! edge, exclusive zone = bar height, keyboard interactivity `none`
//! (never steals focus).
//!
//! Display: 番線 numbers 1..N (current highlighted, occupied marked
//! with a dot), the current 番線's layout mode as a symbol
//! (□ floating / 田 tiling / ■ fullscreen), and a HH:MM clock.
//! Black background, LED orange foreground, drawn with a built-in
//! bitmap font so no font files are needed.
//!
//! State comes from the compositor via
//! `$XDG_RUNTIME_DIR/gauge/state.json` (see `crate::state_file`),
//! polled a few times a second. This is a stopgap until a real
//! shell protocol exists.

use std::{
    io::Write,
    os::unix::io::AsFd,
    time::{Duration, Instant},
};

use smithay::reexports::rustix;
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_output, wl_registry, wl_shm, wl_shm_pool,
        wl_surface,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

use crate::{
    config::{BarPosition, Config, LayoutMode},
    state_file::{ShellState, read_state, state_file_path},
};

// ---------------------------------------------------------------------
// Drawing (pure, unit-tested)
// ---------------------------------------------------------------------

/// LED orange on black, departure-board style. ARGB8888 values.
pub const COLOR_BG: u32 = 0xFF00_0000;
pub const COLOR_LED: u32 = 0xFFFF_8000;
pub const COLOR_DIM: u32 = 0xFF7A_3D00;
pub const COLOR_DARK: u32 = 0xFF1A_0D00;

/// 5x7 bitmap glyphs for digits and colon. Rows top to bottom,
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
    fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![COLOR_BG; (width * height) as usize],
        }
    }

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

/// Render the bar into an ARGB8888 pixel buffer (row-major).
pub fn draw_bar(width: u32, height: u32, state: &ShellState, clock: &str) -> Vec<u32> {
    let mut canvas = Canvas::new(width, height);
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
            canvas.fill_rect(x, 2, cell_w, height - 4, COLOR_LED);
        }
        let color = if is_current {
            COLOR_DARK
        } else if ws.occupied {
            COLOR_LED
        } else {
            COLOR_DIM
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
                if is_current { COLOR_DARK } else { COLOR_LED },
            );
        }
    }

    // Layout-mode symbol for the current 番線.
    let mode = state
        .workspaces
        .get(state.current)
        .map(|ws| ws.layout)
        .unwrap_or(LayoutMode::Floating);
    draw_mode_symbol(&mut canvas, layout.mode_x, text_y, scale, mode);

    // Clock, right-aligned.
    canvas.draw_text(layout.clock_x, text_y, scale, clock, COLOR_LED);

    canvas.pixels
}

fn draw_mode_symbol(canvas: &mut Canvas, x: u32, y: u32, scale: u32, mode: LayoutMode) {
    let size = 7 * scale;
    match mode {
        LayoutMode::Floating => {
            // □ hollow square
            canvas.fill_rect(x, y, size, scale, COLOR_LED);
            canvas.fill_rect(x, y + size - scale, size, scale, COLOR_LED);
            canvas.fill_rect(x, y, scale, size, COLOR_LED);
            canvas.fill_rect(x + size - scale, y, scale, size, COLOR_LED);
        }
        LayoutMode::Tiling => {
            // 田 2x2 grid
            let half = size / 2;
            canvas.fill_rect(x, y, size, scale, COLOR_LED);
            canvas.fill_rect(x, y + size - scale, size, scale, COLOR_LED);
            canvas.fill_rect(x, y + half, size, scale, COLOR_LED);
            canvas.fill_rect(x, y, scale, size, COLOR_LED);
            canvas.fill_rect(x + size - scale, y, scale, size, COLOR_LED);
            canvas.fill_rect(x + half, y, scale, size, COLOR_LED);
        }
        LayoutMode::Fullscreen => {
            // ■ filled square
            canvas.fill_rect(x, y, size, size, COLOR_LED);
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
// Wayland client
// ---------------------------------------------------------------------

struct BufferSlot {
    buffer: Option<wl_buffer::WlBuffer>,
    busy: bool,
    width: u32,
    height: u32,
}

struct Shell {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    surface: Option<wl_surface::WlSurface>,
    layer_surface: Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1>,
    width: u32,
    height: u32,
    configured: bool,
    closed: bool,
    frame_pending: bool,
    buffers: [BufferSlot; 2],
    /// Temp files backing the shm pools (one per buffer slot, so
    /// rewriting one never disturbs a buffer the compositor is
    /// still reading).
    backing: [Option<std::fs::File>; 2],
}

impl Shell {
    fn new() -> Self {
        Self {
            compositor: None,
            shm: None,
            layer_shell: None,
            surface: None,
            layer_surface: None,
            width: 0,
            height: 0,
            configured: false,
            closed: false,
            frame_pending: false,
            buffers: [
                BufferSlot {
                    buffer: None,
                    busy: false,
                    width: 0,
                    height: 0,
                },
                BufferSlot {
                    buffer: None,
                    busy: false,
                    width: 0,
                    height: 0,
                },
            ],
            backing: [None, None],
        }
    }

    fn draw(&mut self, qh: &QueueHandle<Self>, state: &ShellState, clock: &str) {
        if !self.configured || self.width == 0 || self.height == 0 {
            return;
        }
        let (width, height) = (self.width, self.height);
        let pixels = draw_bar(width, height, state, clock);

        // Pick a free buffer slot.
        let Some(slot_index) = self.buffers.iter().position(|slot| !slot.busy) else {
            return; // both busy; next frame callback will retry
        };

        // (Re)write the backing file and (re)create the buffer if the
        // size changed.
        let stride = width * 4;
        let size = (stride * height) as usize;
        let mut bytes = Vec::with_capacity(size);
        for pixel in &pixels {
            bytes.extend_from_slice(&pixel.to_le_bytes());
        }
        if self.backing[slot_index].is_none() {
            let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
            let path = format!("{dir}/gauge-bar-{}-{slot_index}.shm", std::process::id());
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
            let Some(shm) = &self.shm else { return };
            let pool = shm.create_pool(file.as_fd(), size as i32, qh, ());
            let buffer = pool.create_buffer(
                0,
                width as i32,
                height as i32,
                stride as i32,
                wl_shm::Format::Argb8888,
                qh,
                slot_index,
            );
            pool.destroy();
            slot.buffer = Some(buffer);
            slot.width = width;
            slot.height = height;
        }
        slot.busy = true;
        let buffer = slot.buffer.clone().unwrap();

        let surface = self.surface.as_ref().unwrap();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, width as i32, height as i32);
        surface.frame(qh, ());
        self.frame_pending = true;
        surface.commit();
    }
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
                _ => {}
            }
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for Shell {
    fn event(
        state: &mut Self,
        layer_surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                if width > 0 {
                    state.width = width;
                }
                if height > 0 {
                    state.height = height;
                }
                state.configured = true;
                layer_surface.ack_configure(serial);
            }
            zwlr_layer_surface_v1::Event::Closed => {
                state.closed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, usize> for Shell {
    fn event(
        state: &mut Self,
        _buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        slot_index: &usize,
        _: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event
            && let Some(slot) = state.buffers.get_mut(*slot_index)
        {
            slot.busy = false;
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Shell {
    fn event(
        state: &mut Self,
        _callback: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.frame_pending = false;
        }
    }
}

delegate_noop!(Shell: ignore wl_compositor::WlCompositor);
delegate_noop!(Shell: ignore wl_shm::WlShm);
delegate_noop!(Shell: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Shell: ignore wl_surface::WlSurface);
delegate_noop!(Shell: ignore wl_output::WlOutput);
delegate_noop!(Shell: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);

/// Entry point for `gauge-comp shell`.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::load();
    let bar_height = config.bar_height;
    let position = config.bar_position;

    let connection = Connection::connect_to_env()
        .map_err(|e| format!("gauge-shell: cannot connect to compositor: {e}"))?;
    let mut event_queue: EventQueue<Shell> = connection.new_event_queue();
    let qh = event_queue.handle();
    let display = connection.display();
    display.get_registry(&qh, ());

    let mut shell = Shell::new();
    // Roundtrip to collect globals.
    event_queue.roundtrip(&mut shell)?;

    let compositor = shell
        .compositor
        .clone()
        .ok_or("gauge-shell: no wl_compositor global")?;
    let layer_shell = shell
        .layer_shell
        .clone()
        .ok_or("gauge-shell: compositor has no zwlr_layer_shell_v1")?;
    if shell.shm.is_none() {
        return Err("gauge-shell: no wl_shm global".into());
    }

    let surface = compositor.create_surface(&qh, ());
    let layer_surface = layer_shell.get_layer_surface(
        &surface,
        None,
        zwlr_layer_shell_v1::Layer::Top,
        "gauge-bar".to_string(),
        &qh,
        (),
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

    shell.surface = Some(surface);
    shell.layer_surface = Some(layer_surface);
    shell.height = bar_height;

    let state_path = state_file_path();
    let mut current_state = read_state(&state_path).unwrap_or_default();
    let mut current_clock = clock_string();
    let mut dirty = true;
    let mut last_poll = Instant::now() - Duration::from_secs(1);

    eprintln!(
        "gauge-shell: 発車標バー (height={bar_height}, position={})",
        position.name()
    );

    loop {
        // Dispatch pending events, then poll the connection fd with a
        // timeout so state-file / clock changes are picked up.
        if event_queue.dispatch_pending(&mut shell).is_err() {
            break; // compositor went away
        }
        if shell.closed {
            break;
        }
        connection.flush()?;

        if last_poll.elapsed() >= Duration::from_millis(200) {
            last_poll = Instant::now();
            if let Some(state) = read_state(&state_path)
                && state != current_state
            {
                current_state = state;
                dirty = true;
            }
            let clock = clock_string();
            if clock != current_clock {
                current_clock = clock;
                dirty = true;
            }
        }

        if dirty && !shell.frame_pending {
            shell.draw(&qh, &current_state, &current_clock);
            dirty = false;
            connection.flush()?;
        }

        // Wait for events (or timeout to re-poll the state file).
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
                    tv_nsec: 200_000_000,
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

    fn state(current: usize, occupied: &[bool], layout: LayoutMode) -> ShellState {
        ShellState {
            current,
            workspaces: occupied
                .iter()
                .map(|&occupied| WorkspaceState { occupied, layout })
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
        let pixels = draw_bar(640, 32, &state, "12:34");
        let at = |x: u32, y: u32| pixels[(y * 640 + x) as usize];
        // Background is black.
        assert_eq!(at(0, 0), COLOR_BG);
        // Current cell (index 1) highlight block is LED orange at its
        // top-left corner area.
        let scale = glyph_scale(32);
        let x1 = cell_x(1, scale, 3);
        assert_eq!(at(x1 + 1, 3), COLOR_LED);
        // Occupied dot under workspace 1 (index 0): scan the dot row
        // for an LED pixel.
        let text_y = 32u32.saturating_sub(7 * scale + 4 * scale) / 2;
        let dot_y = text_y + 8 * scale;
        let row_has_led = (0..cell_width(scale, false))
            .any(|dx| at(cell_x(0, scale, 3) + dx, dot_y) == COLOR_LED);
        assert!(row_has_led, "occupied dot missing");
        // Unoccupied workspace 3 has no dot.
        let row_has_led = (0..cell_width(scale, false))
            .any(|dx| at(cell_x(2, scale, 3) + dx, dot_y) == COLOR_LED);
        assert!(!row_has_led, "unexpected occupied dot");
        // Clock area has LED pixels.
        let layout = bar_layout(640, 32, 3);
        let clock_has_led = (0..32).any(|y| (layout.clock_x..640).any(|x| at(x, y) == COLOR_LED));
        assert!(clock_has_led);
    }

    #[test]
    fn mode_symbols_differ() {
        let draw = |mode| draw_bar(640, 32, &state(0, &[false], mode), "00:00");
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
        assert_eq!(fullscreen[center as usize], COLOR_LED);
        assert_eq!(floating[center as usize], COLOR_BG);
    }

    #[test]
    fn glyphs_exist_for_clock() {
        for ch in "0123456789:".chars() {
            assert!(glyph(ch).is_some(), "missing glyph {ch}");
        }
    }
}
