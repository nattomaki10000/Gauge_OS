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
        compositor::{CompositorClientState, CompositorState, with_states},
        dmabuf::{DmabufGlobal, DmabufState, ImportNotifier},
        input_method::InputMethodManagerState,
        output::OutputManagerState,
        selection::{data_device::DataDeviceState, primary_selection::PrimarySelectionState},
        session_lock::{LockSurface, SessionLockManagerState, SessionLocker},
        shell::{
            wlr_layer::{KeyboardInteractivity, Layer, WlrLayerShellState},
            xdg::{XdgShellState, XdgToplevelSurfaceData},
        },
        shm::ShmState,
        socket::ListeningSocketSource,
        text_input::TextInputManagerState,
        virtual_keyboard::VirtualKeyboardManagerState,
        xwayland_keyboard_grab::XWaylandKeyboardGrabState,
        xwayland_shell::XWaylandShellState,
    },
    xwayland::{X11Wm, XWayland, XWaylandEvent},
};

use crate::{
    config::LayoutMode,
    state_file::{ShellAction, ShellState, WindowState, WorkspaceState},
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
    /// Super+D press counter, published in the state file; the shell
    /// toggles the launcher （発車） whenever it changes.
    launcher_toggle: u64,
    /// Super+O press counter, published in the state file; the shell
    /// toggles the overview （編成表） whenever it changes.
    overview_toggle: u64,
    /// Super+, press counter, published in the state file; the shell
    /// toggles the settings overlay （運転台） whenever it changes.
    settings_toggle: u64,
    /// Stable IDs for windows, published in the state file so the
    /// shell can refer to a window in a command (overview focus).
    /// Assigned on first sight, pruned when the window dies.
    window_ids: Vec<(Window, u64)>,
    next_window_id: u64,
    /// Seq of the last shell command executed (or already on disk
    /// at startup, so a stale command.json is never re-executed).
    last_command_seq: u64,
    /// (mtime, len) of command.json at last check, to avoid
    /// re-reading it every frame.
    last_command_stamp: Option<(std::time::SystemTime, u64)>,
    pub shm_state: ShmState,
    /// linux-dmabuf-v1 global state. The global itself is created
    /// by the backend once it has a renderer (see
    /// `crate::handlers::dmabuf`); `None` until then, or when the
    /// renderer reports no linear formats.
    pub dmabuf_state: DmabufState,
    pub dmabuf_global: Option<DmabufGlobal>,
    /// Whether screencopy may offer dmabuf buffers (portal
    /// screen sharing). Set by `init_dmabuf`.
    pub dmabuf_screencopy: bool,
    /// Dmabuf imports waiting for renderer validation on the next
    /// backend frame.
    pub pending_dmabuf_imports:
        Vec<(smithay::backend::allocator::dmabuf::Dmabuf, ImportNotifier)>,
    pub output_manager_state: OutputManagerState,
    pub seat_state: SeatState<Compositor>,
    pub data_device_state: DataDeviceState,
    /// Primary selection (middle-click paste), also bridged to X11.
    pub primary_selection_state: PrimarySelectionState,
    /// xwayland-shell-v1 global (associates X11 windows with their
    /// wl_surfaces). See `crate::handlers::x11`.
    pub xwayland_shell_state: XWaylandShellState,
    /// The X11 window manager, once XWayland is ready. `None` when
    /// XWayland is disabled, not installed, or has crashed — the
    /// compositor keeps running without X11 support then.
    pub xwm: Option<X11Wm>,
    /// X display number of our XWayland (children get
    /// `DISPLAY=:<n>`), once spawned.
    pub xdisplay: Option<u32>,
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

    /// A built-in screenshot (PrintScreen / Super+Shift+S) waiting
    /// for the next backend frame. See `crate::screenshot`.
    pub pending_screenshot: bool,
    /// wlr-screencopy copy requests waiting for the next backend
    /// frame. See `crate::handlers::screencopy`.
    pub screencopy_queue: Vec<crate::handlers::screencopy::PendingScreencopy>,

    /// ext-session-lock-v1 global （入庫）. See `crate::lock`.
    pub session_lock_state: SessionLockManagerState,
    /// Lock state machine (unlocked / locking / locked / defunct).
    pub lock_phase: crate::lock::LockPhase,
    /// Lock confirmation waiting for the first cleared frame
    /// before the `locked` event is sent.
    pub pending_locker: Option<SessionLocker>,
    /// The ext-session-lock object that owns the lock, if any.
    /// Lock surfaces from any other lock object are ignored.
    pub current_lock: Option<
        smithay::reexports::wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1,
    >,
    /// Mapped lock surfaces, one per output (single output for
    /// now, but kept per-output like the protocol).
    pub lock_surfaces: Vec<(Output, LockSurface)>,
    /// Solid black background element drawn under lock surfaces.
    pub lock_background: smithay::backend::renderer::element::solid::SolidColorBuffer,
    /// When the lock command was last spawned (Super+L), for the
    /// double-spawn cooldown in `crate::lock`.
    pub lock_spawned_at: Option<std::time::Instant>,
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
        let primary_selection_state = PrimarySelectionState::new::<Self>(&dh);

        // XWayland: xwayland-shell-v1 for surface association and the
        // keyboard-grab protocol XWayland uses for X11 grabs. The
        // server itself is started later (see `start_xwayland`), once
        // a backend exists.
        let xwayland_shell_state = XWaylandShellState::new::<Self>(&dh);
        XWaylandKeyboardGrabState::new::<Self>(&dh);

        // Japanese input: text-input-v3 for apps, input-method-v2 for
        // fcitx5, virtual-keyboard-v1 for keys fcitx5 forwards.
        // NOTE: any client may bind the input-method / virtual-keyboard
        // globals for now (same as Smithay's anvil). Restricting them
        // to the input method process we spawned is future work.
        // Session lock （入庫）: ext-session-lock-v1, swaylock by
        // default. Any client may bind the global (same caveat as
        // input-method below); only one locker is accepted at a
        // time, see `crate::lock`.
        let session_lock_state = SessionLockManagerState::new::<Self, _>(&dh, |_client| true);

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
            .map(|_| {
                let mut ws = Workspace::new(config.default_layout);
                ws.set_formation_ratio(config.formation_width_ratio);
                ws.set_animations(config.animations, config.animation_ms);
                ws
            })
            .collect();

        // Setup a wayland socket that will be used to accept clients
        let socket_name = Self::init_wayland_listener(display, event_loop);

        // Get the loop signal, used to stop the event loop
        let loop_signal = event_loop.get_signal();
        let loop_handle = event_loop.handle();

        let state = Self {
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
            launcher_toggle: 0,
            overview_toggle: 0,
            settings_toggle: 0,
            window_ids: Vec::new(),
            next_window_id: 1,
            // A command file left over from a previous compositor
            // run must not execute again: start from its seq.
            last_command_seq: crate::state_file::read_command(
                &crate::state_file::command_file_path(),
            )
            .map(|command| command.seq)
            .unwrap_or(0),
            last_command_stamp: None,
            shm_state,
            dmabuf_state: DmabufState::new(),
            dmabuf_global: None,
            dmabuf_screencopy: false,
            pending_dmabuf_imports: Vec::new(),
            output_manager_state,
            seat_state,
            data_device_state,
            primary_selection_state,
            xwayland_shell_state,
            xwm: None,
            xdisplay: None,
            text_input_manager_state,
            input_method_manager_state,
            virtual_keyboard_manager_state,
            popups,
            seat,
            suppressed_keys: Vec::new(),
            pending_screenshot: false,
            screencopy_queue: Vec::new(),
            session_lock_state,
            lock_phase: crate::lock::LockPhase::default(),
            pending_locker: None,
            current_lock: None,
            lock_surfaces: Vec::new(),
            lock_background: crate::lock::new_lock_background(),
            lock_spawned_at: None,
        };
        // wlr-screencopy-unstable-v1 for grim & friends.
        state.init_screencopy();
        state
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

    /// Stable ID for a window, assigned on first sight.
    fn window_id(&mut self, window: &Window) -> u64 {
        if let Some((_, id)) = self.window_ids.iter().find(|(w, _)| w == window) {
            return *id;
        }
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.wrapping_add(1).max(1);
        self.window_ids.push((window.clone(), id));
        id
    }

    /// Snapshot for the shell state file, including each 番線's
    /// window list （編成表） with titles. Called from
    /// [`Compositor::publish_state`], which runs every frame and
    /// only writes when the JSON changed, so title changes reach
    /// the shell without a dedicated hook (the xdg-shell
    /// `title_changed` / X11 `property_notify` handlers also call
    /// `publish_state` for immediacy).
    pub fn shell_state(&mut self) -> ShellState {
        // Assign IDs up front (needs &mut self) before borrowing
        // the workspaces for the snapshot.
        let all_windows: Vec<Window> = self
            .workspaces
            .iter()
            .flat_map(|ws| ws.windows.iter().cloned())
            .collect();
        for window in &all_windows {
            self.window_id(window);
        }
        let focused = self.focused_window();
        let id_of = |window: &Window| {
            self.window_ids
                .iter()
                .find(|(w, _)| w == window)
                .map(|(_, id)| *id)
                .unwrap_or(0)
        };
        ShellState {
            current: self.current_workspace,
            launcher_toggle: self.launcher_toggle,
            overview_toggle: self.overview_toggle,
            settings_toggle: self.settings_toggle,
            workspaces: self
                .workspaces
                .iter()
                .map(|ws| WorkspaceState {
                    occupied: !ws.windows.is_empty(),
                    layout: ws.layout,
                    windows: ws
                        .windows
                        .iter()
                        .map(|window| {
                            let (title, app_id) = window_title_app_id(window);
                            WindowState {
                                id: id_of(window),
                                title,
                                app_id,
                                focused: focused.as_ref() == Some(window),
                            }
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    /// Write the shell state file if it changed since last time.
    pub fn publish_state(&mut self) {
        let state = self.shell_state();
        let json = state.to_json();
        if self.published_state.as_deref() == Some(json.as_str()) {
            return;
        }
        let path = crate::state_file::state_file_path();
        match crate::state_file::write_state(&path, &state) {
            Ok(()) => self.published_state = Some(json),
            Err(err) => eprintln!("gauge-comp: failed to write {}: {err}", path.display()),
        }
    }

    /// Super+D: ask the shell to open/close the launcher （発車）.
    /// The launcher UI lives in the shell process; all we do is bump
    /// the counter in the state file it polls. (Stopgap until a real
    /// shell protocol exists.)
    pub fn toggle_launcher(&mut self) {
        if self.is_locked() {
            return;
        }
        self.launcher_toggle = self.launcher_toggle.wrapping_add(1);
        eprintln!("gauge-comp: launcher toggle ({})", self.launcher_toggle);
        self.publish_state();
    }

    /// Super+O: ask the shell to open/close the overview （編成表）,
    /// the same counter mechanism as the launcher.
    pub fn toggle_overview(&mut self) {
        if self.is_locked() {
            return;
        }
        self.overview_toggle = self.overview_toggle.wrapping_add(1);
        eprintln!("gauge-comp: overview toggle ({})", self.overview_toggle);
        self.publish_state();
    }

    /// Super+,: ask the shell to open/close the settings overlay
    /// （運転台）, the same counter mechanism as the launcher.
    pub fn toggle_settings(&mut self) {
        if self.is_locked() {
            return;
        }
        self.settings_toggle = self.settings_toggle.wrapping_add(1);
        eprintln!("gauge-comp: settings toggle ({})", self.settings_toggle);
        self.publish_state();
    }

    /// Check `command.json` for a new shell command (overview
    /// focus / 転線） and execute it. Called every frame from
    /// [`Compositor::refresh`]; the file is only re-read when its
    /// mtime/length changed, and a command runs only when its seq
    /// is newer than the last one seen, so the same file is never
    /// executed twice.
    pub fn poll_shell_command(&mut self) {
        let path = crate::state_file::command_file_path();
        let Ok(metadata) = std::fs::metadata(&path) else {
            return; // no command file (yet)
        };
        let stamp = (
            metadata.modified().unwrap_or(std::time::UNIX_EPOCH),
            metadata.len(),
        );
        if self.last_command_stamp == Some(stamp) {
            return;
        }
        self.last_command_stamp = Some(stamp);
        let Some(command) = crate::state_file::read_command(&path) else {
            eprintln!("gauge-comp: ignoring malformed {}", path.display());
            return;
        };
        if command.seq <= self.last_command_seq {
            return; // stale or already executed
        }
        self.last_command_seq = command.seq;
        if self.is_locked() {
            // 入庫中に届いたシェルコマンド（転線・フォーカス）は
            // 実行せず捨てる。解除後に古いコマンドが効かないよう
            // seq だけ進めておく。
            eprintln!("gauge-comp: 入庫中のためシェルコマンドを破棄しました");
            return;
        }
        self.execute_shell_action(command.action);
    }

    fn execute_shell_action(&mut self, action: ShellAction) {
        match action {
            ShellAction::SwitchWorkspace { workspace } => {
                if workspace < self.workspaces.len() {
                    eprintln!("gauge-comp: 編成表から{}番線へ転線", workspace + 1);
                    self.switch_workspace(workspace);
                } else {
                    eprintln!("gauge-comp: shell command for unknown workspace {workspace}");
                }
            }
            ShellAction::FocusWindow {
                workspace: _hint,
                window_id,
            } => {
                // Look the window up by ID across all 番線： it may
                // have been moved （入換） or closed since the shell
                // snapshot was taken.
                let found = self.window_ids.iter().find_map(|(window, id)| {
                    if *id != window_id {
                        return None;
                    }
                    self.workspaces
                        .iter()
                        .position(|ws| ws.contains_window(window))
                        .map(|index| (index, window.clone()))
                });
                let Some((index, window)) = found else {
                    eprintln!(
                        "gauge-comp: shell command for unknown window id {window_id}                          (closed already?)"
                    );
                    return;
                };
                if index != self.current_workspace {
                    self.switch_workspace(index);
                }
                // In 特急 (fullscreen) mode only the target window is
                // visible; make the chosen window the target.
                if self.workspace().layout == LayoutMode::Fullscreen
                    && self.workspace().fullscreen_target() != Some(&window)
                {
                    self.workspace_mut().set_fullscreen_target(window.clone());
                    self.workspace_mut().apply_layout();
                }
                self.space_mut().raise_element(&window, true);
                self.focus_window(Some(window));
                self.refresh_pointer_focus();
                eprintln!(
                    "gauge-comp: 編成表から{}番線の車両 (id {window_id}) へ転線・フォーカス",
                    index + 1
                );
                self.publish_state();
            }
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
        // While locked （入庫） the pointer can only ever be over
        // the lock surface; windows and layers get no input.
        if self.is_locked() {
            return self.lock_surface_under(pos);
        }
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
        if self.is_locked() {
            return None;
        }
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
        if self.is_locked() {
            return; // 入庫中はロック画面だけがフォーカスを持つ
        }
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
            if let Some(toplevel) = candidate.toplevel() {
                toplevel.send_pending_configure();
            }
        }
        if let Some(keyboard) = self.seat.get_keyboard()
            && keyboard.current_focus().as_ref() != Some(&surface)
        {
            let serial = SERIAL_COUNTER.next_serial();
            keyboard.set_focus(self, Some(surface), serial);
        }
    }

    /// Find a window on any workspace (for commits/popups, which can
    /// arrive for hidden windows too). Includes X11 override-redirect
    /// windows.
    pub fn find_window(&self, surface: &WlSurface) -> Option<Window> {
        self.workspaces
            .iter()
            .find_map(|ws| ws.any_window_by_surface(surface))
    }

    /// Find a managed window (not override-redirect) on any workspace
    /// by its X11 surface, with the workspace index.
    pub fn find_x11_window(
        &self,
        surface: &smithay::xwayland::X11Surface,
    ) -> Option<(usize, Window)> {
        self.workspaces
            .iter()
            .enumerate()
            .find_map(|(index, ws)| ws.window_by_x11(surface).map(|window| (index, window)))
    }

    /// Find an override-redirect window on any workspace by its X11
    /// surface, with the workspace index.
    pub fn find_override_redirect(
        &self,
        surface: &smithay::xwayland::X11Surface,
    ) -> Option<(usize, Window)> {
        self.workspaces.iter().enumerate().find_map(|(index, ws)| {
            ws.override_redirect_by_x11(surface)
                .map(|window| (index, window))
        })
    }

    pub fn workspace_index_of(&self, surface: &WlSurface) -> Option<usize> {
        self.workspaces
            .iter()
            .position(|ws| ws.contains_surface(surface))
    }

    /// The window with keyboard focus, if it is on the current 番線.
    pub fn focused_window(&self) -> Option<Window> {
        let focus = self.seat.get_keyboard()?.current_focus()?;
        self.workspace().window_by_surface(&focus)
    }

    /// Focus a window on the current workspace (or clear focus).
    /// Updates activated states and the workspace's last-focused memory.
    pub fn focus_window(&mut self, window: Option<Window>) {
        if self.is_locked() {
            // 入庫中はウィンドウへフォーカスを渡さない。解除時に
            // last_focused へ戻すので、ここでは何もしない。
            return;
        }
        // An X11 window may not have its wl_surface yet; then focus
        // is cleared for now and `map_window_request` focuses again
        // once association has happened (in practice XWayland
        // associates before mapping).
        let focus_surface = window.as_ref().and_then(surface_of);
        for candidate in &self.workspace().windows {
            candidate.set_activated(Some(candidate) == window.as_ref());
            if let Some(toplevel) = candidate.toplevel() {
                toplevel.send_pending_configure();
            }
        }
        if let Some(window) = &window {
            self.workspace_mut().last_focused = Some(window.clone());
            // 連結: scroll the focused car into view.
            self.workspace_mut().ensure_visible(window);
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

    /// Start XWayland (X11 application support) as a child process.
    ///
    /// Picks a free X display number up front so `DISPLAY` can be set
    /// in our environment before the shell / input method / initial
    /// client are spawned — they all inherit it. If the `Xwayland`
    /// binary is missing or the server dies, we log a warning, clear
    /// `DISPLAY`, and keep running without X11 support. Called once
    /// from `main` when `config.xwayland` is on; when it is off,
    /// `main` clears `DISPLAY` itself so children cannot reach a
    /// host session's X server in nested mode.
    pub fn start_xwayland(&mut self) {
        use std::process::Stdio;

        // Find a display number that looks free, then spawn. The
        // socket/lock check is a hint only (another server could grab
        // the number in between); if spawning fails for a reason
        // other than a missing binary, try the next number.
        let mut spawned = None;
        for display in 0..32u32 {
            if !xdisplay_looks_free(display) {
                continue;
            }
            match XWayland::spawn(
                &self.display_handle,
                display,
                std::iter::empty::<(String, String)>(),
                std::iter::empty::<String>(),
                true,
                Stdio::inherit(),
                Stdio::inherit(),
                |_| (),
            ) {
                Ok(pair) => {
                    spawned = Some((display, pair));
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    eprintln!(
                        "gauge-comp: Xwayland not found; X11 apps unavailable \
                         (install the xwayland package, or set xwayland = false \
                         in ~/.config/gauge/config.toml)"
                    );
                    break;
                }
                Err(err) => {
                    eprintln!("gauge-comp: could not start XWayland on :{display}: {err}");
                }
            }
        }
        let Some((display, (xwayland, client))) = spawned else {
            unsafe { std::env::remove_var("DISPLAY") };
            return;
        };

        // Children spawned from here on (shell, fcitx5, terminal, and
        // anything they launch) reach our XWayland via DISPLAY.
        unsafe { std::env::set_var("DISPLAY", format!(":{display}")) };
        self.xdisplay = Some(display);
        eprintln!("gauge-comp: XWayland starting on DISPLAY=:{display}");

        let display_handle = self.display_handle.clone();
        let ret = self
            .loop_handle
            .insert_source(xwayland, move |event, _, data| match event {
                XWaylandEvent::Ready { x11_socket, .. } => {
                    match X11Wm::start_wm(
                        data.loop_handle.clone(),
                        &display_handle,
                        x11_socket,
                        client.clone(),
                    ) {
                        Ok(mut wm) => {
                            // Default X cursor: same arrow bitmap as
                            // the udev software cursor.
                            let (pixels, size, hotspot) =
                                crate::backend::cursor::default_cursor_rgba();
                            if let Err(err) = wm.set_cursor(&pixels, size, hotspot) {
                                eprintln!("gauge-comp: could not set XWayland cursor: {err}");
                            }
                            data.xwm = Some(wm);
                            eprintln!("gauge-comp: XWayland ready");
                            // Load ~/.Xresources so X11 apps pick up
                            // font settings (xterm's double-size
                            // font for Japanese, etc.) without the
                            // user running xrdb by hand each session.
                            if data.config.xresources {
                                spawn_xrdb();
                            }
                        }
                        Err(err) => {
                            eprintln!("gauge-comp: could not attach X11 window manager: {err}");
                        }
                    }
                }
                XWaylandEvent::Error => {
                    eprintln!(
                        "gauge-comp: XWayland crashed on startup; \
                         continuing without X11 support"
                    );
                    data.xwm = None;
                    data.xdisplay = None;
                    unsafe { std::env::remove_var("DISPLAY") };
                }
            });
        if let Err(err) = ret {
            eprintln!("gauge-comp: could not watch XWayland: {err}");
            unsafe { std::env::remove_var("DISPLAY") };
            self.xdisplay = None;
        }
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
            if let Some(toplevel) = window.toplevel() {
                toplevel.send_pending_configure();
            }
        }
        let direction = (index as i32 - self.current_workspace as i32).signum();
        self.current_workspace = index;
        // 転線: the new 番線 slides in from the direction of travel.
        self.workspace_mut().start_slide(direction);
        self.workspace_mut().apply_layout();
        let target = self
            .workspace()
            .last_focused
            .clone()
            .filter(|window| self.workspace().contains_window(window))
            // In fullscreen mode only the target is visible; focus it.
            .filter(|window| self.space().element_location(window).is_some())
            .or_else(|| self.workspace().topmost_visible_window());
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
        let saved = self.workspace_mut().take_saved_geometry(&window);
        self.workspace_mut().remove_window(&window);
        if let Some(geo) = saved {
            self.workspaces[index].set_saved_geometry(window.clone(), geo);
        }
        self.workspaces[index].add_window(window.clone());
        self.workspaces[index].last_focused = Some(window);
        // Focus the topmost remaining visible window, if any.
        let fallback = self.workspace().topmost_visible_window();
        self.focus_window(fallback);
        self.refresh_pointer_focus();
        eprintln!("gauge-comp: 車両を{}番線へ入換", index + 1);
        self.publish_state();
    }

    /// Super+Left/Right: focus the previous/next window in 号車順
    /// (wrapping). In 連結 the row scrolls to follow.
    pub fn focus_neighbor(&mut self, direction: i32) {
        let windows = self.workspace().windows.clone();
        if windows.is_empty() {
            return;
        }
        let current = self
            .focused_window()
            .and_then(|w| windows.iter().position(|c| *c == w));
        let next = match current {
            Some(index) => {
                (index as i32 + direction.signum()).rem_euclid(windows.len() as i32) as usize
            }
            None if direction < 0 => windows.len() - 1,
            None => 0,
        };
        self.focus_window(Some(windows[next].clone()));
        self.refresh_pointer_focus();
        self.publish_state();
    }

    /// Super+T: cycle the current 番線's layout
    /// Floating （普通） → Tiling （編成） → Formation （連結） →
    /// Fullscreen （特急） → Floating (連結 skipped when
    /// `formation_in_cycle = false`).
    pub fn cycle_layout(&mut self) {
        let next = self
            .workspace()
            .layout
            .next_in_cycle(self.config.formation_in_cycle);
        if next == LayoutMode::Fullscreen {
            // The focused window becomes the 特急 (fullscreen) window.
            if let Some(window) = self.focused_window() {
                self.workspace_mut().set_fullscreen_target(window);
            }
        }
        self.workspace_mut().set_layout(next);
        if let Some(window) = self.focused_window() {
            self.workspace_mut().ensure_visible(&window);
        }
        // Keep focus on a visible window.
        if self
            .focused_window()
            .is_none_or(|w| self.space().element_location(&w).is_none())
        {
            let target = self.workspace().topmost_visible_window();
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
        // 入庫まわり: ロッククライアントの死亡検知と、黒画面を
        // 提示したあとの locked 通知。refresh は両バックエンドが
        // フレーム提示直後に呼ぶので、ここで確認してよい。
        self.check_lock_health();
        self.confirm_pending_lock();
        // Forget IDs of windows that are gone.
        {
            use smithay::utils::IsAlive;
            self.window_ids.retain(|(window, _)| window.alive());
        }
        let mut current_changed = false;
        let now = std::time::Instant::now();
        for (index, workspace) in self.workspaces.iter_mut().enumerate() {
            if workspace.retain_alive() && index == self.current_workspace {
                current_changed = true;
            }
            // 動き: advance tweens (連結 scroll, 転線 slide,
            // position interpolation). Both backends present a
            // frame every vblank/redraw and call refresh right
            // after, so this paces animation to the display
            // without extra timers; idle workspaces do nothing.
            workspace.tick_animations(now);
            workspace.space.refresh();
        }
        if current_changed {
            // The focused window may have closed; fall back gracefully.
            if self.focused_window().is_none() {
                let target = self.workspace().topmost_visible_window();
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
        } else if !self.is_locked()
            && let Some(keyboard) = self.seat.get_keyboard()
            && let Some(focus) = keyboard.current_focus()
            && self.find_window(&focus).is_none()
        {
            // Focus was on a layer surface that is gone or no longer
            // exclusive.
            let target = self.workspace().topmost_visible_window();
            self.focus_window(target);
        }
        // Shell commands (overview focus / 転線） run last so their
        // focus decision is not overwritten by the exclusive-layer
        // handling above while the overview surface is closing.
        self.poll_shell_command();
        self.publish_state();
    }
}

/// (title, app_id) for the state file. xdg-shell windows report
/// both through their toplevel role attributes; X11 windows report
/// the WM_NAME title and WM_CLASS class (instance as fallback).
/// Either may be empty; the shell decides what to display.
fn window_title_app_id(window: &Window) -> (String, String) {
    if let Some(toplevel) = window.toplevel() {
        return with_states(toplevel.wl_surface(), |states| match states
            .data_map
            .get::<XdgToplevelSurfaceData>()
        {
            Some(data) => {
                let data = data.lock().unwrap();
                (
                    data.title.clone().unwrap_or_default(),
                    data.app_id.clone().unwrap_or_default(),
                )
            }
            None => (String::new(), String::new()),
        });
    }
    if let Some(x11) = window.x11_surface() {
        let class = x11.class();
        let app_id = if class.is_empty() {
            x11.instance()
        } else {
            class
        };
        return (x11.title(), app_id);
    }
    (String::new(), String::new())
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

/// Run `xrdb -merge ~/.Xresources` in a thread, if the file
/// exists. Failures (xrdb not installed, bad file) are logged only;
/// X11 apps then just use their defaults. `DISPLAY` is already set
/// in our environment and inherited by the child.
fn spawn_xrdb() {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let path = std::path::PathBuf::from(home).join(".Xresources");
    if !path.is_file() {
        return;
    }
    std::thread::spawn(move || {
        match std::process::Command::new("xrdb")
            .arg("-merge")
            .arg(&path)
            .status()
        {
            Ok(status) if status.success() => {
                eprintln!("gauge-comp: loaded {} via xrdb", path.display());
            }
            Ok(status) => {
                eprintln!(
                    "gauge-comp: xrdb -merge {} failed ({status})",
                    path.display()
                );
            }
            Err(err) => {
                eprintln!(
                    "gauge-comp: could not run xrdb ({err}); ~/.Xresources not loaded                      (install x11-xserver-utils, or set xresources = false)"
                );
            }
        }
    });
}

/// Whether X display `n` looks unused: no socket in /tmp/.X11-unix
/// and no lock file. A hint for picking a number before spawning
/// XWayland; the spawn itself is the real test.
fn xdisplay_looks_free(n: u32) -> bool {
    !std::path::Path::new(&format!("/tmp/.X11-unix/X{n}")).exists()
        && !std::path::Path::new(&format!("/tmp/.X{n}-lock")).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdisplay_probe_uses_socket_and_lock_paths() {
        // A display number far beyond anything in use here is free;
        // the probe must not panic on missing directories either.
        assert!(xdisplay_looks_free(10_000));
    }
}
