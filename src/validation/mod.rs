//! Validation hosts, separate from the emulated Sony machine.
//! Only this explicit CP/M host traps BDOS; Sony BIOS execution has no shortcuts.

use crate::{
    bus::{Bus, FlatMemory},
    cpu::Cpu,
};
use std::io::{self, Write};

#[derive(Debug)]
pub struct ExerciseResult {
    pub finished: bool,
    pub instructions: u64,
    pub cpu_tstates: u64,
    pub output: String,
    pub unexpected_bdos_calls: Vec<u8>,
}

impl ExerciseResult {
    pub fn ok_groups(&self) -> usize {
        self.output.matches("  OK").count()
    }
    pub fn failed_groups(&self) -> usize {
        self.output.matches("ERROR").count()
    }
    pub fn conformance_passed(&self, expected_groups: usize) -> bool {
        self.finished
            && self.unexpected_bdos_calls.is_empty()
            && self.failed_groups() == 0
            && self.ok_groups() == expected_groups
    }
}

pub struct CpmHost {
    pub cpu: Cpu,
    pub memory: FlatMemory,
}

impl CpmHost {
    pub fn load(program: &[u8]) -> io::Result<Self> {
        const LOAD: usize = 0x100;
        const TOP: usize = 0xf000;
        if program.is_empty() || program.len() >= TOP - LOAD {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "CP/M program must be nonempty and fit below the stack at 0xf000",
            ));
        }
        let mut memory = FlatMemory::default();
        memory.bytes[LOAD..LOAD + program.len()].copy_from_slice(program);
        memory.bytes[6..8].copy_from_slice(&(TOP as u16).to_le_bytes());
        let mut cpu = Cpu::default();
        cpu.regs.pc = LOAD as u16;
        cpu.regs.sp = TOP as u16;
        Ok(Self { cpu, memory })
    }

    pub fn run(
        &mut self,
        max_instructions: u64,
        output: &mut impl Write,
    ) -> io::Result<ExerciseResult> {
        self.run_with_output_limit(max_instructions, 1024 * 1024, output)
    }

    /// Limit total captured output independently of the CPU step budget. A
    /// repeated, valid BDOS string must not exhaust the host's memory.
    pub fn run_with_output_limit(
        &mut self,
        max_instructions: u64,
        max_output_bytes: usize,
        output: &mut impl Write,
    ) -> io::Result<ExerciseResult> {
        let mut captured = Vec::new();
        let mut unexpected = Vec::new();
        let mut instructions = 0;
        let mut host_calls = 0;
        while self.cpu.regs.pc != 0
            && instructions < max_instructions
            && host_calls < max_instructions
        {
            if self.cpu.regs.pc == 5 {
                host_calls += 1;
                match self.cpu.regs.c() {
                    2 => {
                        Self::check_output_limit(captured.len(), max_output_bytes)?;
                        captured.push(self.cpu.regs.e());
                        output.write_all(&[self.cpu.regs.e()])?;
                    }
                    9 => {
                        let mut address = self.cpu.regs.de;
                        let mut terminated = false;
                        for _ in 0..65536 {
                            let byte = self.memory.read(address);
                            address = address.wrapping_add(1);
                            if byte == b'$' {
                                terminated = true;
                                break;
                            }
                            Self::check_output_limit(captured.len(), max_output_bytes)?;
                            captured.push(byte);
                            output.write_all(&[byte])?;
                        }
                        if !terminated {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "BDOS string has no '$' terminator in 64 KiB",
                            ));
                        }
                    }
                    other => {
                        unexpected.push(other);
                        return Err(io::Error::new(
                            io::ErrorKind::Unsupported,
                            format!("unsupported BDOS function {other}"),
                        ));
                    }
                }
                output.flush()?;
                let lo = self.memory.read(self.cpu.regs.sp);
                let hi = self.memory.read(self.cpu.regs.sp.wrapping_add(1));
                self.cpu.regs.sp = self.cpu.regs.sp.wrapping_add(2);
                self.cpu.regs.pc = u16::from_le_bytes([lo, hi]);
            } else {
                self.cpu.step(&mut self.memory);
                instructions += 1;
            }
        }
        Ok(ExerciseResult {
            finished: self.cpu.regs.pc == 0,
            instructions,
            cpu_tstates: self.cpu.t_states,
            output: String::from_utf8_lossy(&captured).into_owned(),
            unexpected_bdos_calls: unexpected,
        })
    }

    fn check_output_limit(length: usize, limit: usize) -> io::Result<()> {
        if length >= limit {
            return Err(io::Error::other(
                "CPU exerciser output byte budget exhausted",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executes_real_call_and_returns_from_bdos() {
        // LD DE,010e; LD C,9; CALL 5; JP 0; padding; "hello$".
        let program = [
            0x11, 0x0e, 0x01, 0x0e, 9, 0xcd, 5, 0, 0xc3, 0, 0, 0, 0, 0, b'h', b'i', b'$',
        ];
        let mut host = CpmHost::load(&program).unwrap();
        let result = host.run(100, &mut io::sink()).unwrap();
        assert!(result.finished);
        assert_eq!(result.output, "hi");
        assert_eq!(host.cpu.regs.sp, 0xf000);
        assert!(!result.conformance_passed(67));
    }

    #[test]
    fn nonterminating_program_exhausts_budget_without_success() {
        let mut host = CpmHost::load(&[0xc3, 0, 1]).unwrap();
        let result = host.run(100, &mut io::sink()).unwrap();
        assert!(!result.finished);
        assert_eq!(result.instructions, 100);
    }

    #[test]
    fn malformed_program_and_unsupported_bdos_fail_explicitly() {
        assert!(CpmHost::load(&[]).is_err());
        assert!(CpmHost::load(&vec![0; 65536]).is_err());
        let mut host = CpmHost::load(&[0x0e, 42, 0xcd, 5, 0]).unwrap();
        assert!(host.run(100, &mut io::sink()).is_err());
    }

    #[test]
    fn repeated_bdos_output_is_bounded_across_individually_valid_strings() {
        // LD DE,010b; LD C,9; CALL 5; JP0105; "abc$".
        let program = [
            0x11, 0x0b, 0x01, 0x0e, 9, 0xcd, 5, 0, 0xc3, 5, 1, b'a', b'b', b'c', b'$',
        ];
        let mut host = CpmHost::load(&program).unwrap();
        let mut output = Vec::new();
        assert!(host.run_with_output_limit(1000, 7, &mut output).is_err());
        assert_eq!(output, b"abcabca");
    }
}
