//! Public timing-profile contracts: accelerate mechanics, preserve byte service.
use msx_disk_image::DiskImage;
use sony_msx::devices::fdc::{
    Fdc, FddMode, FddModeError,
    controller::{CLOCK_HZ, Phase},
    drive::{MOTOR_OFF_CYCLES, REVOLUTION_CYCLES, byte_cycles},
    trace::{DiskTraceConfig, Event},
};

fn image() -> DiskImage {
    let mut image = DiskImage::from_bytes(DiskImage::formatted_720k().bytes().to_vec()).unwrap();
    image
        .write_sector(
            0,
            0,
            3,
            &std::array::from_fn::<_, 512, _>(|i| (i * 73) as u8),
        )
        .unwrap();
    image.mark_clean();
    image
}

fn device(mode: FddMode, protected: bool) -> Fdc {
    let mut fdc = Fdc::new();
    fdc.set_mode(mode, 0).unwrap();
    fdc.insert(image(), protected, 0).unwrap();
    fdc.write(5, 0x80, 0);
    fdc.write(1, 0, 0);
    fdc.write(2, 3, 0);
    fdc
}

fn read(fdc: &mut Fdc, command: u8, now: u64) -> (Vec<u8>, Vec<u64>, u64) {
    fdc.write(0, command, now);
    let mut bytes = Vec::new();
    let mut requests = Vec::new();
    for _ in 0..20_000 {
        let state = fdc.snapshot();
        if !state.busy {
            assert_eq!(state.status & 0x1c, 0, "{state:?}");
            return (bytes, requests, state.last_cycle);
        }
        if state.drq {
            requests.push(state.last_cycle);
            bytes.push(fdc.read(3, state.last_cycle));
        } else {
            fdc.advance(state.deadline.expect("BUSY must have a deadline"));
        }
    }
    panic!("bounded read did not finish");
}

fn write(fdc: &mut Fdc, payload: &[u8], now: u64) -> (Vec<u64>, u64) {
    fdc.write(0, 0xa0, now);
    let mut requests = Vec::new();
    for _ in 0..2_000 {
        let state = fdc.snapshot();
        if !state.busy {
            assert_eq!(state.status & 0x7c, 0, "{state:?}");
            assert_eq!(requests.len(), payload.len());
            return (requests, state.last_cycle);
        }
        if state.drq {
            let byte = payload[requests.len()];
            requests.push(state.last_cycle);
            fdc.write(3, byte, state.last_cycle);
        } else {
            fdc.advance(state.deadline.expect("BUSY must have a deadline"));
        }
    }
    panic!("bounded write did not finish");
}

fn relative(times: &[u64]) -> Vec<u64> {
    times.iter().map(|time| time - times[0]).collect()
}

#[test]
fn native_is_default_and_turbo_preserves_every_read_byte_and_native_drq_window() {
    assert_eq!(Fdc::new().mode(), FddMode::Native);
    let mut native = device(FddMode::Native, true);
    let mut turbo = device(FddMode::Turbo, true);
    let (nb, nt, ne) = read(&mut native, 0x84, 1000); // E settling included.
    let (tb, tt, te) = read(&mut turbo, 0x84, 1000);
    assert_eq!(nb, image().read_sector(0, 0, 3).unwrap());
    assert_eq!(tb, nb);
    assert!(tt[0] < nt[0]);
    assert!(te < ne);
    assert_eq!(relative(&tt), relative(&nt));
    assert_eq!(te - tt[0], ne - nt[0]);
    assert!(
        tt.windows(2)
            .all(|pair| [114, 115].contains(&(pair[1] - pair[0])))
    );
    assert!(!turbo.image().unwrap().is_dirty());
}

#[test]
fn both_modes_write_identical_media_crc_metadata_and_read_it_back() {
    let payload: Vec<_> = (0..512).map(|i| (i * 29 + 17) as u8).collect();
    let mut native = device(FddMode::Native, false);
    let mut turbo = device(FddMode::Turbo, false);
    let (nt, ne) = write(&mut native, &payload, 1000);
    let (tt, te) = write(&mut turbo, &payload, 1000);
    assert!(te < ne);
    assert_eq!(relative(&nt), relative(&tt));
    assert_eq!(ne - nt[0], te - tt[0]);
    assert!(
        native.image().unwrap().bytes() == turbo.image().unwrap().bytes(),
        "saved images differ"
    );
    for fdc in [&mut native, &mut turbo] {
        let image = fdc.image().unwrap();
        assert!(image.is_dirty());
        assert!(!image.sector_metadata(0, 0, 3).unwrap().bad_crc);
        assert_eq!(image.read_sector(0, 0, 3).unwrap(), payload);
        let now = fdc.snapshot().last_cycle + 1000;
        assert_eq!(read(fdc, 0x80, now).0, payload);
    }
}

#[test]
fn mode_change_refuses_busy_without_cancelling_or_retargeting_a_transfer() {
    for mode in [FddMode::Native, FddMode::Turbo] {
        let other = if mode == FddMode::Native {
            FddMode::Turbo
        } else {
            FddMode::Native
        };
        let mut fdc = device(mode, false);
        fdc.write(0, 0xa0, 1000);
        let before = fdc.snapshot();
        assert_eq!(fdc.set_mode(other, 1000), Err(FddModeError::Busy));
        assert_eq!(fdc.snapshot(), before);
        assert_eq!(fdc.mode(), mode);
        assert!(fdc.set_mode(mode, 1000).is_ok());
        while !fdc.snapshot().drq {
            fdc.advance(fdc.snapshot().deadline.unwrap());
        }
        let before = fdc.snapshot();
        assert_eq!(
            fdc.set_mode(other, before.last_cycle),
            Err(FddModeError::Busy)
        );
        assert_eq!(fdc.snapshot(), before);
        fdc.write(0, 0xd0, before.last_cycle);
        fdc.set_mode(other, before.last_cycle).unwrap();
        fdc.reset(before.last_cycle);
        assert_eq!(fdc.mode(), other);
        assert_eq!(fdc.snapshot().fdd_mode, other);
    }
}

#[test]
fn initial_write_deadline_is_eight_native_bytes_in_both_modes() {
    for mode in [FddMode::Native, FddMode::Turbo] {
        let mut fdc = device(mode, false);
        fdc.write(0, 0xa0, 1000);
        while !fdc.snapshot().drq {
            fdc.advance(fdc.snapshot().deadline.unwrap());
        }
        let request = fdc.snapshot();
        assert_eq!(request.phase, Phase::WriteFirstCheck);
        assert_eq!(
            request.deadline.unwrap() - request.last_cycle,
            byte_cycles(8)
        );
        fdc.advance(request.deadline.unwrap() - 1);
        assert!(fdc.snapshot().busy && fdc.snapshot().drq);
        fdc.advance(request.deadline.unwrap());
        assert!(!fdc.snapshot().busy);
        assert_ne!(fdc.snapshot().status & 4, 0);
        assert_eq!(fdc.snapshot().bytes_written, 0);
        assert!(!fdc.image().unwrap().is_dirty());
    }
}

#[test]
fn index_force_track_stream_and_write_track_first_byte_deadline_remain_native() {
    let mut native = device(FddMode::Native, false);
    let mut turbo = device(FddMode::Turbo, false);
    let (nb, nt, ne) = read(&mut native, 0xe0, 1000);
    let (tb, tt, te) = read(&mut turbo, 0xe0, 1000);
    assert_eq!(nb, image().read_track(0, 0).unwrap());
    assert_eq!((tb, tt, te), (nb, nt, ne));
    for mode in [FddMode::Native, FddMode::Turbo] {
        let mut fdc = device(mode, false);
        assert_eq!(fdc.drive().revolution_cycles(), REVOLUTION_CYCLES);
        fdc.write(0, 0xd4, 1000);
        fdc.advance(REVOLUTION_CYCLES - 1);
        assert!(!fdc.snapshot().intrq);
        fdc.advance(REVOLUTION_CYCLES);
        assert!(fdc.snapshot().intrq);
        fdc.write(0, 0xd0, REVOLUTION_CYCLES);
        fdc.write(0, 0xf0, REVOLUTION_CYCLES);
        let state = fdc.snapshot();
        assert_eq!(state.phase, Phase::WriteTrackFirstCheck);
        assert_eq!(state.deadline.unwrap() - state.last_cycle, byte_cycles(3));
    }
}

#[test]
fn turbo_shortens_seeks_and_search_timeout_but_preserves_protection_and_existing_motor_deadline() {
    for mode in [FddMode::Native, FddMode::Turbo] {
        let mut fdc = device(mode, true);
        let original = fdc.image().unwrap().bytes().to_vec();
        fdc.write(0, 0xa0, 0);
        assert!(!fdc.snapshot().busy);
        assert_ne!(fdc.snapshot().status & 0x40, 0);
        assert!(
            fdc.image().unwrap().bytes() == original,
            "protected image changed"
        );
        assert!(!fdc.image().unwrap().is_dirty());
        fdc.write(2, 255, 0);
        fdc.write(0, 0x80, 0);
        let deadline = fdc.snapshot().deadline.unwrap();
        let native = 5 * REVOLUTION_CYCLES;
        assert_eq!(
            deadline,
            if mode == FddMode::Native {
                native
            } else {
                native.div_ceil(32)
            }
        );
        fdc.advance(deadline);
        assert_ne!(fdc.snapshot().status & 0x10, 0);
        fdc.write(0, 0x40, deadline); // One step in, 6 ms native rate.
        while fdc.snapshot().busy {
            fdc.advance(fdc.snapshot().deadline.unwrap());
        }
        let rate = (CLOCK_HZ * 6).div_ceil(1000);
        assert_eq!(
            fdc.snapshot().last_cycle - deadline,
            (CLOCK_HZ * 24).div_ceil(1_000_000)
                + if mode == FddMode::Native {
                    rate
                } else {
                    rate.div_ceil(32)
                }
        );
        assert_eq!(fdc.drive().head_track(), 1);
    }
    let mut fdc = device(FddMode::Native, true);
    fdc.write(5, 0, 100);
    let old_deadline = fdc.drive().motor_off_deadline();
    fdc.set_mode(FddMode::Turbo, 100).unwrap();
    assert_eq!(fdc.drive().motor_off_deadline(), old_deadline);
    fdc.write(5, 0x80, 100);
    fdc.write(5, 0, 100);
    assert_eq!(
        fdc.drive().motor_off_deadline(),
        Some(100 + MOTOR_OFF_CYCLES.div_ceil(32))
    );
}

#[test]
fn optional_mode_trace_is_bounded_and_does_not_change_emulated_time() {
    let mut fdc = Fdc::new();
    fdc.set_trace(Some(DiskTraceConfig {
        max_events: 1,
        ..Default::default()
    }));
    fdc.set_mode(FddMode::Turbo, 17).unwrap();
    assert_eq!(fdc.snapshot().last_cycle, 17);
    fdc.set_mode(FddMode::Native, 17).unwrap();
    assert_eq!(fdc.snapshot().last_cycle, 17);
    let trace = fdc.trace().unwrap();
    assert_eq!(trace.events().len(), 1);
    assert_eq!(
        trace.events()[0].event,
        Event::Mode {
            mode: FddMode::Turbo
        }
    );
    assert_eq!(trace.dropped(), 1);
    let mut off = Fdc::new();
    off.set_mode(FddMode::Turbo, 17).unwrap();
    off.set_mode(FddMode::Native, 17).unwrap();
    assert!(off.trace().is_none());
    assert_eq!(fdc.snapshot(), off.snapshot());
}

#[test]
fn crc_and_lost_data_errors_remain_visible_in_turbo_with_identical_service_boundaries() {
    let mut missed = Vec::new();
    for mode in [FddMode::Native, FddMode::Turbo] {
        let mut fdc = device(mode, true);
        let expected = image().read_sector(0, 0, 3).unwrap().to_vec();
        let image = fdc.image_mut().unwrap();
        image
            .write_sector_with_metadata(
                0,
                0,
                3,
                &expected,
                msx_disk_image::SectorMetadata {
                    bad_crc: true,
                    deleted: false,
                },
            )
            .unwrap();
        image.mark_clean();
        fdc.write(0, 0x80, 1000);
        let mut observed = Vec::new();
        while fdc.snapshot().busy {
            let state = fdc.snapshot();
            if state.drq {
                observed.push(fdc.read(3, state.last_cycle));
            } else {
                fdc.advance(state.deadline.unwrap());
            }
        }
        assert_eq!(observed, expected);
        assert_eq!(fdc.snapshot().status & 0x1c, 8);
        assert!(!fdc.image().unwrap().is_dirty());

        let mut fdc = device(mode, true);
        fdc.write(0, 0x80, 1000);
        while !fdc.snapshot().drq {
            fdc.advance(fdc.snapshot().deadline.unwrap());
        }
        let first = fdc.snapshot();
        fdc.advance(first.deadline.unwrap() - 1);
        assert_eq!(fdc.snapshot().status & 4, 0);
        fdc.advance(first.deadline.unwrap()); // Miss exactly one native service window.
        let state = fdc.snapshot();
        assert_ne!(state.status & 4, 0);
        assert!(state.drq && state.busy);
        missed.push((
            state.status & 0x1c,
            state.last_cycle - first.last_cycle,
            fdc.read(3, state.last_cycle),
        ));
    }
    assert_eq!(missed[0], missed[1]);
}
