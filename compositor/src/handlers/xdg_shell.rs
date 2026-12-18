use smithay::{
    desktop::{PopupKind, Window, find_popup_root_surface, get_popup_toplevel_coords},
    input::{
        Seat,
        pointer::{Focus, GrabStartData as PointerGrabStartData},
    },
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            Resource,
            protocol::{wl_seat, wl_surface::WlSurface},
        },
    },
    utils::{Rectangle, Serial},
    wayland::{
        compositor::with_states,
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
            XdgToplevelSurfaceData,
        },
    },
};

use crate::{
    Compositor,
    config::LayoutMode,
    grabs::{MoveSurfaceGrab, ResizeSurfaceGrab},
};

impl XdgShellHandler for Compositor {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let window = Window::new_wayland_window(surface);
        // New windows open on the current 番線 and take focus, so the
        // initial terminal accepts typing immediately.
        self.add_window(window.clone());
        window.toplevel().unwrap().send_pending_configure();
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain_popup(&surface);
        let _ = self.popups.track_popup(PopupKind::Xdg(surface));
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            let geometry = positioner.get_geometry();
            state.geometry = geometry;
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: wl_seat::WlSeat, serial: Serial) {
        let seat = Seat::from_resource(&seat).unwrap();

        let wl_surface = surface.wl_surface();

        // Dragging only works in Floating （普通） mode on the current
        // 番線; tiling/fullscreen placement is compositor-controlled.
        if self.workspace().layout != LayoutMode::Floating {
            return;
        }
        if let Some(start_data) = check_grab(&seat, wl_surface, serial) {
            let pointer = seat.get_pointer().unwrap();

            let Some(window) = self.workspace().window_by_surface(wl_surface) else {
                return;
            };
            let Some(initial_window_location) = self.space().element_location(&window) else {
                return;
            };

            let grab = MoveSurfaceGrab {
                start_data,
                window,
                initial_window_location,
            };

            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: wl_seat::WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        let seat = Seat::from_resource(&seat).unwrap();

        let wl_surface = surface.wl_surface();

        // Dragging only works in Floating （普通） mode on the current
        // 番線; tiling/fullscreen placement is compositor-controlled.
        if self.workspace().layout != LayoutMode::Floating {
            return;
        }
        if let Some(start_data) = check_grab(&seat, wl_surface, serial) {
            let pointer = seat.get_pointer().unwrap();

            let Some(window) = self.workspace().window_by_surface(wl_surface) else {
                return;
            };
            let Some(initial_window_location) = self.space().element_location(&window) else {
                return;
            };
            let initial_window_size = window.geometry().size;

            surface.with_pending_state(|state| {
                state.states.set(xdg_toplevel::State::Resizing);
            });

            surface.send_pending_configure();

            let grab = ResizeSurfaceGrab::start(
                start_data,
                window,
                edges.into(),
                Rectangle::new(initial_window_location, initial_window_size),
            );

            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    fn grab(&mut self, _surface: PopupSurface, _seat: wl_seat::WlSeat, _serial: Serial) {
        // TODO popup grabs
    }

    fn fullscreen_request(
        &mut self,
        surface: ToplevelSurface,
        _output: Option<smithay::reexports::wayland_server::protocol::wl_output::WlOutput>,
    ) {
        // Client asked for fullscreen: switch its 番線 to 特急 mode
        // with this window as the fullscreen target.
        let wl_surface = surface.wl_surface().clone();
        let Some(index) = self.workspace_index_of(&wl_surface) else {
            return;
        };
        if let Some(window) = self.workspaces[index].window_by_surface(&wl_surface) {
            self.workspaces[index].set_fullscreen_target(window);
        }
        self.workspaces[index].set_layout(LayoutMode::Fullscreen);
        if index == self.current_workspace {
            if let Some(window) = self.workspace().window_by_surface(surface.wl_surface()) {
                self.focus_window(Some(window));
            }
            self.refresh_pointer_focus();
        }
    }

    fn title_changed(&mut self, _surface: ToplevelSurface) {
        // 編成表 (overview) shows titles; publish immediately
        // instead of waiting for the next frame's refresh.
        self.publish_state();
    }

    fn app_id_changed(&mut self, _surface: ToplevelSurface) {
        self.publish_state();
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        let wl_surface = surface.wl_surface();
        let Some(index) = self.workspace_index_of(wl_surface) else {
            return;
        };
        let is_target = self.workspaces[index]
            .fullscreen_target()
            .is_some_and(|w| crate::workspace::surface_of(w).as_ref() == Some(wl_surface));
        if self.workspaces[index].layout == LayoutMode::Fullscreen && is_target {
            self.workspaces[index].set_layout(LayoutMode::Floating);
            if index == self.current_workspace {
                self.refresh_pointer_focus();
            }
        }
    }
}

fn check_grab(
    seat: &Seat<Compositor>,
    surface: &WlSurface,
    serial: Serial,
) -> Option<PointerGrabStartData<Compositor>> {
    let pointer = seat.get_pointer()?;

    // Check that this surface has a click grab.
    if !pointer.has_grab(serial) {
        return None;
    }

    let start_data = pointer.grab_start_data()?;

    let (focus, _) = start_data.focus.as_ref()?;
    // If the focus was for a different surface, ignore the request.
    if !focus.id().same_client_as(&surface.id()) {
        return None;
    }

    Some(start_data)
}

/// Should be called on `WlSurface::commit`. Windows on hidden 番線
/// commit too, so this searches every workspace.
pub fn handle_commit(state: &mut Compositor, surface: &WlSurface) {
    // Handle toplevel commits. X11 windows have no xdg state; their
    // commits only need the generic on_commit path.
    if let Some(window) = state.find_window(surface)
        && window.toplevel().is_some()
    {
        let initial_configure_sent = with_states(surface, |states| {
            states
                .data_map
                .get::<XdgToplevelSurfaceData>()
                .unwrap()
                .lock()
                .unwrap()
                .initial_configure_sent
        });

        if !initial_configure_sent {
            window.toplevel().unwrap().send_configure();
        }
    }

    // Handle popup commits.
    state.popups.commit(surface);
    if let Some(popup) = state.popups.find_popup(surface) {
        match popup {
            PopupKind::Xdg(ref xdg) => {
                if !xdg.is_initial_configure_sent() {
                    // NOTE: This should never fail as the initial configure is always
                    // allowed.
                    xdg.send_configure().expect("initial configure failed");
                }
            }
            PopupKind::InputMethod(ref _input_method) => {}
        }
    }
}

impl Compositor {
    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) else {
            return;
        };
        let Some(index) = self.workspace_index_of(&root) else {
            return;
        };
        let Some(window) = self.workspaces[index].window_by_surface(&root) else {
            return;
        };
        let space = &self.workspaces[index].space;
        let Some(output) = space.outputs().next() else {
            return;
        };
        let Some(output_geo) = space.output_geometry(output) else {
            return;
        };
        // Hidden (fullscreen) windows have no geometry; use the output.
        let window_geo = space.element_geometry(&window).unwrap_or(output_geo);

        // The target geometry for the positioner should be relative to its parent's geometry, so
        // we will compute that here.
        let mut target = output_geo;
        target.loc -= get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        target.loc -= window_geo.loc;

        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }
}
