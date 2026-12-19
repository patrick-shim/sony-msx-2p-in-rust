//! One CPU request latch, sharing measured slots with the command engine.
//! Allocation is decided sixteen master clocks before the access. A later CPU
//! request replaces the latch contents without revoking an allocated slot.
//! https://openmsx.org/vdp-vram-timing/vdp-timing.html#allocation-of-access-slots
use super::{Event, Vdp, timing};

#[derive(Clone, Copy, Default)]
pub(super) struct CpuVramRequest {
    pub(super) physical_address: u32,
    pub(super) write: bool,
    pub(super) value: u8,
    pub(super) expansion: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct CpuReadResult {
    pub(super) ready_at: u64,
    pub(super) value: u8,
}

impl Vdp {
    fn cpu_timing_registers(&self) -> [u8; 64] {
        let mut regs = self.registers;
        regs[1] = (regs[1] & !0x40) | (self.line_mode[1] & 0x40);
        regs[8] = (regs[8] & !2) | (self.line_mode[2] & 2);
        if self.clock.display_line(&self.registers).is_none() {
            regs[1] &= !0x40;
        }
        regs
    }

    pub(super) fn queue_cpu_vram(&mut self, write: bool, value: u8) {
        self.commands
            .reserve_cpu_vram_access(&self.cpu_timing_registers());
        self.pending_cpu = Some(CpuVramRequest {
            physical_address: self.address() as u32,
            write,
            value,
            expansion: self.registers[45] & 0x40 != 0,
        });
    }

    pub(super) fn advance_command_bus(&mut self, cycles: u32, regs: &[u8; 64]) {
        let end = self.commands.master_clock() + u64::from(cycles) * 6;
        if self.pending_cpu.is_some() {
            self.commands.update_cpu_allocation(regs);
        }
        loop {
            let event = self
                .commands
                .cpu_slot()
                .into_iter()
                .chain(self.pending_read.as_ref().map(|read| read.ready_at))
                .min()
                .filter(|&at| at <= end);
            let Some(slot) = event else {
                break;
            };
            self.commands.advance_master(
                slot - self.commands.master_clock(),
                regs,
                self.vram.as_mut_slice(),
            );
            if self.pending_read.is_some_and(|read| read.ready_at == slot) {
                self.data_buffer = self.pending_read.take().unwrap().value;
            }
            if self.commands.cpu_slot() != Some(slot) {
                continue;
            }
            if let Some(request) = self.pending_cpu.take() {
                if request.write {
                    if !request.expansion {
                        let line_start = self.clock.cycles / timing::CYCLES_PER_LINE * 1368;
                        self.render_scanned_pixels_at(false, (slot - line_start) as u32);
                        self.vram[request.physical_address as usize] = request.value;
                        if let Some(trace) = &mut self.trace {
                            trace.record(
                                slot.div_ceil(6),
                                Event::VramWrite {
                                    physical_address: request.physical_address,
                                    value: request.value,
                                },
                            );
                        }
                    }
                } else {
                    // A read's data is available three master clocks after its
                    // RAS/access-slot start (one to CAS, then two to data).
                    self.pending_read = Some(CpuReadResult {
                        ready_at: slot + 3,
                        value: if request.expansion {
                            255
                        } else {
                            self.vram[request.physical_address as usize]
                        },
                    });
                }
            }
            self.commands.finish_cpu_access();
        }
        self.commands.advance_master(
            end - self.commands.master_clock(),
            regs,
            self.vram.as_mut_slice(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_pointer(vdp: &mut Vdp, address: u16) {
        vdp.write(0x99, address as u8);
        vdp.write(0x99, 0x40 | (address >> 8) as u8);
    }
    fn read_pointer(vdp: &mut Vdp, address: u16) {
        vdp.write(0x99, address as u8);
        vdp.write(0x99, (address >> 8) as u8);
    }
    fn active_bitmap() -> Vdp {
        let mut vdp = Vdp::default();
        vdp.write_register(0, 6); // SCREEN 5, two sprite planes enabled.
        vdp.write_register(1, 0x40);
        vdp.advance(70 * 228);
        vdp
    }

    #[test]
    fn cpu_writes_wait_for_sixteen_master_clock_allocation_without_stalling_the_cpu() {
        let mut vdp = Vdp::default();
        write_pointer(&mut vdp, 0);
        vdp.write(0x98, 0xa5);
        assert_eq!(vdp.vram()[0], 0);
        vdp.advance(2); // 12 master clocks: even blanking cannot commit yet.
        assert_eq!(vdp.vram()[0], 0);
        vdp.advance(1); // slot 16 has now passed.
        assert_eq!(vdp.vram()[0], 0xa5);
    }

    #[test]
    fn measured_240_312_316_overrun_keeps_the_allocated_slot_and_latest_latch() {
        let mut vdp = active_bitmap();
        vdp.advance(40); // master phase 240: slot 252's allocation was missed.
        write_pointer(&mut vdp, 0);
        vdp.write(0x98, 0x11);
        vdp.advance(12); // phase 312; slot 316 was allocated at phase 300.
        assert_eq!(vdp.vram()[0], 0);
        vdp.write(0x98, 0x22);
        vdp.advance(1); // phase 318 passes the already allocated slot 316.
        assert_eq!(vdp.vram()[0], 0, "the overwritten request must not commit");
        assert_eq!(
            vdp.vram()[1],
            0x22,
            "address counter advances on each port access"
        );
    }

    #[test]
    fn cpu_wins_a_shared_slot_and_the_command_cannot_reuse_it_after_commit() {
        let mut vdp = active_bitmap();
        vdp.advance(40);
        write_pointer(&mut vdp, 0);
        vdp.write(0x98, 0x77); // CPU owns slot 316.
        for (register, value) in [(36, 10), (40, 2), (42, 1), (44, 0xcc), (46, 0xc0)] {
            vdp.write_register(register, value);
        }
        vdp.advance(13); // phase 318: command request was denied slot 316.
        assert_eq!(vdp.vram()[0], 0x77);
        assert_eq!(vdp.vram()[5], 0);
        vdp.advance(4); // phase 342, before the next slot 348.
        assert_eq!(vdp.vram()[5], 0);
        vdp.advance(1);
        assert_eq!(vdp.vram()[5], 0xcc);
    }

    #[test]
    fn read_ahead_is_delayed_and_too_fast_reads_replace_one_pending_request() {
        let mut vdp = Vdp::default();
        vdp.debug_load_vram(0, &[0xa1, 0xb2, 0xc3]).unwrap();
        read_pointer(&mut vdp, 0);
        assert_eq!(vdp.data_buffer, 0);
        vdp.advance(3);
        assert_eq!(
            vdp.data_buffer, 0,
            "slot 16's read data is not ready until master clock 19"
        );
        vdp.advance(1);
        assert_eq!(vdp.read(0x98), 0xa1);
        assert_eq!(
            vdp.read(0x98),
            0xa1,
            "pending prefetch has not reached VRAM"
        );
        vdp.advance(4);
        assert_eq!(
            vdp.read(0x98),
            0xc3,
            "the overwritten read for byte 1 is lost"
        );
    }

    #[test]
    fn text_mode_measured_hundred_clock_gap_can_drop_fast_cpu_requests() {
        let mut vdp = Vdp::default();
        vdp.write_register(1, 0x50);
        vdp.advance(70 * 228 + 12); // phase 72, just after access slot 66.
        write_pointer(&mut vdp, 0);
        vdp.write(0x98, 0x31);
        vdp.advance(12); // phase 144, still before access slot 166.
        vdp.write(0x98, 0x42);
        vdp.advance(4);
        assert_eq!(&vdp.vram()[..2], &[0, 0x42]);
    }

    #[test]
    fn pending_accesses_are_independent_of_cpu_time_chunking() {
        let mut first = active_bitmap();
        let mut second = active_bitmap();
        for vdp in [&mut first, &mut second] {
            vdp.advance(40);
            write_pointer(vdp, 3);
            vdp.write(0x98, 0xa7);
        }
        first.advance(32);
        for _ in 0..32 {
            second.advance(1);
        }
        assert_eq!(first.vram(), second.vram());
        assert_eq!(first.command_snapshot(), second.command_snapshot());
        assert_eq!(first.data_buffer, second.data_buffer);
        assert!(first.pending_cpu.is_none() && second.pending_cpu.is_none());
    }
}
