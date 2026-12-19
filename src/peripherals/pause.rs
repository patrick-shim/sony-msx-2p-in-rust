//! External MB670836 pause/speed policy. This gate is not Z80 HALT and is
//! unrelated to the Sony F4 boot flag. The eight-frame speed curve is an
//! explicitly chosen policy matching the reference, not measured chip timing.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PauseController {
    engaged: bool,
    speed_level: u8,
    speed_paused: bool,
    frame_index: u64,
}
impl PauseController {
    pub fn press_button(&mut self) {
        self.engaged = !self.engaged;
    }
    pub fn button_engaged(&self) -> bool {
        self.engaged
    }
    pub fn set_speed_level(&mut self, level: u8) {
        self.speed_level = level.min(7);
        if self.speed_level == 0 {
            self.speed_paused = false;
        }
    }
    pub fn speed_level(&self) -> u8 {
        self.speed_level
    }
    pub fn on_vsync(&mut self) {
        self.speed_paused = (self.frame_index % 8) < u64::from(self.speed_level);
        self.frame_index = self.frame_index.wrapping_add(1);
    }
    pub fn cpu_should_pause(&self) -> bool {
        self.engaged || self.speed_paused
    }
    pub fn frame_index(&self) -> u64 {
        self.frame_index
    }
    pub fn speed_paused(&self) -> bool {
        self.speed_paused
    }
}

mod state;
