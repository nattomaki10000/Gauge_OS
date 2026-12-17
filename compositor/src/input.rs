use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
        KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    input::{
        keyboard::{FilterResult, Keysym, ModifiersState},
        pointer::{AxisFrame, ButtonEvent, MotionEvent},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::SERIAL_COUNTER,
};

use crate::state::Compositor;

impl Compositor {
    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match event {
            InputEvent::Keyboard { event, .. } => {
                let serial = SERIAL_COUNTER.next_serial();
                let time = Event::time(&event);
                let key_state = event.state();

                // Take the suppressed-keys list out so the filter closure can
                // mutate it while `self` is borrowed by `input`.
                let mut suppressed_keys = std::mem::take(&mut self.suppressed_keys);

                let action = self
                    .seat
                    .get_keyboard()
                    .unwrap()
                    .input(
                        self,
                        event.key_code(),
                        key_state,
                        serial,
                        time,
                        |_, modifiers, handle| {
                            let keysym = handle.modified_sym();
                            if key_state == KeyState::Pressed {
                                match process_keybind(*modifiers, keysym) {
                                    Some(action) => {
                                        suppressed_keys.push(keysym);
                                        FilterResult::Intercept(action)
                                    }
                                    None => FilterResult::Forward,
                                }
                            } else if suppressed_keys.contains(&keysym) {
                                suppressed_keys.retain(|k| *k != keysym);
                                FilterResult::Intercept(KeyAction::None)
                            } else {
                                FilterResult::Forward
                            }
                        },
                    )
                    .unwrap_or(KeyAction::None);

                self.suppressed_keys = suppressed_keys;

                match action {
                    KeyAction::None => {}
                    KeyAction::Quit => self.loop_signal.stop(),
                    KeyAction::SpawnTerminal => {
                        crate::spawn_terminal(self.config.terminal.as_deref())
                    }
                    KeyAction::VtSwitch(vt) => {
                        // Only meaningful on the udev backend; nested runs
                        // have no session and ignore this.
                        if let Some(udev) = self.udev.as_mut() {
                            udev.change_vt(vt);
                        }
                    }
                }
            }
            InputEvent::PointerMotion { event, .. } => {
                // Relative motion (libinput mice on the udev backend).
                let Some(output) = self.space.outputs().next() else {
                    return;
                };
                let output_geo = self.space.output_geometry(output).unwrap();

                let pointer = self.seat.get_pointer().unwrap();
                let mut pos = pointer.current_location() + event.delta();
                // Clamp to the output so the cursor cannot get lost.
                pos.x = pos.x.clamp(
                    output_geo.loc.x as f64,
                    (output_geo.loc.x + output_geo.size.w - 1) as f64,
                );
                pos.y = pos.y.clamp(
                    output_geo.loc.y as f64,
                    (output_geo.loc.y + output_geo.size.h - 1) as f64,
                );

                let serial = SERIAL_COUNTER.next_serial();
                let under = self.surface_under(pos);
                pointer.motion(
                    self,
                    under,
                    &MotionEvent {
                        location: pos,
                        serial,
                        time: event.time(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerMotionAbsolute { event, .. } => {
                let Some(output) = self.space.outputs().next() else {
                    return;
                };

                let output_geo = self.space.output_geometry(output).unwrap();

                let pos = event.position_transformed(output_geo.size) + output_geo.loc.to_f64();

                let serial = SERIAL_COUNTER.next_serial();

                let pointer = self.seat.get_pointer().unwrap();

                let under = self.surface_under(pos);

                pointer.motion(
                    self,
                    under,
                    &MotionEvent {
                        location: pos,
                        serial,
                        time: event.time(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerButton { event, .. } => {
                let pointer = self.seat.get_pointer().unwrap();
                let keyboard = self.seat.get_keyboard().unwrap();

                let serial = SERIAL_COUNTER.next_serial();

                let button = event.button_code();

                let button_state = event.state();

                if ButtonState::Pressed == button_state && !pointer.is_grabbed() {
                    if let Some((window, _loc)) = self
                        .space
                        .element_under(pointer.current_location())
                        .map(|(w, l)| (w.clone(), l))
                    {
                        self.space.raise_element(&window, true);
                        keyboard.set_focus(
                            self,
                            Some(window.toplevel().unwrap().wl_surface().clone()),
                            serial,
                        );
                        self.space.elements().for_each(|window| {
                            window.toplevel().unwrap().send_pending_configure();
                        });
                    } else {
                        self.space.elements().for_each(|window| {
                            window.set_activated(false);
                            window.toplevel().unwrap().send_pending_configure();
                        });
                        keyboard.set_focus(self, Option::<WlSurface>::None, serial);
                    }
                };

                pointer.button(
                    self,
                    &ButtonEvent {
                        button,
                        state: button_state,
                        serial,
                        time: event.time(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerAxis { event, .. } => {
                let source = event.source();

                let horizontal_amount = event.amount(Axis::Horizontal).unwrap_or_else(|| {
                    event.amount_v120(Axis::Horizontal).unwrap_or(0.0) * 15.0 / 120.
                });
                let vertical_amount = event.amount(Axis::Vertical).unwrap_or_else(|| {
                    event.amount_v120(Axis::Vertical).unwrap_or(0.0) * 15.0 / 120.
                });
                let horizontal_amount_discrete = event.amount_v120(Axis::Horizontal);
                let vertical_amount_discrete = event.amount_v120(Axis::Vertical);

                let mut frame = AxisFrame::new(event.time()).source(source);
                if horizontal_amount != 0.0 {
                    frame = frame.value(Axis::Horizontal, horizontal_amount);
                    if let Some(discrete) = horizontal_amount_discrete {
                        frame = frame.v120(Axis::Horizontal, discrete as i32);
                    }
                }
                if vertical_amount != 0.0 {
                    frame = frame.value(Axis::Vertical, vertical_amount);
                    if let Some(discrete) = vertical_amount_discrete {
                        frame = frame.v120(Axis::Vertical, discrete as i32);
                    }
                }

                if source == AxisSource::Finger {
                    if event.amount(Axis::Horizontal) == Some(0.0) {
                        frame = frame.stop(Axis::Horizontal);
                    }
                    if event.amount(Axis::Vertical) == Some(0.0) {
                        frame = frame.stop(Axis::Vertical);
                    }
                }

                let pointer = self.seat.get_pointer().unwrap();
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            _ => {}
        }
    }
}

/// Actions triggered by compositor keybinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyAction {
    None,
    Quit,
    SpawnTerminal,
    VtSwitch(i32),
}

/// xkb keysyms for Ctrl+Alt+F1..F12 (`KEY_XF86Switch_VT_1..=12`).
const XF86_SWITCH_VT_1: u32 = 0x1008_FE01;
const XF86_SWITCH_VT_12: u32 = 0x1008_FE0C;

/// Compositor keybinds (deliberately minimal for now):
///
/// - `Super+Return` — launch a terminal
/// - `Super+Shift+Q` — quit the compositor
/// - `Ctrl+Alt+F1..F12` — switch VT (udev backend only; the keysym is
///   produced by xkb when Ctrl+Alt+F<n> is pressed)
fn process_keybind(modifiers: ModifiersState, keysym: Keysym) -> Option<KeyAction> {
    if modifiers.logo && keysym == Keysym::Return {
        Some(KeyAction::SpawnTerminal)
    } else if modifiers.logo && modifiers.shift && keysym == Keysym::Q {
        Some(KeyAction::Quit)
    } else if (XF86_SWITCH_VT_1..=XF86_SWITCH_VT_12).contains(&keysym.raw()) {
        Some(KeyAction::VtSwitch(
            (keysym.raw() - XF86_SWITCH_VT_1 + 1) as i32,
        ))
    } else {
        None
    }
}
