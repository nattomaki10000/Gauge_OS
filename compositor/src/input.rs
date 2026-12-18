use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
        KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    input::{
        keyboard::{FilterResult, Keysym, ModifiersState},
        pointer::{AxisFrame, ButtonEvent, MotionEvent},
    },
    utils::SERIAL_COUNTER,
};

use smithay::wayland::shell::wlr_layer::Layer;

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
                let keybinds = KeybindConfig {
                    layout_cycle: self.config.layout_cycle_key,
                    launcher: self.config.launcher_key,
                    overview: self.config.overview_key,
                    screenshot: self.config.screenshot_key,
                };

                // The filter runs before Smithay forwards the key to
                // the focused client or to an input-method keyboard
                // grab (fcitx5), so compositor keybinds (Super+Return,
                // Super+digit, Super+T, Super+Shift+Q, VT switch) win
                // even while Japanese input is active. Keys fcitx5
                // forwards back through its virtual keyboard bypass
                // this path (see handlers::input_method), so they do
                // not retrigger keybinds.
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
                            // Base keysym (Shift not applied), so
                            // Super+Shift+1 is seen as "1", not "!".
                            let raw_keysym =
                                handle.raw_latin_sym_or_raw_current_sym().unwrap_or(keysym);
                            if key_state == KeyState::Pressed {
                                match process_keybind(*modifiers, keysym, raw_keysym, keybinds) {
                                    Some(action) => {
                                        suppressed_keys.push(raw_keysym);
                                        FilterResult::Intercept(action)
                                    }
                                    None => FilterResult::Forward,
                                }
                            } else if suppressed_keys.contains(&raw_keysym) {
                                suppressed_keys.retain(|k| *k != raw_keysym);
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
                    KeyAction::SwitchWorkspace(index) => self.switch_workspace(index),
                    KeyAction::MoveWindowToWorkspace(index) => {
                        self.move_focused_to_workspace(index)
                    }
                    KeyAction::CycleLayout => self.cycle_layout(),
                    KeyAction::ToggleLauncher => self.toggle_launcher(),
                    KeyAction::ToggleOverview => self.toggle_overview(),
                    KeyAction::Screenshot => self.request_screenshot(),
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
                let Some(output) = self.space().outputs().next() else {
                    return;
                };
                let output_geo = self.space().output_geometry(output).unwrap();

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
                let Some(output) = self.space().outputs().next() else {
                    return;
                };

                let output_geo = self.space().output_geometry(output).unwrap();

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

                let serial = SERIAL_COUNTER.next_serial();

                let button = event.button_code();

                let button_state = event.state();

                if ButtonState::Pressed == button_state && !pointer.is_grabbed() {
                    let pos = pointer.current_location();
                    // Overlay/top layer surfaces sit above windows.
                    // On-demand/exclusive ones take keyboard focus on
                    // click; `none` ones (e.g. the 発車標バー） never
                    // steal it, and clicking them keeps window focus.
                    let upper_layer = self.layer_under(pos, &[Layer::Overlay, Layer::Top]);
                    match upper_layer {
                        Some((layer, surface, _)) => {
                            if layer.can_receive_keyboard_focus() {
                                self.focus_layer_surface(surface);
                            }
                        }
                        None => {
                            // Only the current 番線 is hit-tested.
                            let clicked =
                                self.space().element_under(pos).map(|(w, _loc)| w.clone());
                            if let Some(window) = &clicked {
                                self.space_mut().raise_element(window, true);
                                // X11 override-redirect windows
                                // (menus/tooltips) never take
                                // keyboard focus from us.
                                if !crate::workspace::is_override_redirect(window) {
                                    self.focus_window(clicked);
                                }
                            } else if let Some((layer, surface, _)) =
                                self.layer_under(pos, &[Layer::Bottom, Layer::Background])
                            {
                                if layer.can_receive_keyboard_focus() {
                                    self.focus_layer_surface(surface);
                                }
                            } else {
                                self.focus_window(None);
                            }
                        }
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
    /// 転線: switch to workspace (0-based index).
    SwitchWorkspace(usize),
    /// 入換: move focused window to workspace (0-based index).
    MoveWindowToWorkspace(usize),
    /// Cycle current workspace layout （普通→編成→特急）.
    CycleLayout,
    /// Super+D: toggle the launcher （発車） in the shell.
    ToggleLauncher,
    /// Super+O: toggle the overview （編成表） in the shell.
    ToggleOverview,
    /// PrintScreen / Super+Shift+S: full-output screenshot to PNG.
    Screenshot,
}

/// xkb keysyms for Ctrl+Alt+F1..F12 (`KEY_XF86Switch_VT_1..=12`).
const XF86_SWITCH_VT_1: u32 = 0x1008_FE01;
const XF86_SWITCH_VT_12: u32 = 0x1008_FE0C;

/// Compositor keybinds:
///
/// - `Super+Return` — launch a terminal
/// - `Super+Shift+Q` — quit the compositor
/// - `Super+1..9` — 転線 (switch 番線/workspace)
/// - `Super+Shift+1..9` — 入換 (move focused window to that 番線)
/// - `Super+T` — cycle layout 普通→編成→特急 (if `layout_cycle_key`)
/// - `Super+D` — toggle the launcher （発車） (if `launcher_key`)
/// - `Super+O` — toggle the overview （編成表） (if `overview_key`)
/// - `PrintScreen`, `Super+Shift+S` — screenshot (if `screenshot_key`)
/// - `Ctrl+Alt+F1..F12` — switch VT (udev backend only; the keysym is
///   produced by xkb when Ctrl+Alt+F<n> is pressed)
///
/// `raw_keysym` is the base keysym without Shift, used for digits and T
/// so Super+Shift+1 is recognized as "1" rather than "!".
/// Which optional keybinds are enabled (config `*_key` settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KeybindConfig {
    layout_cycle: bool,
    launcher: bool,
    overview: bool,
    screenshot: bool,
}

fn process_keybind(
    modifiers: ModifiersState,
    keysym: Keysym,
    raw_keysym: Keysym,
    keybinds: KeybindConfig,
) -> Option<KeyAction> {
    if modifiers.logo && keysym == Keysym::Return {
        Some(KeyAction::SpawnTerminal)
    } else if modifiers.logo && modifiers.shift && keysym == Keysym::Q {
        Some(KeyAction::Quit)
    } else if modifiers.logo && (b'0' as u32..=b'9' as u32).contains(&raw_keysym.raw()) {
        // 1..9 -> 1..9番線, 0 -> 10番線 (for workspaces > 9).
        let index = if raw_keysym.raw() == b'0' as u32 {
            9
        } else {
            (raw_keysym.raw() - b'1' as u32) as usize
        };
        if modifiers.shift {
            Some(KeyAction::MoveWindowToWorkspace(index))
        } else {
            Some(KeyAction::SwitchWorkspace(index))
        }
    } else if keybinds.layout_cycle && modifiers.logo && !modifiers.shift && raw_keysym == Keysym::t
    {
        Some(KeyAction::CycleLayout)
    } else if keybinds.launcher && modifiers.logo && !modifiers.shift && raw_keysym == Keysym::d {
        Some(KeyAction::ToggleLauncher)
    } else if keybinds.overview && modifiers.logo && !modifiers.shift && raw_keysym == Keysym::o {
        Some(KeyAction::ToggleOverview)
    } else if keybinds.screenshot
        && (keysym == Keysym::Print
            || (modifiers.logo && modifiers.shift && raw_keysym == Keysym::s))
    {
        Some(KeyAction::Screenshot)
    } else if (XF86_SWITCH_VT_1..=XF86_SWITCH_VT_12).contains(&keysym.raw()) {
        Some(KeyAction::VtSwitch(
            (keysym.raw() - XF86_SWITCH_VT_1 + 1) as i32,
        ))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_KEYS: KeybindConfig = KeybindConfig {
        layout_cycle: true,
        launcher: true,
        overview: true,
        screenshot: true,
    };

    fn mods(logo: bool, shift: bool) -> ModifiersState {
        ModifiersState {
            logo,
            shift,
            ..Default::default()
        }
    }

    #[test]
    fn workspace_digits() {
        // Super+3 -> 3番線 (index 2)
        assert_eq!(
            process_keybind(mods(true, false), Keysym::_3, Keysym::_3, ALL_KEYS),
            Some(KeyAction::SwitchWorkspace(2))
        );
        // Super+Shift+3: modified sym is "#" on many layouts, raw is "3".
        assert_eq!(
            process_keybind(mods(true, true), Keysym::numbersign, Keysym::_3, ALL_KEYS),
            Some(KeyAction::MoveWindowToWorkspace(2))
        );
        assert_eq!(
            process_keybind(mods(true, false), Keysym::_0, Keysym::_0, ALL_KEYS),
            Some(KeyAction::SwitchWorkspace(9))
        );
        // Without Super, digits go to the client.
        assert_eq!(
            process_keybind(mods(false, false), Keysym::_3, Keysym::_3, ALL_KEYS),
            None
        );
    }

    #[test]
    fn layout_cycle_key_can_be_disabled() {
        assert_eq!(
            process_keybind(mods(true, false), Keysym::t, Keysym::t, ALL_KEYS),
            Some(KeyAction::CycleLayout)
        );
        assert_eq!(
            process_keybind(
                mods(true, false),
                Keysym::t,
                Keysym::t,
                KeybindConfig {
                    layout_cycle: false,
                    ..ALL_KEYS
                }
            ),
            None
        );
    }

    #[test]
    fn launcher_key_can_be_disabled() {
        assert_eq!(
            process_keybind(mods(true, false), Keysym::d, Keysym::d, ALL_KEYS),
            Some(KeyAction::ToggleLauncher)
        );
        assert_eq!(
            process_keybind(
                mods(true, false),
                Keysym::d,
                Keysym::d,
                KeybindConfig {
                    launcher: false,
                    ..ALL_KEYS
                }
            ),
            None
        );
        // Plain "d" goes to the client.
        assert_eq!(
            process_keybind(mods(false, false), Keysym::d, Keysym::d, ALL_KEYS),
            None
        );
    }

    #[test]
    fn overview_key_can_be_disabled() {
        assert_eq!(
            process_keybind(mods(true, false), Keysym::o, Keysym::o, ALL_KEYS),
            Some(KeyAction::ToggleOverview)
        );
        assert_eq!(
            process_keybind(
                mods(true, false),
                Keysym::o,
                Keysym::o,
                KeybindConfig {
                    overview: false,
                    ..ALL_KEYS
                }
            ),
            None
        );
        // Plain "o" and Super+Shift+O go to the client.
        assert_eq!(
            process_keybind(mods(false, false), Keysym::o, Keysym::o, ALL_KEYS),
            None
        );
        assert_eq!(
            process_keybind(mods(true, true), Keysym::O, Keysym::o, ALL_KEYS),
            None
        );
    }

    #[test]
    fn screenshot_keys_can_be_disabled() {
        // PrintScreen alone.
        assert_eq!(
            process_keybind(mods(false, false), Keysym::Print, Keysym::Print, ALL_KEYS),
            Some(KeyAction::Screenshot)
        );
        // Super+Shift+S (modified sym is "S", raw is "s").
        assert_eq!(
            process_keybind(mods(true, true), Keysym::S, Keysym::s, ALL_KEYS),
            Some(KeyAction::Screenshot)
        );
        // Plain "s" and Super+S go to the client.
        assert_eq!(
            process_keybind(mods(false, false), Keysym::s, Keysym::s, ALL_KEYS),
            None
        );
        assert_eq!(
            process_keybind(mods(true, false), Keysym::s, Keysym::s, ALL_KEYS),
            None
        );
        // Disabled by config: both keys go to the client.
        assert_eq!(
            process_keybind(
                mods(false, false),
                Keysym::Print,
                Keysym::Print,
                KeybindConfig {
                    screenshot: false,
                    ..ALL_KEYS
                }
            ),
            None
        );
        assert_eq!(
            process_keybind(
                mods(true, true),
                Keysym::S,
                Keysym::s,
                KeybindConfig {
                    screenshot: false,
                    ..ALL_KEYS
                }
            ),
            None
        );
    }

    #[test]
    fn existing_binds_still_work() {
        assert_eq!(
            process_keybind(mods(true, false), Keysym::Return, Keysym::Return, ALL_KEYS),
            Some(KeyAction::SpawnTerminal)
        );
        assert_eq!(
            process_keybind(mods(true, true), Keysym::Q, Keysym::q, ALL_KEYS),
            Some(KeyAction::Quit)
        );
    }
}
