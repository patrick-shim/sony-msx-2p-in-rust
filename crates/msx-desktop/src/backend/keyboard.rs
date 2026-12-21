//! Switch edges for Sony's Japanese MSX matrix. Physical keys preserve QWERTY
//! positions, not host text/IME composition. Paste is handled by session text
//! scheduling. JIS matrix: https://map.grauw.nl/articles/keymatrix.php
use egui::{Event, Key, Modifiers};
use sony_msx::peripherals::JoystickState;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEdge {
    pub row: u8,
    pub column: u8,
    pub pressed: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum VirtualKey {
    Shift,
    Ctrl,
    Graph,
    Caps,
    Code,
    Colon,
    Underscore,
    Stop,
    Select,
    Yen,
    At,
    Caret,
    OpenBracket,
    CloseBracket,
}
impl VirtualKey {
    pub fn matrix(self) -> (u8, u8) {
        match self {
            Self::Shift => (6, 0),
            Self::Ctrl => (6, 1),
            Self::Graph => (6, 2),
            Self::Caps => (6, 3),
            Self::Code => (6, 4),
            Self::Colon => (2, 0),
            Self::Underscore => (2, 5),
            Self::Stop => (7, 4),
            Self::Select => (7, 6),
            Self::Yen => (1, 4),
            Self::At => (1, 5),
            Self::Caret => (1, 3),
            Self::OpenBracket => (1, 6),
            Self::CloseBracket => (2, 1),
        }
    }
}
#[derive(Debug, Default)]
pub struct KeyboardMapper {
    held: BTreeMap<Key, Vec<(u8, u8)>>,
    virtual_held: BTreeSet<VirtualKey>,
    modifiers: Modifiers,
    matrix: [[bool; 8]; 16],
    game_mode: bool,
}
impl KeyboardMapper {
    pub fn handle_event(&mut self, event: &Event) -> Vec<KeyEdge> {
        match event {
            Event::Key {
                key,
                physical_key,
                pressed,
                repeat,
                modifiers,
            } => {
                self.modifiers = *modifiers;
                let identity = physical_key.unwrap_or(*key);
                if *pressed {
                    if !repeat {
                        self.held
                            .entry(identity)
                            .or_insert_with(|| binding(identity));
                    }
                } else {
                    self.held.remove(&identity);
                }
                self.recompute()
            }
            Event::WindowFocused(false) => self.release_all(),
            _ => Vec::new(),
        }
    }
    /// Modifier-only changes are not Key variants in egui. Call once per frame
    /// while captured, including when no printable key events were received.
    pub fn sync_modifiers(&mut self, modifiers: Modifiers) -> Vec<KeyEdge> {
        self.modifiers = modifiers;
        self.recompute()
    }
    pub fn virtual_key(&mut self, key: VirtualKey, pressed: bool) -> Vec<KeyEdge> {
        if pressed {
            self.virtual_held.insert(key);
        } else {
            self.virtual_held.remove(&key);
        }
        self.recompute()
    }
    pub fn set_game_mode(&mut self, enabled: bool) -> Vec<KeyEdge> {
        self.game_mode = enabled;
        self.recompute()
    }
    pub fn game_mode(&self) -> bool {
        self.game_mode
    }
    /// Keyboard-game controls are a separate input source, merged by the host
    /// with gamepads using OR. They never release another source's held switch.
    pub fn joystick(&self) -> JoystickState {
        let down = |key| self.game_mode && self.held.contains_key(&key);
        JoystickState {
            up: down(Key::ArrowUp),
            down: down(Key::ArrowDown),
            left: down(Key::ArrowLeft),
            right: down(Key::ArrowRight),
            trigger_a: down(Key::Z),
            trigger_b: down(Key::X),
        }
    }
    pub fn release_all(&mut self) -> Vec<KeyEdge> {
        self.held.clear();
        self.virtual_held.clear();
        self.modifiers = Modifiers::NONE;
        self.recompute()
    }
    fn recompute(&mut self) -> Vec<KeyEdge> {
        let mut next = [[false; 8]; 16];
        for (key, switches) in &self.held {
            if self.game_mode
                && matches!(
                    key,
                    Key::ArrowUp
                        | Key::ArrowDown
                        | Key::ArrowLeft
                        | Key::ArrowRight
                        | Key::Z
                        | Key::X
                )
            {
                continue;
            }
            for &(row, column) in switches {
                next[usize::from(row)][usize::from(column)] = true;
            }
        }
        for &key in &self.virtual_held {
            let (row, column) = key.matrix();
            next[usize::from(row)][usize::from(column)] = true;
            if key == VirtualKey::Underscore {
                next[6][0] = true;
            }
        }
        next[6][0] |= self.modifiers.shift;
        next[6][1] |= self.modifiers.ctrl;
        next[6][2] |= self.modifiers.alt;
        next[6][4] |= self.modifiers.mac_cmd;
        let mut edges = Vec::new();
        for (row, (keys, held)) in next.iter().zip(&self.matrix).enumerate() {
            for (column, (&pressed, &was)) in keys.iter().zip(held).enumerate() {
                if pressed != was {
                    edges.push(KeyEdge {
                        row: row as u8,
                        column: column as u8,
                        pressed,
                    });
                }
            }
        }
        self.matrix = next;
        edges
    }
}
pub fn merge_joysticks(a: JoystickState, b: JoystickState) -> JoystickState {
    JoystickState {
        up: a.up || b.up,
        down: a.down || b.down,
        left: a.left || b.left,
        right: a.right || b.right,
        trigger_a: a.trigger_a || b.trigger_a,
        trigger_b: a.trigger_b || b.trigger_b,
    }
}
fn binding(key: Key) -> Vec<(u8, u8)> {
    let letter = match key {
        Key::A => Some(0),
        Key::B => Some(1),
        Key::C => Some(2),
        Key::D => Some(3),
        Key::E => Some(4),
        Key::F => Some(5),
        Key::G => Some(6),
        Key::H => Some(7),
        Key::I => Some(8),
        Key::J => Some(9),
        Key::K => Some(10),
        Key::L => Some(11),
        Key::M => Some(12),
        Key::N => Some(13),
        Key::O => Some(14),
        Key::P => Some(15),
        Key::Q => Some(16),
        Key::R => Some(17),
        Key::S => Some(18),
        Key::T => Some(19),
        Key::U => Some(20),
        Key::V => Some(21),
        Key::W => Some(22),
        Key::X => Some(23),
        Key::Y => Some(24),
        Key::Z => Some(25),
        _ => None,
    };
    if let Some(offset) = letter {
        let position = offset + 6;
        return vec![(2 + position / 8, position % 8)];
    }
    let key = match key {
        Key::Num0 => (0, 0),
        Key::Num1 => (0, 1),
        Key::Num2 => (0, 2),
        Key::Num3 => (0, 3),
        Key::Num4 => (0, 4),
        Key::Num5 => (0, 5),
        Key::Num6 => (0, 6),
        Key::Num7 => (0, 7),
        Key::Num8 => (1, 0),
        Key::Num9 => (1, 1),
        Key::Minus => (1, 2),
        Key::Equals => (1, 3),
        Key::Backslash => (1, 4),
        Key::OpenBracket => (1, 5),
        Key::CloseBracket => (1, 6),
        Key::Semicolon => (1, 7),
        Key::Quote | Key::Colon => (2, 0),
        Key::Comma => (2, 2),
        Key::Period => (2, 3),
        Key::Slash => (2, 4),
        Key::Backtick => (2, 5),
        Key::F1 => (6, 5),
        Key::F2 => (6, 6),
        Key::F3 => (6, 7),
        Key::F4 => (7, 0),
        Key::F5 => (7, 1),
        Key::F6 => (6, 3),
        Key::F7 => (6, 2),
        Key::F8 => (6, 4),
        Key::Escape => (7, 2),
        Key::Tab => (7, 3),
        Key::End => (7, 4),
        Key::Backspace => (7, 5),
        Key::PageUp => (7, 6),
        Key::Enter => (7, 7),
        Key::Space => (8, 0),
        Key::Home => (8, 1),
        Key::Insert => (8, 2),
        Key::Delete => (8, 3),
        Key::ArrowLeft => (8, 4),
        Key::ArrowUp => (8, 5),
        Key::ArrowDown => (8, 6),
        Key::ArrowRight => (8, 7),
        // Logical punctuation aliases when the integration supplies no physical key.
        Key::Plus => return vec![(1, 7), (6, 0)],
        Key::Pipe => return vec![(1, 4), (6, 0)],
        Key::Questionmark => return vec![(2, 4), (6, 0)],
        Key::Exclamationmark => return vec![(0, 1), (6, 0)],
        Key::OpenCurlyBracket => return vec![(1, 6), (6, 0)],
        Key::CloseCurlyBracket => return vec![(2, 1), (6, 0)],
        _ => return Vec::new(),
    };
    vec![key]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(key: Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }
    #[test]
    fn repeat_and_text_do_not_duplicate_matrix_presses() {
        let mut mapper = KeyboardMapper::default();
        assert_eq!(
            mapper.handle_event(&event(Key::A, true)),
            [KeyEdge {
                row: 2,
                column: 6,
                pressed: true
            }]
        );
        assert!(mapper.handle_event(&event(Key::A, true)).is_empty());
        assert!(mapper.handle_event(&Event::Text("a".into())).is_empty());
        assert_eq!(
            mapper.handle_event(&event(Key::A, false)),
            [KeyEdge {
                row: 2,
                column: 6,
                pressed: false
            }]
        );
    }
    #[test]
    fn multiple_sources_keep_shared_modifier_until_the_last_release() {
        let mut mapper = KeyboardMapper::default();
        mapper.virtual_key(VirtualKey::Shift, true);
        mapper.sync_modifiers(Modifiers {
            shift: true,
            ..Modifiers::NONE
        });
        assert!(mapper.virtual_key(VirtualKey::Shift, false).is_empty());
        assert_eq!(
            mapper.sync_modifiers(Modifiers::NONE),
            [KeyEdge {
                row: 6,
                column: 0,
                pressed: false
            }]
        );
        mapper.handle_event(&event(Key::F7, true));
        mapper.sync_modifiers(Modifiers {
            alt: true,
            ..Modifiers::NONE
        });
        let mut release = event(Key::F7, false);
        if let Event::Key { modifiers, .. } = &mut release {
            modifiers.alt = true;
        }
        assert!(
            mapper
                .handle_event(&release)
                .iter()
                .all(|edge| edge.row != 6 || edge.column != 2 || edge.pressed)
        );
    }
    #[test]
    fn focus_loss_capture_release_and_game_mode_never_leave_stuck_keys() {
        let mut mapper = KeyboardMapper::default();
        mapper.handle_event(&event(Key::Z, true));
        mapper.handle_event(&event(Key::ArrowUp, true));
        let edges = mapper.set_game_mode(true);
        assert_eq!(edges.len(), 2);
        assert!(edges.iter().all(|edge| !edge.pressed));
        assert!(mapper.joystick().trigger_a && mapper.joystick().up);
        assert!(mapper.handle_event(&Event::WindowFocused(false)).is_empty());
        assert_eq!(mapper.joystick(), JoystickState::default());
        assert!(mapper.release_all().is_empty());
    }
    #[test]
    fn japanese_matrix_and_special_switches_have_known_coordinates() {
        assert_eq!(binding(Key::A), [(2, 6)]);
        assert_eq!(binding(Key::Z), [(5, 7)]);
        assert_eq!(binding(Key::Quote), [(2, 0)]);
        assert_eq!(VirtualKey::CloseBracket.matrix(), (2, 1));
        assert_eq!(binding(Key::F6), [(6, 3)]);
        assert!(binding(Key::F9).is_empty());
        let a = JoystickState {
            trigger_a: true,
            ..Default::default()
        };
        assert!(merge_joysticks(a, JoystickState::default()).trigger_a);
    }
    #[test]
    fn native_edges_reach_real_ppi_matrix_and_focus_loss_releases_the_chord() {
        use sony_msx::devices::ppi::{Keyboard, Ppi};
        let mut mapper = KeyboardMapper::default();
        let mut keyboard = Keyboard::default();
        let mut ppi = Ppi::default();
        ppi.write(3, 0x82);
        let event = Event::Key {
            key: Key::Q,
            physical_key: Some(Key::A),
            pressed: true,
            repeat: false,
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::NONE
            },
        };
        for edge in mapper.handle_event(&event) {
            keyboard.set_key(edge.row, edge.column, edge.pressed);
        }
        ppi.write(2, 2);
        assert_eq!(
            ppi.read(1, 0, &keyboard),
            0xbf,
            "physical A, not logical Q, controls the MSX switch"
        );
        ppi.write(2, 6);
        assert_eq!(
            ppi.read(1, 0, &keyboard),
            0xfe,
            "SHIFT is a real row6 switch"
        );
        mapper
            .virtual_key(VirtualKey::Graph, true)
            .into_iter()
            .for_each(|edge| keyboard.set_key(edge.row, edge.column, edge.pressed));
        for edge in mapper.handle_event(&Event::WindowFocused(false)) {
            keyboard.set_key(edge.row, edge.column, edge.pressed);
        }
        for row in 0..=10 {
            ppi.write(2, row);
            assert_eq!(
                ppi.read(1, 0, &keyboard),
                0xff,
                "row {row} stuck after focus loss"
            );
        }
    }
    #[test]
    fn keyboard_and_controller_release_independently_through_real_joystick_pins() {
        use sony_msx::peripherals::PeripheralHub;
        let mut mapper = KeyboardMapper::default();
        mapper.set_game_mode(true);
        mapper.handle_event(&event(Key::Z, true));
        let controller = JoystickState {
            trigger_b: true,
            ..Default::default()
        };
        let mut hub = PeripheralHub::default();
        hub.set_joystick(0, merge_joysticks(mapper.joystick(), controller), 0);
        assert_eq!(hub.psg_read(0x0f, 0), 0xcf);
        mapper.release_all();
        hub.set_joystick(0, merge_joysticks(mapper.joystick(), controller), 0);
        assert_eq!(hub.psg_read(0x0f, 0), 0xdf);
        hub.set_joystick(0, JoystickState::default(), 0);
        assert_eq!(hub.psg_read(0x0f, 0), 0xff);
    }
}
