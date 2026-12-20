//! Screenshots: built-in capture (PrintScreen / Super+Shift+S) and
//! the frame source for wlr-screencopy clients (grim etc., see
//! `crate::handlers::screencopy`).
//!
//! Both paths share one capture: the current workspace （番線） —
//! windows plus layer-shell surfaces (発車標バー, launcher overlay) —
//! is rendered into an offscreen GLES texture and read back. The
//! cursor is *not* included (on the winit backend it belongs to the
//! host session anyway; keeping both backends identical is simpler
//! and matches most screenshot tools' default).
//!
//! Requests are queued on the compositor state
//! (`pending_screenshot`, `screencopy_queue`) and fulfilled by
//! whichever backend is running, once per frame, because only the
//! backend owns the renderer. Both backends render continuously
//! (winit redraw loop; udev vblank-paced timer), so a queued request
//! is served on the next frame.

use std::path::{Path, PathBuf};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen, damage::OutputDamageTracker,
            element::surface::WaylandSurfaceRenderElement, gles::GlesRenderer,
        },
    },
    desktop::{Space, Window, space::render_output},
    output::Output,
    utils::{Rectangle, Transform},
};

use crate::Compositor;

/// One captured frame: top-down RGBA8, `width * height * 4` bytes.
pub struct Capture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Capture {
    /// Crop `region` (x, y, width, height; must already be clamped
    /// to the capture) and convert to the byte order of wl_shm
    /// Xrgb8888/Argb8888 (B, G, R, X/A per pixel), rows packed with
    /// stride `width * 4`.
    pub fn region_bgra(&self, region: (u32, u32, u32, u32)) -> Vec<u8> {
        let (x, y, w, h) = region;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h {
            let src_row = ((y + row) * self.width + x) as usize * 4;
            for col in 0..w as usize {
                let px = &self.rgba[src_row + col * 4..src_row + col * 4 + 4];
                out.extend_from_slice(&[px[2], px[1], px[0], 0xff]);
            }
        }
        out
    }
}

/// Clamp a requested region (logical/output coordinates, may be
/// negative or oversized) to the output extents. `None` when the
/// region does not overlap the output at all.
pub fn clamp_region(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    output_width: u32,
    output_height: u32,
) -> Option<(u32, u32, u32, u32)> {
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + width).min(output_width as i32);
    let y1 = (y + height).min(output_height as i32);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// Render the scene into an offscreen texture and read it back.
///
/// The damage tracker is static with `Transform::Normal` (not the
/// output's own transform — the winit output is Flipped180 to
/// compensate for host presentation), so the texture holds the scene
/// in logical orientation. Smithay's GLES projection already flips
/// Y when rendering, so the `glReadPixels` readback comes back
/// top-down as-is; flipping rows again produced upside-down PNGs
/// (VM-verified 2026-12-20).
pub fn capture_output(
    renderer: &mut GlesRenderer,
    output: &Output,
    space: &Space<Window>,
) -> Result<Capture, String> {
    let mode = output
        .current_mode()
        .ok_or_else(|| "output has no current mode".to_string())?;
    let size = mode.size;
    if size.w <= 0 || size.h <= 0 {
        return Err(format!("output size is empty: {}x{}", size.w, size.h));
    }
    let scale = output.current_scale().fractional_scale();

    let mut offscreen = Offscreen::<smithay::backend::renderer::gles::GlesTexture>::create_buffer(
        renderer,
        Fourcc::Abgr8888,
        (size.w, size.h).into(),
    )
    .map_err(|err| format!("could not create offscreen buffer: {err}"))?;
    let mut framebuffer = renderer
        .bind(&mut offscreen)
        .map_err(|err| format!("could not bind offscreen buffer: {err}"))?;

    let mut damage_tracker = OutputDamageTracker::new(size, scale, Transform::Normal);
    render_output::<_, WaylandSurfaceRenderElement<GlesRenderer>, _, _>(
        output,
        renderer,
        &mut framebuffer,
        1.0,
        0,
        [space],
        &[],
        &mut damage_tracker,
        [0.1, 0.1, 0.1, 1.0],
    )
    .map_err(|err| format!("offscreen render failed: {err:?}"))?;

    let mapping = renderer
        .copy_framebuffer(
            &framebuffer,
            Rectangle::from_size((size.w, size.h).into()),
            Fourcc::Abgr8888,
        )
        .map_err(|err| format!("framebuffer readback failed: {err}"))?;
    let bytes = renderer
        .map_texture(&mapping)
        .map_err(|err| format!("could not map readback: {err}"))?;

    Ok(Capture {
        width: size.w as u32,
        height: size.h as u32,
        rgba: packed_rgba(bytes, size.w as u32, size.h as u32),
    })
}

/// Copy the readback into packed top-down RGBA, preserving row
/// order (see `capture_output`: the readback is already top-down).
fn packed_rgba(bytes: &[u8], width: u32, height: u32) -> Vec<u8> {
    let stride = width as usize * 4;
    let mut out = Vec::with_capacity(stride * height as usize);
    for row in 0..height as usize {
        let start = row * stride;
        // A short readback should not happen; pad defensively rather
        // than panic inside the compositor.
        match bytes.get(start..start + stride) {
            Some(slice) => out.extend_from_slice(slice),
            None => out.resize(out.len() + stride, 0),
        }
    }
    out
}

/// Resolve the screenshot directory: configured value (leading `~/`
/// expanded) or `~/Pictures`.
pub fn screenshot_dir(configured: Option<&str>, home: Option<&Path>) -> PathBuf {
    match configured {
        Some(dir) if !dir.is_empty() => {
            if let Some(rest) = dir.strip_prefix("~/") {
                match home {
                    Some(home) => home.join(rest),
                    None => PathBuf::from(rest),
                }
            } else if dir == "~" {
                home.map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from(dir))
            } else {
                PathBuf::from(dir)
            }
        }
        _ => match home {
            Some(home) => home.join("Pictures"),
            None => PathBuf::from("Pictures"),
        },
    }
}

/// `gauge-YYYYMMDD-HHMMSS.png` from broken-down local time fields.
fn filename_for(year: i32, month: i32, day: i32, hour: i32, min: i32, sec: i32) -> String {
    format!("gauge-{year:04}{month:02}{day:02}-{hour:02}{min:02}{sec:02}.png")
}

fn timestamp_filename() -> String {
    // SAFETY: localtime_r with a valid tm buffer; same pattern as
    // the shell clock in shell.rs.
    unsafe {
        let mut time: libc::time_t = 0;
        libc::time(&mut time);
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&time, &mut tm).is_null() {
            return "gauge-screenshot.png".to_string();
        }
        filename_for(
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
        )
    }
}

/// Save a capture as PNG under the screenshot directory (created if
/// needed). Same-second captures get `-1`, `-2`, ... suffixes
/// instead of overwriting.
pub fn save_png(capture: &Capture, configured_dir: Option<&str>) -> std::io::Result<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dir = screenshot_dir(configured_dir, home.as_deref());
    std::fs::create_dir_all(&dir)?;

    let base = timestamp_filename();
    let stem = base.trim_end_matches(".png");
    for attempt in 0..1000 {
        let name = if attempt == 0 {
            base.clone()
        } else {
            format!("{stem}-{attempt}.png")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                write_png(file, capture)?;
                return Ok(path);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::other(
        "could not find a free screenshot filename",
    ))
}

fn write_png(file: std::fs::File, capture: &Capture) -> std::io::Result<()> {
    let mut encoder = png::Encoder::new(file, capture.width, capture.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|err| std::io::Error::other(err.to_string()))?;
    writer
        .write_image_data(&capture.rgba)
        .map_err(|err| std::io::Error::other(err.to_string()))?;
    writer
        .finish()
        .map_err(|err| std::io::Error::other(err.to_string()))
}

impl Compositor {
    /// PrintScreen / Super+Shift+S: queue a full-output screenshot.
    /// Fulfilled by the backend on its next frame
    /// ([`Compositor::process_captures`]).
    pub fn request_screenshot(&mut self) {
        if self.is_locked() {
            // 入庫中は撮影しない（キー自体も input 側で止まるが、
            // 二重に守る）。
            eprintln!("gauge-comp: 入庫中のためスクリーンショットを拒否しました");
            return;
        }
        self.pending_screenshot = true;
        eprintln!("gauge-comp: screenshot requested");
    }

    /// Fulfill queued screenshot / screencopy requests with one
    /// capture. Called by both backends once per frame; a no-op
    /// when nothing is queued.
    pub fn process_captures(&mut self, renderer: &mut GlesRenderer, output: &Output) {
        if !self.pending_screenshot && self.screencopy_queue.is_empty() {
            return;
        }
        if self.is_locked() {
            // 入庫中は screencopy (grim 等) にも画面を渡さない。
            // 隠れたセッションはもちろん、ロック画面自体も渡さない。
            self.pending_screenshot = false;
            for pending in std::mem::take(&mut self.screencopy_queue) {
                pending.fail();
            }
            eprintln!("gauge-comp: 入庫中のため画面キャプチャを拒否しました");
            return;
        }
        let screenshot = std::mem::take(&mut self.pending_screenshot);
        let screencopy = std::mem::take(&mut self.screencopy_queue);

        let capture = match capture_output(renderer, output, self.space()) {
            Ok(capture) => capture,
            Err(err) => {
                eprintln!("gauge-comp: screenshot failed: {err}");
                for pending in screencopy {
                    pending.fail();
                }
                return;
            }
        };

        if screenshot {
            // PNG encoding can take a while at full resolution; keep
            // it off the compositor thread. The screencopy clients
            // below need the pixels synchronously, so they share a
            // clone only when both kinds of request coincide.
            let configured_dir = self.config.screenshot_dir.clone();
            let to_save = Capture {
                width: capture.width,
                height: capture.height,
                rgba: capture.rgba.clone(),
            };
            std::thread::spawn(
                move || match save_png(&to_save, configured_dir.as_deref()) {
                    Ok(path) => eprintln!("gauge-comp: screenshot saved to {}", path.display()),
                    Err(err) => eprintln!("gauge-comp: could not save screenshot: {err}"),
                },
            );
        }

        for pending in screencopy {
            pending.fulfill(&capture);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_rgba_preserves_row_order() {
        // 1x2 image: red top row, green bottom row. The GLES
        // readback is already top-down (VM-verified 2026-12-20:
        // flipping here made saved PNGs upside down), so the row
        // order must pass through unchanged. Screencopy clients
        // (grim) share this Capture and get empty flags (not
        // y_inverted), which likewise means top-down.
        let bytes = [255, 0, 0, 255, 0, 255, 0, 255];
        assert_eq!(packed_rgba(&bytes, 1, 2), bytes);
    }

    #[test]
    fn region_bgra_crops_and_swaps_channels() {
        // 2x1: red, blue.
        let capture = Capture {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 255],
        };
        // Whole frame as Xrgb8888 bytes: B,G,R,X.
        assert_eq!(
            capture.region_bgra((0, 0, 2, 1)),
            [0, 0, 255, 255, 255, 0, 0, 255]
        );
        // Cropped to the blue pixel only.
        assert_eq!(capture.region_bgra((1, 0, 1, 1)), [255, 0, 0, 255]);

        // 1x2 top-down (red over green): screencopy rows stay in
        // top-to-bottom order, matching empty (not y_inverted) flags.
        let capture = Capture {
            width: 1,
            height: 2,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
        };
        assert_eq!(
            capture.region_bgra((0, 0, 1, 2)),
            [0, 0, 255, 255, 0, 255, 0, 255]
        );
    }

    #[test]
    fn clamp_region_clips_to_output() {
        assert_eq!(clamp_region(0, 0, 100, 50, 100, 50), Some((0, 0, 100, 50)));
        assert_eq!(clamp_region(-10, -5, 50, 50, 100, 50), Some((0, 0, 40, 45)));
        assert_eq!(
            clamp_region(90, 40, 50, 50, 100, 50),
            Some((90, 40, 10, 10))
        );
        assert_eq!(clamp_region(200, 0, 10, 10, 100, 50), None);
        assert_eq!(clamp_region(0, 0, 0, 10, 100, 50), None);
    }

    #[test]
    fn screenshot_dir_defaults_and_expansion() {
        let home = Path::new("/home/tooru");
        assert_eq!(
            screenshot_dir(None, Some(home)),
            PathBuf::from("/home/tooru/Pictures")
        );
        assert_eq!(
            screenshot_dir(Some("~/shots"), Some(home)),
            PathBuf::from("/home/tooru/shots")
        );
        assert_eq!(
            screenshot_dir(Some("/tmp/shots"), Some(home)),
            PathBuf::from("/tmp/shots")
        );
        assert_eq!(screenshot_dir(None, None), PathBuf::from("Pictures"));
    }

    #[test]
    fn filename_format() {
        assert_eq!(
            filename_for(2026, 12, 17, 21, 8, 5),
            "gauge-20261217-210805.png"
        );
    }

    #[test]
    fn save_png_writes_a_valid_png_and_avoids_overwrite() {
        let dir = std::env::temp_dir().join(format!("gauge-shot-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let capture = Capture {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 255],
        };
        let dir_str = dir.to_string_lossy().into_owned();
        let first = save_png(&capture, Some(&dir_str)).unwrap();
        let second = save_png(&capture, Some(&dir_str)).unwrap();
        assert_ne!(first, second);
        let bytes = std::fs::read(&first).unwrap();
        // PNG magic.
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
