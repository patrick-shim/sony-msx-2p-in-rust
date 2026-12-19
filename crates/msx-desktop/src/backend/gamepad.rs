//! Gilrs0.11 polling stays on the GUI thread. Cached states are projected onto
//! two stable connectors; disconnects produce releases and axes use hysteresis.
use gilrs::{Axis, Button, GamepadId, Gilrs};
use sony_msx::peripherals::JoystickState;

#[derive(Debug, Clone)]
pub struct GamepadDevice {
    pub id: usize,
    pub name: String,
    pub port: Option<usize>,
}
#[derive(Debug, Default, Clone, Copy)]
struct AxisLatch {
    negative: bool,
    positive: bool,
}
impl AxisLatch {
    fn update(&mut self, value: f32) {
        let value = if value.is_finite() { value } else { 0.0 };
        self.negative = if self.negative {
            value < -0.18
        } else {
            value < -0.25
        };
        self.positive = if self.positive {
            value > 0.18
        } else {
            value > 0.25
        };
    }
}
pub struct GamepadInput {
    gilrs: Option<Gilrs>,
    assigned: [Option<GamepadId>; 2],
    states: [JoystickState; 2],
    axes: [[AxisLatch; 2]; 2],
    status: String,
    #[cfg(test)]
    injected_states: Option<[JoystickState; 2]>,
}
impl Default for GamepadInput {
    fn default() -> Self {
        Self::new()
    }
}
impl GamepadInput {
    pub fn new() -> Self {
        match Gilrs::new() {
            Ok(gilrs) => Self {
                gilrs: Some(gilrs),
                assigned: [None; 2],
                states: [JoystickState::default(); 2],
                axes: [[AxisLatch::default(); 2]; 2],
                status: "Controller backend ready".into(),
                #[cfg(test)]
                injected_states: None,
            },
            Err(error) => Self {
                gilrs: None,
                assigned: [None; 2],
                states: [JoystickState::default(); 2],
                axes: [[AxisLatch::default(); 2]; 2],
                status: format!("Controller input unavailable: {error}"),
                #[cfg(test)]
                injected_states: None,
            },
        }
    }
    pub fn status(&self) -> &str {
        &self.status
    }
    pub fn states(&self) -> [JoystickState; 2] {
        self.states
    }
    pub fn devices(&self) -> Vec<GamepadDevice> {
        self.gilrs
            .as_ref()
            .map(|gilrs| {
                gilrs
                    .gamepads()
                    .filter(|(_, gamepad)| gamepad.is_connected())
                    .map(|(id, gamepad)| GamepadDevice {
                        id: usize::from(id),
                        name: gamepad.name().to_owned(),
                        port: self.assigned.iter().position(|slot| *slot == Some(id)),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn poll(&mut self) -> Vec<(usize, JoystickState)> {
        let previous = self.states;
        #[cfg(test)]
        if let Some(states) = self.injected_states {
            self.states = states;
            return states
                .into_iter()
                .enumerate()
                .filter(|(port, state)| *state != previous[*port])
                .collect();
        }
        if let Some(gilrs) = &mut self.gilrs {
            // Event storms cannot monopolize a GUI update; remaining events are
            // drained on the next update. State changes remain cached by gilrs.
            for _ in 0..4096 {
                if gilrs.next_event().is_none() {
                    break;
                }
            }
            for port in 0..2 {
                if self.assigned[port].is_some_and(|id| !gilrs.gamepad(id).is_connected()) {
                    self.assigned[port] = None;
                    self.axes[port] = [AxisLatch::default(); 2];
                }
            }
            for (id, gamepad) in gilrs.gamepads() {
                if gamepad.is_connected()
                    && !self.assigned.contains(&Some(id))
                    && let Some(port) = self.assigned.iter().position(Option::is_none)
                {
                    self.assigned[port] = Some(id);
                    self.axes[port] = [AxisLatch::default(); 2];
                }
            }
            for port in 0..2 {
                self.states[port] = if let Some(id) = self.assigned[port] {
                    let gamepad = gilrs.gamepad(id);
                    self.axes[port][0].update(gamepad.value(Axis::LeftStickX));
                    self.axes[port][1].update(gamepad.value(Axis::LeftStickY));
                    JoystickState {
                        left: self.axes[port][0].negative || gamepad.is_pressed(Button::DPadLeft),
                        right: self.axes[port][0].positive || gamepad.is_pressed(Button::DPadRight),
                        up: self.axes[port][1].positive || gamepad.is_pressed(Button::DPadUp),
                        down: self.axes[port][1].negative || gamepad.is_pressed(Button::DPadDown),
                        trigger_a: gamepad.is_pressed(Button::South),
                        trigger_b: gamepad.is_pressed(Button::East),
                    }
                } else {
                    JoystickState::default()
                };
            }
        } else {
            self.states = [JoystickState::default(); 2];
        }
        self.states
            .into_iter()
            .enumerate()
            .filter(|(port, state)| *state != previous[*port])
            .collect()
    }
    /// Focus loss releases the host projection. While unfocused the UI should
    /// not poll/forward controller state; reacquisition requires explicit capture.
    pub fn release_all(&mut self) -> Vec<(usize, JoystickState)> {
        let previous = self.states;
        self.states = [JoystickState::default(); 2];
        self.axes = [[AxisLatch::default(); 2]; 2];
        previous
            .into_iter()
            .enumerate()
            .filter(|(_, state)| *state != JoystickState::default())
            .map(|(port, _)| (port, JoystickState::default()))
            .collect()
    }
    /// Deterministic held/disconnected host state for headless UI contracts.
    /// This seam is absent from production builds and opens no native device.
    #[cfg(test)]
    pub(crate) fn set_test_states(&mut self, states: [JoystickState; 2]) {
        self.injected_states = Some(states);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn injected_projection_reports_press_disconnect_and_reconnect_edges_once() {
        let mut input = GamepadInput {
            gilrs: None,
            assigned: [None; 2],
            states: [JoystickState::default(); 2],
            axes: [[AxisLatch::default(); 2]; 2],
            status: "test".into(),
            injected_states: None,
        };
        let held = JoystickState {
            right: true,
            trigger_a: true,
            ..Default::default()
        };
        input.set_test_states([held, JoystickState::default()]);
        assert_eq!(input.poll(), vec![(0, held)]);
        assert!(input.poll().is_empty());
        input.set_test_states([JoystickState::default(); 2]);
        assert_eq!(input.poll(), vec![(0, JoystickState::default())]);
        assert!(input.poll().is_empty());
        input.set_test_states([held, JoystickState::default()]);
        assert_eq!(input.poll(), vec![(0, held)]);
    }
    #[test]
    fn stick_deadzone_hysteresis_avoids_chatter_and_nan_releases() {
        let mut axis = AxisLatch::default();
        axis.update(0.24);
        assert!(!axis.positive);
        axis.update(0.26);
        assert!(axis.positive);
        axis.update(0.20);
        assert!(axis.positive);
        axis.update(0.17);
        assert!(!axis.positive);
        axis.update(-0.3);
        assert!(axis.negative);
        axis.update(f32::NAN);
        assert!(!axis.negative && !axis.positive);
    }
    #[test]
    fn unavailable_or_disconnected_projection_clears_both_ports() {
        let mut input = GamepadInput {
            gilrs: None,
            assigned: [None; 2],
            states: [JoystickState {
                trigger_a: true,
                ..Default::default()
            }; 2],
            axes: [[AxisLatch::default(); 2]; 2],
            status: "unavailable".into(),
            injected_states: None,
        };
        assert_eq!(input.poll().len(), 2);
        assert_eq!(input.states(), [JoystickState::default(); 2]);
        assert!(input.poll().is_empty());
        assert!(input.release_all().is_empty());
    }
}
