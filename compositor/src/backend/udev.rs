//! udev/DRM backend: run directly on a TTY.
//!
//! libseat session + DRM/KMS scanout (GBM/EGL, GLES renderer) + libinput.
//! Deliberately single-GPU / single-output for now (the QEMU virtio-gpu
//! test environment and simple real hardware); multi-output and hotplug
//! reconfiguration come later. Structure follows Smithay's anvil example
//! (MIT License, see `LICENSE-smithay.txt`), reduced to one device.
//!
//! The cursor is software-composited (see [`super::cursor`]): the DRM
//! cursor plane is disabled by passing no GBM device for it to
//! `DrmOutputManager`, and frames are fully composited
//! (`FrameFlags::empty`, no direct scanout) for maximum compatibility
//! with virtio-gpu. Both can be revisited once real-hardware behaviour is
//! known.
//!
//! VT switching: Ctrl+Alt+F<n> is handled in `crate::input` and calls
//! [`UdevData::change_vt`]; the resulting libseat pause/activate events
//! suspend/resume libinput and the DRM device so switching away and back
//! does not wedge the compositor.

use std::{io, path::PathBuf, time::Duration};

use smithay::{
    backend::{
        SwapBuffersError,
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmError, DrmEvent,
            compositor::FrameFlags,
            exporter::gbm::{GbmFramebufferExporter, NodeFilter},
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        egl::{EGLContext, EGLDisplay},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            ImportAll, ImportDma, ImportMem, ImportMemWl, Renderer,
            element::{AsRenderElements, RenderElement, surface::WaylandSurfaceRenderElement},
            gles::GlesRenderer,
        },
        session::{
            Event as SessionEvent, Session,
            libseat::{LibSeatSession, LibSeatSessionNotifier},
        },
        udev::{UdevBackend, UdevEvent, all_gpus, primary_gpu},
    },
    desktop::{
        layer_map_for_output,
        space::{SpaceRenderElements, space_render_elements},
    },
    input::pointer::{CursorImageAttributes, CursorImageStatus},
    output::{Mode as WlMode, Output, PhysicalProperties},
    reexports::{
        calloop::{
            EventLoop, RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        drm::control::{Device as ControlDevice, ModeTypeFlags, connector, crtc},
        input::Libinput,
        rustix::fs::OFlags,
    },
    utils::{DeviceFd, IsAlive, Scale, Transform},
    wayland::compositor,
};

use super::cursor::{PointerElement, PointerRenderElement};
use crate::Compositor;

smithay::render_elements! {
    pub UdevRenderElements<R, E> where R: ImportAll + ImportMem;
    Pointer=PointerRenderElement<R>,
    Space=SpaceRenderElements<R, E>,
    // 入庫中: ロック画面＋黒背景（crate::lock）。
    Lock=crate::lock::LockRenderElements<R>,
}

impl<R, E> std::fmt::Debug for UdevRenderElements<R, E>
where
    R: Renderer + ImportAll + ImportMem,
    E: RenderElement<R> + std::fmt::Debug,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pointer(arg0) => f.debug_tuple("Pointer").field(arg0).finish(),
            Self::Space(arg0) => f.debug_tuple("Space").field(arg0).finish(),
            Self::Lock(arg0) => f.debug_tuple("Lock").field(arg0).finish(),
            Self::_GenericCatcher(arg0) => f.debug_tuple("_GenericCatcher").field(arg0).finish(),
        }
    }
}

type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;

pub struct UdevData {
    session: LibSeatSession,
    libinput: Libinput,
    drm_output_manager: DrmOutputManager<Allocator, Exporter, (), DrmDeviceFd>,
    renderer: GlesRenderer,
    output: Option<Output>,
    drm_output: Option<DrmOutput<Allocator, Exporter, (), DrmDeviceFd>>,
    pointer_element: PointerElement,
    /// Session is active (not VT-switched away).
    active: bool,
    /// A frame was queued and we are waiting for its vblank.
    frame_queued: bool,
    render_timer: Option<RegistrationToken>,
}

impl UdevData {
    pub fn change_vt(&mut self, vt: i32) {
        if let Err(err) = self.session.change_vt(vt) {
            eprintln!("gauge-comp: failed to switch to VT {vt}: {err}");
        }
    }

    fn frame_duration(&self) -> Duration {
        self.output
            .as_ref()
            .and_then(|output| output.current_mode())
            .map(|mode| Duration::from_secs_f64(1_000.0 / mode.refresh as f64))
            .unwrap_or(Duration::from_millis(16))
    }
}

fn err(message: String) -> Box<dyn std::error::Error> {
    Box::new(io::Error::other(message))
}

/// Initialize the udev/DRM backend and register its event sources.
pub fn init_udev(
    event_loop: &mut EventLoop<'static, Compositor>,
    state: &mut Compositor,
) -> Result<(), Box<dyn std::error::Error>> {
    let (session, notifier): (LibSeatSession, LibSeatSessionNotifier) = LibSeatSession::new()
        .map_err(|e| {
            err(format!(
                "failed to create libseat session: {e}. \
                 Run gauge-comp from a TTY login session (not over SSH), \
                 and make sure libseat/logind is available."
            ))
        })?;
    let seat_name = session.seat();

    let gpu_path = find_gpu(&seat_name)?;
    eprintln!(
        "gauge-comp: udev backend, seat {seat_name}, GPU {}",
        gpu_path.display()
    );

    let mut session_for_open = session.clone();
    let fd = session_for_open
        .open(
            &gpu_path,
            OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
        )
        .map_err(|e| {
            err(format!(
                "failed to open {} via libseat: {e}",
                gpu_path.display()
            ))
        })?;
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));

    let (drm, drm_notifier) = DrmDevice::new(fd.clone(), true)
        .map_err(|e| err(format!("failed to initialize DRM device: {e}")))?;
    let gbm =
        GbmDevice::new(fd).map_err(|e| err(format!("failed to initialize GBM device: {e}")))?;

    // SAFETY: the EGL display/context are only used on this thread.
    let egl_display = unsafe { EGLDisplay::new(gbm.clone()) }
        .map_err(|e| err(format!("failed to create EGL display: {e}")))?;
    let egl_context = EGLContext::new(&egl_display)
        .map_err(|e| err(format!("failed to create EGL context: {e}")))?;
    // SAFETY: see above; the context is not current on any other thread.
    let renderer = unsafe { GlesRenderer::new(egl_context) }
        .map_err(|e| err(format!("failed to create GLES renderer: {e}")))?;
    state.shm_state.update_formats(renderer.shm_formats());
    // linux-dmabuf global (client GPU buffers; portal screen
    // sharing allocates its capture buffers through it). The
    // feedback main device is the GPU node we opened.
    let main_device = std::fs::metadata(&gpu_path)
        .map(|meta| {
            use std::os::unix::fs::MetadataExt;
            meta.rdev()
        })
        .ok();
    state.init_dmabuf(renderer.dmabuf_formats(), main_device);

    let allocator = GbmAllocator::new(
        gbm.clone(),
        GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
    );
    let exporter = GbmFramebufferExporter::new(gbm, NodeFilter::None);
    let render_formats = renderer
        .egl_context()
        .dmabuf_render_formats()
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let drm_output_manager = DrmOutputManager::new(
        drm,
        allocator,
        exporter,
        // No GBM device for the cursor plane: software cursor only.
        None,
        [Fourcc::Argb8888, Fourcc::Abgr8888],
        render_formats,
    );

    // libinput, sharing the libseat session for device access.
    let mut libinput =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput
        .udev_assign_seat(&seat_name)
        .map_err(|_| err(format!("libinput failed to assign seat {seat_name}")))?;
    let libinput_backend = LibinputInputBackend::new(libinput.clone());

    let udev_backend = UdevBackend::new(&seat_name)
        .map_err(|e| err(format!("failed to initialize udev backend: {e}")))?;

    state.udev = Some(Box::new(UdevData {
        session,
        libinput,
        drm_output_manager,
        renderer,
        output: None,
        drm_output: None,
        pointer_element: PointerElement::new(),
        active: true,
        frame_queued: false,
        render_timer: None,
    }));

    let handle = event_loop.handle();

    handle.insert_source(drm_notifier, |event, _metadata, state| match event {
        DrmEvent::VBlank(_crtc) => state.udev_frame_submitted(),
        DrmEvent::Error(error) => eprintln!("gauge-comp: DRM error: {error}"),
    })?;

    handle.insert_source(notifier, |event, &mut (), state| match event {
        SessionEvent::PauseSession => state.udev_pause(),
        SessionEvent::ActivateSession => state.udev_activate(),
    })?;

    handle.insert_source(libinput_backend, |event, _, state| {
        state.process_input_event(event);
    })?;

    handle.insert_source(udev_backend, |event, _, state| {
        // Single-output for now: only react to changes while we have no
        // output yet (e.g. connector became available after startup).
        if matches!(event, UdevEvent::Changed { .. } | UdevEvent::Added { .. })
            && state
                .udev
                .as_ref()
                .is_some_and(|udev| udev.output.is_none())
            && let Err(e) = state.udev_setup_output()
        {
            eprintln!("gauge-comp: output setup failed: {e}");
        }
    })?;

    state.udev_setup_output()?;
    state.schedule_udev_render(Duration::ZERO);
    Ok(())
}

fn find_gpu(seat_name: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Ok(path) = std::env::var("GAUGE_DRM_DEVICE")
        && !path.is_empty()
    {
        return Ok(PathBuf::from(path));
    }
    if let Ok(Some(path)) = primary_gpu(seat_name) {
        return Ok(path);
    }
    if let Ok(gpus) = all_gpus(seat_name)
        && let Some(path) = gpus.into_iter().next()
    {
        return Ok(path);
    }
    Err(err(
        "no GPU found for this seat (set GAUGE_DRM_DEVICE=/dev/dri/cardN to override)".into(),
    ))
}

impl Compositor {
    /// Find the first connected connector, create the wl_output and the
    /// DRM output for it. No-op if an output already exists.
    fn udev_setup_output(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let Some(mut udev) = self.udev.take() else {
            return Ok(());
        };
        let result = self.udev_setup_output_inner(&mut udev);
        self.udev = Some(udev);
        result
    }

    fn udev_setup_output_inner(
        &mut self,
        udev: &mut UdevData,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if udev.output.is_some() {
            return Ok(());
        }

        let drm = udev.drm_output_manager.device();
        let resources = drm
            .resource_handles()
            .map_err(|e| err(format!("failed to get DRM resources: {e}")))?;

        // First connected connector with modes, and a CRTC that can drive it.
        let mut chosen: Option<(connector::Info, crtc::Handle)> = None;
        for connector_handle in resources.connectors() {
            let Ok(info) = drm.get_connector(*connector_handle, false) else {
                continue;
            };
            if info.state() != connector::State::Connected || info.modes().is_empty() {
                continue;
            }
            let crtc = info
                .current_encoder()
                .and_then(|encoder| drm.get_encoder(encoder).ok())
                .and_then(|encoder| encoder.crtc())
                .or_else(|| {
                    info.encoders().iter().find_map(|encoder_handle| {
                        let encoder = drm.get_encoder(*encoder_handle).ok()?;
                        resources
                            .filter_crtcs(encoder.possible_crtcs())
                            .into_iter()
                            .next()
                    })
                });
            if let Some(crtc) = crtc {
                chosen = Some((info, crtc));
                break;
            }
        }
        let Some((connector_info, crtc)) = chosen else {
            return Err(err(
                "no connected DRM connector found (is a display attached?)".into(),
            ));
        };

        let mode_id = connector_info
            .modes()
            .iter()
            .position(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
            .unwrap_or(0);
        let drm_mode = connector_info.modes()[mode_id];
        let wl_mode = WlMode::from(drm_mode);

        let output_name = format!(
            "{}-{}",
            connector_info.interface().as_str(),
            connector_info.interface_id()
        );
        let (phys_w, phys_h) = connector_info.size().unwrap_or((0, 0));
        let output = Output::new(
            output_name.clone(),
            PhysicalProperties {
                size: (phys_w as i32, phys_h as i32).into(),
                subpixel: connector_info.subpixel().into(),
                make: "Gauge OS".into(),
                model: "Unknown".into(),
                serial_number: "Unknown".into(),
            },
        );
        let _global = output.create_global::<Compositor>(&self.display_handle);
        output.set_preferred(wl_mode);
        output.change_current_state(
            Some(wl_mode),
            Some(Transform::Normal),
            None,
            Some((0, 0).into()),
        );
        self.map_output(&output);

        // Primary plane only: no overlay/cursor plane scanout.
        let mut planes = udev
            .drm_output_manager
            .device()
            .planes(&crtc)
            .map_err(|e| err(format!("failed to query DRM planes: {e}")))?;
        planes.overlay.clear();
        planes.cursor.clear();

        let drm_output = udev
            .drm_output_manager
            .lock()
            .initialize_output::<_, UdevRenderElements<GlesRenderer, WaylandSurfaceRenderElement<GlesRenderer>>>(
                crtc,
                drm_mode,
                &[connector_info.handle()],
                &output,
                Some(planes),
                &mut udev.renderer,
                &DrmOutputRenderElements::default(),
            )
            .map_err(|e| err(format!("failed to initialize DRM output: {e:?}")))?;

        eprintln!(
            "gauge-comp: output {output_name} {}x{}@{}",
            wl_mode.size.w,
            wl_mode.size.h,
            wl_mode.refresh / 1000
        );

        // Start the pointer in the middle of the output.
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.set_location((wl_mode.size.w as f64 / 2.0, wl_mode.size.h as f64 / 2.0).into());
        }

        udev.output = Some(output);
        udev.drm_output = Some(drm_output);
        Ok(())
    }

    /// Schedule a render after `delay` (deduplicated).
    pub fn schedule_udev_render(&mut self, delay: Duration) {
        let Some(udev) = self.udev.as_mut() else {
            return;
        };
        if !udev.active || udev.output.is_none() || udev.render_timer.is_some() {
            return;
        }
        let timer = if delay.is_zero() {
            Timer::immediate()
        } else {
            Timer::from_duration(delay)
        };
        match self.loop_handle.insert_source(timer, |_, _, state| {
            if let Some(udev) = state.udev.as_mut() {
                udev.render_timer = None;
            }
            state.udev_render();
            TimeoutAction::Drop
        }) {
            Ok(token) => {
                if let Some(udev) = self.udev.as_mut() {
                    udev.render_timer = Some(token);
                }
            }
            Err(e) => eprintln!("gauge-comp: failed to schedule render timer: {e}"),
        }
    }

    fn udev_render(&mut self) {
        let Some(mut udev) = self.udev.take() else {
            return;
        };
        let mut reschedule: Option<Duration> = None;

        if udev.active
            && !udev.frame_queued
            && let (Some(output), Some(drm_output)) =
                (udev.output.clone(), udev.drm_output.as_mut())
        {
            // Validate queued dmabuf imports before anything
            // renders or captures this frame.
            self.process_dmabuf_imports(&mut udev.renderer);

            // Cursor status: reset if the client surface died.
            if let CursorImageStatus::Surface(surface) = &self.cursor_status
                && !surface.alive()
            {
                self.cursor_status = CursorImageStatus::default_named();
            }
            udev.pointer_element.set_status(self.cursor_status.clone());

            let output_geo = self.space().output_geometry(&output).unwrap();
            let scale = Scale::from(output.current_scale().fractional_scale());
            let pointer_location = self
                .seat
                .get_pointer()
                .map(|pointer| pointer.current_location())
                .unwrap_or_default();
            let hotspot = if let CursorImageStatus::Surface(surface) = &self.cursor_status {
                compositor::with_states(surface, |states| {
                    states
                        .data_map
                        .get::<std::sync::Mutex<CursorImageAttributes>>()
                        .map(|attrs| attrs.lock().unwrap().hotspot)
                        .unwrap_or_default()
                })
            } else {
                (0, 0).into()
            };
            let cursor_pos = (pointer_location - output_geo.loc.to_f64() - hotspot.to_f64())
                .to_physical(scale)
                .to_i32_round();

            // Front-to-back: cursor first, then windows.
            let mut elements: Vec<
                UdevRenderElements<GlesRenderer, WaylandSurfaceRenderElement<GlesRenderer>>,
            > = Vec::new();
            if output_geo.to_f64().contains(pointer_location) {
                elements.extend(udev.pointer_element.render_elements(
                    &mut udev.renderer,
                    cursor_pos,
                    scale,
                    1.0,
                ));
            }
            // 入庫中はロック画面と黒背景だけを描く（ウィンドウ・
            // バー等は出さない）。カーソルはロッククライアントの
            // 指定に従うため通常通り重ねる。
            let locked = self.is_locked();
            if locked {
                elements.extend(
                    self.lock_render_elements(&mut udev.renderer, &output)
                        .into_iter()
                        .map(UdevRenderElements::Lock),
                );
            } else {
                match space_render_elements(&mut udev.renderer, [self.space()], &output, 1.0) {
                    Ok(space_elements) => {
                        elements.extend(space_elements.into_iter().map(UdevRenderElements::Space));
                    }
                    Err(e) => {
                        eprintln!("gauge-comp: failed to collect render elements: {e:?}")
                    }
                }
            }

            match drm_output.render_frame(
                &mut udev.renderer,
                &elements,
                if locked {
                    [0.0, 0.0, 0.0, 1.0]
                } else {
                    [0.1, 0.1, 0.1, 1.0]
                },
                FrameFlags::empty(),
            ) {
                Ok(result) => {
                    if result.is_empty {
                        // No damage: poll again next frame.
                        reschedule = Some(udev.frame_duration());
                    } else {
                        match drm_output.queue_frame(()) {
                            Ok(()) => udev.frame_queued = true,
                            Err(e) => {
                                eprintln!("gauge-comp: failed to queue frame: {e:?}");
                                reschedule = Some(udev.frame_duration());
                            }
                        }
                    }
                }
                Err(e) => {
                    let swap_error = match e {
                        smithay::backend::drm::compositor::RenderFrameError::PrepareFrame(err) => {
                            Some(SwapBuffersError::from(err))
                        }
                        smithay::backend::drm::compositor::RenderFrameError::RenderFrame(
                            smithay::backend::renderer::damage::Error::Rendering(err),
                        ) => Some(SwapBuffersError::from(err)),
                        other => {
                            eprintln!("gauge-comp: render failed: {other:?}");
                            reschedule = Some(udev.frame_duration());
                            None
                        }
                    };
                    if let Some(swap_error) = swap_error {
                        eprintln!("gauge-comp: render failed: {swap_error:?}");
                        match swap_error {
                            SwapBuffersError::AlreadySwapped => udev.frame_queued = true,
                            SwapBuffersError::TemporaryFailure(inner)
                                if matches!(
                                    inner.downcast_ref::<DrmError>(),
                                    Some(DrmError::DeviceInactive)
                                ) =>
                            {
                                // Session paused; ActivateSession reschedules.
                            }
                            _ => reschedule = Some(udev.frame_duration()),
                        }
                    }
                }
            }

            // Screenshot / screencopy requests queued since the
            // last frame (rendered offscreen; the scanout frame
            // above is unaffected).
            self.process_captures(&mut udev.renderer, &output);

            // Frame callbacks + housekeeping, like the winit backend.
            if self.is_locked() {
                self.send_lock_frames(&output);
            } else {
                self.space().elements().for_each(|window| {
                    window.send_frame(
                        &output,
                        self.start_time.elapsed(),
                        Some(Duration::ZERO),
                        |_, _| Some(output.clone()),
                    )
                });
                for layer in layer_map_for_output(&output).layers() {
                    layer.send_frame(
                        &output,
                        self.start_time.elapsed(),
                        Some(Duration::ZERO),
                        |_, _| Some(output.clone()),
                    );
                }
            }
            self.refresh();
            let _ = self.display_handle.flush_clients();
        }

        self.udev = Some(udev);
        if let Some(delay) = reschedule {
            self.schedule_udev_render(delay);
        }
    }

    fn udev_frame_submitted(&mut self) {
        let Some(udev) = self.udev.as_mut() else {
            return;
        };
        udev.frame_queued = false;
        if let Some(drm_output) = udev.drm_output.as_ref()
            && let Err(e) = drm_output.frame_submitted()
        {
            eprintln!("gauge-comp: frame_submitted failed: {e:?}");
        }
        // Render the next frame right away; queue_frame paces us to vblank.
        self.schedule_udev_render(Duration::ZERO);
    }

    fn udev_pause(&mut self) {
        eprintln!("gauge-comp: session paused (VT switch away)");
        if let Some(udev) = self.udev.as_mut() {
            udev.active = false;
            udev.frame_queued = false;
            udev.libinput.suspend();
            udev.drm_output_manager.pause();
            if let Some(token) = udev.render_timer.take() {
                self.loop_handle.remove(token);
            }
        }
    }

    fn udev_activate(&mut self) {
        eprintln!("gauge-comp: session activated");
        if let Some(udev) = self.udev.as_mut() {
            if let Err(e) = udev.libinput.resume() {
                eprintln!("gauge-comp: failed to resume libinput: {e:?}");
            }
            let activate_result = udev.drm_output_manager.lock().activate(false);
            if let Err(e) = activate_result {
                eprintln!("gauge-comp: failed to activate DRM device ({e}), retrying with reset");
                if let Err(e) = udev.drm_output_manager.lock().activate(true) {
                    eprintln!("gauge-comp: DRM activate failed: {e}");
                }
            }
            udev.active = true;
            udev.frame_queued = false;
        }
        self.schedule_udev_render(Duration::ZERO);
    }

    /// Restore the DRM device state on exit so the TTY comes back cleanly.
    pub fn udev_shutdown(&mut self) {
        if let Some(mut udev) = self.udev.take() {
            if let Some(token) = udev.render_timer.take() {
                self.loop_handle.remove(token);
            }
            udev.drm_output = None;
            if let Err(e) = udev.drm_output_manager.device_mut().reset_state() {
                eprintln!("gauge-comp: failed to reset DRM state on exit: {e}");
            }
        }
    }
}
