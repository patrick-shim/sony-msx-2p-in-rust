//! Deterministic machine audio. Owns chips, rational output timing and optional
//! bounded diagnostics; filesystem/device-driver delivery belongs to the host.
pub mod capture;
pub mod clock;
pub mod live;
pub mod mixer;
pub mod trace;

use crate::devices::{psg::Psg, scc::Scc, ym2413::Ym2413};
use capture::{CaptureConfig, PcmCapture};
use clock::{DEFAULT_SAMPLE_RATE, SampleClock};
use mixer::{Levels, MixConfig, Mixer, MixerSnapshot, round_div};
use trace::{AudioTrace, AudioTraceConfig, Chip, Event};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioError {
    SampleRate(u32),
    CycleWindow,
    CaptureLimit,
    Gain,
    ConfigurationAfterStart,
    TraceLimit,
}
impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SampleRate(rate) => {
                write!(f, "unsupported audio rate {rate}; expected 8000..192000 Hz")
            }
            Self::CycleWindow => f.write_str("audio end cycle must exceed its start cycle"),
            Self::CaptureLimit => f.write_str("audio capture cannot exceed 64000000 samples"),
            Self::Gain => f.write_str("Q8 audio gains must be at most 4096"),
            Self::ConfigurationAfterStart => {
                f.write_str("audio sample rate and gains must be configured before execution")
            }
            Self::TraceLimit => f.write_str("audio trace cannot exceed 1000000 events"),
        }
    }
}
impl std::error::Error for AudioError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSnapshot {
    pub cycle: u64,
    pub sample_rate: u32,
    pub frames: u64,
    pub clipped_frames: u64,
    pub window_start: u64,
    pub integrals: [i64; 3],
    pub mixer: MixerSnapshot,
    pub scc_attached: bool,
    pub scc_slots: [bool; 2],
    pub fmpac_slots: [bool; 2],
    pub click_level: bool,
}
pub struct AudioSystem {
    psg: Psg,
    scc: Option<Scc>,
    scc2: Option<Scc>,
    fmpac: [Option<Ym2413>; 2],
    click_level: bool,
    ym2413: Ym2413,
    cycle: u64,
    clock: SampleClock,
    window_start: u64,
    integrals: [i64; 3],
    mixer: Mixer,
    clipped_frames: u64,
    capture: Option<PcmCapture>,
    live_queue: Option<live::PcmQueue>,
    trace: Option<AudioTrace>,
}
impl Default for AudioSystem {
    fn default() -> Self {
        Self::new(DEFAULT_SAMPLE_RATE, MixConfig::default()).expect("default audio configuration")
    }
}
impl AudioSystem {
    pub fn new(sample_rate: u32, mix: MixConfig) -> Result<Self, AudioError> {
        Ok(Self {
            psg: Psg::default(),
            scc: None,
            scc2: None,
            fmpac: [None, None],
            click_level: false,
            ym2413: Ym2413::default(),
            cycle: 0,
            clock: SampleClock::new(sample_rate)?,
            window_start: 0,
            integrals: [0; 3],
            mixer: Mixer::new(sample_rate, mix)?,
            clipped_frames: 0,
            capture: None,
            live_queue: None,
            trace: None,
        })
    }
    pub fn configure(&mut self, sample_rate: u32, mix: MixConfig) -> Result<(), AudioError> {
        if self.cycle != 0 {
            return Err(AudioError::ConfigurationAfterStart);
        }
        let clock = SampleClock::new(sample_rate)?;
        let mixer = Mixer::new(sample_rate, mix)?;
        self.clock = clock;
        self.mixer = mixer;
        Ok(())
    }
    pub fn psg(&self) -> &Psg {
        &self.psg
    }
    pub fn scc(&self) -> Option<&Scc> {
        self.scc.as_ref()
    }
    pub fn scc_in_slot(&self, slot: u8) -> Option<&Scc> {
        match slot {
            1 => self.scc.as_ref(),
            2 => self.scc2.as_ref(),
            _ => None,
        }
    }
    fn scc_mut_in_slot(&mut self, slot: u8) -> Option<&mut Scc> {
        match slot {
            1 => self.scc.as_mut(),
            2 => self.scc2.as_mut(),
            _ => None,
        }
    }
    pub fn fmpac(&self, slot: u8) -> Option<&Ym2413> {
        self.fmpac
            .get(usize::from(slot.wrapping_sub(1)))
            .and_then(Option::as_ref)
    }
    pub fn ym2413(&self) -> &Ym2413 {
        &self.ym2413
    }
    pub fn sample_rate(&self) -> u32 {
        self.clock.rate()
    }
    pub fn capture(&self) -> Option<&PcmCapture> {
        self.capture.as_ref()
    }
    pub fn set_live_queue(&mut self, queue: Option<live::PcmQueue>) {
        if let Some(old) = &self.live_queue {
            old.clear();
        }
        if let Some(new) = &queue {
            new.clear();
        }
        self.live_queue = queue;
    }
    pub fn live_queue(&self) -> Option<&live::PcmQueue> {
        self.live_queue.as_ref()
    }
    pub fn configure_capture(&mut self, config: Option<CaptureConfig>) -> Result<(), AudioError> {
        self.capture = config.map(PcmCapture::new).transpose()?;
        Ok(())
    }
    pub fn trace(&self) -> Option<&AudioTrace> {
        self.trace.as_ref()
    }
    pub fn set_trace(&mut self, config: Option<AudioTraceConfig>) -> Result<(), AudioError> {
        if let Some(config) = config {
            if config
                .end_cycle
                .is_some_and(|end| end <= config.start_cycle)
            {
                return Err(AudioError::CycleWindow);
            }
            if config.max_events > 1_000_000 {
                return Err(AudioError::TraceLimit);
            }
        }
        self.trace = config.map(AudioTrace::new);
        Ok(())
    }
    pub fn snapshot(&self) -> AudioSnapshot {
        AudioSnapshot {
            cycle: self.cycle,
            sample_rate: self.clock.rate(),
            frames: self.clock.frames(),
            clipped_frames: self.clipped_frames,
            window_start: self.window_start,
            integrals: self.integrals,
            mixer: self.mixer.snapshot(),
            scc_attached: self.scc.is_some(),
            scc_slots: [self.scc.is_some(), self.scc2.is_some()],
            fmpac_slots: self.fmpac.each_ref().map(Option::is_some),
            click_level: self.click_level,
        }
    }
    fn record(&mut self, event: Event) {
        if let Some(trace) = &mut self.trace {
            trace.record(self.cycle, event);
        }
    }
    /// Earlier timestamps do not rewind hardware. Construct a new system to
    /// begin a new time epoch; reset only resets chips at the current time.
    pub fn advance_to(&mut self, now: u64) {
        while self.cycle < now {
            let end = now.min(self.clock.next_cycle());
            let delta = (end - self.cycle) as u32; // <= one output interval (448 cycles at 8kHz).
            self.integrals[0] +=
                self.psg.advance(delta) + i64::from(self.click_level) * 512 * i64::from(delta);
            self.integrals[1] += self.scc.as_mut().map_or(0, |chip| chip.advance(delta));
            self.integrals[1] += self.scc2.as_mut().map_or(0, |chip| chip.advance(delta));
            self.integrals[2] += self.ym2413.advance(delta);
            for chip in self.fmpac.iter_mut().flatten() {
                self.integrals[2] += chip.advance(delta);
            }
            self.cycle = end;
            if end == self.clock.next_cycle() {
                let width = end - self.window_start;
                let levels = Levels {
                    psg: round_div(self.integrals[0], width),
                    scc: round_div(self.integrals[1], width),
                    ym2413: round_div(self.integrals[2], width),
                };
                let (pcm, clipped) = self.mixer.mix(levels);
                self.clipped_frames = self.clipped_frames.saturating_add(u64::from(clipped));
                if let Some(capture) = &mut self.capture {
                    capture.record(end, pcm);
                }
                if let Some(queue) = &self.live_queue {
                    queue.push(pcm);
                }
                self.clock.complete_frame();
                self.record(Event::Frame {
                    index: self.clock.frames() - 1,
                    levels,
                    pcm,
                    clipped,
                });
                self.window_start = end;
                self.integrals = [0; 3];
            }
        }
    }
    pub fn psg_select(&mut self, value: u8, now: u64) {
        self.advance_to(now);
        self.psg.select(value);
        self.record(Event::Select {
            chip: Chip::Psg,
            value,
        });
    }
    pub fn psg_write(&mut self, value: u8, now: u64) {
        self.advance_to(now);
        let register = self.psg.selected();
        self.psg.write(value);
        self.record(Event::Write {
            chip: Chip::Psg,
            register,
            value,
        });
    }
    pub fn psg_read(&mut self, now: u64) -> u8 {
        self.advance_to(now);
        let register = self.psg.selected();
        let value = self.psg.read();
        self.record(Event::Read {
            chip: Chip::Psg,
            register,
            value,
        });
        value
    }
    /// Return the actual externally wired port-A pins, with one trace event.
    pub fn psg_read_with_port_a(&mut self, port_a: u8, now: u64) -> u8 {
        self.advance_to(now);
        let register = self.psg.selected();
        let value = if register == 14 {
            port_a
        } else {
            self.psg.read()
        };
        self.record(Event::Read {
            chip: Chip::Psg,
            register,
            value,
        });
        value
    }
    pub fn click_write(&mut self, level: bool, now: u64) {
        self.advance_to(now);
        if self.click_level != level {
            self.click_level = level;
            self.record(Event::Click { level });
        }
    }
    pub fn ym2413_select(&mut self, value: u8, now: u64) {
        self.advance_to(now);
        self.ym2413.select(value);
        self.record(Event::Select {
            chip: Chip::Ym2413,
            value,
        });
    }
    pub fn ym2413_write(&mut self, value: u8, now: u64) {
        self.advance_to(now);
        let register = self.ym2413.selected();
        self.ym2413.write(value);
        self.record(Event::Write {
            chip: Chip::Ym2413,
            register,
            value,
        });
    }
    pub fn attach_scc(&mut self, now: u64) {
        self.advance_to(now);
        self.scc = Some(Scc::default());
        self.record(Event::SccAttached { attached: true });
    }
    pub fn detach_scc(&mut self, now: u64) {
        self.advance_to(now);
        self.scc = None;
        self.record(Event::SccAttached { attached: false });
    }
    pub fn scc_write(&mut self, register: u8, value: u8, now: u64) {
        self.advance_to(now);
        if let Some(scc) = &mut self.scc {
            scc.write(register, value);
            self.record(Event::Write {
                chip: Chip::Scc,
                register,
                value,
            });
        }
    }
    pub fn scc_read(&mut self, register: u8, now: u64) -> u8 {
        self.advance_to(now);
        let value = self.scc.as_mut().map_or(255, |scc| scc.read(register));
        self.record(Event::Read {
            chip: Chip::Scc,
            register,
            value,
        });
        value
    }
    pub fn scc_peek(&self, register: u8) -> u8 {
        self.scc.as_ref().map_or(255, |scc| scc.peek(register))
    }
    /// Independent external connectors; decoding a disabled sound window does
    /// not detach or silence its chip. Only insertion/removal uses these APIs.
    pub fn attach_scc_in_slot(&mut self, slot: u8, now: u64) -> bool {
        if !(1..=2).contains(&slot) {
            return false;
        }
        self.advance_to(now);
        if slot == 1 {
            self.scc = Some(Scc::default());
        } else {
            self.scc2 = Some(Scc::default());
        }
        self.record(Event::SlotAttached {
            slot,
            fm: false,
            attached: true,
        });
        true
    }
    pub fn detach_scc_in_slot(&mut self, slot: u8, now: u64) -> bool {
        if !(1..=2).contains(&slot) {
            return false;
        }
        self.advance_to(now);
        if slot == 1 {
            self.scc = None;
        } else {
            self.scc2 = None;
        }
        self.record(Event::SlotAttached {
            slot,
            fm: false,
            attached: false,
        });
        true
    }
    pub fn scc_write_in_slot(&mut self, slot: u8, register: u8, value: u8, now: u64) {
        self.advance_to(now);
        if let Some(scc) = self.scc_mut_in_slot(slot) {
            scc.write(register, value);
            self.record(Event::Write {
                chip: if slot == 1 { Chip::Scc } else { Chip::Scc2 },
                register,
                value,
            });
        }
    }
    pub fn scc_set_plus_mode_in_slot(&mut self, slot: u8, enabled: bool, now: u64) {
        self.advance_to(now);
        if let Some(chip) = self.scc_mut_in_slot(slot) {
            chip.set_plus_mode(enabled);
        }
    }
    pub fn scc_read_in_slot(&mut self, slot: u8, register: u8, now: u64) -> u8 {
        self.advance_to(now);
        let value = self
            .scc_mut_in_slot(slot)
            .map_or(255, |chip| chip.read(register));
        self.record(Event::Read {
            chip: if slot == 1 { Chip::Scc } else { Chip::Scc2 },
            register,
            value,
        });
        value
    }
    pub fn attach_fmpac(&mut self, slot: u8, now: u64) -> bool {
        if !(1..=2).contains(&slot) {
            return false;
        }
        self.advance_to(now);
        self.fmpac[usize::from(slot - 1)] = Some(Ym2413::default());
        self.record(Event::SlotAttached {
            slot,
            fm: true,
            attached: true,
        });
        true
    }
    pub fn detach_fmpac(&mut self, slot: u8, now: u64) -> bool {
        if !(1..=2).contains(&slot) {
            return false;
        }
        self.advance_to(now);
        self.fmpac[usize::from(slot - 1)] = None;
        self.record(Event::SlotAttached {
            slot,
            fm: true,
            attached: false,
        });
        true
    }
    pub fn fmpac_select(&mut self, slot: u8, value: u8, now: u64) {
        self.advance_to(now);
        if let Some(chip) = self
            .fmpac
            .get_mut(usize::from(slot.wrapping_sub(1)))
            .and_then(Option::as_mut)
        {
            chip.select(value);
            self.record(Event::Select {
                chip: if slot == 1 {
                    Chip::FmPac1
                } else {
                    Chip::FmPac2
                },
                value,
            });
        }
    }
    pub fn fmpac_write(&mut self, slot: u8, value: u8, now: u64) {
        self.advance_to(now);
        if let Some(chip) = self
            .fmpac
            .get_mut(usize::from(slot.wrapping_sub(1)))
            .and_then(Option::as_mut)
        {
            let register = chip.selected();
            chip.write(value);
            self.record(Event::Write {
                chip: if slot == 1 {
                    Chip::FmPac1
                } else {
                    Chip::FmPac2
                },
                register,
                value,
            });
        }
    }
    pub(crate) fn trace_scc_bank(
        &mut self,
        slot: u8,
        page: u8,
        value: u8,
        enabled: bool,
        now: u64,
    ) {
        self.advance_to(now);
        self.record(Event::SccBank {
            slot,
            page,
            value,
            enabled,
        });
    }
    /// Reset chip and filter state without rewinding the output timeline.
    /// Capture/trace ownership and any already generated samples survive.
    pub fn reset(&mut self, now: u64) {
        self.advance_to(now);
        if let Some(queue) = &self.live_queue {
            queue.clear();
        }
        self.psg.reset();
        self.ym2413.reset();
        if let Some(scc) = &mut self.scc {
            scc.reset();
        }
        if let Some(scc) = &mut self.scc2 {
            scc.reset();
        }
        for chip in self.fmpac.iter_mut().flatten() {
            chip.reset();
        }
        self.click_level = false;
        self.mixer = Mixer::new(self.clock.rate(), self.mixer.config()).expect("validated mix");
        self.record(Event::Reset);
    }
}

mod state;
