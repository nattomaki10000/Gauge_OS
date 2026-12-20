//! XWayland / X11 window management.
//!
//! The XWayland server itself is started in
//! [`Compositor::start_xwayland`]; this module is the X11 window
//! manager side: X11 windows become regular [`Window`]s on the
//! current 番線 and share the floating/tiling/fullscreen layout,
//! focus, move and resize machinery with xdg-shell windows.
//! Override-redirect windows (menus, tooltips) are mapped at their
//! client-chosen position above managed windows and are not laid
//! out or focused by us.
//!
//! Clipboard and primary selection are bridged both ways: X11
//! selections are exposed to Wayland clients here, Wayland
//! selections are mirrored to X11 in `handlers::mod`
//! (`SelectionHandler`).

use std::os::unix::io::OwnedFd;

use smithay::{
    desktop::Window,
    input::pointer::Focus,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Rectangle, SERIAL_COUNTER},
    wayland::{
        selection::{
            SelectionTarget,
            data_device::{
                clear_data_device_selection, current_data_device_selection_userdata,
                request_data_device_client_selection, set_data_device_selection,
            },
            primary_selection::{
                clear_primary_selection, current_primary_selection_userdata,
                request_primary_client_selection, set_primary_selection,
            },
        },
        xwayland_keyboard_grab::XWaylandKeyboardGrabHandler,
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        X11Surface, X11Wm, XwmHandler,
        xwm::{Reorder, ResizeEdge as X11ResizeEdge, WmWindowProperty, XwmId},
    },
};

use crate::{
    Compositor,
    config::LayoutMode,
    grabs::{MoveSurfaceGrab, ResizeSurfaceGrab},
};

impl XWaylandShellHandler for Compositor {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell_state
    }
}

impl XWaylandKeyboardGrabHandler for Compositor {
    fn keyboard_focus_for_xsurface(&self, surface: &WlSurface) -> Option<WlSurface> {
        if self.is_locked() {
            // 入庫中はX11アプリにキーボードグラブを渡さない
            // （パスワード入力を奪われないため）。
            return None;
        }
        // Only managed windows may hold an X11 keyboard grab.
        let window = self.find_window(surface)?;
        if crate::workspace::is_override_redirect(&window) {
            return None;
        }
        Some(surface.clone())
    }
}

impl XwmHandler for Compositor {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.xwm.as_mut().expect("XWM handler without XWayland")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn new_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn map_window_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Err(err) = window.set_mapped(true) {
            eprintln!("gauge-comp: could not map X11 window: {err:?}");
            return;
        }
        eprintln!(
            "gauge-comp: X11 window mapped: {:?} ({:?})",
            window.title(),
            window.class()
        );
        // New windows open on the current 番線 and take focus, like
        // xdg-shell windows.
        let window = Window::new_x11_window(window);
        self.add_window(window);
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let location = window.last_configure().loc;
        let window = Window::new_x11_window(window);
        self.workspace_mut().add_override_redirect(window, location);
        self.refresh_pointer_focus();
    }

    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.remove_x11_window(&window);
        if !window.is_override_redirect() {
            let _ = window.set_mapped(false);
        }
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.remove_x11_window(&window);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        let mut geo = window.last_configure();
        if let Some(x) = x {
            geo.loc.x = x;
        }
        if let Some(y) = y {
            geo.loc.y = y;
        }
        if let Some(w) = w {
            geo.size.w = w as i32;
        }
        if let Some(h) = h {
            geo.size.h = h as i32;
        }

        if window.is_override_redirect() {
            // Menus position themselves; grant and mirror.
            let _ = window.configure(geo);
            if let Some((index, elem)) = self.find_override_redirect(&window) {
                self.workspaces[index]
                    .space
                    .map_element(elem, geo.loc, true);
            }
            return;
        }

        match self.find_x11_window(&window) {
            // Not mapped yet: grant the requested geometry so the
            // initial size is honored when it maps.
            None => {
                let _ = window.configure(geo);
            }
            Some((index, elem)) => {
                if self.workspaces[index].layout == LayoutMode::Floating {
                    // Floating: grant size and position (dialogs
                    // centering themselves rely on this).
                    let _ = window.configure(geo);
                    self.workspaces[index]
                        .space
                        .map_element(elem, geo.loc, false);
                } else {
                    // Tiling/fullscreen placement is ours; re-assert.
                    self.workspaces[index].apply_layout();
                }
            }
        }
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        geometry: Rectangle<i32, Logical>,
        _above: Option<smithay::xwayland::xwm::X11Window>,
    ) {
        if window.is_override_redirect() {
            if let Some((index, elem)) = self.find_override_redirect(&window) {
                self.workspaces[index]
                    .space
                    .map_element(elem, geometry.loc, true);
            }
            return;
        }
        // Managed windows: mirror the position in floating mode
        // (echo of our own configure, or the client moved itself).
        // In tiling/fullscreen the layout owns placement.
        if let Some((index, elem)) = self.find_x11_window(&window)
            && self.workspaces[index].layout == LayoutMode::Floating
            && self.workspaces[index]
                .space
                .element_location(&elem)
                .is_some()
        {
            self.workspaces[index]
                .space
                .map_element(elem, geometry.loc, false);
        }
    }

    fn property_notify(&mut self, _xwm: XwmId, _window: X11Surface, _property: WmWindowProperty) {
        // Title/class may have changed; the 編成表 (overview) shows
        // them. publish_state only writes when something changed.
        self.publish_state();
    }

    fn maximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        let Some((index, elem)) = self.find_x11_window(&window) else {
            return;
        };
        let workspace = &mut self.workspaces[index];
        let Some(area) = workspace.area() else {
            return;
        };
        if let Some(loc) = workspace.space.element_location(&elem) {
            workspace.set_saved_geometry(elem.clone(), Rectangle::new(loc, elem.geometry().size));
        }
        let _ = window.set_maximized(true);
        let _ = window.configure(area);
        workspace.space.map_element(elem, area.loc, false);
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        let Some((index, elem)) = self.find_x11_window(&window) else {
            return;
        };
        let _ = window.set_maximized(false);
        if let Some(geo) = self.workspaces[index].take_saved_geometry(&elem) {
            let _ = window.configure(geo);
            self.workspaces[index]
                .space
                .map_element(elem, geo.loc, false);
        } else {
            self.workspaces[index].apply_layout();
        }
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        // Same as an xdg-shell fullscreen request: the window's 番線
        // switches to 特急 with this window as the target.
        let Some((index, elem)) = self.find_x11_window(&window) else {
            return;
        };
        self.workspaces[index].set_fullscreen_target(elem.clone());
        self.workspaces[index].set_layout(LayoutMode::Fullscreen);
        if index == self.current_workspace {
            self.focus_window(Some(elem));
            self.refresh_pointer_focus();
        }
        self.publish_state();
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        let Some((index, elem)) = self.find_x11_window(&window) else {
            return;
        };
        if self.workspaces[index].layout == LayoutMode::Fullscreen
            && self.workspaces[index].fullscreen_target() == Some(&elem)
        {
            self.workspaces[index].set_layout(LayoutMode::Floating);
            if index == self.current_workspace {
                self.refresh_pointer_focus();
            }
            self.publish_state();
        }
    }

    fn resize_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        _button: u32,
        edges: X11ResizeEdge,
    ) {
        // Dragging only works in Floating （普通） mode on the
        // current 番線, like xdg-shell resize requests.
        if self.workspace().layout != LayoutMode::Floating {
            return;
        }
        let Some(elem) = self.workspace().window_by_x11(&window) else {
            return;
        };
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let Some(start_data) = pointer.grab_start_data() else {
            return;
        };
        let Some(loc) = self.space().element_location(&elem) else {
            return;
        };
        let grab = ResizeSurfaceGrab::start(
            start_data,
            elem.clone(),
            edges.into(),
            Rectangle::new(loc, elem.geometry().size),
        );
        pointer.set_grab(self, grab, SERIAL_COUNTER.next_serial(), Focus::Clear);
    }

    fn move_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32) {
        if self.workspace().layout != LayoutMode::Floating {
            return;
        }
        let Some(elem) = self.workspace().window_by_x11(&window) else {
            return;
        };
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let Some(start_data) = pointer.grab_start_data() else {
            return;
        };
        let Some(initial_window_location) = self.space().element_location(&elem) else {
            return;
        };
        // Unmaximize on drag, like most window managers.
        if window.is_maximized() {
            let _ = window.set_maximized(false);
            if let Some(geo) = self.workspace_mut().take_saved_geometry(&elem) {
                let rect = Rectangle::new(initial_window_location, geo.size);
                let _ = window.configure(rect);
            }
        }
        let grab = MoveSurfaceGrab {
            start_data,
            window: elem,
            initial_window_location,
        };
        pointer.set_grab(self, grab, SERIAL_COUNTER.next_serial(), Focus::Clear);
    }

    fn active_window_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        _timestamp: u32,
        _currently_active_window: Option<X11Surface>,
    ) {
        // Focus the window if it is on the current 番線. We do not
        // yank the user to another 番線 for a client request.
        if let Some(elem) = self.workspace().window_by_x11(&window) {
            self.space_mut().raise_element(&elem, true);
            self.focus_window(Some(elem));
        }
    }

    fn allow_selection_access(&mut self, xwm: XwmId, _selection: SelectionTarget) -> bool {
        // Only while an X11 window of this XWayland has keyboard
        // focus (same policy as Smithay's anvil).
        let Some(focused) = self.focused_window() else {
            return false;
        };
        focused
            .x11_surface()
            .is_some_and(|surface| surface.xwm_id() == Some(xwm))
    }

    /// An X client is reading the selection: serve it from the
    /// Wayland owner.
    fn send_selection(
        &mut self,
        _xwm: XwmId,
        selection: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        match selection {
            SelectionTarget::Clipboard => {
                if let Err(err) = request_data_device_client_selection(&self.seat, mime_type, fd) {
                    eprintln!("gauge-comp: could not serve Wayland clipboard to X11: {err:?}");
                }
            }
            SelectionTarget::Primary => {
                if let Err(err) = request_primary_client_selection(&self.seat, mime_type, fd) {
                    eprintln!(
                        "gauge-comp: could not serve Wayland primary selection to X11: {err:?}"
                    );
                }
            }
        }
    }

    /// An X client took ownership of a selection: expose it to
    /// Wayland clients.
    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        match selection {
            SelectionTarget::Clipboard => {
                set_data_device_selection(&self.display_handle, &self.seat, mime_types, ())
            }
            SelectionTarget::Primary => {
                set_primary_selection(&self.display_handle, &self.seat, mime_types, ())
            }
        }
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        match selection {
            SelectionTarget::Clipboard => {
                if current_data_device_selection_userdata(&self.seat).is_some() {
                    clear_data_device_selection(&self.display_handle, &self.seat)
                }
            }
            SelectionTarget::Primary => {
                if current_primary_selection_userdata(&self.seat).is_some() {
                    clear_primary_selection(&self.display_handle, &self.seat)
                }
            }
        }
    }

    fn disconnected(&mut self, _xwm: XwmId) {
        eprintln!("gauge-comp: XWayland disconnected; continuing without X11 support");
        self.xwm = None;
        self.xdisplay = None;
        unsafe { std::env::remove_var("DISPLAY") };
    }
}

impl Compositor {
    /// An X11 window unmapped or was destroyed: drop it from its
    /// 番線 (managed or override-redirect) and fix focus up.
    fn remove_x11_window(&mut self, surface: &X11Surface) {
        if let Some((index, elem)) = self.find_override_redirect(surface) {
            self.workspaces[index].remove_override_redirect(&elem);
            if index == self.current_workspace {
                self.refresh_pointer_focus();
            }
            return;
        }
        let Some((index, elem)) = self.find_x11_window(surface) else {
            return;
        };
        let was_focused =
            index == self.current_workspace && self.focused_window().as_ref() == Some(&elem);
        self.workspaces[index].remove_window(&elem);
        if index == self.current_workspace {
            if was_focused {
                let target = self.workspace().topmost_visible_window();
                self.focus_window(target);
            }
            self.refresh_pointer_focus();
        }
        self.publish_state();
    }
}
