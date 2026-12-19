//! Sony floppy composition. The command processor, mechanism, raw-sector image
//! and memory-window glue own separate state and borrow each other per access.
//! Filesystem persistence lives in the host storage crate, outside the device.
pub mod controller;
pub mod drive;
pub mod sony;
pub mod timing;
pub mod trace;

pub use timing::{FddMode, FddModeError};

use controller::{Controller, ControllerSnapshot};
use drive::{Drive, DriveError};
use msx_disk_image::DiskImage;
use sony::SonyGlue;
use trace::{DiskTrace, DiskTraceConfig, Event};

#[derive(Default)]
pub struct Fdc {
    controller: Controller,
    drive: Drive,
    glue: SonyGlue,
}
impl Fdc {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn mode(&self) -> FddMode {
        self.drive.mode()
    }
    /// Change mechanical convenience timing without touching CPU speed or
    /// mounted bytes. In-flight commands retain their complete timing contract.
    pub fn set_mode(&mut self, mode: FddMode, now: u64) -> Result<(), FddModeError> {
        self.advance(now);
        if self.mode() == mode {
            return Ok(());
        }
        if self.snapshot().busy {
            return Err(FddModeError::Busy);
        }
        self.drive.set_mode(mode);
        self.controller.record_event(now, Event::Mode { mode });
        Ok(())
    }
    pub fn drive(&self) -> &Drive {
        &self.drive
    }
    pub fn image(&self) -> Option<&DiskImage> {
        self.drive.image()
    }
    /// Host persistence acknowledgement and explicit debugger access only.
    /// Emulated writes go through the controller, which enforces protection.
    pub fn image_mut(&mut self) -> Option<&mut DiskImage> {
        self.drive.image_mut()
    }
    pub fn snapshot(&self) -> ControllerSnapshot {
        self.controller.snapshot(&self.drive)
    }
    pub fn trace(&self) -> Option<&DiskTrace> {
        self.controller.trace()
    }
    pub fn set_trace(&mut self, config: Option<DiskTraceConfig>) {
        self.controller.set_trace(config);
    }
    pub fn advance(&mut self, now: u64) {
        self.controller.advance(now, &mut self.drive);
    }
    /// Synchronize before changing the physical write-protect sense line.
    /// The host must separately authorize any writable backing file.
    pub fn set_write_protected(&mut self, protected: bool, now: u64) {
        self.advance(now);
        self.drive.set_write_protected(protected);
        self.advance(now);
    }
    pub fn reset(&mut self, now: u64) {
        self.controller.abort_for_reset(now, &mut self.drive);
        self.controller.reset();
        self.glue.reset(&mut self.drive, now);
        self.advance(now);
    }
    pub fn insert(
        &mut self,
        image: DiskImage,
        write_protected: bool,
        now: u64,
    ) -> Result<Option<DiskImage>, DriveError> {
        self.advance(now);
        let previous = self.drive.insert(image, write_protected, now)?;
        self.advance(now);
        self.controller.record_event(
            now,
            Event::Media {
                inserted: true,
                generation: self.drive.media_generation(),
                write_protected,
            },
        );
        Ok(previous)
    }
    pub fn eject(&mut self, now: u64) -> Result<Option<DiskImage>, DriveError> {
        self.advance(now);
        let previous = self.drive.eject()?;
        self.advance(now);
        self.controller.record_event(
            now,
            Event::Media {
                inserted: false,
                generation: self.drive.media_generation(),
                write_protected: false,
            },
        );
        Ok(previous)
    }
    pub fn peek(&self, register: u8, now: u64) -> u8 {
        let snapshot = self.snapshot();
        match register & 7 {
            0 => self.controller.peek_status(now, &self.drive),
            1 => snapshot.track,
            2 => snapshot.sector,
            3 => snapshot.data,
            index => self.glue.peek(
                index,
                &self.drive,
                self.controller.intrq(),
                self.controller.drq(),
            ),
        }
    }
    pub fn read(&mut self, register: u8, now: u64) -> u8 {
        self.advance(now);
        match register & 7 {
            index @ 0..=3 => self.controller.read_register(index, now, &mut self.drive),
            index => {
                let value = self.glue.read(
                    index,
                    &mut self.drive,
                    self.controller.intrq(),
                    self.controller.drq(),
                );
                self.controller
                    .record_event(now, Event::RegisterRead { index, value });
                value
            }
        }
    }
    pub fn write(&mut self, register: u8, value: u8, now: u64) {
        self.advance(now);
        match register & 7 {
            index @ 0..=3 => self
                .controller
                .write_register(index, value, now, &mut self.drive),
            index @ 4..=5 => {
                self.glue.write(index, value, &mut self.drive, now);
                self.controller.record_event(
                    now,
                    Event::Selection {
                        side: self.glue.side_latch(),
                        drive: self.glue.drive_latch(),
                        available: self.drive.available(),
                        motor: self.drive.motor_on(now),
                    },
                );
                self.advance(now);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sony_wrapper_preserves_physical_head_and_active_low_lines() {
        let mut fdc = Fdc::default();
        assert_eq!(fdc.read(1, 0), 255);
        assert_ne!(fdc.read(0, 0) & 4, 0);
        fdc.write(0, 0x40, 0);
        fdc.advance(50_000);
        assert_eq!(fdc.drive().head_track(), 1);
        assert_eq!(fdc.read(1, 50_000), 255);
        fdc.write(0, 0, 50_000);
        fdc.advance(100_000);
        assert_eq!(fdc.drive().head_track(), 0);
        fdc.write(5, 1, 100_000);
        assert_eq!(fdc.read(0, 100_000) & 4, 0);
        fdc.write(0, 0xd8, 100_000);
        assert_eq!(fdc.read(7, 100_000) & 0x40, 0);
    }
    #[test]
    fn snapshot_and_peek_do_not_acknowledge_interrupts_or_disk_change() {
        let mut fdc = Fdc::default();
        let image = DiskImage::from_bytes(DiskImage::formatted_720k().bytes().to_vec()).unwrap();
        fdc.insert(image, true, 0).unwrap();
        fdc.write(0, 0xd8, 0);
        assert_eq!(fdc.peek(5, 0) & 4, 0);
        assert!(fdc.snapshot().intrq);
        assert_eq!(fdc.read(5, 0) & 4, 0);
        assert_eq!(fdc.read(5, 0) & 4, 4);
        // Immediate force-interrupt is level-held until a new force command
        // clears I3; ordinary status acknowledgement must not release it.
        fdc.read(0, 0);
        assert!(fdc.snapshot().intrq);
        fdc.write(0, 0xd0, 0);
        assert!(!fdc.snapshot().intrq);
    }
}

mod state;
