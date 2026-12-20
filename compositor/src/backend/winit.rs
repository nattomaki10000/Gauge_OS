use std::time::Duration;

use smithay::{
    backend::{
        egl::EGLDevice,
        renderer::{
            ImportDma, damage::OutputDamageTracker, element::surface::WaylandSurfaceRenderElement,
            gles::GlesRenderer,
        },
        winit::{self, WinitEvent},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::calloop::EventLoop,
    utils::{Rectangle, Transform},
};

use smithay::desktop::layer_map_for_output;

use crate::Compositor;

pub fn init_winit(
    event_loop: &mut EventLoop<'static, Compositor>,
    state: &mut Compositor,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut backend, winit) = winit::init::<GlesRenderer>()?;

    let mode = Mode {
        size: backend.window_size(),
        refresh: 60_000,
    };

    let output = Output::new(
        "winit".to_string(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Smithay".into(),
            model: "Winit".into(),
            serial_number: "Unknown".into(),
        },
    );
    let _global = output.create_global::<Compositor>(&state.display_handle);
    output.change_current_state(
        Some(mode),
        Some(Transform::Flipped180),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);

    // linux-dmabuf global (client GPU buffers; portal screen
    // sharing). Feedback main device from the EGL render node,
    // like Smithay's anvil; v3 fallback when unknown.
    let main_device = EGLDevice::device_for_display(backend.renderer().egl_context().display())
        .and_then(|device| device.try_get_render_node())
        .ok()
        .flatten()
        .map(|node| node.dev_id());
    state.init_dmabuf(backend.renderer().dmabuf_formats(), main_device);

    state.map_output(&output);

    let mut damage_tracker = OutputDamageTracker::from_output(&output);

    event_loop
        .handle()
        .insert_source(winit, move |event, _, state| {
            match event {
                WinitEvent::Resized { size, .. } => {
                    output.change_current_state(
                        Some(Mode {
                            size,
                            refresh: 60_000,
                        }),
                        None,
                        None,
                        None,
                    );
                    // Layer surfaces re-arrange, then tiling/fullscreen
                    // geometry follows the (exclusive-zone-aware) area.
                    layer_map_for_output(&output).arrange();
                    state.sync_usable_area();
                    state.apply_all_layouts();
                    // 入庫中ならロック画面を新しい大きさに合わせる。
                    state.on_output_resized(&output);
                }
                WinitEvent::Input(event) => state.process_input_event(event),
                WinitEvent::Redraw => {
                    // Validate queued dmabuf imports before
                    // rendering/captures this frame.
                    state.process_dmabuf_imports(backend.renderer());
                    let size = backend.window_size();
                    let damage = Rectangle::from_size(size);

                    {
                        let (renderer, mut framebuffer) = backend.bind().unwrap();
                        if state.is_locked() {
                            // 入庫中: ロック画面と黒背景だけを描く。
                            // ウィンドウ・バー・ランチャー等は一切出さない。
                            let elements = state.lock_render_elements(renderer, &output);
                            smithay::desktop::space::render_output::<
                                _,
                                crate::lock::LockRenderElements<GlesRenderer>,
                                smithay::desktop::Window,
                                _,
                            >(
                                &output,
                                renderer,
                                &mut framebuffer,
                                1.0,
                                0,
                                std::iter::empty::<
                                    &smithay::desktop::Space<smithay::desktop::Window>,
                                >(),
                                &elements,
                                &mut damage_tracker,
                                [0.0, 0.0, 0.0, 1.0],
                            )
                            .unwrap();
                        } else {
                            smithay::desktop::space::render_output::<
                                _,
                                WaylandSurfaceRenderElement<GlesRenderer>,
                                _,
                                _,
                            >(
                                &output,
                                renderer,
                                &mut framebuffer,
                                1.0,
                                0,
                                [state.space()],
                                &[],
                                &mut damage_tracker,
                                [0.1, 0.1, 0.1, 1.0],
                            )
                            .unwrap();
                        }
                    }
                    backend.submit(Some(&[damage])).unwrap();

                    // Screenshot / screencopy requests queued since
                    // the last frame (rendered offscreen, so this
                    // does not disturb the submitted frame).
                    state.process_captures(backend.renderer(), &output);

                    if state.is_locked() {
                        state.send_lock_frames(&output);
                    } else {
                        state.space().elements().for_each(|window| {
                            window.send_frame(
                                &output,
                                state.start_time.elapsed(),
                                Some(Duration::ZERO),
                                |_, _| Some(output.clone()),
                            )
                        });
                        for layer in layer_map_for_output(&output).layers() {
                            layer.send_frame(
                                &output,
                                state.start_time.elapsed(),
                                Some(Duration::ZERO),
                                |_, _| Some(output.clone()),
                            );
                        }
                    }

                    state.refresh();
                    let _ = state.display_handle.flush_clients();

                    // Ask for redraw to schedule new frame.
                    backend.window().request_redraw();
                }
                WinitEvent::CloseRequested => {
                    state.loop_signal.stop();
                }
                _ => (),
            };
        })?;

    Ok(())
}
