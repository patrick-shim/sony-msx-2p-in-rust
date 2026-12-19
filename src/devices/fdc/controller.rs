//! WD2793-compatible programmer-visible command processor.
//!
//! All deadlines use emulated 3,579,545 Hz CPU time. MFM byte periods retain
//! the fractional 32 us component, so 6,250 bytes occupy exactly one revolution.
//! Raw sector images use canonical System-34 tracks. DMK images retain physical
//! IDs, order/duplicates, length, CRC/DAM fields and decoded track streams.
//! This remains a digital MFM model, not magnetic flux or weak-bit emulation.
//! Optional Turbo timing shortens mechanical command waits, never the byte
//! stream or its host-service windows. Each command latches the selected mode.

use super::FddMode;
use super::drive::{Drive, REVOLUTION_CYCLES};
use super::trace::{DiskTrace, DiskTraceConfig, Event};
use msx_disk_image::SectorMetadata;

pub const CLOCK_HZ: u64 = 3_579_545;
pub const SETTLE_CYCLES: u64 = (CLOCK_HZ * 30).div_ceil(1000);
pub const SEARCH_REVOLUTIONS: u64 = 5;
pub const TRACK_BYTES: usize = 6250;
const BUSY: u8 = 1;
const DRQ: u8 = 2;
const LOST: u8 = 4;
const CRC: u8 = 8;
const RNF: u8 = 16;
const RECORD_TYPE: u8 = 32;
const WRITE_PROTECT: u8 = 64;
const NOT_READY: u8 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Step,
    StepSettle,
    Verify,
    Search,
    Read,
    WriteFirstRequest,
    WriteFirstCheck,
    WriteStart,
    Write,
    ReadTrackWait,
    WriteTrackRequest,
    WriteTrackFirstCheck,
    WriteTrackWait,
    TrackWrite,
    TrackWriteCrc,
    Complete,
    SearchError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transfer {
    None,
    ReadSector,
    WriteSector,
    ReadAddress,
    ReadTrack,
    WriteTrack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControllerSnapshot {
    pub fdd_mode: FddMode,
    pub command: u8,
    pub track: u8,
    pub sector: u8,
    pub data: u8,
    pub status: u8,
    pub busy: bool,
    pub drq: bool,
    pub intrq: bool,
    pub phase: Phase,
    pub deadline: Option<u64>,
    pub position: usize,
    pub transfer_len: usize,
    pub latched_track: u8,
    pub latched_side: u8,
    pub latched_sector: u8,
    pub head_loaded: bool,
    pub commands_accepted: u64,
    pub bytes_read: u64,
    pub bytes_written: u64,
    pub sectors_written: u64,
    pub last_cycle: u64,
}

pub struct Controller {
    timing: FddMode,
    command: u8,
    track: u8,
    sector: u8,
    data: u8,
    errors: u8,
    type_one: bool,
    busy: bool,
    drq: bool,
    intrq: bool,
    phase: Phase,
    transfer: Transfer,
    deadline: Option<u64>,
    last_cycle: u64,
    direction_in: bool,
    remaining_steps: u16,
    restore: bool,
    update_track: bool,
    step_rate: u64,
    seek_target: u8,
    head_loaded_until: u64,
    force_flags: u8,
    force_index: Option<u64>,
    immediate_irq: bool,
    last_ready: bool,
    latched_track: u8,
    latched_side: u8,
    latched_sector: u8,
    latched_track_register: u8,
    latched_physical: Option<usize>,
    media_generation: u64,
    buffer: Vec<u8>,
    position: usize,
    pending_write: Option<u8>,
    byte_origin: u64,
    byte_tick: u64,
    write_start: u64,
    final_errors: u8,
    search_error: u8,
    commands_accepted: u64,
    bytes_read: u64,
    bytes_written: u64,
    sectors_written: u64,
    trace: Option<DiskTrace>,
}

impl Default for Controller {
    fn default() -> Self {
        Self {
            timing: FddMode::Native,
            command: 0,
            track: 255,
            sector: 1,
            data: 0,
            errors: 0,
            type_one: true,
            busy: false,
            drq: false,
            intrq: false,
            phase: Phase::Idle,
            transfer: Transfer::None,
            deadline: None,
            last_cycle: 0,
            direction_in: true,
            remaining_steps: 0,
            restore: false,
            update_track: false,
            step_rate: 0,
            seek_target: 0,
            head_loaded_until: 0,
            force_flags: 0,
            force_index: None,
            immediate_irq: false,
            last_ready: false,
            latched_track: 0,
            latched_side: 0,
            latched_sector: 1,
            latched_track_register: 255,
            latched_physical: None,
            media_generation: 0,
            buffer: Vec::new(),
            position: 0,
            pending_write: None,
            byte_origin: 0,
            byte_tick: 0,
            write_start: 0,
            final_errors: 0,
            search_error: 0,
            commands_accepted: 0,
            bytes_read: 0,
            bytes_written: 0,
            sectors_written: 0,
            trace: None,
        }
    }
}

impl Controller {
    pub fn drq(&self) -> bool {
        self.drq
    }
    pub fn intrq(&self) -> bool {
        self.intrq
    }
    pub fn set_trace(&mut self, config: Option<DiskTraceConfig>) {
        self.trace = config.map(DiskTrace::new);
    }
    pub fn trace(&self) -> Option<&DiskTrace> {
        self.trace.as_ref()
    }
    pub(super) fn record_event(&mut self, now: u64, event: Event) {
        if let Some(trace) = &mut self.trace {
            trace.record(now, event);
        }
    }
    pub fn reset(&mut self) {
        let trace = self.trace.take();
        *self = Self::default();
        self.trace = trace;
    }
    /// Complete pending time and release Write Gate before the wrapper resets
    /// register state. Already written sector prefixes remain on mounted media.
    /// A partial raw-track format is retained only when all standard sector
    /// records can be decoded; otherwise the dirty medium records write fault.
    pub fn abort_for_reset(&mut self, now: u64, drive: &mut Drive) {
        self.advance(now, drive);
        if self.busy {
            self.force(0xd0, self.last_cycle, drive);
        }
    }
    pub fn peek_status(&self, now: u64, drive: &Drive) -> u8 {
        let mut status = (self.errors & !NOT_READY) | if self.busy { BUSY } else { 0 };
        if self.type_one {
            status &= !(2 | 4 | 32 | 64);
            if drive.index_pulse(now) {
                status |= 2;
            }
            if drive.available() && drive.head_track() == 0 {
                status |= 4;
            }
            if self.head_loaded_until > now {
                status |= 32;
            }
            if drive.write_protected() {
                status |= 64;
            }
        } else if self.drq {
            status |= DRQ;
        }
        if !drive.ready() {
            status |= NOT_READY;
        }
        status
    }
    pub fn snapshot(&self, drive: &Drive) -> ControllerSnapshot {
        ControllerSnapshot {
            fdd_mode: drive.mode(),
            command: self.command,
            track: self.track,
            sector: self.sector,
            data: self.data,
            status: self.peek_status(self.last_cycle, drive),
            busy: self.busy,
            drq: self.drq,
            intrq: self.intrq,
            phase: self.phase,
            deadline: self.deadline,
            position: self.position,
            transfer_len: self.buffer.len(),
            latched_track: self.latched_track,
            latched_side: self.latched_side,
            latched_sector: self.latched_sector,
            head_loaded: self.head_loaded_until > self.last_cycle,
            commands_accepted: self.commands_accepted,
            bytes_read: self.bytes_read,
            bytes_written: self.bytes_written,
            sectors_written: self.sectors_written,
            last_cycle: self.last_cycle,
        }
    }
    pub fn peek_snapshot(&self, drive: &Drive) -> ControllerSnapshot {
        self.snapshot(drive)
    }

    pub fn read_register(&mut self, index: u8, now: u64, drive: &mut Drive) -> u8 {
        self.advance(now, drive);
        let value = match index & 3 {
            0 => {
                let status = self.peek_status(self.last_cycle, drive);
                if !self.immediate_irq {
                    self.set_intrq(false, self.last_cycle);
                }
                self.record_event(self.last_cycle, Event::Status { value: status });
                status
            }
            1 => self.track,
            2 => self.sector,
            _ => {
                let value = self.data;
                if self.drq {
                    if matches!(
                        self.transfer,
                        Transfer::ReadSector | Transfer::ReadAddress | Transfer::ReadTrack
                    ) {
                        self.bytes_read = self.bytes_read.wrapping_add(1);
                        self.record_event(
                            self.last_cycle,
                            Event::Byte {
                                write: false,
                                index: self.position.saturating_sub(1),
                                value,
                                substituted: false,
                            },
                        );
                    }
                    self.set_drq(false, self.last_cycle);
                }
                value
            }
        };
        self.record_event(
            self.last_cycle,
            Event::RegisterRead {
                index: index & 3,
                value,
            },
        );
        value
    }
    pub fn write_register(&mut self, index: u8, value: u8, now: u64, drive: &mut Drive) {
        self.advance(now, drive);
        self.record_event(
            self.last_cycle,
            Event::RegisterWrite {
                index: index & 3,
                value,
            },
        );
        match index & 3 {
            0 => self.issue(value, self.last_cycle, drive),
            1 if !self.busy => self.track = value,
            2 if !self.busy => self.sector = value,
            3 => {
                self.data = value;
                if self.drq {
                    if matches!(self.transfer, Transfer::WriteSector | Transfer::WriteTrack) {
                        self.pending_write = Some(value);
                    }
                    self.set_drq(false, self.last_cycle);
                }
            }
            _ => {}
        }
    }

    pub fn advance(&mut self, now: u64, drive: &mut Drive) {
        let target = now.max(self.last_cycle);
        let ready = drive.ready();
        if self.force_flags & 1 != 0 && !self.last_ready && ready
            || self.force_flags & 2 != 0 && self.last_ready && !ready
        {
            self.set_intrq(true, target);
        }
        self.last_ready = ready;
        if self.force_flags & 4 != 0
            && self.force_index.is_none()
            && ready
            && drive.motor_on(target)
        {
            self.force_index = Some(target.saturating_add(Self::next_index(drive, target)));
        }
        if let Some(index) = self.force_index.filter(|&index| index <= target) {
            self.force_index = None;
            if ready && drive.motor_on(index) {
                self.set_intrq(true, index);
                // I2 means EVERY index pulse, until another command clears it.
                let revolutions = (target - index) / REVOLUTION_CYCLES + 1;
                self.force_index =
                    Some(index.saturating_add(revolutions.saturating_mul(REVOLUTION_CYCLES)));
            }
        }
        if self.busy
            && !self.type_one
            && (!ready || drive.media_generation() != self.media_generation)
        {
            self.errors |= if !ready { NOT_READY } else { RNF };
            self.record_event(target, Event::MediaChanged);
            self.finish(target, drive);
        }
        while let Some(deadline) = self.deadline.filter(|&deadline| deadline <= target) {
            self.deadline = None;
            self.last_cycle = deadline;
            self.event(deadline, drive);
        }
        self.last_cycle = target;
    }
    fn set_drq(&mut self, asserted: bool, now: u64) {
        if self.drq != asserted {
            self.drq = asserted;
            self.record_event(
                now,
                Event::Drq {
                    asserted,
                    index: self.position,
                },
            );
        }
    }
    fn set_intrq(&mut self, asserted: bool, now: u64) {
        let asserted = asserted || self.immediate_irq;
        if self.intrq != asserted {
            self.intrq = asserted;
            self.record_event(now, Event::Intrq { asserted });
        }
    }
    fn set_error(&mut self, bits: u8, now: u64) {
        self.errors |= bits;
        self.record_event(
            now,
            Event::Error {
                status: self.errors,
            },
        );
    }
    fn finish(&mut self, now: u64, drive: &Drive) {
        self.busy = false;
        self.phase = Phase::Idle;
        self.deadline = None;
        self.transfer = Transfer::None;
        self.pending_write = None;
        self.set_drq(false, now);
        if self.head_loaded_until != 0 {
            self.head_loaded_until = now.saturating_add(3 * CLOCK_HZ);
        }
        self.set_intrq(true, now);
        self.record_event(
            now,
            Event::Complete {
                status: self.peek_status(now, drive),
            },
        );
    }
    fn issue(&mut self, command: u8, now: u64, drive: &mut Drive) {
        if command & 0xf0 == 0xd0 {
            self.force(command, now, drive);
            return;
        }
        if self.busy {
            return;
        }
        self.timing = drive.mode();
        self.command = command;
        self.commands_accepted = self.commands_accepted.wrapping_add(1);
        self.record_event(now, Event::Command { value: command });
        self.errors = 0;
        self.final_errors = 0;
        self.search_error = 0;
        self.force_flags = 0;
        self.force_index = None;
        self.set_intrq(false, now);
        self.set_drq(false, now);
        self.buffer.clear();
        self.position = 0;
        self.pending_write = None;
        self.busy = true;
        self.type_one = command & 0x80 == 0;
        if self.type_one {
            self.start_type_one(now, drive);
            return;
        }
        self.head_loaded_until = u64::MAX;
        self.latched_track = drive.head_track();
        self.latched_side = drive.side();
        self.latched_sector = self.sector;
        self.latched_track_register = self.track;
        self.media_generation = drive.media_generation();
        self.transfer = match command & 0xf0 {
            0x80 | 0x90 => Transfer::ReadSector,
            0xa0 | 0xb0 => Transfer::WriteSector,
            0xc0 => Transfer::ReadAddress,
            0xe0 => Transfer::ReadTrack,
            0xf0 => Transfer::WriteTrack,
            _ => unreachable!(),
        };
        if !drive.ready() {
            self.finish(now, drive);
            return;
        }
        if matches!(self.transfer, Transfer::WriteSector | Transfer::WriteTrack)
            && drive.write_protected()
        {
            self.set_error(WRITE_PROTECT, now);
            self.finish(now, drive);
            return;
        }
        let settle = if command & 4 != 0 {
            self.timing.mechanical_cycles(SETTLE_CYCLES)
        } else {
            0
        };
        let start = now.saturating_add(settle);
        match self.transfer {
            Transfer::ReadTrack => {
                self.phase = Phase::ReadTrackWait;
                self.deadline = Some(start.saturating_add(Self::next_index(drive, start)));
            }
            Transfer::WriteTrack => {
                self.phase = Phase::WriteTrackRequest;
                self.deadline = Some(start);
                if settle == 0 {
                    self.event(now, drive);
                }
            }
            _ => self.start_search(start, drive),
        }
    }
    fn force(&mut self, command: u8, now: u64, drive: &mut Drive) {
        let was_busy = self.busy;
        if was_busy {
            self.commit_partial_write(now, drive);
            if self.transfer == Transfer::WriteTrack
                && self.position > 0
                && drive.media_generation() == self.media_generation
                && let Some(image) = drive.image_mut()
                && image
                    .write_track_tokens(self.latched_track, self.latched_side, &self.buffer)
                    .is_err()
            {
                self.set_error(RECORD_TYPE, now);
            }
        }
        self.command = command;
        self.commands_accepted = self.commands_accepted.wrapping_add(1);
        self.record_event(now, Event::Command { value: command });
        if !was_busy {
            self.type_one = true;
            self.errors = 0;
        }
        self.busy = false;
        self.phase = Phase::Idle;
        self.deadline = None;
        self.transfer = Transfer::None;
        self.pending_write = None;
        self.set_drq(false, now);
        if self.head_loaded_until != 0 {
            self.head_loaded_until = now.saturating_add(3 * CLOCK_HZ);
        }
        self.immediate_irq = command & 8 != 0;
        self.force_flags = command & 7;
        self.last_ready = drive.ready();
        self.force_index = if command & 4 != 0 && drive.motor_on(now) && drive.ready() {
            Some(now.saturating_add(Self::next_index(drive, now)))
        } else {
            None
        };
        self.set_intrq(self.immediate_irq, now);
    }
    fn next_index(drive: &Drive, now: u64) -> u64 {
        let cycles = drive.cycles_until_index(now);
        if cycles == 0 {
            REVOLUTION_CYCLES - drive.rotation_phase(now)
        } else {
            cycles
        }
    }
    fn byte_cycles(bytes: u64) -> u64 {
        (bytes * CLOCK_HZ * 32).div_ceil(1_000_000)
    }
    fn byte_at(&self, tick: u64) -> u64 {
        self.byte_origin.saturating_add(Self::byte_cycles(tick))
    }

    fn start_type_one(&mut self, now: u64, drive: &mut Drive) {
        self.transfer = Transfer::None;
        self.head_loaded_until = if self.command & 0x0c != 0 {
            u64::MAX
        } else {
            0
        };
        self.step_rate = self.timing.mechanical_cycles(
            (CLOCK_HZ * [6, 12, 20, 30][usize::from(self.command & 3)]).div_ceil(1000),
        );
        self.restore = self.command & 0xf0 == 0;
        self.seek_target = self.data;
        self.update_track = self.command & 0xe0 <= 0x10 || self.command & 0x10 != 0;
        match self.command & 0xe0 {
            0 => {
                if self.restore {
                    self.direction_in = false;
                    self.data = 0;
                    self.seek_target = 0;
                    self.remaining_steps = 255;
                    if drive.available() && drive.head_track() == 0 {
                        self.track = 0;
                        self.finish_type_one(now, drive);
                        return;
                    }
                    self.track = 255;
                } else {
                    self.direction_in = self.seek_target > self.track;
                    self.remaining_steps = u16::from(self.seek_target.abs_diff(self.track));
                }
            }
            0x40 => {
                self.direction_in = true;
                self.remaining_steps = 1;
            }
            0x60 => {
                self.direction_in = false;
                self.remaining_steps = 1;
            }
            _ => self.remaining_steps = 1,
        }
        if self.remaining_steps == 0 {
            self.finish_type_one(now, drive);
            return;
        }
        self.phase = Phase::Step;
        self.deadline = Some(now.saturating_add((CLOCK_HZ * 24).div_ceil(1_000_000)));
    }
    fn finish_type_one(&mut self, now: u64, drive: &Drive) {
        if self.command & 4 != 0 {
            self.phase = Phase::Verify;
            self.deadline = Some(now.saturating_add(self.timing.mechanical_cycles(SETTLE_CYCLES)));
        } else {
            self.finish(now, drive);
        }
    }
    fn start_search(&mut self, start: u64, drive: &Drive) {
        self.phase = Phase::Search;
        self.latched_physical = None;
        if drive.image().is_some_and(|image| image.is_dmk()) {
            self.start_physical_search(start, drive);
            return;
        }
        let valid_track = self.transfer == Transfer::ReadAddress
            || self.latched_track == self.latched_track_register;
        let valid_side = self.command & 2 == 0 || ((self.command >> 3) & 1) == self.latched_side;
        if !valid_track || !valid_side || !drive.motor_on(start) {
            self.search_error(start, RNF);
            return;
        }
        let search = if self.transfer == Transfer::ReadAddress {
            drive.geometry().and_then(|geometry| {
                (1..=geometry.sectors_per_track)
                    .filter_map(|sector| {
                        drive
                            .cycles_until_sector_id(sector, start)
                            .ok()
                            .map(|cycles| (cycles, sector))
                    })
                    .min()
            })
        } else {
            drive
                .cycles_until_sector_id(self.latched_sector, start)
                .ok()
                .map(|cycles| (cycles, self.latched_sector))
        };
        if let Some((cycles, sector)) = search {
            self.latched_sector = sector;
            self.deadline = Some(start.saturating_add(self.timing.mechanical_cycles(cycles)));
        } else {
            self.search_error(start, RNF);
        }
    }
    fn start_physical_search(&mut self, start: u64, drive: &Drive) {
        if !drive.motor_on(start) {
            self.search_error(start, RNF);
            return;
        }
        let Some(image) = drive.image() else {
            self.search_error(start, RNF);
            return;
        };
        let Ok(ids) = image.sector_ids(self.latched_track, self.latched_side) else {
            self.search_error(start, RNF);
            return;
        };
        let mut bad_crc = false;
        let mut selected = None;
        for (index, id) in ids.iter().enumerate() {
            if self.transfer != Transfer::ReadAddress {
                if id.track != self.latched_track_register
                    || id.sector != self.latched_sector
                    || self.command & 2 != 0 && id.side != (self.command >> 3) & 1
                {
                    continue;
                }
                if id.id_crc_bad {
                    bad_crc = true;
                    continue;
                }
                if !id.data_present {
                    continue;
                }
            }
            if let Ok(delay) =
                drive.cycles_until_physical_id(self.latched_track, self.latched_side, index, start)
                && selected.is_none_or(|(old, _)| delay < old)
            {
                selected = Some((delay, index));
            }
        }
        if let Some((delay, index)) = selected {
            self.latched_physical = Some(index);
            self.deadline = Some(start.saturating_add(self.timing.mechanical_cycles(delay)));
        } else {
            self.search_error(start, if bad_crc { CRC | RNF } else { RNF });
        }
    }
    fn search_error(&mut self, start: u64, error: u8) {
        self.search_error = error;
        self.phase = Phase::SearchError;
        self.deadline = Some(
            start.saturating_add(
                self.timing
                    .mechanical_cycles(SEARCH_REVOLUTIONS * REVOLUTION_CYCLES),
            ),
        );
    }

    fn event(&mut self, now: u64, drive: &mut Drive) {
        match self.phase {
            Phase::Idle => {}
            Phase::Step => {
                if drive.available() {
                    drive.step(self.direction_in);
                }
                if self.update_track {
                    self.track = if self.direction_in {
                        self.track.wrapping_add(1)
                    } else {
                        self.track.wrapping_sub(1)
                    };
                }
                self.remaining_steps -= 1;
                if !self.direction_in
                    && drive.available()
                    && drive.head_track() == 0
                    && self.restore
                {
                    self.track = 0;
                    self.remaining_steps = 0;
                }
                self.record_event(
                    now,
                    Event::Seek {
                        track: drive.head_track(),
                    },
                );
                self.phase = Phase::StepSettle;
                self.deadline = Some(now.saturating_add(self.step_rate));
            }
            Phase::StepSettle => {
                if self.remaining_steps == 0 {
                    if self.restore && (!drive.available() || drive.head_track() != 0) {
                        self.set_error(RNF, now);
                    }
                    self.finish_type_one(now, drive);
                } else {
                    self.phase = Phase::Step;
                    self.deadline = Some(now);
                }
            }
            Phase::Verify => {
                if let Some(image) = drive.image().filter(|image| image.is_dmk()) {
                    let ids = image
                        .sector_ids(drive.head_track(), drive.side())
                        .unwrap_or_default();
                    let candidate = ids
                        .iter()
                        .enumerate()
                        .filter(|(_, id)| id.track == self.track && !id.id_crc_bad)
                        .filter_map(|(index, _)| {
                            drive
                                .cycles_until_physical_id(
                                    drive.head_track(),
                                    drive.side(),
                                    index,
                                    now,
                                )
                                .ok()
                        })
                        .min();
                    if drive.ready()
                        && drive.motor_on(now)
                        && let Some(delay) = candidate
                    {
                        self.phase = Phase::Complete;
                        self.deadline = Some(
                            now.saturating_add(self.timing.mechanical_cycles(delay))
                                .saturating_add(Self::byte_cycles(7)),
                        );
                    } else {
                        self.search_error(now, RNF);
                    }
                    return;
                }
                if drive.ready()
                    && drive.motor_on(now)
                    && drive.head_track() == self.track
                    && drive
                        .image()
                        .is_some_and(|image| image.read_sector(self.track, drive.side(), 1).is_ok())
                {
                    let delay = drive.cycles_until_sector_id(1, now).unwrap_or(0);
                    self.phase = Phase::Complete;
                    self.deadline = Some(
                        now.saturating_add(self.timing.mechanical_cycles(delay))
                            .saturating_add(Self::byte_cycles(7)),
                    );
                } else {
                    self.search_error(now, RNF);
                }
            }
            Phase::SearchError => {
                self.set_error(self.search_error, now);
                self.finish(now, drive);
            }
            Phase::Search => self.found_id(now, drive),
            Phase::Read => self.read_event(now, drive),
            Phase::WriteFirstRequest => {
                self.set_drq(true, now);
                self.phase = Phase::WriteFirstCheck;
                // WD279X-02 flow: 2 gap bytes after ID CRC, then DRQ,
                // then exactly 8 byte times to supply the first payload byte.
                self.deadline = Some(now.saturating_add(Self::byte_cycles(8)));
            }
            Phase::WriteFirstCheck => {
                if self.pending_write.is_none() {
                    self.set_error(LOST, now);
                    self.finish(now, drive);
                } else {
                    self.phase = Phase::WriteStart;
                    self.deadline = Some(self.write_start);
                }
            }
            Phase::WriteStart => {
                self.byte_origin = now;
                self.byte_tick = 0;
                self.phase = Phase::Write;
                self.write_event(now, drive);
            }
            Phase::Write => self.write_event(now, drive),
            Phase::ReadTrackWait => {
                match drive
                    .image()
                    .and_then(|image| image.read_track(self.latched_track, self.latched_side).ok())
                {
                    Some(bytes) => {
                        self.buffer = bytes;
                        self.begin_read(now);
                        self.read_event(now, drive);
                    }
                    None => {
                        self.set_error(RNF, now);
                        self.finish(now, drive);
                    }
                }
            }
            Phase::WriteTrackRequest => {
                self.set_drq(true, now);
                self.phase = Phase::WriteTrackFirstCheck;
                self.deadline = Some(now.saturating_add(Self::byte_cycles(3)));
            }
            Phase::WriteTrackFirstCheck => {
                if self.pending_write.is_none() {
                    self.set_error(LOST, now);
                    self.finish(now, drive);
                } else {
                    self.phase = Phase::WriteTrackWait;
                    self.deadline = Some(now.saturating_add(Self::next_index(drive, now)));
                }
            }
            Phase::WriteTrackWait => {
                if self.pending_write.is_none() {
                    self.set_error(LOST, now);
                    self.finish(now, drive);
                } else {
                    self.byte_origin = now;
                    self.byte_tick = 0;
                    self.phase = Phase::TrackWrite;
                    self.track_write_event(now, drive);
                }
            }
            Phase::TrackWrite => self.track_write_event(now, drive),
            Phase::TrackWriteCrc => {
                self.phase = Phase::TrackWrite;
                self.set_drq(true, now);
                self.deadline = Some(self.byte_at(self.byte_tick));
            }
            Phase::Complete => self.complete_transfer(now, drive),
        }
    }
    fn found_id(&mut self, now: u64, drive: &mut Drive) {
        if let Some(index) = self.latched_physical {
            self.found_physical_id(now, drive, index);
            return;
        }
        if self.transfer == Transfer::ReadAddress {
            let Some(geometry) = drive.geometry() else {
                self.set_error(NOT_READY, now);
                self.finish(now, drive);
                return;
            };
            let size = (geometry.sector_size / 128).trailing_zeros() as u8;
            let header = [
                self.latched_track,
                self.latched_side,
                self.latched_sector,
                size,
            ];
            let crc = crc16(&[
                0xa1, 0xa1, 0xa1, 0xfe, header[0], header[1], header[2], header[3],
            ]);
            self.buffer = [header.as_slice(), &crc.to_be_bytes()].concat();
            self.sector = self.latched_track;
            self.begin_read(now.saturating_add(Self::byte_cycles(1)));
            return;
        }
        let Ok(bytes) =
            drive.read_sector(self.latched_track, self.latched_side, self.latched_sector)
        else {
            self.search_error(now, RNF);
            return;
        };
        self.buffer = bytes.to_vec();
        self.position = 0;
        if self.transfer == Transfer::ReadSector {
            if let Some(metadata) = drive.image().and_then(|image| {
                image
                    .sector_metadata(self.latched_track, self.latched_side, self.latched_sector)
                    .ok()
            }) {
                if metadata.deleted {
                    self.final_errors |= RECORD_TYPE;
                }
                if metadata.bad_crc {
                    self.final_errors |= CRC;
                }
            }
            self.begin_read(now.saturating_add(Self::byte_cycles(45)));
        } else {
            self.phase = Phase::WriteFirstRequest;
            self.deadline = Some(now.saturating_add(Self::byte_cycles(9)));
            self.write_start = now.saturating_add(Self::byte_cycles(45));
        }
    }
    fn found_physical_id(&mut self, now: u64, drive: &mut Drive, index: usize) {
        let Some(image) = drive.image() else {
            self.search_error(now, RNF);
            return;
        };
        let Ok(ids) = image.sector_ids(self.latched_track, self.latched_side) else {
            self.search_error(now, RNF);
            return;
        };
        let Some(id) = ids.get(index) else {
            self.search_error(now, RNF);
            return;
        };
        if self.transfer == Transfer::ReadAddress {
            let Ok(field) = image.read_id_field(self.latched_track, self.latched_side, index)
            else {
                self.search_error(now, RNF);
                return;
            };
            self.buffer = field.to_vec();
            self.sector = id.track;
            if id.id_crc_bad {
                self.final_errors |= CRC;
            }
            self.begin_read(now.saturating_add(Self::byte_cycles(1)));
            return;
        }
        let Ok(bytes) = image.read_physical_sector(self.latched_track, self.latched_side, index)
        else {
            self.search_error(now, RNF);
            return;
        };
        self.buffer = bytes.to_vec();
        self.position = 0;
        let distance = image
            .sector_data_position(self.latched_track, self.latched_side, index)
            .ok()
            .flatten()
            .unwrap_or(id.position + 45)
            .saturating_sub(id.position) as u64;
        if self.transfer == Transfer::ReadSector {
            if id.deleted {
                self.final_errors |= RECORD_TYPE;
            }
            if id.data_crc_bad {
                self.final_errors |= CRC;
            }
            self.begin_read(now.saturating_add(Self::byte_cycles(distance)));
        } else {
            self.phase = Phase::WriteFirstRequest;
            self.deadline = Some(now.saturating_add(Self::byte_cycles(9)));
            self.write_start = now.saturating_add(Self::byte_cycles(distance));
        }
    }
    fn begin_read(&mut self, now: u64) {
        self.position = 0;
        self.byte_origin = now;
        self.byte_tick = 0;
        self.phase = Phase::Read;
        self.deadline = Some(now);
    }
    fn read_event(&mut self, now: u64, drive: &mut Drive) {
        if self.position == 0 && self.transfer == Transfer::ReadSector {
            // The DAM type describes THIS record, rather than accumulating
            // deleted-record status across an entire multi-sector command.
            self.errors = (self.errors & !RECORD_TYPE) | (self.final_errors & RECORD_TYPE);
        }
        if self.drq {
            self.set_error(LOST, now);
            self.record_event(
                now,
                Event::Byte {
                    write: false,
                    index: self.position.saturating_sub(1),
                    value: self.data,
                    substituted: true,
                },
            );
        }
        if self.position == self.buffer.len() {
            self.set_drq(false, now);
            self.phase = Phase::Complete;
            self.deadline = Some(if self.transfer == Transfer::ReadSector {
                self.byte_at(self.byte_tick + 2)
            } else {
                now
            });
            if self.transfer != Transfer::ReadSector {
                self.complete_transfer(now, drive);
            }
            return;
        }
        self.data = self.buffer[self.position];
        self.position += 1;
        self.set_drq(true, now);
        self.byte_tick += 1;
        self.deadline = Some(self.byte_at(self.byte_tick));
    }
    fn write_event(&mut self, now: u64, drive: &mut Drive) {
        if self.position == self.buffer.len() {
            self.set_drq(false, now);
            self.phase = Phase::Complete;
            self.deadline = Some(self.byte_at(self.byte_tick + 2));
            return;
        }
        let value = self.pending_write.take();
        if value.is_none() {
            self.set_error(LOST, now);
        }
        let byte = value.unwrap_or(0);
        if drive.write_protected() {
            self.set_error(WRITE_PROTECT, now);
            self.finish(now, drive);
            return;
        }
        self.buffer[self.position] = byte;
        if let Some(image) = drive.image_mut() {
            // Materialize the physically written prefix immediately, preserving
            // the old tail. A host save cannot acknowledge unwritten buffering.
            let metadata = SectorMetadata {
                deleted: self.command & 1 != 0,
                bad_crc: true,
            };
            if image
                .write_physical_sector(
                    self.latched_track,
                    self.latched_side,
                    self.latched_physical
                        .unwrap_or(usize::from(self.latched_sector.saturating_sub(1))),
                    &self.buffer,
                    metadata,
                )
                .is_err()
            {
                self.set_error(RECORD_TYPE, now);
                self.finish(now, drive);
                return;
            }
        }
        self.bytes_written = self.bytes_written.wrapping_add(1);
        self.record_event(
            now,
            Event::Byte {
                write: true,
                index: self.position,
                value: byte,
                substituted: value.is_none(),
            },
        );
        self.position += 1;
        self.byte_tick += 1;
        self.set_drq(self.position < self.buffer.len(), now);
        self.deadline = Some(self.byte_at(self.byte_tick));
        if !drive.ready() {
            self.set_error(NOT_READY, now);
            self.finish(now, drive);
        }
    }
    fn track_write_event(&mut self, now: u64, drive: &mut Drive) {
        if self.position >= TRACK_BYTES {
            self.complete_transfer(now, drive);
            return;
        }
        let value = self.pending_write.take();
        if value.is_none() {
            self.set_error(LOST, now);
        }
        let byte = value.unwrap_or(0);
        if self.position == 0
            && let Some(image) = drive.image_mut()
        {
            image.mark_dirty();
        }
        self.buffer.push(byte);
        self.bytes_written = self.bytes_written.wrapping_add(1);
        self.record_event(
            now,
            Event::Byte {
                write: true,
                index: self.position,
                value: byte,
                substituted: value.is_none(),
            },
        );
        let cells = if byte == 0xf7 { 2 } else { 1 };
        self.position += cells;
        self.byte_tick += cells as u64;
        if self.position >= TRACK_BYTES {
            self.set_drq(false, now);
            self.phase = Phase::Complete;
            self.deadline = Some(self.byte_at(TRACK_BYTES as u64));
        } else if cells == 2 {
            self.set_drq(false, now);
            self.phase = Phase::TrackWriteCrc;
            self.deadline = Some(self.byte_at(self.byte_tick - 1));
        } else {
            self.set_drq(true, now);
            self.deadline = Some(self.byte_at(self.byte_tick));
        }
        if !drive.ready() {
            self.set_error(NOT_READY, now);
            self.finish(now, drive);
        }
    }
    fn complete_transfer(&mut self, now: u64, drive: &mut Drive) {
        if self.transfer == Transfer::WriteSector {
            let metadata = SectorMetadata {
                deleted: self.command & 1 != 0,
                bad_crc: false,
            };
            if drive.write_protected() {
                self.set_error(WRITE_PROTECT, now);
            } else if let Some(image) = drive.image_mut() {
                if image
                    .write_physical_sector(
                        self.latched_track,
                        self.latched_side,
                        self.latched_physical
                            .unwrap_or(usize::from(self.latched_sector.saturating_sub(1))),
                        &self.buffer,
                        metadata,
                    )
                    .is_err()
                {
                    self.set_error(RECORD_TYPE, now);
                } else {
                    self.sectors_written = self.sectors_written.wrapping_add(1);
                    self.record_event(
                        now,
                        Event::SectorCommit {
                            track: self.latched_track,
                            side: self.latched_side,
                            sector: self.latched_sector,
                            bytes: self.buffer.len(),
                            deleted: metadata.deleted,
                        },
                    );
                }
            }
        } else if self.transfer == Transfer::WriteTrack {
            if drive.write_protected() {
                self.set_error(WRITE_PROTECT, now);
            } else if let Some(image) = drive.image_mut()
                && image
                    .write_track_tokens(self.latched_track, self.latched_side, &self.buffer)
                    .is_err()
            {
                self.set_error(RECORD_TYPE, now);
            }
        }
        self.errors |= self.final_errors;
        let fatal_error = self.errors & (CRC | WRITE_PROTECT | NOT_READY) != 0
            || self.transfer == Transfer::WriteSector && self.errors & RECORD_TYPE != 0;
        if matches!(self.transfer, Transfer::ReadSector | Transfer::WriteSector)
            && self.command & 0x10 != 0
            && !fatal_error
        {
            self.sector = self.sector.wrapping_add(1);
            self.latched_sector = self.sector;
            self.position = 0;
            self.buffer.clear();
            self.pending_write = None;
            self.final_errors = 0;
            self.start_search(now, drive);
        } else {
            self.finish(now, drive);
        }
    }
    fn commit_partial_write(&mut self, now: u64, drive: &mut Drive) {
        if self.transfer != Transfer::WriteSector
            || self.position == 0
            || drive.media_generation() != self.media_generation
            || !drive.ready()
            || drive.write_protected()
        {
            return;
        }
        if let Some(image) = drive.image_mut()
            && let Ok(original) = image.read_physical_sector(
                self.latched_track,
                self.latched_side,
                self.latched_physical
                    .unwrap_or(usize::from(self.latched_sector.saturating_sub(1))),
            )
        {
            let mut bytes = original.to_vec();
            let count = self.position.min(bytes.len());
            bytes[..count].copy_from_slice(&self.buffer[..count]);
            let metadata = SectorMetadata {
                deleted: self.command & 1 != 0,
                bad_crc: true,
            };
            if image
                .write_physical_sector(
                    self.latched_track,
                    self.latched_side,
                    self.latched_physical
                        .unwrap_or(usize::from(self.latched_sector.saturating_sub(1))),
                    &bytes,
                    metadata,
                )
                .is_ok()
            {
                self.record_event(
                    now,
                    Event::SectorCommit {
                        track: self.latched_track,
                        side: self.latched_side,
                        sector: self.latched_sector,
                        bytes: count,
                        deleted: metadata.deleted,
                    },
                );
            }
        }
    }
}

fn crc16(bytes: &[u8]) -> u16 {
    let mut crc = 0xffffu16;
    for &byte in bytes {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

#[cfg(test)]
#[path = "controller/tests.rs"]
mod tests;

mod state;
