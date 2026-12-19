use super::*;
use msx_disk_image::{
    DiskImage, MFM_FIRST_ID_MARK, MFM_SECTOR_RECORD_BYTES, MSX_720K, crc16_ccitt,
};

struct Fixture {
    controller: Controller,
    drive: Drive,
    now: u64,
}
impl Fixture {
    fn new() -> Self {
        let mut bytes = vec![0; MSX_720K.byte_len()];
        for (sector, data) in bytes.as_chunks_mut::<512>().0.iter_mut().enumerate() {
            for (index, byte) in data.iter_mut().enumerate() {
                *byte = (sector as u8).wrapping_mul(17).wrapping_add(index as u8);
            }
        }
        let mut drive = Drive::default();
        drive
            .insert(DiskImage::from_bytes(bytes).unwrap(), false, 0)
            .unwrap();
        drive.set_motor(true, 0);
        let mut controller = Controller::default();
        controller.write_register(1, 0, 0, &mut drive);
        Self {
            controller,
            drive,
            now: 0,
        }
    }
    fn write(&mut self, register: u8, value: u8) {
        self.controller
            .write_register(register, value, self.now, &mut self.drive);
    }
    fn read(&mut self, register: u8) -> u8 {
        self.controller
            .read_register(register, self.now, &mut self.drive)
    }
    fn advance(&mut self, cycles: u64) {
        self.now += cycles;
        self.controller.advance(self.now, &mut self.drive);
    }
    fn next(&mut self) {
        let deadline = self
            .controller
            .snapshot(&self.drive)
            .deadline
            .expect("busy controller must schedule a deadline");
        assert!(deadline >= self.now, "deadline={deadline} now={}", self.now);
        self.advance(deadline - self.now);
    }
    fn finish(&mut self) {
        for _ in 0..100_000 {
            if !self.controller.busy {
                return;
            }
            self.next();
        }
        panic!("controller failed to finish");
    }
    fn read_transfer(&mut self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for _ in 0..100_000 {
            if self.controller.drq() {
                bytes.push(self.read(3));
            }
            if !self.controller.busy {
                return bytes;
            }
            self.next();
        }
        panic!("read transfer failed to complete");
    }
    fn write_transfer(&mut self, bytes: &[u8]) {
        let mut index = 0;
        for _ in 0..100_000 {
            if self.controller.drq() && index < bytes.len() {
                self.write(3, bytes[index]);
                index += 1;
            }
            if !self.controller.busy {
                assert_eq!(index, bytes.len());
                return;
            }
            self.next();
        }
        panic!("write transfer failed to complete");
    }
}

#[test]
fn rational_byte_cadence_is_114_115_cycles_and_one_track_has_no_drift() {
    assert_eq!(Controller::byte_cycles(6250), REVOLUTION_CYCLES);
    let deltas: Vec<_> = (1..=10)
        .map(|n| Controller::byte_cycles(n) - Controller::byte_cycles(n - 1))
        .collect();
    assert!(deltas.contains(&114));
    assert!(deltas.contains(&115));
    assert!(deltas.iter().all(|d| matches!(*d, 114 | 115)));
}

#[test]
fn seek_steps_at_real_deadlines_and_verify_waits_for_settle_and_a_valid_id() {
    let mut f = Fixture::new();
    f.write(3, 3);
    f.write(0, 0x14);
    assert_eq!(f.drive.head_track(), 0);
    assert_eq!(f.controller.track, 0);
    assert!(f.controller.busy);
    f.next();
    assert_eq!(f.drive.head_track(), 1);
    assert_eq!(f.controller.track, 1);
    f.finish();
    assert_eq!(f.drive.head_track(), 3);
    assert_eq!(f.controller.track, 3);
    assert_eq!(f.read(0) & (RNF | CRC | BUSY), 0);
    assert!(!f.controller.intrq());
    assert!(f.now >= 3 * (CLOCK_HZ * 6).div_ceil(1000) + SETTLE_CYCLES);
    f.write(0, 0x0c);
    f.finish();
    assert_eq!(f.drive.head_track(), 0);
    assert_eq!(f.controller.track, 0);
    assert_ne!(f.read(0) & 0x24, 0);
}

#[test]
fn all_step_directions_remember_direction_and_only_t_flag_updates_track() {
    let mut f = Fixture::new();
    for (command, head, track) in [
        (0x40, 1, 0),
        (0x20, 2, 0),
        (0x50, 3, 1),
        (0x70, 2, 0),
        (0x60, 1, 0),
        (0x20, 0, 0),
    ] {
        f.write(0, command);
        f.finish();
        assert_eq!(f.drive.head_track(), head);
        assert_eq!(f.controller.track, track);
    }
    f.write(1, 42);
    f.write(0, 0x60);
    f.finish();
    assert_eq!(f.controller.track, 42);
    assert_eq!(f.read(0) & 4, 4);
    f.drive.eject().unwrap();
    f.write(0, 0x50);
    f.finish();
    assert_eq!(f.drive.head_track(), 1);
    assert_eq!(f.read(0) & NOT_READY, NOT_READY); // Type I still operates with READY low.
}

#[test]
fn seek_compares_data_with_track_register_not_physical_head_and_verify_can_fail() {
    let mut f = Fixture::new();
    f.drive.set_head_track(10);
    f.write(3, 2);
    f.write(0, 0x14);
    f.finish();
    assert_eq!(f.controller.track, 2);
    assert_eq!(f.drive.head_track(), 12);
    assert_eq!(f.read(0) & RNF, RNF);
}

#[test]
fn busy_ignores_new_commands_and_track_sector_writes_but_force_always_aborts() {
    let mut f = Fixture::new();
    f.write(3, 4);
    f.write(0, 0x10);
    f.write(1, 99);
    f.write(2, 9);
    f.write(0, 0x80);
    assert_eq!(f.controller.command, 0x10);
    assert_eq!(f.controller.track, 0);
    assert_eq!(f.controller.sector, 1);
    f.write(0, 0xd0);
    assert!(!f.controller.busy);
    assert!(!f.controller.intrq());
    f.advance(CLOCK_HZ);
    assert_eq!(f.drive.head_track(), 0);
}

#[test]
fn read_sector_streams_every_byte_and_keeps_busy_through_the_crc_tail() {
    let mut f = Fixture::new();
    let expected = f.drive.read_sector(0, 0, 1).unwrap().to_vec();
    f.write(0, 0x80);
    assert!(f.controller.busy);
    assert!(!f.controller.drq());
    let id = f.drive.cycles_until_sector_id(1, 0).unwrap();
    f.advance(id + Controller::byte_cycles(45) - 1);
    assert!(!f.controller.drq());
    f.advance(1);
    assert!(f.controller.drq());
    assert_eq!(f.read(3), expected[0]);
    let mut rest = f.read_transfer();
    rest.insert(0, expected[0]);
    assert_eq!(rest, expected);
    assert_eq!(f.controller.bytes_read, 512);
    assert_eq!(f.read(0) & (LOST | CRC | RNF | BUSY), 0);
    assert!(f.now >= id + Controller::byte_cycles(45) + Controller::byte_cycles(514));
}

#[test]
fn lost_read_bytes_advance_on_the_disk_even_when_the_cpu_does_not_poll() {
    let mut f = Fixture::new();
    f.write(0, 0x80);
    f.next();
    f.next();
    assert!(f.controller.drq());
    f.advance(Controller::byte_cycles(3));
    assert_eq!(f.read(3), 3);
    assert_eq!(f.controller.errors & LOST, LOST);
    f.advance(REVOLUTION_CYCLES);
    assert!(!f.controller.busy);
    assert!(f.controller.intrq());
    assert_eq!(f.controller.errors & LOST, LOST);
}

#[test]
fn read_deleted_and_bad_crc_metadata_are_reported_without_inventing_sector_bytes() {
    let mut f = Fixture::new();
    f.drive
        .image_mut()
        .unwrap()
        .set_sector_metadata(
            0,
            0,
            1,
            SectorMetadata {
                deleted: true,
                bad_crc: true,
            },
        )
        .unwrap();
    f.write(0, 0x80);
    assert_eq!(f.read_transfer().len(), 512);
    assert_eq!(f.read(0) & (RECORD_TYPE | CRC | RNF), RECORD_TYPE | CRC);
}

#[test]
fn mismatched_track_side_sector_and_motor_state_search_five_revolutions() {
    for (track, side, sector, command, motor) in [
        (1, 0, 1, 0x80, true),
        (0, 1, 1, 0x82, true),
        (0, 0, 10, 0x80, true),
        (0, 0, 1, 0x80, false),
    ] {
        let mut f = Fixture::new();
        f.write(1, track);
        f.drive.set_side(side);
        f.write(2, sector);
        if !motor {
            f.drive.set_motor(false, 0);
            f.advance(super::super::drive::MOTOR_OFF_CYCLES + 1);
        }
        let start = f.now;
        f.write(0, command);
        assert!(f.controller.busy);
        f.finish();
        assert!(f.now >= start + 5 * REVOLUTION_CYCLES);
        assert_eq!(f.read(0) & RNF, RNF);
    }
}

#[test]
fn first_write_requires_a_drq_response_within_eight_mfm_bytes() {
    let mut f = Fixture::new();
    let original = f.drive.image().unwrap().bytes().to_vec();
    f.write(3, 0x55); // A value written BEFORE DRQ cannot satisfy the request.
    f.write(0, 0xa0);
    f.next();
    f.next();
    assert!(f.controller.drq());
    let first = f.now;
    f.advance(Controller::byte_cycles(8) - 1);
    assert!(f.controller.busy);
    f.advance(1);
    assert!(!f.controller.busy);
    assert!(f.controller.intrq());
    assert_eq!(f.controller.errors & LOST, LOST);
    assert_eq!(f.now, first + Controller::byte_cycles(8));
    assert_eq!(f.drive.image().unwrap().bytes(), original);
    assert!(!f.drive.is_dirty());
}

#[test]
fn writes_commit_real_cpu_bytes_and_latch_chs_against_late_side_register_changes() {
    let mut f = Fixture::new();
    let bytes: Vec<_> = (0..512).map(|i| (i as u8).wrapping_mul(3)).collect();
    f.write(0, 0xa1);
    f.next();
    f.next();
    assert!(f.controller.drq());
    f.drive.set_side(1);
    f.write(1, 42);
    f.write(2, 9);
    f.write_transfer(&bytes);
    assert_eq!(f.drive.read_sector(0, 0, 1).unwrap(), bytes);
    assert_ne!(f.drive.read_sector(0, 1, 1).unwrap(), bytes);
    assert_eq!(
        f.drive.image().unwrap().sector_metadata(0, 0, 1).unwrap(),
        SectorMetadata {
            deleted: true,
            bad_crc: false
        }
    );
    assert!(f.drive.is_dirty());
    assert_eq!(f.read(0) & (LOST | CRC | RNF | WRITE_PROTECT), 0);
}

#[test]
fn missed_mid_write_drq_fills_zeroes_and_finishes_instead_of_stalling_forever() {
    let mut f = Fixture::new();
    f.write(0, 0xa0);
    f.next();
    f.next();
    f.write(3, 0x71);
    f.finish();
    let bytes = f.drive.read_sector(0, 0, 1).unwrap();
    assert_eq!(bytes[0], 0x71);
    assert!(bytes[1..].iter().all(|b| *b == 0));
    assert_eq!(f.controller.errors & LOST, LOST);
    assert_eq!(f.controller.bytes_written, 512);
}

#[test]
fn force_during_a_sector_write_leaves_a_partial_bad_crc_sector() {
    let mut f = Fixture::new();
    let original = f.drive.read_sector(0, 0, 1).unwrap().to_vec();
    f.write(0, 0xa0);
    f.next();
    f.next();
    f.write(3, 0xaa);
    f.next();
    f.next();
    assert_eq!(f.controller.position, 1);
    f.write(0, 0xd0);
    let image = f.drive.image().unwrap();
    let bytes = image.read_sector(0, 0, 1).unwrap();
    assert_eq!(bytes[0], 0xaa);
    assert_eq!(&bytes[1..], &original[1..]);
    assert!(image.sector_metadata(0, 0, 1).unwrap().bad_crc);
    assert!(image.is_dirty());
}

#[test]
fn media_becomes_dirty_at_write_gate_before_the_whole_sector_is_committed() {
    let mut f = Fixture::new();
    f.write(0, 0xa0);
    f.next();
    f.next();
    f.write(3, 0x55);
    assert!(!f.drive.is_dirty()); // The first byte is still held before Write Gate.
    f.next();
    f.next();
    assert_eq!(f.controller.position, 1);
    assert!(f.drive.is_dirty());
    assert!(f.drive.eject().is_err());
    assert!(
        f.drive
            .insert(
                DiskImage::from_bytes(vec![0; MSX_720K.byte_len()]).unwrap(),
                false,
                f.now
            )
            .is_err()
    );
    f.write(0, 0xd0);
    assert_eq!(f.drive.read_sector(0, 0, 1).unwrap()[0], 0x55);
}

#[test]
fn reset_abort_retains_physically_written_bytes_even_after_a_host_save_acknowledgement() {
    let mut f = Fixture::new();
    f.write(0, 0xa0);
    f.next();
    f.next();
    f.write(3, 0x5a);
    f.next();
    f.next();
    assert_eq!(f.drive.read_sector(0, 0, 1).unwrap()[0], 0x5a);
    assert!(
        f.drive
            .image()
            .unwrap()
            .sector_metadata(0, 0, 1)
            .unwrap()
            .bad_crc
    );
    f.drive.image_mut().unwrap().mark_clean();
    f.controller.abort_for_reset(f.now, &mut f.drive);
    f.controller.reset();
    assert_eq!(f.drive.read_sector(0, 0, 1).unwrap()[0], 0x5a);
    assert!(
        f.drive
            .image()
            .unwrap()
            .sector_metadata(0, 0, 1)
            .unwrap()
            .bad_crc
    );
    assert!(!f.controller.busy);
}

#[test]
fn write_protect_and_not_ready_commands_do_not_modify_media() {
    let mut f = Fixture::new();
    f.drive.set_write_protected(true);
    f.write(0, 0xa0);
    assert!(!f.controller.busy);
    assert_eq!(f.read(0) & WRITE_PROTECT, WRITE_PROTECT);
    assert!(!f.drive.is_dirty());
    f.drive.eject().unwrap();
    f.write(0, 0x80);
    assert!(!f.controller.busy);
    assert_eq!(f.read(0) & NOT_READY, NOT_READY);
}

#[test]
fn eject_and_reinsert_cancel_pending_io_without_redirecting_it_to_new_media() {
    let mut f = Fixture::new();
    f.write(0, 0xa0);
    f.next();
    f.next();
    f.write(3, 0xaa);
    f.drive.eject().unwrap();
    f.drive
        .insert(
            DiskImage::from_bytes(vec![0x77; MSX_720K.byte_len()]).unwrap(),
            false,
            f.now,
        )
        .unwrap();
    f.advance(REVOLUTION_CYCLES);
    assert!(!f.controller.busy);
    assert_eq!(f.controller.errors & RNF, RNF);
    assert!(f.drive.image().unwrap().bytes().iter().all(|b| *b == 0x77));
    assert!(!f.drive.is_dirty());
}

#[test]
fn read_address_returns_real_id_crc_and_copies_cylinder_into_sector_register() {
    let mut f = Fixture::new();
    f.drive.set_head_track(7);
    f.drive.set_side(1);
    f.write(0, 0xc0);
    let bytes = f.read_transfer();
    assert_eq!(bytes.len(), 6);
    assert_eq!(&bytes[..4], &[7, 1, 1, 2]);
    assert_eq!(
        &bytes[4..],
        &crc16_ccitt(&[0xa1, 0xa1, 0xa1, 0xfe, 7, 1, 1, 2]).to_be_bytes()
    );
    assert_eq!(f.read(2), 7);
}

#[test]
fn read_track_is_index_framed_and_returns_all_canonical_mfm_bytes() {
    let mut f = Fixture::new();
    let expected = f.drive.image().unwrap().read_track(0, 0).unwrap();
    f.write(0, 0xe0);
    assert!(!f.controller.drq());
    f.advance(REVOLUTION_CYCLES - 1);
    assert!(!f.controller.drq());
    f.advance(1);
    assert!(f.controller.drq());
    assert_eq!(f.controller.byte_origin, REVOLUTION_CYCLES);
    assert_eq!(f.read_transfer(), expected);
    assert_eq!(f.now, 2 * REVOLUTION_CYCLES);
    for sector in 0..9 {
        assert_eq!(
            expected[MFM_FIRST_ID_MARK + sector * MFM_SECTOR_RECORD_BYTES],
            0xfe
        );
    }
}

#[test]
fn multisector_reads_increment_sr_without_wrapping_to_another_head_or_track() {
    let mut f = Fixture::new();
    f.write(2, 8);
    f.write(0, 0x90);
    let expected = [
        f.drive.read_sector(0, 0, 8).unwrap(),
        f.drive.read_sector(0, 0, 9).unwrap(),
    ]
    .concat();
    assert_eq!(f.read_transfer(), expected);
    assert_eq!(f.controller.sector, 10);
    assert_eq!(f.controller.errors & RNF, RNF);
    assert_eq!(f.drive.head_track(), 0);
    assert_eq!(f.drive.side(), 0);
}

#[test]
fn force_interrupt_immediate_index_and_ready_edges_have_distinct_clear_rules() {
    let mut f = Fixture::new();
    f.write(0, 0xd8);
    assert!(f.controller.intrq());
    f.read(0);
    assert!(f.controller.intrq());
    f.write(0, 0xd0);
    assert!(!f.controller.intrq());
    f.write(0, 0xd4);
    f.advance(REVOLUTION_CYCLES - 1);
    assert!(!f.controller.intrq());
    f.advance(1);
    assert!(f.controller.intrq());
    f.read(0);
    assert!(!f.controller.intrq());
    f.advance(REVOLUTION_CYCLES);
    assert!(f.controller.intrq());
    f.read(0);
    f.write(0, 0xd2);
    f.drive.eject().unwrap();
    f.advance(1);
    assert!(f.controller.intrq());
    f.read(0);
    f.write(0, 0xd1);
    f.drive
        .insert(
            DiskImage::from_bytes(vec![0; MSX_720K.byte_len()]).unwrap(),
            false,
            f.now,
        )
        .unwrap();
    f.advance(1);
    assert!(f.controller.intrq());
}

#[test]
fn optional_trace_is_bounded_and_does_not_change_transfer_results() {
    let mut plain = Fixture::new();
    let mut traced = Fixture::new();
    assert!(plain.controller.trace().is_none());
    traced.controller.set_trace(Some(DiskTraceConfig {
        max_events: 12,
        transfers: true,
        registers: true,
        status_reads: true,
        ..Default::default()
    }));
    plain.write(0, 0x80);
    traced.write(0, 0x80);
    assert_eq!(plain.read_transfer(), traced.read_transfer());
    assert_eq!(
        plain.controller.snapshot(&plain.drive),
        traced.controller.snapshot(&traced.drive)
    );
    assert_eq!(traced.controller.trace().unwrap().events().len(), 12);
    assert!(traced.controller.trace().unwrap().dropped() > 0);
}

fn formatting_tokens(fill: u8) -> Vec<u8> {
    let mut tokens = vec![0x4e; 80];
    tokens.extend([0; 12]);
    tokens.extend([0xf6, 0xf6, 0xf6, 0xfc]);
    tokens.extend([0x4e; 50]);
    for sector in 1..=9 {
        tokens.extend([0; 12]);
        tokens.extend([0xf5, 0xf5, 0xf5, 0xfe, 0, 0, sector, 2, 0xf7]);
        tokens.extend([0x4e; 22]);
        tokens.extend([0; 12]);
        tokens.extend([0xf5, 0xf5, 0xf5, 0xfb]);
        tokens.extend(std::iter::repeat_n(fill, 512));
        tokens.push(0xf7);
        tokens.extend([0x4e; 84]);
    }
    let physical = msx_disk_image::expand_write_track_tokens(&tokens)
        .unwrap()
        .len();
    tokens.extend(std::iter::repeat_n(0x4e, TRACK_BYTES - physical));
    tokens
}

#[test]
fn write_track_interprets_all_format_tokens_and_f7_takes_two_physical_byte_times() {
    let mut f = Fixture::new();
    let tokens = formatting_tokens(0xe5);
    assert_eq!(tokens.len(), TRACK_BYTES - 18);
    f.write(0, 0xf0);
    assert!(f.controller.drq());
    f.write_transfer(&tokens);
    assert_eq!(f.now, 2 * REVOLUTION_CYCLES);
    assert_eq!(f.controller.position, TRACK_BYTES);
    assert_eq!(f.controller.bytes_written, tokens.len() as u64);
    assert_eq!(f.read(0) & (LOST | RECORD_TYPE | WRITE_PROTECT), 0);
    for sector in 1..=9 {
        assert!(
            f.drive
                .read_sector(0, 0, sector)
                .unwrap()
                .iter()
                .all(|b| *b == 0xe5)
        );
        assert_eq!(
            f.drive
                .image()
                .unwrap()
                .sector_metadata(0, 0, sector)
                .unwrap(),
            SectorMetadata::default()
        );
    }
    let raw = f.drive.image().unwrap().read_track(0, 0).unwrap();
    assert_eq!(&raw[92..96], &[0xc2, 0xc2, 0xc2, 0xfc]);
    assert_eq!(&raw[158..162], &[0xa1, 0xa1, 0xa1, 0xfe]);
}

#[test]
fn write_track_aborts_without_first_index_data_and_rejects_unrepresentable_format() {
    let mut f = Fixture::new();
    let original = f.drive.image().unwrap().bytes().to_vec();
    f.write(0, 0xf0);
    f.finish();
    assert_eq!(f.controller.errors & LOST, LOST);
    assert!(!f.drive.is_dirty());
    assert_eq!(f.now, Controller::byte_cycles(3));
    f.write(0, 0xf0);
    f.write_transfer(&vec![0x4e; TRACK_BYTES]);
    assert_eq!(f.controller.errors & RECORD_TYPE, RECORD_TYPE);
    assert_eq!(f.drive.image().unwrap().bytes(), original);
}

#[test]
fn multi_sector_writes_each_target_in_order_before_reporting_end_of_track() {
    let mut f = Fixture::new();
    f.write(2, 8);
    f.write(0, 0xb0);
    let data = [vec![0x11; 512], vec![0x22; 512]].concat();
    f.write_transfer(&data);
    assert_eq!(f.drive.read_sector(0, 0, 8).unwrap(), &[0x11; 512]);
    assert_eq!(f.drive.read_sector(0, 0, 9).unwrap(), &[0x22; 512]);
    assert_eq!(f.controller.sector, 10);
    assert_eq!(f.controller.sectors_written, 2);
    assert_eq!(f.controller.errors & RNF, RNF);
}

#[test]
fn jumping_over_whole_frames_matches_small_time_steps_including_lost_data() {
    let mut big = Fixture::new();
    let mut small = Fixture::new();
    big.write(0, 0x80);
    small.write(0, 0x80);
    big.advance(REVOLUTION_CYCLES);
    for _ in 0..REVOLUTION_CYCLES {
        small.advance(1);
    }
    assert_eq!(
        big.controller.snapshot(&big.drive),
        small.controller.snapshot(&small.drive)
    );
    assert_eq!(big.controller.errors & LOST, LOST);
    assert!(!big.controller.busy);
}

#[test]
fn index_commands_issued_inside_a_pulse_wait_for_the_actual_next_leading_edge() {
    for command in [0xd4, 0xe0, 0xf0] {
        let mut f = Fixture::new();
        f.advance(5000);
        assert!(f.drive.index_pulse(f.now));
        f.write(0, command);
        if command == 0xf0 {
            f.write(3, 0x4e);
            f.next();
        }
        f.advance(REVOLUTION_CYCLES - f.now - 1);
        assert!(!f.controller.drq());
        assert!(!f.controller.intrq());
        f.advance(1);
        if command == 0xd4 {
            assert!(f.controller.intrq());
        } else {
            assert!(f.controller.drq());
            assert_eq!(f.controller.byte_origin, REVOLUTION_CYCLES);
        }
    }
}

#[test]
fn multi_sector_record_type_tracks_the_current_dam_and_is_not_a_sticky_error() {
    for (first_deleted, last_deleted) in [(true, false), (false, true)] {
        let mut f = Fixture::new();
        for (sector, deleted) in [(8, first_deleted), (9, last_deleted)] {
            f.drive
                .image_mut()
                .unwrap()
                .set_sector_metadata(
                    0,
                    0,
                    sector,
                    SectorMetadata {
                        deleted,
                        bad_crc: false,
                    },
                )
                .unwrap();
        }
        f.write(2, 8);
        f.write(0, 0x90);
        f.next();
        f.next();
        assert_eq!(f.read(0) & RECORD_TYPE != 0, first_deleted);
        assert_eq!(f.read_transfer().len(), 1024);
        assert_eq!(f.read(0) & RECORD_TYPE != 0, last_deleted);
    }
}

#[test]
fn first_sector_data_matches_the_canonical_track_byte_position() {
    let mut f = Fixture::new();
    let raw = f.drive.image().unwrap().read_track(0, 0).unwrap();
    assert_eq!(raw[MFM_FIRST_ID_MARK + 44], 0xfb);
    let id = f.drive.cycles_until_sector_id(1, 0).unwrap();
    f.write(0, 0x80);
    f.next();
    assert_eq!(
        f.controller.snapshot(&f.drive).deadline,
        Some(id + Controller::byte_cycles(45))
    );
    f.next();
    assert_eq!(f.read(3), raw[MFM_FIRST_ID_MARK + 45]);
}

#[test]
fn restore_initializes_its_documented_track_and_data_registers() {
    let mut f = Fixture::new();
    f.drive.set_head_track(3);
    f.write(1, 42);
    f.write(3, 17);
    f.write(0, 0);
    assert_eq!(f.read(1), 255);
    assert_eq!(f.read(3), 0);
    f.finish();
    assert_eq!(f.read(1), 0);
    assert_eq!(f.drive.head_track(), 0);
}
