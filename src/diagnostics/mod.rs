//! Opt-in diagnostics. No global switches, wall clocks, or device reads are used.
//! Bus records contain instruction-start cycles and access ordinals, **not**
//! fabricated sub-instruction cycle timestamps.

pub mod audio;
pub mod digest;
pub mod image;
pub mod logging;

use crate::bus::{BusAccess, BusEvent, BusObserver};
use crate::cpu::registers::Registers;
use std::io::{self, Write};

#[derive(Debug, Clone, Copy)]
pub struct TraceConfig {
    pub start_cycle: u64,
    pub end_cycle: Option<u64>,
    pub max_records: u64,
    pub bus: bool,
}

impl Default for TraceConfig {
    fn default() -> Self {
        Self {
            start_cycle: 0,
            end_cycle: None,
            max_records: 100_000,
            bus: false,
        }
    }
}

/// A deterministic TSV stream. Once capped, recording stops while emulation
/// continues. I/O failures are retained and returned by `finish`, never ignored.
pub struct TraceWriter<W: Write> {
    writer: W,
    config: TraceConfig,
    records: u64,
    cycle: u64,
    sequence: u64,
    ordinal: u32,
    failure: Option<io::Error>,
}

impl<W: Write> TraceWriter<W> {
    pub fn new(mut writer: W, config: TraceConfig) -> io::Result<Self> {
        writeln!(
            writer,
            "# sony-msx-trace-v1; sequence=cpu-step; bus cycles=step-start; kind=prefix means unretired continuation; values=hex"
        )?;
        writeln!(
            writer,
            "kind\tsequence\tcycle\tordinal\tpc_or_address\tvalue_or_af\tbc\tde\thl\tix\tiy\tsp\twz\tr\tstep_cpu_tstates"
        )?;
        Ok(Self {
            writer,
            config,
            records: 0,
            cycle: 0,
            sequence: 0,
            ordinal: 0,
            failure: None,
        })
    }

    pub fn begin_step(&mut self, sequence: u64, cycle: u64) {
        self.sequence = sequence;
        self.cycle = cycle;
        self.ordinal = 0;
    }

    pub fn records(&self) -> u64 {
        self.records
    }

    fn enabled(&self) -> bool {
        self.failure.is_none()
            && self.records < self.config.max_records
            && self.cycle >= self.config.start_cycle
            && self.config.end_cycle.is_none_or(|end| self.cycle < end)
    }

    pub fn cpu_step(&mut self, before: &Registers, cpu_tstates: u32, retired: bool) {
        self.register_record(if retired { "cpu" } else { "prefix" }, before, cpu_tstates);
    }
    /// An external hardware pause retires no instruction and charges no CPU
    /// T-states. Machine time still advances, visible in successive cycles.
    pub fn wait_step(&mut self, before: &Registers) {
        self.register_record("wait", before, 0);
    }
    fn register_record(&mut self, kind: &str, before: &Registers, cpu_tstates: u32) {
        if !self.enabled() {
            return;
        }
        let result = writeln!(
            self.writer,
            "{kind}\t{}\t{}\t-\t{:04x}\t{:04x}\t{:04x}\t{:04x}\t{:04x}\t{:04x}\t{:04x}\t{:04x}\t{:04x}\t{:02x}\t{}",
            self.sequence,
            self.cycle,
            before.pc,
            before.af,
            before.bc,
            before.de,
            before.hl,
            before.ix,
            before.iy,
            before.sp,
            before.wz,
            before.r,
            cpu_tstates
        );
        self.record_result(result);
    }

    fn record_result(&mut self, result: io::Result<()>) {
        match result {
            Ok(()) => self.records += 1,
            Err(error) => self.failure = Some(error),
        }
    }

    pub fn finish(mut self) -> io::Result<W> {
        if let Some(error) = self.failure.take() {
            return Err(error);
        }
        self.writer.flush()?;
        Ok(self.writer)
    }
}

impl<W: Write> BusObserver for TraceWriter<W> {
    fn observe(&mut self, event: BusEvent) {
        let ordinal = self.ordinal;
        self.ordinal = self.ordinal.saturating_add(1);
        if !self.config.bus || !self.enabled() {
            return;
        }
        let kind = match event.access {
            BusAccess::MemoryRead => "mem-r",
            BusAccess::MemoryWrite => "mem-w",
            BusAccess::PortRead => "io-r",
            BusAccess::PortWrite => "io-w",
        };
        let result = writeln!(
            self.writer,
            "{kind}\t{}\t{}\t{ordinal}\t{:04x}\t{:02x}",
            self.sequence, self.cycle, event.address, event.value
        );
        self.record_result(result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Bus, FlatMemory, ObservedBus};

    #[test]
    fn trace_is_bounded_and_observation_preserves_transfers() {
        let mut memory = FlatMemory::default();
        let mut trace = TraceWriter::new(
            Vec::new(),
            TraceConfig {
                max_records: 2,
                bus: true,
                ..Default::default()
            },
        )
        .unwrap();
        trace.begin_step(7, 100);
        {
            let mut bus = ObservedBus::new(&mut memory, &mut trace);
            bus.write(0xffff, 0x42);
            assert_eq!(bus.read(0xffff), 0x42);
            bus.write(0, 0x99);
        }
        assert_eq!(memory.bytes[0], 0x99);
        assert_eq!(trace.records(), 2);
        let output = String::from_utf8(trace.finish().unwrap()).unwrap();
        assert!(output.contains("mem-w\t7\t100\t0\tffff\t42"));
        assert!(!output.contains("0099"));
    }

    #[test]
    fn cycle_window_is_start_inclusive_end_exclusive() {
        let mut trace = TraceWriter::new(
            Vec::new(),
            TraceConfig {
                start_cycle: 10,
                end_cycle: Some(20),
                ..Default::default()
            },
        )
        .unwrap();
        for cycle in [9, 10, 19, 20] {
            trace.begin_step(cycle, cycle);
            trace.cpu_step(&Registers::default(), 4, true);
        }
        assert_eq!(trace.records(), 2);
    }

    #[test]
    fn output_failure_is_reported() {
        struct FailsAfterHeader {
            writes: u8,
        }
        impl Write for FailsAfterHeader {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.writes >= 2 {
                    return Err(io::Error::other("disk full"));
                }
                self.writes += 1;
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut trace =
            TraceWriter::new(FailsAfterHeader { writes: 0 }, TraceConfig::default()).unwrap();
        trace.cpu_step(&Registers::default(), 4, true);
        assert!(trace.finish().is_err());
    }
    #[test]
    fn prefix_yields_are_identified_as_unretired_steps() {
        let mut trace = TraceWriter::new(Vec::new(), TraceConfig::default()).unwrap();
        trace.cpu_step(&Registers::default(), 262144, false);
        let output = String::from_utf8(trace.finish().unwrap()).unwrap();
        assert!(output.lines().any(|line| line.starts_with("prefix\t")));
    }
}
