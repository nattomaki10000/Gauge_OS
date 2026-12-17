use std::{ffi::OsString, sync::Arc};

use smithay::{
    desktop::{LayerSurface, PopupManager, Space, Window, WindowSurfaceType, layer_map_for_output},
    input::{Seat, SeatState, keyboard::Keysym, pointer::CursorImageStatus},
    output::Output,
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, generic::Generic,
        },
        wayland_server::{
            Display, DisplayHandle,
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::{
        compositor::{CompositorClientState, CompositorState},
        input_method::InputMethodManagerState,
        output::OutputManagerState,
        selection::data_device::DataDeviceState,
        shell::{
            wlr_layer::{KeyboardInteractivity, Layer, WlrLayerShellState},
            xdg::XdgShellState,
        },
        shm::ShmState,
        socket::ListeningSocketSource,
        text_input::TextInputManagerState,
        virtual_keyboard::VirtualKeyboardManagerState,
    },
};

use crate::{
    config::LayoutMode,
    state_file::{ShellState, WorkspaceState},
    workspace::{Workspace, surface_of},
};

pub struct Compositor {
    pub config: crate::config::Config,
    pub start_time: std::time::Instant,
    pub socket_name: OsString,
    pub display_handle: DisplayHandle,

    /// Workspaces （番線）. Only `workspaces[current_workspace]` is
    /// rendered and receives input.
    pub workspaces: Vec<Workspace>,
    pub current_workspace: usize,
    pub loop_signal: LoopSignal,
    pub loop_handle: LoopHandle<'static, Compositor>,

    /// Current cursor image requested by clients (rendered by the udev
    /// backend as a software cursor; the winit host draws its own).
    pub cursor_status: CursorImageStatus,

    /// udev/DRM backend state; `None` when running nested (winit).
    pub udev: Option<Box<crate::backend::udev::UdevData>>,

    // Smithay State
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub layer_shell_state: WlrLayerShellState,
    /// Layer surfaces created before any output existed; mapped once
    /// an output appears.
    pub pending_layers: Vec<(LayerSurface, String)>,
    /// The (single, for now) output, once a backend created it.
    pub output: Option<Output>,
    /// Last state JSON written for the shell, to avoid rewriting.
    published_state: Option<String>,
    pub shm_state: ShmState,
    pub output_manager_state: OutputManagerState,
    pub seat_state: SeatState<Compositor>,
    pub data_device_state: DataDeviceState,
    /// text-input-v3 (apps), input-method-v2 (fcitx5) and
    /// virtual-keyboard-v1 (keys fcitx5 forwards) globals.
    /// See `crate::handlers::input_method`.
    pub text_input_manager_state: TextInputManagerState,
    pub input_method_manager_state: InputMethodManagerState,
    pub virtual_keyboard_manager_state: VirtualKeyboardManagerState,
    pub popups: PopupManager,

    pub seat: Seat<Self>,

    /// Keys whose press triggered a compositor keybind; their release is
    /// not forwarded to clients either. Stored as base (unmodified)
    /// keysyms so releasing Shift before the digit still matches.
    pub suppressed_keys: Vec<Keysym>,
}

impl Compositor {
    pub fn new(event_loop: &mut EventLoop<'static, Self>, display: Display<Self>) -> Self {
        let start_time = std::time::Instant::now();

        let dh = display.handle();

        // Here we initialize implementations of some wayland protocols
        // Some of them require us to implement traits on the Compositor state,
        // you can find those implementations in the `crate::handlers` module

        // Initialize protocols needed for displaying windows
        let compositor_state = CompositorState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&dh);
        let shm_state = ShmState::new::<Self>(&dh, vec![]);
        let popups = PopupManager::default();

        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);

        // Data device is responsible for clipboard and drag-and-drop
        let data_device_state = DataDeviceState::new::<Self>(&dh);

        // Japanese input: text-input-v3 for apps, input-method-v2 for
        // fcitx5, virtual-keyboard-v1 for keys fcitx5 forwards.
        // NOTE: any client may bind the input-method / virtual-keyboard
        // globals for now (same as Smithay's anvil). Restricting them
        // to the input method process we spawned is future work.
        let text_input_manager_state = TextInputManagerState::new::<Self>(&dh);
        let input_method_manager_state =
            InputMethodManagerState::new::<Self, _>(&dh, |_client| true);
        let virtual_keyboard_manager_state =
            VirtualKeyboardManagerState::new::<Self, _>(&dh, |_client| true);

        // A seat is a group of keyboards, pointer and touch devices.
        // A seat typically has a pointer and maintains a keyboard focus and a pointer focus.
        let mut seat_state = SeatState::new();
        let mut seat: Seat<Self> = seat_state.new_wl_seat(&dh, "seat0");

        // Notify clients that we have a keyboard, for the sake of the example we assume that keyboard is always present.
        // You may want to track keyboard hot-plug in real compositor.
        seat.add_keyboard(Default::default(), 200, 25).unwrap();

        // Notify clients that we have a pointer (mouse)
        // Here we assume that there is always pointer plugged in
        seat.add_pointer();

        let config = crate::config::Config::load();
        // 番線: each workspace starts in the configured default layout.
        let workspaces = (0..config.workspaces)
            .map(|_| Workspace::new(config.default_layout))
            .collect();

        // Setup a wayland socket that will be used to accept clients
        let socket_name = Self::init_wayland_listener(display, event_loop);

        // Get the loop signal, used to stop the event loop
        let loop_signal = event_loop.get_signal();
        let loop_handle = event_loop.handle();

        Self {
            config,
            start_time,
            display_handle: dh,

            workspaces,
            current_workspace: 0,
            loop_signal,
            loop_handle,
            cursor_status: CursorImageStatus::default_named(),
            udev: None,
            socket_name,

            compositor_state,
            xdg_shell_state,
            layer_shell_state,
            pending_layers: Vec::new(),
            output: None,
            published_state: None,
            shm_state,
            output_manager_state,
            seat_state,
            data_device_state,
            text_input_manager_state,
            input_method_manager_state,
            virtual_keyboard_manager_state,
            popups,
            seat,
            suppressed_keys: Vec::new(),
        }
    }

    fn init_wayland_listener(
        display: Display<Compositor>,
        event_loop: &mut EventLoop<Self>,
    ) -> OsString {
        // Creates a new listening socket, automatically choosing the next available `wayland` socket name.
        let listening_socket = ListeningSocketSource::new_auto().unwrap();

        // Get the name of the listening socket.
        // Clients will connect to this socket.
        let socket_name = listening_socket.socket_name().to_os_string();

        let loop_handle = event_loop.handle();

        loop_handle
            .insert_source(listening_socket, move |client_stream, _, state| {
                // Inside the callback, you should insert the client into the display.
                //
                // You may also associate some data with the client when inserting the client.
                state
                    .display_handle
                    .insert_client(client_stream, Arc::new(ClientState::default()))
                    .unwrap();
            })
            .expect("Failed to init the wayland event source.");

        // You also need to add the display itself to the event loop, so that client events will be processed by wayland-server.
        loop_handle
            .insert_source(
                Generic::new(display, Interest::READ, Mode::Level),
                |_, display, state| {
                    // Safety: we don't drop the display
                    unsafe {
                        display.get_mut().dispatch_clients(state).unwrap();
                    }
                    Ok(PostAction::Continue)
                },
            )
            .unwrap();

        socket_name
    }

    /// The current workspace （番線）.
    pub fn workspace(&self) -> &Workspace {
        &self.workspaces[self.current_workspace]
    }

    pub fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspaces[self.current_workspace]
    }

    /// The current workspace's space: the only one rendered and
    /// hit-tested.
    pub fn space(&self) -> &Space<Window> {
        &self.workspace().space
    }

    pub fn space_mut(&mut self) -> &mut Space<Window> {
        &mut self.workspace_mut().space
    }

    /// Map an output into every workspace so each 番線 can arrange and
    /// render against it when it becomes current.
    pub fn map_output(&mut self, output: &Output) {
        self.output = Some(output.clone());
        for workspace in &mut self.workspaces {
            workspace.space.map_output(output, (0, 0));
        }
        // Map any layer surfaces that arrived before the output.
        let pending = std::mem::take(&mut self.pending_layers);
        if !pending.is_empty() {
            let mut map = layer_map_for_output(output);
            for (layer, _namespace) in pending {
                let _ = map.map_layer(&layer);
            }
            drop(map);
        }
        self.sync_usable_area();
        self.apply_all_layouts();
    }

    /// Recompute the usable area (output minus layer-shell exclusive
    /// zones, e.g. the 発車標バー） and push it to every workspace.
    /// Returns true if the area changed.
    pub fn sync_usable_area(&mut self) -> bool {
        let Some(output) = self.output.clone() else {
            return false;
        };
        let Some(output_geo) = self.space().output_geometry(&output) else {
            return false;
        };
        let zone = {
            let mut map = layer_map_for_output(&output);
            map.arrange();
            map.non_exclusive_zone()
        };
        let area = smithay::utils::Rectangle::new(output_geo.loc + zone.loc, zone.size);
        let mut changed = false;
        for workspace in &mut self.workspaces {
            if workspace.area() != Some(area) {
                changed = true;
            }
            workspace.set_area(area);
        }
        changed
    }

    /// Snapshot for the shell state file.
    pub fn shell_state(&self) -> ShellState {
        ShellState {
            current: self.current_workspace,
            workspaces: self
                .workspaces
                .iter()
                .map(|ws| WorkspaceState {
                    occupied: !ws.windows.is_empty(),
                    layout: ws.layout,
                })
                .collect(),
        }
    }

    /// Write the shell state file if it changed since last time.
    pub fn publish_state(&mut self) {
        let json = self.shell_state().to_json();
        if self.published_state.as_deref() == Some(json.as_str()) {
            return;
        }
        let path = crate::state_file::state_file_path();
        match crate::state_file::write_state(&path, &self.shell_state()) {
            Ok(()) => self.published_state = Some(json),
            Err(err) => eprintln!("gauge-comp: failed to write {}: {err}", path.display()),
        }
    }

    /// Re-arrange every workspace (e.g. after an output resize).
    pub fn apply_all_layouts(&mut self) {
        for workspace in &mut self.workspaces {
            workspace.apply_layout();
        }
    }

    /// Topmost layer surface under `pos` on one of `layers`, with the
    /// surface and its location. `pos` is in global logical coords.
    pub fn layer_under(
        &self,
        pos: Point<f64, Logical>,
        layers: &[Layer],
    ) -> Option<(LayerSurface, WlSurface, Point<f64, Logical>)> {
        let output = self.output.as_ref()?;
        let output_geo = self.space().output_geometry(output)?;
        let map = layer_map_for_output(output);
        for layer_kind in layers {
            if let Some(layer) = map.layer_under(*layer_kind, pos - output_geo.loc.to_f64()) {
                let layer_loc = map.layer_geometry(layer)?.loc;
                if let Some((surface, loc)) = layer.surface_under(
                    pos - output_geo.loc.to_f64() - layer_loc.to_f64(),
                    WindowSurfaceType::ALL,
                ) {
                    return Some((
                        layer.clone(),
                        surface,
                        (loc + layer_loc + output_geo.loc).to_f64(),
                    ));
                }
            }
        }
        None
    }

    pub fn surface_under(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        // Overlay/top layers above windows, bottom/background below.
        if let Some((_, surface, loc)) = self.layer_under(pos, &[Layer::Overlay, Layer::Top]) {
            return Some((surface, loc));
        }
        if let Some(found) = self
            .space()
            .element_under(pos)
            .and_then(|(window, location)| {
                window
                    .surface_under(pos - location.to_f64(), WindowSurfaceType::ALL)
                    .map(|(s, p)| (s, (p + location).to_f64()))
            })
        {
            return Some(found);
        }
        self.layer_under(pos, &[Layer::Bottom, Layer::Background])
            .map(|(_, surface, loc)| (surface, loc))
    }

    /// The topmost layer surface demanding exclusive keyboard focus
    /// (top/overlay layer only, per wlr-layer-shell convention).
    pub fn exclusive_layer_surface(&self) -> Option<WlSurface> {
        self.layer_shell_state
            .layer_surfaces()
            .rev()
            .find(|layer| {
                layer.alive()
                    && layer.with_cached_state(|state| {
                        state.keyboard_interactivity == KeyboardInteractivity::Exclusive
                            && matches!(state.layer, Layer::Top | Layer::Overlay)
                    })
            })
            .map(|layer| layer.wl_surface().clone())
    }

    /// Give keyboard focus to a layer surface (exclusive / on-demand),
    /// deactivating windows.
    pub fn focus_layer_surface(&mut self, surface: WlSurface) {
        if self
            .seat
            .get_keyboard()
            .and_then(|keyboard| keyboard.current_focus())
            .as_ref()
            == Some(&surface)
        {
            return; // already focused; called every frame for exclusive
        }
        for candidate in &self.workspace().windows {
            candidate.set_activated(false);
            candidate.toplevel().unwrap().send_pending_configure();
        }
        if let Some(keyboard) = self.seat.get_keyboard()
            && keyboard.current_focus().as_ref() != Some(&surface)
        {
            let serial = SERIAL_COUNTER.next_serial();
            keyboard.set_focus(self, Some(surface), serial);
        }
    }

    /// Find a window on any workspace (for commits/popups, which can
    /// arrive for hidden windows too).
    pub fn find_window(&self, surface: &WlSurface) -> Option<Window> {
        self.workspaces.iter().find_map(|ws| ws.window(surface))
    }

    pub fn workspace_index_of(&self, surface: &WlSurface) -> Option<usize> {
        self.workspaces.iter().position(|ws| ws.contains(surface))
    }

    /// The window with keyboard focus, if it is on the current 番線.
    pub fn focused_window(&self) -> Option<Window> {
        let focus = self.seat.get_keyboard()?.current_focus()?;
        self.workspace().window(&focus)
    }

    /// Focus a window on the current workspace (or clear focus).
    /// Updates activated states and the workspace's last-focused memory.
    pub fn focus_window(&mut self, window: Option<Window>) {
        let focus_surface = window.as_ref().map(surface_of);
        for candidate in &self.workspace().windows {
            candidate.set_activated(Some(surface_of(candidate)) == focus_surface);
            candidate.toplevel().unwrap().send_pending_configure();
        }
        if let Some(surface) = &focus_surface {
            self.workspace_mut().last_focused = Some(surface.clone());
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            let serial = SERIAL_COUNTER.next_serial();
            keyboard.set_focus(self, focus_surface, serial);
        }
    }

    /// Recompute pointer focus from the current pointer location, so a
    /// 番線 switch does not leave input going to a hidden window.
    pub fn refresh_pointer_focus(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let location = pointer.current_location();
        let under = self.surface_under(location);
        let serial = SERIAL_COUNTER.next_serial();
        pointer.motion(
            self,
            under,
            &smithay::input::pointer::MotionEvent {
                location,
                serial,
                time: smithay::backend::input::InputTime::now(),
            },
        );
        pointer.frame(self);
    }

    /// A new toplevel appeared: put it on the current 番線 and focus it
    /// (so the initial terminal accepts typing immediately).
    pub fn add_window(&mut self, window: Window) {
        self.workspace_mut().add_window(window.clone());
        self.focus_window(Some(window));
        self.publish_state();
    }

    /// 転線: switch to workspace `index` (0-based). Focus goes to the
    /// window last focused there, or nowhere if it is empty.
    pub fn switch_workspace(&mut self, index: usize) {
        if index >= self.workspaces.len() || index == self.current_workspace {
            return;
        }
        // Deactivate the window we are leaving.
        if let Some(window) = self.focused_window() {
            window.set_activated(false);
            window.toplevel().unwrap().send_pending_configure();
        }
        self.current_workspace = index;
        self.workspace_mut().apply_layout();
        let target = self
            .workspace()
            .last_focused
            .clone()
            .and_then(|surface| self.workspace().window(&surface))
            // In fullscreen mode only the target is visible; focus it.
            .filter(|window| self.space().element_location(window).is_some())
            .or_else(|| {
                // Fall back to the topmost visible window.
                self.space().elements().last().cloned()
            });
        self.focus_window(target);
        self.refresh_pointer_focus();
        eprintln!(
            "gauge-comp: {}番線 ({})",
            index + 1,
            self.workspace().layout.name()
        );
        self.publish_state();
    }

    /// 入換: move the focused window to workspace `index`, staying on
    /// the current 番線. Focus falls back to another visible window.
    pub fn move_focused_to_workspace(&mut self, index: usize) {
        if index >= self.workspaces.len() || index == self.current_workspace {
            return;
        }
        let Some(window) = self.focused_window() else {
            return;
        };
        let surface = surface_of(&window);
        let saved = self.workspace_mut().take_saved_geometry(&surface);
        self.workspace_mut().remove_window(&surface);
        if let Some(geo) = saved {
            self.workspaces[index].set_saved_geometry(surface.clone(), geo);
        }
        self.workspaces[index].add_window(window);
        self.workspaces[index].last_focused = Some(surface);
        // Focus the topmost remaining visible window, if any.
        let fallback = self.space().elements().last().cloned();
        self.focus_window(fallback);
        self.refresh_pointer_focus();
        eprintln!("gauge-comp: 車両を{}番線へ入換", index + 1);
        self.publish_state();
    }

    /// Super+T: cycle the current 番線's layout
    /// Floating （普通） → Tiling （編成） → Fullscreen （特急） → Floating.
    pub fn cycle_layout(&mut self) {
        let next = self.workspace().layout.next();
        if next == LayoutMode::Fullscreen {
            // The focused window becomes the 特急 (fullscreen) window.
            if let Some(window) = self.focused_window() {
                self.workspace_mut()
                    .set_fullscreen_target(surface_of(&window));
            }
        }
        self.workspace_mut().set_layout(next);
        // Keep focus on a visible window.
        if self
            .focused_window()
            .is_none_or(|w| self.space().element_location(&w).is_none())
        {
            let target = self.space().elements().last().cloned();
            self.focus_window(target);
        }
        self.refresh_pointer_focus();
        eprintln!(
            "gauge-comp: {}番線 layout = {}",
            self.current_workspace + 1,
            next.name()
        );
        self.publish_state();
    }

    /// Per-frame housekeeping: drop destroyed windows on every 番線,
    /// re-arrange where needed, and refresh spaces (output enter/leave).
    pub fn refresh(&mut self) {
        let mut current_changed = false;
        for (index, workspace) in self.workspaces.iter_mut().enumerate() {
            if workspace.retain_alive() && index == self.current_workspace {
                current_changed = true;
            }
            workspace.space.refresh();
        }
        if current_changed {
            // The focused window may have closed; fall back gracefully.
            if self.focused_window().is_none() {
                let target = self.space().elements().last().cloned();
                if target.is_some() {
                    self.focus_window(target);
                }
            }
            self.refresh_pointer_focus();
        }
        self.popups.cleanup();
        if let Some(output) = self.output.clone() {
            layer_map_for_output(&output).cleanup();
        }
        // Exclusive layer surfaces hold keyboard focus while they live;
        // when they go away, hand focus back to a window.
        if let Some(surface) = self.exclusive_layer_surface() {
            self.focus_layer_surface(surface);
        } else if let Some(keyboard) = self.seat.get_keyboard()
            && let Some(focus) = keyboard.current_focus()
            && self.find_window(&focus).is_none()
        {
            // Focus was on a layer surface that is gone or no longer
            // exclusive.
            let target = self.space().elements().last().cloned();
            self.focus_window(target);
        }
        self.publish_state();
    }
}

/// Data associated with a wayland client that connects to Compositor.
/// One instance of this type per client.
#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}
