//! linux-dmabuf-v1: clients (browsers, GTK4, and crucially
//! xdg-desktop-portal-wlr for screen sharing) submit GPU buffers
//! instead of wl_shm.
//!
//! The global is created by whichever backend starts, once it has
//! a renderer: feedback needs the render device and the
//! renderer's dmabuf formats. Only linear modifiers are
//! advertised (see `crate::portal` for why), synthesizing a
//! linear entry for fourccs the renderer reports only with an
//! implicit (`Modifier::Invalid`) modifier. If the renderer
//! reports neither linear nor implicit formats the global is not
//! created and clients stay on shm, as before.
//!
//! Import validation is deferred: `dmabuf_imported` only queues
//! the buffer, and the backend drains the queue with its renderer
//! on the next frame ([`Compositor::process_dmabuf_imports`]).
//! The renderer lives in the backends (winit's is not reachable
//! from protocol handlers at all), and both backends render
//! continuously, so the delay is at most a frame. For
//! `create_immed` buffers the wl_buffer already exists and may be
//! used (e.g. in a screencopy copy request) before validation;
//! screencopy requests are fulfilled after the drain in the same
//! frame, so ordering still holds.

use smithay::{
    backend::{
        allocator::{Buffer as _, Format, dmabuf::Dmabuf},
        renderer::{ImportDma, gles::GlesRenderer},
    },
    wayland::dmabuf::{
        DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier,
    },
};

use crate::Compositor;

impl DmabufHandler for Compositor {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        // Validated against the renderer on the next backend
        // frame; see module docs.
        self.pending_dmabuf_imports.push((dmabuf, notifier));
    }
}

impl Compositor {
    /// Create the linux-dmabuf global from the backend renderer's
    /// formats. `main_device` is the render node's dev_t for
    /// dmabuf feedback (v4+); without it the global falls back to
    /// v3 (format/modifier events only), which
    /// xdg-desktop-portal-wlr can still bind but may not be able
    /// to allocate buffers from.
    pub fn init_dmabuf(
        &mut self,
        renderer_formats: impl IntoIterator<Item = Format>,
        main_device: Option<libc::dev_t>,
    ) {
        if self.dmabuf_global.is_some() {
            return;
        }
        let reported: Vec<Format> = renderer_formats.into_iter().collect();
        let formats = crate::portal::advertised_dmabuf_formats(reported.iter().copied());
        // One summary line so a portal failure can be told apart
        // from the startup log alone (reported vs advertised).
        eprintln!(
            "gauge-comp: {}",
            crate::portal::dmabuf_format_summary(&reported, &formats)
        );
        if formats.is_empty() {
            eprintln!(
                "gauge-comp: renderer reports no linear or implicit dmabuf formats; \
                 linux-dmabuf disabled (clients use wl_shm)"
            );
            return;
        }
        self.dmabuf_screencopy =
            self.config.portal && crate::portal::screencopy_dmabuf_supported(&formats);
        let count = formats.len();
        let global = match main_device {
            Some(device) => match DmabufFeedbackBuilder::new(device, formats.clone()).build() {
                Ok(feedback) => self
                    .dmabuf_state
                    .create_global_with_default_feedback::<Compositor>(
                        &self.display_handle,
                        &feedback,
                    ),
                Err(err) => {
                    eprintln!(
                        "gauge-comp: dmabuf feedback build failed ({err}); \
                         falling back to linux-dmabuf v3"
                    );
                    self.dmabuf_state
                        .create_global::<Compositor>(&self.display_handle, formats)
                }
            },
            None => self
                .dmabuf_state
                .create_global::<Compositor>(&self.display_handle, formats),
        };
        self.dmabuf_global = Some(global);
        eprintln!(
            "gauge-comp: linux-dmabuf global ({count} linear formats, \
             screencopy dmabuf {})",
            if self.dmabuf_screencopy { "on" } else { "off" }
        );
    }

    /// Validate queued dmabuf imports against the backend
    /// renderer and answer their notifiers. Called by both
    /// backends once per frame, before rendering/captures.
    pub fn process_dmabuf_imports(&mut self, renderer: &mut GlesRenderer) {
        for (dmabuf, notifier) in std::mem::take(&mut self.pending_dmabuf_imports) {
            if renderer.import_dmabuf(&dmabuf, None).is_ok() {
                let _ = notifier.successful::<Compositor>();
            } else {
                eprintln!(
                    "gauge-comp: dmabuf import failed (format {:?})",
                    dmabuf.format()
                );
                notifier.failed();
            }
        }
    }
}
