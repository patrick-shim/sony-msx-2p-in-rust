//! Independent drive-mechanism and Sony memory-window wiring contracts.
use msx_disk_image::DiskImage;
use sony_msx::devices::fdc::{
    drive::{
        Drive, DriveError, INDEX_PULSE_CYCLES, MOTOR_OFF_CYCLES, REVOLUTION_CYCLES, byte_cycles,
        byte_deadline,
    },
    sony::SonyGlue,
    trace::{DiskTrace, DiskTraceConfig, Event},
};

fn clean_image() -> DiskImage {
    let mut image = DiskImage::formatted_720k();
    image.mark_clean();
    image
}
fn mounted(protected: bool) -> Drive {
    let mut drive = Drive::new();
    drive.insert(clean_image(), protected, 0).unwrap();
    drive
}

#[test]
fn physical_head_and_selected_side_are_independent_of_media_and_cannot_leave_the_mechanism() {
    let mut drive = Drive::default();
    assert!(drive.available());
    assert!(!drive.ready());
    assert!(drive.is_track00());
    drive.set_head_track(255);
    assert_eq!(drive.head_track(), 79);
    drive.step(true);
    assert_eq!(drive.head_track(), 79);
    drive.set_available(false);
    drive.step(false);
    drive.restore();
    assert_eq!(drive.head_track(), 79);
    assert!(!drive.is_track00());
    drive.set_available(true);
    for _ in 0..100 {
        drive.step(false);
    }
    assert_eq!(drive.head_track(), 0);
    assert!(drive.is_track00());
    drive.set_side(0xff);
    assert_eq!(drive.side(), 1);
    drive.insert(clean_image(), false, 99).unwrap();
    assert_eq!(drive.side(), 1);
    drive.set_head_track(27);
    drive.eject().unwrap();
    assert_eq!(drive.head_track(), 27);
}

#[test]
fn readiness_is_media_and_selection_but_index_requires_a_rotating_disk() {
    let mut drive = mounted(false);
    assert!(drive.ready());
    assert!(!drive.motor_on(0));
    assert!(!drive.index_pulse(0));
    assert_eq!(drive.cycles_until_index(0), u64::MAX);
    drive.set_motor(true, 100);
    assert!(drive.index_pulse(100));
    assert!(!drive.index_pulse(100 + INDEX_PULSE_CYCLES));
    assert!(drive.index_pulse(100 + REVOLUTION_CYCLES));
    drive.set_available(false);
    assert!(!drive.ready());
    assert!(!drive.index_pulse(100));
    drive.set_available(true);
    drive.eject().unwrap();
    assert!(!drive.index_pulse(100));
}

#[test]
fn delayed_motor_off_does_not_extend_on_repeated_writes_and_stopped_rotation_keeps_its_phase() {
    let mut drive = mounted(false);
    drive.set_motor(true, 100);
    drive.set_motor(false, 1000);
    let deadline = 1000 + MOTOR_OFF_CYCLES;
    drive.set_motor(false, 1100);
    assert_eq!(drive.motor_off_deadline(), Some(deadline));
    assert!(drive.motor_on(deadline - 1));
    assert!(!drive.motor_on(deadline));
    let stopped = drive.rotation_phase(deadline);
    assert_eq!(drive.rotation_phase(deadline + 123456), stopped);
    assert!(drive.ready());
    drive.set_motor(true, deadline + 123456);
    assert_eq!(drive.rotation_phase(deadline + 123456), stopped);
    assert_eq!(
        drive.rotation_phase(deadline + 123457),
        (stopped + 1) % REVOLUTION_CYCLES
    );
}

#[test]
fn media_changes_are_monotonic_events_and_dirty_eject_or_replacement_is_transactional() {
    let mut drive = mounted(false);
    assert_eq!(drive.media_generation(), 1);
    assert!(drive.disk_changed());
    assert!(drive.disk_changed());
    assert!(drive.take_disk_changed());
    assert!(!drive.disk_changed());
    drive.write_sector(0, 0, 2, &[0x5a; 512]).unwrap();
    assert!(drive.is_dirty());
    assert!(matches!(drive.eject(), Err(DriveError::DirtyMedia)));
    assert!(matches!(
        drive.insert(clean_image(), false, 1),
        Err(DriveError::DirtyMedia)
    ));
    assert_eq!(drive.media_generation(), 1);
    assert!(!drive.disk_changed());
    assert_eq!(drive.read_sector(0, 0, 2).unwrap(), &[0x5a; 512]);
    drive.image_mut().unwrap().mark_clean();
    let previous = drive.eject().unwrap().unwrap();
    assert_eq!(previous.read_sector(0, 0, 2).unwrap(), &[0x5a; 512]);
    assert_eq!(drive.media_generation(), 2);
    assert!(drive.take_disk_changed());
    assert!(drive.eject().unwrap().is_none());
    assert_eq!(drive.media_generation(), 2);
}

#[test]
fn protected_and_invalid_writes_leave_the_complete_media_unchanged() {
    let mut drive = mounted(true);
    let before = drive.image().unwrap().bytes().to_vec();
    assert!(matches!(
        drive.write_sector(0, 0, 1, &[3; 512]),
        Err(DriveError::WriteProtected)
    ));
    assert_eq!(drive.image().unwrap().bytes(), before);
    assert!(!drive.is_dirty());
    drive.set_write_protected(false);
    for (track, side, sector, length) in [
        (80, 0, 1, 512),
        (0, 2, 1, 512),
        (0, 0, 0, 512),
        (0, 0, 10, 512),
        (0, 0, 1, 511),
    ] {
        assert!(
            drive
                .write_sector(track, side, sector, &vec![0xa5; length])
                .is_err()
        );
        assert_eq!(drive.image().unwrap().bytes(), before);
        assert!(!drive.is_dirty());
    }
}

#[test]
fn explicit_sector_targets_are_not_redirected_by_later_head_or_side_changes() {
    let mut drive = mounted(false);
    drive.set_head_track(4);
    drive.set_side(0);
    let latched = (drive.head_track(), drive.side(), 3);
    drive.set_head_track(7);
    drive.set_side(1);
    drive
        .write_sector(latched.0, latched.1, latched.2, &[0x6d; 512])
        .unwrap();
    assert_eq!(drive.read_sector(4, 0, 3).unwrap(), &[0x6d; 512]);
    assert_ne!(drive.read_sector(7, 1, 3).unwrap(), &[0x6d; 512]);
}

#[test]
fn sony_raw_latches_selection_and_active_low_controller_lines_are_distinct() {
    let mut drive = mounted(false);
    let mut sony = SonyGlue::default();
    sony.write(4, 0xff, &mut drive, 0);
    assert_eq!(sony.read(4, &mut drive, false, false), 0xff);
    assert_eq!(drive.side(), 1);
    for (select, available) in [(0, true), (1, false), (2, true), (3, false)] {
        sony.write(5, select | 0x80, &mut drive, 100);
        assert_eq!(drive.available(), available);
        assert!(drive.motor_on(100));
        assert_eq!(sony.drive_latch(), select | 0x80);
    }
    for (irq, drq, expected) in [
        (false, false, 0xff),
        (true, false, 0xbf),
        (false, true, 0x7f),
        (true, true, 0x3f),
    ] {
        assert_eq!(sony.read(7, &mut drive, irq, drq), expected);
    }
    assert_eq!(sony.read(6, &mut drive, true, true), 255);
}

#[test]
fn sony_change_peek_never_acknowledges_and_an_absent_drive_cannot_consume_drive_a_change() {
    let mut drive = mounted(false);
    let mut sony = SonyGlue::default();
    assert_eq!(sony.peek(5, &drive, false, false) & 4, 0);
    assert_eq!(sony.peek(5, &drive, false, false) & 4, 0);
    sony.write(5, 1, &mut drive, 0);
    assert_eq!(sony.read(5, &mut drive, false, false) & 4, 4);
    assert!(drive.disk_changed());
    sony.write(5, 0, &mut drive, 0);
    assert_eq!(sony.read(5, &mut drive, false, false) & 4, 0);
    assert!(!drive.disk_changed());
    assert_eq!(sony.read(5, &mut drive, false, false) & 4, 4);
}

#[test]
fn rotational_search_uses_motor_phase_and_rejects_headers_inside_the_recognition_window() {
    let mut drive = mounted(false);
    assert!(matches!(
        drive.cycles_until_sector_id(1, 0),
        Err(DriveError::MotorStopped)
    ));
    drive.set_motor(true, 100_000);
    let first = drive.cycles_until_sector_id(1, 100_000).unwrap();
    assert_eq!(first, 18_442);
    let near_id = 100_000 + first - 1;
    let next = drive.cycles_until_sector_id(1, near_id).unwrap();
    assert!(next > REVOLUTION_CYCLES - 500);
    assert!(matches!(
        drive.cycles_until_sector_id(0, 100_000),
        Err(DriveError::InvalidSector(0))
    ));
    assert!(matches!(
        drive.cycles_until_sector_id(10, 100_000),
        Err(DriveError::InvalidSector(10))
    ));
    assert_eq!(drive.cycles_until_index(100_000), 0);
    assert_eq!(
        drive.cycles_until_index(100_000 + INDEX_PULSE_CYCLES),
        REVOLUTION_CYCLES - INDEX_PULSE_CYCLES
    );
}

#[test]
fn sector_latency_matches_address_marks_in_the_domain_serialized_track() {
    let mut drive = mounted(false);
    drive.set_motor(true, 0);
    let track = drive.image().unwrap().read_track(0, 0).unwrap();
    for sector in 1..=9u8 {
        let signature = [0xa1, 0xa1, 0xa1, 0xfe, 0, 0, sector, 2];
        let offset = track
            .windows(signature.len())
            .position(|window| window == signature)
            .unwrap()
            + 3;
        let expected = (offset as u64 * REVOLUTION_CYCLES).div_ceil(track.len() as u64);
        assert_eq!(drive.cycles_until_sector_id(sector, 0).unwrap(), expected);
    }
}

#[test]
fn cumulative_mfm_byte_deadlines_do_not_accumulate_integer_rounding_drift() {
    assert_eq!(byte_cycles(0), 0);
    assert_eq!(byte_cycles(1), 115);
    assert_eq!(byte_cycles(6250), REVOLUTION_CYCLES);
    let increments: Vec<_> = (1..=6250)
        .map(|index| byte_cycles(index) - byte_cycles(index - 1))
        .collect();
    assert!(increments.iter().all(|&delta| [114, 115].contains(&delta)));
    assert_eq!(increments.iter().sum::<u64>(), REVOLUTION_CYCLES);
    assert_eq!(byte_deadline(100, 6250), 100 + REVOLUTION_CYCLES);
}

#[test]
fn trace_filtering_is_bounded_and_media_sector_commits_survive_byte_filtering() {
    let mut trace = DiskTrace::new(DiskTraceConfig {
        start_cycle: 10,
        end_cycle: Some(20),
        max_events: 2,
        ..Default::default()
    });
    trace.record(
        10,
        Event::Byte {
            write: true,
            index: 0,
            value: 1,
            substituted: false,
        },
    );
    trace.record(
        11,
        Event::Media {
            inserted: true,
            generation: 1,
            write_protected: false,
        },
    );
    trace.record(
        12,
        Event::SectorCommit {
            track: 1,
            side: 0,
            sector: 2,
            bytes: 512,
            deleted: false,
        },
    );
    trace.record(13, Event::Command { value: 0x80 });
    trace.record(20, Event::Command { value: 0 });
    assert_eq!(trace.events().len(), 2);
    assert_eq!(trace.dropped(), 1);
    assert!(matches!(trace.events()[0].event, Event::Media { .. }));
    assert!(matches!(
        trace.events()[1].event,
        Event::SectorCommit { .. }
    ));
}
