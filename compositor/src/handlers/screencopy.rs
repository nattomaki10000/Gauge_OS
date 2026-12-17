//! wlr-screencopy-unstable-v1: let external tools (grim, wf-recorder
//! style clients) capture the screen.
//!
//! Smithay (at the pinned rev) has no screencopy handler — it ships
//! the newer ext-image-copy-capture, which grim only recently
//! learned — so this implements the wlr protocol directly on
//! `wayland-protocols-wlr`'s server bindings, using Smithay's
//! `Dispatch2`/`GlobalDispatch2` so it composes with
//! `delegate_dispatch2!(Compositor)`.
//!
//! Scope, deliberately small:
//! - wl_shm buffers only (Xrgb8888). No linux_dmabuf event; grim
//!   falls back to shm when dmabuf is not advertised.
//! - Single output: the requested wl_output is not matched against
//!   ours (there is only one); regions are clamped to its extents.
//! - `overlay_cursor` is accepted but the cursor is never composited
//!   (same as the built-in screenshot; see `crate::screenshot`).
//! - `copy_with_damage` is served on the next frame like `copy`,
//!   reporting the whole region as damaged. That satisfies grim
//!   (which uses plain `copy`) and simple recorders; proper damage
//!   tracking can come with ext-image-copy-capture later.

use std::sync::atomic::{AtomicBool, Ordering};

use smithay::{
    reexports::wayland_server::{
        Client, DataInit, DisplayHandle, New, Resource,
        protocol::{wl_buffer::WlBuffer, wl_shm},
    },
    wayland::{Dispatch2, GlobalDispatch2, shm::with_buffer_contents_mut},
};
use wayland_protocols_wlr::screencopy::v1::server::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
};

use crate::{Compositor, screenshot::Capture};

/// Global data for the screencopy manager.
pub struct ScreencopyGlobalData;

struct ScreencopyManagerData;

struct ScreencopyFrameData {
    /// Region to copy, clamped to the output: (x, y, width, height).
    /// `None` when the request could not be served (no output yet,
    /// region outside the output); the frame already got `failed`.
    region: Option<(u32, u32, u32, u32)>,
    /// A copy request was already accepted for this frame.
    used: AtomicBool,
}

/// A screencopy copy request waiting for the next backend frame.
pub struct PendingScreencopy {
    frame: ZwlrScreencopyFrameV1,
    buffer: WlBuffer,
    region: (u32, u32, u32, u32),
    with_damage: bool,
}

impl PendingScreencopy {
    /// Write the captured region into the client buffer and send
    /// flags/damage/ready (or `failed` on any mismatch).
    pub fn fulfill(self, capture: &Capture) {
        if !self.frame.is_alive() {
            return;
        }
        // The output may have been resized between the request and
        // this frame; re-clamp and require the size to still match
        // the buffer the client allocated.
        let region = crate::screenshot::clamp_region(
            self.region.0 as i32,
            self.region.1 as i32,
            self.region.2 as i32,
            self.region.3 as i32,
            capture.width,
            capture.height,
        );
        let Some(region) = region.filter(|r| r.2 == self.region.2 && r.3 == self.region.3) else {
            self.frame.failed();
            return;
        };
        let pixels = capture.region_bgra(region);
        let row_bytes = (region.2 * 4) as usize;

        let written = with_buffer_contents_mut(&self.buffer, |ptr, len, data| {
            if data.width != region.2 as i32
                || data.height != region.3 as i32
                || data.stride < row_bytes as i32
                || !matches!(
                    data.format,
                    wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888
                )
            {
                return false;
            }
            let needed =
                data.offset as usize + data.stride as usize * (region.3 as usize - 1) + row_bytes;
            if needed > len {
                return false;
            }
            // SAFETY: `ptr`/`len` describe the client's shm pool as
            // validated by Smithay; the bounds check above keeps all
            // writes inside it. A client that shrinks its pool
            // concurrently is handled by Smithay's SIGBUS guard.
            unsafe {
                for row in 0..region.3 as usize {
                    let dst = ptr.add(data.offset as usize + row * data.stride as usize);
                    std::ptr::copy_nonoverlapping(
                        pixels.as_ptr().add(row * row_bytes),
                        dst,
                        row_bytes,
                    );
                }
            }
            true
        });

        match written {
            Ok(true) => {
                self.frame.flags(zwlr_screencopy_frame_v1::Flags::empty());
                if self.with_damage && self.frame.version() >= 2 {
                    self.frame.damage(0, 0, region.2, region.3);
                }
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                let secs = now.as_secs();
                self.frame
                    .ready((secs >> 32) as u32, secs as u32, now.subsec_nanos());
                self.buffer.release();
            }
            _ => self.frame.failed(),
        }
    }

    /// Capture itself failed; tell the client.
    pub fn fail(self) {
        if self.frame.is_alive() {
            self.frame.failed();
        }
    }
}

impl Compositor {
    /// Advertise the screencopy global. Called once from
    /// `Compositor::new`.
    pub fn init_screencopy(&self) {
        self.display_handle
            .create_global::<Compositor, ZwlrScreencopyManagerV1, ScreencopyGlobalData>(
                3,
                ScreencopyGlobalData,
            );
    }

    fn new_screencopy_frame(
        &mut self,
        frame: New<ZwlrScreencopyFrameV1>,
        data_init: &mut DataInit<'_, Compositor>,
        region: Option<(i32, i32, i32, i32)>,
    ) {
        let output_size = self
            .output
            .as_ref()
            .and_then(|output| output.current_mode())
            .map(|mode| (mode.size.w as u32, mode.size.h as u32));
        let clamped = output_size.and_then(|(out_w, out_h)| match region {
            Some((x, y, w, h)) => crate::screenshot::clamp_region(x, y, w, h, out_w, out_h),
            None => Some((0, 0, out_w, out_h)),
        });

        let frame = data_init.init(
            frame,
            ScreencopyFrameData {
                region: clamped,
                used: AtomicBool::new(false),
            },
        );
        match clamped {
            Some((_, _, width, height)) => {
                frame.buffer(wl_shm::Format::Xrgb8888, width, height, width * 4);
                if frame.version() >= 3 {
                    frame.buffer_done();
                }
            }
            None => frame.failed(),
        }
    }
}

impl GlobalDispatch2<ZwlrScreencopyManagerV1, Compositor> for ScreencopyGlobalData {
    fn bind(
        &self,
        _state: &mut Compositor,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        data_init: &mut DataInit<'_, Compositor>,
    ) {
        data_init.init(resource, ScreencopyManagerData);
    }
}

impl Dispatch2<ZwlrScreencopyManagerV1, Compositor> for ScreencopyManagerData {
    fn request(
        &self,
        state: &mut Compositor,
        _client: &Client,
        _resource: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        _dhandle: &DisplayHandle,
        data_init: &mut DataInit<'_, Compositor>,
    ) {
        match request {
            zwlr_screencopy_manager_v1::Request::CaptureOutput { frame, .. } => {
                state.new_screencopy_frame(frame, data_init, None);
            }
            zwlr_screencopy_manager_v1::Request::CaptureOutputRegion {
                frame,
                x,
                y,
                width,
                height,
                ..
            } => {
                state.new_screencopy_frame(frame, data_init, Some((x, y, width, height)));
            }
            zwlr_screencopy_manager_v1::Request::Destroy => {}
            _ => {}
        }
    }
}

impl Dispatch2<ZwlrScreencopyFrameV1, Compositor> for ScreencopyFrameData {
    fn request(
        &self,
        state: &mut Compositor,
        _client: &Client,
        resource: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Compositor>,
    ) {
        let (buffer, with_damage) = match request {
            zwlr_screencopy_frame_v1::Request::Copy { buffer } => (buffer, false),
            zwlr_screencopy_frame_v1::Request::CopyWithDamage { buffer } => (buffer, true),
            zwlr_screencopy_frame_v1::Request::Destroy => return,
            _ => return,
        };
        if self.used.swap(true, Ordering::SeqCst) {
            resource.post_error(
                zwlr_screencopy_frame_v1::Error::AlreadyUsed,
                "frame already used to copy a buffer",
            );
            return;
        }
        let Some(region) = self.region else {
            resource.failed();
            return;
        };
        state.screencopy_queue.push(PendingScreencopy {
            frame: resource.clone(),
            buffer,
            region,
            with_damage,
        });
    }
}
