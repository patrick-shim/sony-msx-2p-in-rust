use sony_msx::devices::rtc::{BATTERY_BYTES, CLOCK_HZ, RTC_TICK_HZ, Rtc};
fn write(rtc: &mut Rtc, register: u8, value: u8, now: u64) {
    rtc.select(register);
    rtc.write(value, now);
}
fn bank(rtc: &mut Rtc, bank: u8, run: bool, now: u64) {
    write(rtc, 13, bank | if run { 8 } else { 0 }, now);
}
fn pair(rtc: &mut Rtc, offset: u8, value: u8) {
    write(rtc, offset, value % 10, 0);
    write(rtc, offset + 1, value / 10, 0);
}
fn date(year: u8, month: u8, day: u8, hour: u8, minute: u8, second: u8, leap: u8) -> Rtc {
    let mut rtc = Rtc::default();
    bank(&mut rtc, 1, false, 0);
    write(&mut rtc, 10, 1, 0);
    write(&mut rtc, 11, leap, 0);
    bank(&mut rtc, 0, false, 0);
    for (offset, value) in [
        (0, second),
        (2, minute),
        (4, hour),
        (7, day),
        (9, month),
        (11, year),
    ] {
        pair(&mut rtc, offset, value);
    }
    bank(&mut rtc, 0, true, 0);
    rtc
}
fn digits(rtc: &Rtc, offset: usize) -> u8 {
    rtc.banks()[0][offset] + 10 * rtc.banks()[0][offset + 1]
}

#[test]
fn deterministic_epoch_masks_banks_and_write_only_registers() {
    let mut rtc = Rtc::default();
    assert_eq!(
        (digits(&rtc, 11), digits(&rtc, 9), digits(&rtc, 7)),
        (8, 1, 1)
    );
    assert_eq!(rtc.banks()[0][6], 5);
    rtc.select(0xfd);
    assert_eq!(rtc.selected(), 13);
    rtc.write(0xfa, 0);
    rtc.select(0);
    assert_eq!(rtc.read(0), 0xfa);
    rtc.select(1);
    rtc.write(0xff, 0);
    assert_eq!(rtc.read(0), 0xff);
    bank(&mut rtc, 1, false, 0);
    write(&mut rtc, 0, 0xff, 0);
    rtc.select(0);
    assert_eq!(rtc.read(0), 0xf0);
    for register in [14, 15] {
        rtc.select(register);
        assert_eq!(rtc.read(0), 0xff);
    }
    bank(&mut rtc, 0, true, 0);
    rtc.advance_to(CLOCK_HZ * 61);
    assert_eq!((digits(&rtc, 0), digits(&rtc, 2)), (1, 1));
    assert_eq!(rtc.banks()[2][1], 15, "time updates must not clobber CMOS");
}

#[test]
fn leap_counter_is_independent_of_year_digits_and_advances_on_year_rollover() {
    let mut leap = date(1, 2, 28, 23, 59, 59, 0);
    leap.advance_to(CLOCK_HZ);
    assert_eq!((digits(&leap, 9), digits(&leap, 7)), (2, 29));
    let mut common = date(0, 2, 28, 23, 59, 59, 1);
    common.advance_to(CLOCK_HZ);
    assert_eq!((digits(&common, 9), digits(&common, 7)), (3, 1));
    let mut end = date(99, 12, 31, 23, 59, 59, 3);
    end.advance_to(CLOCK_HZ);
    assert_eq!(
        (
            digits(&end, 11),
            digits(&end, 9),
            digits(&end, 7),
            end.banks()[1][11]
        ),
        (0, 1, 1, 0)
    );
}

#[test]
fn twelve_hour_noon_and_midnight_have_the_separate_pm_flag() {
    let mut noon = date(8, 1, 1, 11, 59, 59, 0);
    bank(&mut noon, 1, false, 0);
    write(&mut noon, 10, 0, 0);
    bank(&mut noon, 0, true, 0);
    noon.advance_to(CLOCK_HZ);
    assert_eq!(digits(&noon, 4), 20);
    assert_eq!(digits(&noon, 7), 1);
    let mut midnight = date(8, 1, 1, 23, 59, 59, 0);
    bank(&mut midnight, 1, false, 0);
    write(&mut midnight, 10, 0, 0);
    bank(&mut midnight, 0, false, 0);
    pair(&mut midnight, 4, 31);
    bank(&mut midnight, 0, true, 0);
    midnight.advance_to(CLOCK_HZ);
    assert_eq!(digits(&midnight, 4), 0);
    assert_eq!(digits(&midnight, 7), 2);
}

#[test]
fn all_month_lengths_and_a_century_of_four_year_cycles_are_correct() {
    for (month, last) in [
        (1, 31),
        (2, 29),
        (3, 31),
        (4, 30),
        (5, 31),
        (6, 30),
        (7, 31),
        (8, 31),
        (9, 30),
        (10, 31),
        (11, 30),
        (12, 31),
    ] {
        let mut rtc = date(8, month, last, 23, 59, 59, 0);
        rtc.advance_to(CLOCK_HZ);
        assert_eq!(digits(&rtc, 7), 1);
        assert_eq!(digits(&rtc, 9), month % 12 + 1);
    }
    let mut rtc = date(8, 1, 1, 0, 0, 0, 0);
    rtc.advance_to(CLOCK_HZ * 86_400 * 36_525);
    assert_eq!(
        (
            digits(&rtc, 11),
            digits(&rtc, 9),
            digits(&rtc, 7),
            rtc.banks()[1][11]
        ),
        (8, 1, 1, 0)
    );
    assert_eq!(rtc.banks()[0][6], 4);
}

#[test]
fn stopped_timer_retains_divider_phase_and_at_most_one_held_second() {
    let mut rtc = Rtc::default();
    rtc.advance_to(CLOCK_HZ / 4);
    bank(&mut rtc, 0, false, CLOCK_HZ / 4);
    rtc.advance_to(CLOCK_HZ / 2);
    bank(&mut rtc, 0, true, CLOCK_HZ / 2);
    rtc.advance_to(CLOCK_HZ);
    assert_eq!(
        digits(&rtc, 0),
        1,
        "subsecond stop must not shift the crystal phase"
    );
    bank(&mut rtc, 0, false, CLOCK_HZ);
    rtc.advance_to(CLOCK_HZ * 100);
    assert_eq!(digits(&rtc, 0), 1);
    assert!(rtc.snapshot().held_second);
    bank(&mut rtc, 0, true, CLOCK_HZ * 100);
    assert_eq!(digits(&rtc, 0), 2, "held carry policy is bounded to one");
}

#[test]
fn reset_clears_alarm_only_and_holds_the_fractional_divider() {
    let mut rtc = date(8, 1, 1, 12, 34, 56, 0);
    bank(&mut rtc, 1, true, 0);
    write(&mut rtc, 2, 5, 0);
    write(&mut rtc, 10, 1, 0);
    write(&mut rtc, 11, 3, 0);
    write(&mut rtc, 15, 3, 0);
    assert!(rtc.banks()[1][2..9].iter().all(|&value| value == 0));
    assert_eq!((rtc.banks()[1][10], rtc.banks()[1][11]), (1, 3));
    rtc.advance_to(CLOCK_HZ * 3600);
    assert_eq!(digits(&rtc, 0), 56);
    assert_eq!(rtc.snapshot().divider_ticks, 0);
    write(&mut rtc, 15, 0, CLOCK_HZ * 3600);
    rtc.advance_to(CLOCK_HZ * 3601);
    assert_eq!(digits(&rtc, 0), 57);
}

#[test]
fn each_test_input_bypasses_its_normal_counter_carry_at_sixteen_khz() {
    let first_tick = CLOCK_HZ.div_ceil(RTC_TICK_HZ);
    for test in 0..16 {
        let mut rtc = Rtc::default();
        write(&mut rtc, 14, test, 0);
        rtc.advance_to(first_tick);
        assert_eq!(digits(&rtc, 0), u8::from(test & 1 != 0));
        assert_eq!(digits(&rtc, 2), u8::from(test & 2 != 0));
        assert_eq!(digits(&rtc, 7), 1 + u8::from(test & 4 != 0));
        assert_eq!(digits(&rtc, 11), 8 + u8::from(test & 8 != 0));
        assert_eq!(rtc.banks()[1][11], u8::from(test & 8 != 0));
    }
}

#[test]
fn every_test_combination_is_chunk_invariant_and_handles_maximum_timestamp() {
    for test in 0..16 {
        let mut whole = date(99, 2, 28, 23, 59, 59, 3);
        write(&mut whole, 14, test, 0);
        let mut split = whole.clone();
        whole.advance_to(u64::MAX);
        for now in [
            219,
            100_003,
            CLOCK_HZ * 123,
            CLOCK_HZ * 86_400 + 999,
            u64::MAX / 3,
            u64::MAX / 2,
            u64::MAX - 1,
            u64::MAX,
        ] {
            split.advance_to(now);
        }
        assert_eq!(whole, split, "TEST={test}");
        let before = whole.clone();
        whole.advance_to(0);
        assert_eq!(whole, before);
    }
}

#[test]
fn alarm_comparator_and_pulse_controls_are_observable_without_cpu_interrupts() {
    let mut rtc = date(8, 1, 1, 12, 34, 0, 0);
    let current = *rtc.banks();
    bank(&mut rtc, 1, true, 0);
    for register in 2..=8 {
        write(&mut rtc, register, current[0][usize::from(register)], 0);
    }
    write(&mut rtc, 15, 12, 0);
    write(&mut rtc, 13, 12, 0);
    assert!(rtc.alarm_match());
    assert!(!rtc.alarm_pin_high());
    rtc.advance_to(CLOCK_HZ * 60);
    assert!(!rtc.alarm_match());
    assert!(rtc.alarm_pin_high());
    let mut pulse = Rtc::default();
    write(&mut pulse, 15, 8, 0);
    assert!(pulse.alarm_pin_high());
    pulse.advance_to(CLOCK_HZ.div_ceil(32));
    assert!(!pulse.alarm_pin_high());
    pulse.advance_to(CLOCK_HZ.div_ceil(16));
    assert!(pulse.alarm_pin_high());
}

#[test]
fn battery_import_is_exact_atomic_and_control_reset_preserves_all_nibbles() {
    let mut rtc = Rtc::default();
    for bank_index in 2..4 {
        bank(&mut rtc, bank_index, true, 0);
        for register in 0..13 {
            write(&mut rtc, register, (bank_index + register) & 15, 0);
        }
    }
    let saved = rtc.battery_bytes();
    assert_eq!(saved.len(), BATTERY_BYTES);
    let mut loaded = Rtc::default();
    loaded.load_battery(&saved, 1000).unwrap();
    assert_eq!(loaded.battery_bytes(), saved);
    let before = loaded.clone();
    for bytes in [&saved[..51], &[0u8; 53][..]] {
        assert!(loaded.load_battery(bytes, 0).is_err());
        assert_eq!(loaded, before);
    }
    let mut wrong = saved;
    wrong[0] = 0xff;
    assert!(loaded.load_battery(&wrong, 0).is_err());
    assert_eq!(loaded, before);
    rtc.reset_bus(0);
    assert_eq!(rtc.battery_bytes(), saved);
    assert_eq!(rtc.selected(), 0);
    assert_eq!(rtc.mode(), 8);
}

#[test]
fn arbitrary_bcd_writes_and_zero_calendar_fields_never_underflow_or_hang() {
    let mut rtc = Rtc::default();
    bank(&mut rtc, 0, false, 0);
    for register in 0..13 {
        write(&mut rtc, register, 15, 0);
    }
    pair(&mut rtc, 7, 0);
    pair(&mut rtc, 9, 0);
    bank(&mut rtc, 0, true, 0);
    rtc.advance_to(u64::MAX);
    assert!((1..=12).contains(&digits(&rtc, 9)));
    assert!((1..=31).contains(&digits(&rtc, 7)));
    assert!(digits(&rtc, 0) < 60);
    assert!(digits(&rtc, 2) < 60);
}

#[test]
fn physical_adjust_rounds_seconds_without_mutating_cmos() {
    let mut lower = date(8, 1, 1, 23, 59, 29, 0);
    lower.adjust_seconds(0);
    assert_eq!((digits(&lower, 2), digits(&lower, 0)), (59, 0));
    let mut upper = date(8, 1, 1, 23, 59, 30, 0);
    upper.adjust_seconds(0);
    assert_eq!(
        (
            digits(&upper, 7),
            digits(&upper, 4),
            digits(&upper, 2),
            digits(&upper, 0)
        ),
        (2, 0, 0, 0)
    );
    assert_eq!(upper.banks()[2][0], 10);
}
