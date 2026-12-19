//! Independent WD2793 protocol tests through the Sony FDC wrapper.
//! All media is synthetic and all time is explicit emulated CPU time.
use msx_disk_image::{DiskImage, SectorMetadata};
use sony_msx::devices::fdc::{
    Fdc,
    drive::{REVOLUTION_CYCLES, byte_cycles},
    trace::DiskTraceConfig,
};

struct Rig {
    fdc: Fdc,
    now: u64,
}
impl Rig {
    fn new(image: DiskImage, protected: bool) -> Self {
        let mut fdc = Fdc::default();
        fdc.insert(image, protected, 0).unwrap();
        fdc.write(5, 0x80, 0);
        fdc.write(1, 0, 0);
        fdc.write(2, 2, 0);
        Self { fdc, now: 0 }
    }
    fn write(&mut self, reg: u8, value: u8) {
        self.fdc.write(reg, value, self.now);
    }
    fn event(&mut self) {
        let deadline = self
            .fdc
            .snapshot()
            .deadline
            .expect("busy operation must have a future event");
        assert!(deadline >= self.now, "time cannot rewind");
        self.now = deadline;
        self.fdc.advance(self.now);
    }
    fn request(&mut self) -> bool {
        for _ in 0..20_000 {
            let state = self.fdc.snapshot();
            if state.drq {
                return true;
            }
            if !state.busy {
                return false;
            }
            self.event();
        }
        panic!("FDC did not reach a byte request within a bounded event budget");
    }
    fn complete(&mut self) {
        for _ in 0..20_000 {
            if !self.fdc.snapshot().busy {
                return;
            }
            self.event();
        }
        panic!("FDC did not complete within a bounded event budget");
    }
    fn collect(&mut self) -> Vec<u8> {
        let mut bytes = Vec::new();
        while self.request() {
            bytes.push(self.fdc.read(3, self.now));
        }
        bytes
    }
}
fn image() -> DiskImage {
    let mut image = DiskImage::formatted_720k();
    let bytes: Vec<_> = (0..512)
        .map(|index| ((index * 73 + 19) & 255) as u8)
        .collect();
    image.write_sector(0, 0, 2, &bytes).unwrap();
    image.mark_clean();
    image
}

#[test]
fn read_data_is_clock_paced_and_missing_bytes_sets_lost_without_replaying_them() {
    let image = image();
    let original = image.read_sector(0, 0, 2).unwrap().to_vec();
    let mut rig = Rig::new(image, false);
    rig.write(0, 0x80);
    assert!(rig.request());
    let first = rig.now;
    assert_eq!(rig.fdc.read(7, rig.now) & 0x80, 0);
    assert_eq!(rig.fdc.read(3, rig.now), original[0]);
    assert_ne!(rig.fdc.read(7, rig.now) & 0x80, 0);
    rig.now = first + byte_cycles(1) - 1;
    rig.fdc.advance(rig.now);
    assert!(!rig.fdc.snapshot().drq);
    rig.now = first + byte_cycles(3);
    rig.fdc.advance(rig.now);
    assert_eq!(rig.fdc.read(3, rig.now), original[3]);
    assert_ne!(rig.fdc.peek(0, rig.now) & 4, 0);
    let tail = rig.collect();
    assert_eq!(tail, &original[4..]);
    assert!(rig.fdc.snapshot().intrq);
    assert_eq!(rig.fdc.read(7, rig.now) & 0x40, 0);
    rig.fdc.read(0, rig.now);
    assert!(!rig.fdc.snapshot().intrq);
}

#[test]
fn a_first_write_byte_arriving_at_the_check_deadline_aborts_without_destroying_a_sector() {
    let image = image();
    let original = image.bytes().to_vec();
    let mut rig = Rig::new(image, false);
    rig.write(0, 0xa0);
    assert!(rig.request());
    let requested = rig.now;
    let check = rig.fdc.snapshot().deadline.unwrap();
    assert_eq!(check - requested, byte_cycles(8));
    assert!(check - requested < REVOLUTION_CYCLES / 100);
    rig.now = check;
    rig.write(3, 0xa5);
    assert!(!rig.fdc.snapshot().busy);
    assert_ne!(rig.fdc.peek(0, rig.now) & 4, 0);
    assert_eq!(rig.fdc.image().unwrap().bytes(), original);
    assert!(!rig.fdc.image().unwrap().is_dirty());
}

#[test]
fn write_track_first_byte_has_three_byte_periods_even_when_index_is_far_away() {
    // WD279X-02 TypeIII flowchart checks the initial DRQ before waiting index:
    // https://info-coach.fr/atari/documents/general/fd/wd2797.pdf#page=16
    let original = image();
    let bytes = original.bytes().to_vec();
    let mut rig = Rig::new(original, false);
    rig.write(0, 0xf0);
    assert!(rig.fdc.snapshot().drq);
    let check = byte_cycles(3);
    rig.now = check - 1;
    rig.fdc.advance(rig.now);
    assert!(rig.fdc.snapshot().busy);
    assert!(rig.fdc.snapshot().drq);
    rig.now = check;
    rig.write(3, 0x4e);
    assert!(!rig.fdc.snapshot().busy);
    assert!(rig.fdc.snapshot().intrq);
    assert_ne!(rig.fdc.peek(0, rig.now) & 4, 0);
    assert_eq!(rig.fdc.image().unwrap().bytes(), bytes);
    assert!(!rig.fdc.image().unwrap().is_dirty());
}

#[test]
fn sector_payload_timing_matches_the_same_canonical_track_read_track_exposes() {
    use msx_disk_image::{MFM_FIRST_ID_MARK, MFM_SECTOR_RECORD_BYTES};
    let image = image();
    let track = image.read_track(0, 0).unwrap();
    let id_offset = MFM_FIRST_ID_MARK + MFM_SECTOR_RECORD_BYTES;
    // FE, CHRN, CRC, Gap2, 12 zeros, three A1 sync bytes, FB, then payload.
    let payload_offset = id_offset + 1 + 4 + 2 + 22 + 12 + 3 + 1;
    assert_eq!(track[id_offset], 0xfe);
    assert_eq!(track[payload_offset - 1], 0xfb);
    let expected = byte_cycles(payload_offset as u64);

    let mut read = Rig::new(image, false);
    read.write(0, 0x80);
    assert!(read.request());
    // ID search and data transfer may round their fractional deadlines
    // separately; they must still agree to within one physical CPU cycle.
    assert!(read.now.abs_diff(expected) <= 1);
    assert_eq!(read.fdc.read(3, read.now), track[payload_offset]);

    let mut write = Rig::new(self::image(), false);
    write.write(0, 0xa0);
    assert!(write.request());
    write.write(3, 0xa5);
    while write.fdc.snapshot().position == 0 {
        write.event();
    }
    assert!(write.now.abs_diff(expected) <= 1);
    assert_eq!(
        write.fdc.image().unwrap().read_sector(0, 0, 2).unwrap()[0],
        0xa5
    );
}

#[test]
fn an_abandoned_mid_sector_write_keeps_its_prefix_and_substitutes_zero_for_each_missed_byte() {
    let mut rig = Rig::new(image(), false);
    rig.write(0, 0xa0);
    for value in 0x90..0x98 {
        assert!(rig.request());
        rig.write(3, value);
    }
    rig.complete();
    let sector = rig.fdc.image().unwrap().read_sector(0, 0, 2).unwrap();
    assert_eq!(
        &sector[..8],
        &[0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97]
    );
    assert!(sector[8..].iter().all(|&byte| byte == 0));
    assert_ne!(rig.fdc.peek(0, rig.now) & 4, 0);
    assert_eq!(rig.fdc.snapshot().sectors_written, 1);
}

#[test]
fn a_late_side_latch_write_cannot_redirect_an_already_transferring_sector() {
    let image = image();
    let other = image.read_sector(0, 1, 2).unwrap().to_vec();
    let mut rig = Rig::new(image, false);
    rig.write(0, 0xa0);
    for index in 0..512 {
        assert!(rig.request());
        if index == 1 {
            rig.write(4, 1);
        }
        rig.write(3, (index as u8).wrapping_add(0x31));
    }
    rig.complete();
    let expected: Vec<_> = (0..512)
        .map(|index| (index as u8).wrapping_add(0x31))
        .collect();
    assert_eq!(
        rig.fdc.image().unwrap().read_sector(0, 0, 2).unwrap(),
        expected
    );
    assert_eq!(
        rig.fdc.image().unwrap().read_sector(0, 1, 2).unwrap(),
        other
    );
    assert_eq!(rig.fdc.snapshot().latched_side, 0);
    assert_eq!(rig.fdc.drive().side(), 1);
}

#[test]
fn in_flight_physical_writes_are_dirty_and_cannot_be_discarded_by_eject_or_replacement() {
    let mut rig = Rig::new(image(), false);
    rig.write(0, 0xa0);
    assert!(rig.request());
    rig.write(3, 0xa5);
    while rig.fdc.snapshot().position == 0 {
        rig.event();
    }
    let generation = rig.fdc.drive().media_generation();
    assert!(rig.fdc.image().unwrap().is_dirty());
    assert!(rig.fdc.eject(rig.now).is_err());
    assert!(rig.fdc.insert(image(), false, rig.now).is_err());
    assert_eq!(rig.fdc.drive().media_generation(), generation);
    assert!(rig.fdc.snapshot().busy);
    rig.write(0, 0xd0);
    assert_eq!(
        rig.fdc.image().unwrap().read_sector(0, 0, 2).unwrap()[0],
        0xa5
    );
    assert!(
        rig.fdc
            .image()
            .unwrap()
            .sector_metadata(0, 0, 2)
            .unwrap()
            .bad_crc
    );
}

#[test]
fn controller_reset_preserves_a_physically_written_prefix_as_a_bad_crc_sector() {
    let original = image();
    let tail = original.read_sector(0, 0, 2).unwrap()[1..].to_vec();
    let mut rig = Rig::new(original, false);
    rig.write(0, 0xa0);
    assert!(rig.request());
    rig.write(3, 0xb7);
    while rig.fdc.snapshot().position == 0 {
        rig.event();
    }
    rig.fdc.reset(rig.now);
    assert!(!rig.fdc.snapshot().busy);
    let image = rig.fdc.image().unwrap();
    let sector = image.read_sector(0, 0, 2).unwrap();
    assert_eq!(sector[0], 0xb7);
    assert_eq!(&sector[1..], tail);
    assert!(image.is_dirty());
    assert!(image.sector_metadata(0, 0, 2).unwrap().bad_crc);
}

#[test]
fn force_index_interrupt_remains_armed_for_every_index_pulse_until_cleared() {
    // Primary WD279X-02 TypeIV table calls I2 "Every Index Pulse":
    // https://map.grauw.nl/resources/disk/westerndigital_wd279x02.pdf#page=18
    let mut rig = Rig::new(image(), false);
    rig.write(0, 0xd4);
    rig.now = REVOLUTION_CYCLES;
    rig.fdc.advance(rig.now);
    assert!(rig.fdc.snapshot().intrq);
    rig.fdc.read(0, rig.now);
    assert!(!rig.fdc.snapshot().intrq);
    rig.now = 2 * REVOLUTION_CYCLES;
    rig.fdc.advance(rig.now);
    assert!(rig.fdc.snapshot().intrq);
    rig.fdc.read(0, rig.now);
    rig.write(0, 0xd0);
    rig.now = 3 * REVOLUTION_CYCLES;
    rig.fdc.advance(rig.now);
    assert!(!rig.fdc.snapshot().intrq);
}

#[test]
fn force_ready_conditions_can_observe_both_edges_without_being_reissued() {
    let mut fdc = Fdc::default();
    fdc.write(0, 0xd3, 0);
    fdc.insert(image(), false, 10).unwrap();
    assert!(fdc.snapshot().intrq);
    fdc.read(0, 10);
    assert!(!fdc.snapshot().intrq);
    fdc.eject(20).unwrap();
    assert!(fdc.snapshot().intrq);
}

#[test]
fn bad_crc_and_deleted_record_metadata_are_reported_after_the_actual_payload() {
    let mut image = image();
    let payload = image.read_sector(0, 0, 2).unwrap().to_vec();
    image
        .set_sector_metadata(
            0,
            0,
            2,
            SectorMetadata {
                deleted: true,
                bad_crc: true,
            },
        )
        .unwrap();
    image.mark_clean();
    let mut rig = Rig::new(image, false);
    rig.write(0, 0x80);
    assert_eq!(rig.collect(), payload);
    assert_eq!(rig.fdc.peek(0, rig.now) & 0x28, 0x28);
    assert!(!rig.fdc.snapshot().busy);
    assert!(rig.fdc.snapshot().intrq);
}

#[test]
fn read_track_produces_the_exact_domain_track_stream_one_byte_at_a_time() {
    let image = image();
    let expected = image.read_track(0, 0).unwrap();
    let mut rig = Rig::new(image, false);
    rig.write(0, 0xe0);
    let bytes = rig.collect();
    assert_eq!(bytes.len(), 6250);
    assert_eq!(bytes, expected);
    assert_eq!(rig.fdc.peek(0, rig.now) & 0x1c, 0);
}

#[test]
fn write_track_expands_crc_tokens_without_shortening_the_physical_revolution() {
    use msx_disk_image::{MFM_FIRST_ID_MARK, MFM_SECTOR_RECORD_BYTES, MFM_TRACK_BYTES};

    let mut target = DiskImage::formatted_720k();
    for sector in 1..=9 {
        target.write_sector(0, 0, sector, &[0x5a; 512]).unwrap();
    }
    let expected = target.read_track(0, 0).unwrap();
    // Derive formatting tokens from the independent disk domain's actual track,
    // replacing missing-clock sync bytes and each two-byte CRC field.
    let mut tokens = Vec::with_capacity(MFM_TRACK_BYTES);
    let mut position = 0;
    while position < expected.len() {
        if (92..95).contains(&position) {
            tokens.push(0xf6);
        } else if let Some(relative) = position
            .checked_sub(MFM_FIRST_ID_MARK - 3)
            .filter(|relative| relative / MFM_SECTOR_RECORD_BYTES < 9)
        {
            let offset = relative % MFM_SECTOR_RECORD_BYTES;
            match offset {
                0..=2 | 44..=46 => tokens.push(0xf5),
                8 | 560 => {
                    tokens.push(0xf7);
                    position += 1;
                }
                _ => tokens.push(expected[position]),
            }
        } else {
            tokens.push(expected[position]);
        }
        position += 1;
    }
    assert_eq!(tokens.len(), MFM_TRACK_BYTES - 18);

    let mut rig = Rig::new(image(), false);
    rig.write(0, 0xf0);
    assert!(rig.fdc.snapshot().drq);
    let mut crc_requests = 0;
    let mut previous = None;
    for &token in &tokens {
        assert!(rig.request());
        if let Some((0xf7, requested)) = previous {
            // F7 emits two bytes. Rational rounding allows either 229 or 230 T
            // states between successive requests across this CRC pair.
            assert!((229..=230).contains(&(rig.now - requested)));
            crc_requests += 1;
        }
        previous = Some((token, rig.now));
        rig.write(3, token);
    }
    rig.complete();
    assert_eq!(crc_requests, 18);
    assert_eq!(rig.now, 2 * REVOLUTION_CYCLES);
    assert_eq!(rig.fdc.snapshot().position, MFM_TRACK_BYTES);
    assert_eq!(rig.fdc.snapshot().bytes_written, tokens.len() as u64);
    assert_eq!(rig.fdc.peek(0, rig.now) & 0x7c, 0);
    assert_eq!(rig.fdc.image().unwrap().read_track(0, 0).unwrap(), expected);
}

#[test]
fn optional_disk_tracing_changes_neither_payload_nor_final_controller_state() {
    let mut plain = Rig::new(image(), false);
    let mut traced = Rig::new(image(), false);
    traced.fdc.set_trace(Some(DiskTraceConfig {
        max_events: 17,
        transfers: true,
        registers: true,
        status_reads: true,
        ..Default::default()
    }));
    plain.write(0, 0x80);
    traced.write(0, 0x80);
    assert_eq!(plain.collect(), traced.collect());
    assert_eq!(plain.now, traced.now);
    assert_eq!(plain.fdc.snapshot(), traced.fdc.snapshot());
    assert_eq!(
        plain.fdc.image().unwrap().bytes(),
        traced.fdc.image().unwrap().bytes()
    );
    assert!(plain.fdc.trace().is_none());
    assert_eq!(traced.fdc.trace().unwrap().events().len(), 17);
    assert!(traced.fdc.trace().unwrap().dropped() > 0);
}
