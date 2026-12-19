//! Owned 3.5-inch drive mechanics and mounted media. Absolute time arguments are
//! emulated CPU cycles. There is no filesystem or wall-clock dependency here.
//! Rotation is a canonical 300 RPM track model, not flux or spindle spin-up
//! emulation. The head and motor survive media insertion and ejection.
use super::FddMode;
use msx_disk_image::{
    DiskImage, Geometry, ImageError, MFM_FIRST_ID_MARK, MFM_SECTOR_RECORD_BYTES, MFM_TRACK_BYTES,
    SectorMetadata,
};

pub const SYSTEM_CLOCK_HZ: u64 = 3_579_545;
pub const REVOLUTION_CYCLES: u64 = SYSTEM_CLOCK_HZ / 5;
pub const MOTOR_OFF_CYCLES: u64 = SYSTEM_CLOCK_HZ * 4;
pub const INDEX_PULSE_CYCLES: u64 = REVOLUTION_CYCLES / 64;
pub const TRACK_BYTES: u64 = MFM_TRACK_BYTES as u64;
pub const ID_FIRST_BYTE: u64 = MFM_FIRST_ID_MARK as u64;
pub const ID_SECTOR_STRIDE: u64 = MFM_SECTOR_RECORD_BYTES as u64;

/// Exact cumulative 250 kbit/s MFM byte time, rounded once at the deadline.
/// Differencing successive values naturally produces the 114/115 T cadence.
pub fn byte_cycles(bytes: u64) -> u64 {
    ((u128::from(bytes) * u128::from(REVOLUTION_CYCLES)).div_ceil(u128::from(TRACK_BYTES)))
        .min(u128::from(u64::MAX)) as u64
}
pub fn byte_deadline(start: u64, bytes: u64) -> u64 {
    start.saturating_add(byte_cycles(bytes))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveError {
    NoMedia,
    Unavailable,
    WriteProtected,
    DirtyMedia,
    MotorStopped,
    InvalidSector(u8),
    Image(ImageError),
}
impl std::fmt::Display for DriveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoMedia => f.write_str("no disk is inserted"),
            Self::Unavailable => f.write_str("the physical drive is not selected"),
            Self::WriteProtected => f.write_str("the inserted disk is write-protected"),
            Self::DirtyMedia => f.write_str("disk has unpersisted changes; save or explicitly discard them before replacing/ejecting"),
            Self::MotorStopped => f.write_str("the drive motor is stopped"),
            Self::InvalidSector(sector) => write!(f,"sector {sector} does not exist on this disk"),
            Self::Image(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for DriveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Image(error) => Some(error),
            _ => None,
        }
    }
}
impl From<ImageError> for DriveError {
    fn from(error: ImageError) -> Self {
        Self::Image(error)
    }
}

pub struct Drive {
    mode: FddMode,
    image: Option<DiskImage>,
    head_track: u8,
    side: u8,
    available: bool,
    write_protected: bool,
    changed: bool,
    generation: u64,
    motor: bool,
    motor_off_deadline: Option<u64>,
    rotation_epoch: u64,
    phase_at_epoch: u64,
}
impl Default for Drive {
    fn default() -> Self {
        Self {
            mode: FddMode::Native,
            image: None,
            head_track: 0,
            side: 0,
            available: true,
            write_protected: false,
            changed: false,
            generation: 0,
            motor: false,
            motor_off_deadline: None,
            rotation_epoch: 0,
            phase_at_epoch: 0,
        }
    }
}
impl Drive {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn mode(&self) -> FddMode {
        self.mode
    }
    /// Only the owning wrapper may switch profiles after its BUSY guard.
    /// Existing absolute deadlines and physical rotation phase are retained.
    pub(super) fn set_mode(&mut self, mode: FddMode) {
        self.mode = mode;
    }
    pub fn image(&self) -> Option<&DiskImage> {
        self.image.as_ref()
    }
    /// Domain APIs preserve image size/geometry. Controller writes should use
    /// Drive::write_sector, which additionally enforces the drive sense lines.
    /// The host may call mark_clean only after a successful explicit save.
    pub fn image_mut(&mut self) -> Option<&mut DiskImage> {
        self.image.as_mut()
    }
    pub fn geometry(&self) -> Option<Geometry> {
        self.image.as_ref().map(DiskImage::geometry)
    }
    pub fn media_generation(&self) -> u64 {
        self.generation
    }
    pub fn is_dirty(&self) -> bool {
        self.image.as_ref().is_some_and(DiskImage::is_dirty)
    }
    pub fn insert(
        &mut self,
        image: DiskImage,
        write_protected: bool,
        _now: u64,
    ) -> Result<Option<DiskImage>, DriveError> {
        if self.is_dirty() {
            return Err(DriveError::DirtyMedia);
        }
        let previous = self.image.replace(image);
        self.write_protected = write_protected;
        self.changed = true;
        self.generation = self.generation.wrapping_add(1);
        Ok(previous)
    }
    pub fn eject(&mut self) -> Result<Option<DiskImage>, DriveError> {
        if self.is_dirty() {
            return Err(DriveError::DirtyMedia);
        }
        let previous = self.image.take();
        if previous.is_some() {
            self.changed = true;
            self.generation = self.generation.wrapping_add(1);
            self.write_protected = false;
        }
        Ok(previous)
    }
    pub fn available(&self) -> bool {
        self.available
    }
    pub fn set_available(&mut self, selected: bool) {
        self.available = selected;
    }
    pub fn ready(&self) -> bool {
        self.available && self.image.is_some()
    }
    pub fn write_protected(&self) -> bool {
        self.image.is_some()
            && (self.write_protected
                || self
                    .image
                    .as_ref()
                    .is_some_and(DiskImage::image_write_protected))
    }
    pub fn set_write_protected(&mut self, protected: bool) {
        self.write_protected = protected;
    }
    pub fn head_track(&self) -> u8 {
        self.head_track
    }
    pub fn physical_track(&self) -> u8 {
        self.head_track
    }
    /// The mechanism has 80 cylinders even when a smaller image is mounted.
    pub fn set_head_track(&mut self, track: u8) {
        self.head_track = track.min(79);
    }
    pub fn set_physical_track(&mut self, track: u8) {
        self.set_head_track(track);
    }
    pub fn step(&mut self, inward: bool) {
        if self.available {
            self.head_track = if inward {
                self.head_track.saturating_add(1).min(79)
            } else {
                self.head_track.saturating_sub(1)
            };
        }
    }
    pub fn restore(&mut self) {
        if self.available {
            self.head_track = 0;
        }
    }
    pub fn is_track00(&self) -> bool {
        self.available && self.head_track == 0
    }
    pub fn side(&self) -> u8 {
        self.side
    }
    pub fn set_side(&mut self, side: u8) {
        self.side = side & 1;
    }
    pub fn disk_changed(&self) -> bool {
        self.changed
    }
    pub fn take_disk_changed(&mut self) -> bool {
        let changed = self.changed;
        self.changed = false;
        changed
    }

    pub fn motor_on(&self, now: u64) -> bool {
        self.motor
            && self
                .motor_off_deadline
                .is_none_or(|deadline| now < deadline)
    }
    pub fn motor_latched(&self) -> bool {
        self.motor
    }
    pub fn motor_off_deadline(&self) -> Option<u64> {
        self.motor_off_deadline
    }
    pub fn rotation_phase(&self, now: u64) -> u64 {
        let until = self
            .motor_off_deadline
            .map_or(now, |deadline| now.min(deadline));
        let elapsed = if self.motor {
            until.saturating_sub(self.rotation_epoch)
        } else {
            0
        };
        (self.phase_at_epoch + elapsed % REVOLUTION_CYCLES) % REVOLUTION_CYCLES
    }
    pub fn set_motor(&mut self, on: bool, now: u64) {
        let now = now.max(self.rotation_epoch);
        let phase = self.rotation_phase(now);
        let spinning = self.motor_on(now);
        self.phase_at_epoch = phase;
        self.rotation_epoch = now;
        if on {
            self.motor = true;
            self.motor_off_deadline = None;
        } else if spinning {
            // Repeated OFF writes must not postpone the original deadline.
            self.motor_off_deadline
                .get_or_insert(now.saturating_add(self.mode.mechanical_cycles(MOTOR_OFF_CYCLES)));
        } else {
            self.motor = false;
            self.motor_off_deadline = None;
        }
    }
    pub fn revolution_cycles(&self) -> u64 {
        REVOLUTION_CYCLES
    }
    pub fn index_pulse(&self, now: u64) -> bool {
        self.ready() && self.motor_on(now) && self.rotation_phase(now) < INDEX_PULSE_CYCLES
    }
    /// u64::MAX means there can be no index edge while this mechanism is idle.
    pub fn cycles_until_index(&self, now: u64) -> u64 {
        if !self.ready() || !self.motor_on(now) {
            return u64::MAX;
        }
        let phase = self.rotation_phase(now);
        if phase < INDEX_PULSE_CYCLES {
            0
        } else {
            REVOLUTION_CYCLES - phase
        }
    }
    pub fn cycles_until_index_pulse(&self, now: u64) -> u64 {
        self.cycles_until_index(now)
    }
    /// Next canonical ID FE mark, with a four-byte recognition lookahead.
    /// Sector numbers are one-based. This geometry models standard 9x512 MFM
    /// tracks; nonstandard flux tracks are outside the sector-image contract.
    pub fn cycles_until_sector_id(&self, sector: u8, now: u64) -> Result<u64, DriveError> {
        let image = self.selected_image()?;
        if sector == 0 || sector > image.geometry().sectors_per_track {
            return Err(DriveError::InvalidSector(sector));
        }
        if !self.motor_on(now) {
            return Err(DriveError::MotorStopped);
        }
        let phase = self.rotation_phase(now);
        let byte = (phase * TRACK_BYTES).div_ceil(REVOLUTION_CYCLES);
        let target_byte = ID_FIRST_BYTE + u64::from(sector - 1) * ID_SECTOR_STRIDE;
        let mut target = (target_byte * REVOLUTION_CYCLES).div_ceil(TRACK_BYTES);
        if target < phase || target_byte < byte + 4 {
            target += REVOLUTION_CYCLES;
        }
        Ok(target - phase)
    }
    /// Physical decoded-track position. The same four-byte recognition
    /// lookahead applies to duplicate/nonstandard IDs as to raw DSK tracks.
    pub fn cycles_until_physical_id(
        &self,
        track: u8,
        side: u8,
        index: usize,
        now: u64,
    ) -> Result<u64, DriveError> {
        let image = self.selected_image()?;
        if !self.motor_on(now) {
            return Err(DriveError::MotorStopped);
        }
        let ids = image.sector_ids(track, side)?;
        let id = ids.get(index).ok_or(DriveError::InvalidSector(0))?;
        let length = image.track_byte_len(track, side)? as u64;
        let phase = self.rotation_phase(now);
        let byte = (phase * length).div_ceil(REVOLUTION_CYCLES);
        let position = id.position as u64;
        let mut target = (position * REVOLUTION_CYCLES).div_ceil(length);
        if target < phase || position < byte + 4 {
            target += REVOLUTION_CYCLES;
        }
        Ok(target - phase)
    }
    fn selected_image(&self) -> Result<&DiskImage, DriveError> {
        if !self.available {
            return Err(DriveError::Unavailable);
        }
        self.image.as_ref().ok_or(DriveError::NoMedia)
    }
    pub fn read_sector(&self, track: u8, side: u8, sector: u8) -> Result<&[u8], DriveError> {
        Ok(self.selected_image()?.read_sector(track, side, sector)?)
    }
    pub fn sector_metadata(
        &self,
        track: u8,
        side: u8,
        sector: u8,
    ) -> Result<SectorMetadata, DriveError> {
        Ok(self
            .selected_image()?
            .sector_metadata(track, side, sector)?)
    }
    pub fn write_sector(
        &mut self,
        track: u8,
        side: u8,
        sector: u8,
        bytes: &[u8],
    ) -> Result<(), DriveError> {
        self.write_sector_with_metadata(track, side, sector, bytes, SectorMetadata::default())
    }
    pub fn write_sector_with_metadata(
        &mut self,
        track: u8,
        side: u8,
        sector: u8,
        bytes: &[u8],
        metadata: SectorMetadata,
    ) -> Result<(), DriveError> {
        if !self.available {
            return Err(DriveError::Unavailable);
        }
        if self.write_protected() {
            return Err(DriveError::WriteProtected);
        }
        self.image
            .as_mut()
            .ok_or(DriveError::NoMedia)?
            .write_sector_with_metadata(track, side, sector, bytes, metadata)?;
        Ok(())
    }
}

mod state;
