//! Japanese input: text-input-v3 (apps) + input-method-v2 (fcitx5),
//! plus virtual-keyboard-v1 for the keys fcitx5 forwards.
//!
//! How it fits together:
//!
//! - Apps (foot, GTK, Qt) bind `zwp_text_input_manager_v3` and enable a
//!   text input on the focused surface. Smithay's `WlSurface`
//!   keyboard-target implementation sends text-input enter/leave (and
//!   input-method activate/deactivate) whenever keyboard focus moves,
//!   so focus changes and 番線 switches are followed automatically as
//!   long as focus goes through `KeyboardHandle::set_focus` (it does:
//!   `Compositor::focus_window` / `focus_layer_surface`).
//! - fcitx5 binds `zwp_input_method_manager_v2`, grabs the keyboard,
//!   and receives keys through the grab. Compositor keybinds still win:
//!   the filter in `crate::input` intercepts Super+Return / Super+digit
//!   / Super+T / Super+Shift+Q / VT-switch *before* Smithay forwards a
//!   key to the grab, so they work while the IME is active.
//! - Conversion results come back as preedit/commit strings on the
//!   text input; the candidate window is an input popup surface,
//!   tracked in the `PopupManager` so the existing window rendering
//!   (both backends) draws it at the text cursor rectangle.
//! - Keys fcitx5 does not consume are forwarded through its own
//!   virtual keyboard. Those must bypass the keyboard grab, otherwise
//!   they would be sent straight back to fcitx5 in a loop.

use smithay::{
    backend::input::{Event, InputEvent, KeyboardKeyEvent},
    desktop::{PopupKind, PopupManager, layer_map_for_output},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Rectangle, SERIAL_COUNTER},
    wayland::{
        input_method::{InputMethodHandler, InputMethodSeat, PopupSurface},
        text_input::TextInputActivation,
        virtual_keyboard::{
            VirtualKeyboardBackend, VirtualKeyboardHandler, VirtualKeyboardSpecialEvent,
        },
    },
};

use crate::Compositor;

// Default hooks: activation/deactivation needs no compositor action
// (fcitx5 shows/hides its own candidate window).
impl TextInputActivation for Compositor {}

impl InputMethodHandler for Compositor {
    fn new_popup(&mut self, surface: PopupSurface) {
        // Tracked as a popup of the parent window, so window rendering
        // in both backends includes the candidate window, positioned
        // from the text cursor rectangle (see `parent_geometry`).
        if let Err(err) = self.popups.track_popup(PopupKind::from(surface)) {
            eprintln!("gauge-comp: failed to track input popup: {err:?}");
        }
    }

    fn dismiss_popup(&mut self, surface: PopupSurface) {
        if let Some(parent) = surface.get_parent().map(|parent| parent.surface.clone()) {
            let _ = PopupManager::dismiss_popup(&parent, &PopupKind::from(surface));
        }
    }

    fn popup_repositioned(&mut self, _surface: PopupSurface) {
        // Nothing to do: rendering reads the popup location (the text
        // cursor rectangle) every frame.
    }

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        // Window on any 番線 (the focused one is on the current 番線,
        // but be permissive). Smithay combines this with the text
        // cursor rectangle to place the candidate window.
        if let Some(window) = self.find_window(parent) {
            return window.geometry();
        }
        // Layer surface parent (e.g. a future launcher with text input).
        if let Some(output) = &self.output {
            let map = layer_map_for_output(output);
            for layer in map.layers() {
                if layer.wl_surface() == parent
                    && let Some(geometry) = map.layer_geometry(layer)
                {
                    return geometry;
                }
            }
        }
        Rectangle::default()
    }
}

impl VirtualKeyboardHandler for Compositor {
    fn process_virtual_keyboard_event(&mut self, event: InputEvent<VirtualKeyboardBackend>) {
        match event {
            // The device's keycodes only mean anything under its own
            // keymap, so activate it before processing events. fcitx5
            // sends back (a copy of) the seat keymap, so this is
            // normally a no-op in effect.
            InputEvent::DeviceAdded { device }
            | InputEvent::Special(VirtualKeyboardSpecialEvent::KeymapChanged { device }) => {
                let Some(keymap) = device.keymap() else {
                    return;
                };
                let keyboard = self.seat.get_keyboard().unwrap();
                if let Err(err) = keyboard.set_keymap_from_keymap_file(self, keymap) {
                    eprintln!("gauge-comp: failed to apply virtual keyboard keymap: {err:?}");
                }
            }
            InputEvent::Keyboard { event } => {
                let grab_client = self.seat.input_method().keyboard_grab_client();
                if grab_client.is_some() && grab_client == event.device().client() {
                    // Forwarded by the input method itself: deliver
                    // straight to the focused client, bypassing the
                    // grab (sending it to the grab would loop back into
                    // fcitx5). Compositor keybinds are not re-checked:
                    // they already intercepted the physical key before
                    // it reached the grab.
                    let keyboard = self.seat.get_keyboard().unwrap();
                    keyboard.input_forward_bypassing_grab(
                        self,
                        event.key_code(),
                        event.state(),
                        SERIAL_COUNTER.next_serial(),
                        Event::time(&event),
                        true,
                    );
                } else if self.is_locked() {
                    // 入庫中は通常クライアントの仮想キーボード
                    // （wtype 等）からのキー注入を受け付けない。
                    // ロック解除は物理キーボードからだけ。
                } else {
                    // Any other virtual keyboard (e.g. wtype): treat
                    // like a physical keyboard, keybinds included.
                    self.process_input_event::<VirtualKeyboardBackend>(InputEvent::Keyboard {
                        event,
                    });
                }
            }
            InputEvent::Special(VirtualKeyboardSpecialEvent::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            }) => {
                let keyboard = self.seat.get_keyboard().unwrap();
                keyboard.with_xkb_state(self, |mut context| {
                    context.set_modifier_mask(mods_depressed, mods_latched, mods_locked, group)
                });
            }
            // Held keys are released as Keyboard events before
            // DeviceRemoved, so there is nothing to clean up here.
            InputEvent::DeviceRemoved { .. } => {}
            _ => {}
        }
    }
}
