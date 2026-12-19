//! Native host devices; the UI and callbacks never borrow an emulated Machine.
pub mod audio;
pub mod fonts;
pub mod gamepad;
pub mod keyboard;
pub mod library;
pub use audio::{AudioMetrics, AudioOutput};
pub use gamepad::{GamepadDevice, GamepadInput};
pub use keyboard::{KeyEdge, KeyboardMapper, VirtualKey, merge_joysticks};
