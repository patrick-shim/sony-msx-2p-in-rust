//! RP5C01 nibble registers and battery calendar advanced by emulated clocks.
//! Every calendar jump is bounded, including u64::MAX and TEST mode. Illegal
//! software-written BCD is normalized on the next advance; raw nibbles remain
//! observable until then. See docs/peripherals-grounding.md for exact scope.
use std::fmt;
pub const CLOCK_HZ: u64 = 3_579_545;
pub const RTC_TICK_HZ: u64 = 16_384;
/// Four banks of13 unpacked nibbles, bank-major. Bus latch, mode/test/reset,
/// subsecond phase and host time are not part of the battery file.
pub const BATTERY_BYTES: usize = 52;
const MASKS: [[u8; 13]; 4] = [
    [15, 7, 15, 7, 15, 3, 7, 15, 3, 15, 1, 15, 15],
    [0, 0, 15, 7, 15, 3, 7, 15, 3, 0, 1, 3, 0],
    [15; 13],
    [15; 13],
];
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RtcError {
    BatteryLength { actual: usize },
    InvalidNibble { index: usize },
}
impl fmt::Display for RtcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BatteryLength { actual } => write!(
                f,
                "RTC battery has {actual} bytes; expected {BATTERY_BYTES}"
            ),
            Self::InvalidNibble { index } => {
                write!(f, "RTC battery nibble {index} contains unsupported bits")
            }
        }
    }
}
impl std::error::Error for RtcError {}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RtcSnapshot {
    pub banks: [[u8; 13]; 4],
    pub selected: u8,
    pub mode: u8,
    pub test: u8,
    pub reset: u8,
    pub cycles: u64,
    pub divider_ticks: u16,
    pub clock_remainder: u64,
    pub held_second: bool,
    pub alarm_pin_high: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rtc {
    banks: [[u8; 13]; 4],
    selected: u8,
    mode: u8,
    test: u8,
    reset: u8,
    last_cycles: u64,
    clock_remainder: u64,
    divider: u16,
    held_second: bool,
}
impl Default for Rtc {
    fn default() -> Self {
        let mut banks = [[0; 13]; 4];
        // Deterministic1988-01-01 Friday; MSX year08 is relative to1980. The leap
        // counter is independent of the two year digits, as on the physical chip.
        banks[0][6] = 5;
        banks[0][7] = 1;
        banks[0][9] = 1;
        banks[0][11] = 8;
        banks[2][0] = 10;
        Self {
            banks,
            selected: 0,
            mode: 8,
            test: 0,
            reset: 0,
            last_cycles: 0,
            clock_remainder: 0,
            divider: 0,
            held_second: false,
        }
    }
}
#[derive(Debug, Clone, Copy)]
struct Calendar {
    second: u8,
    minute: u8,
    hour: u8,
    weekday: u8,
    day: u8,
    month: u8,
    year: u8,
    leap: u8,
}
fn bcd(bank: &[u8; 13], offset: usize) -> u16 {
    u16::from(bank[offset]) + 10 * u16::from(bank[offset + 1])
}
fn month_days(month: u8, leap: u8) -> u8 {
    match month {
        2 => {
            if leap == 0 {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
impl Rtc {
    pub fn banks(&self) -> &[[u8; 13]; 4] {
        &self.banks
    }
    pub fn selected(&self) -> u8 {
        self.selected
    }
    pub fn mode(&self) -> u8 {
        self.mode
    }
    pub fn select(&mut self, value: u8) {
        self.selected = value & 15;
    }
    pub fn read(&mut self, cycles: u64) -> u8 {
        self.advance_to(cycles);
        0xf0 | match self.selected {
            13 => self.mode,
            14 | 15 => 15,
            register => self.banks[usize::from(self.mode & 3)][usize::from(register)],
        }
    }
    pub fn write(&mut self, value: u8, cycles: u64) {
        self.advance_to(cycles);
        let value = value & 15;
        match self.selected {
            13 => {
                let starts = self.mode & 8 == 0 && value & 8 != 0;
                self.mode = value;
                if starts && self.held_second {
                    self.held_second = false;
                    self.advance_counters(0, 1);
                }
            }
            14 => self.test = value,
            15 => {
                self.reset = value;
                if value & 1 != 0 {
                    self.banks[1][2..9].fill(0);
                }
                if value & 2 != 0 {
                    self.divider = 0;
                    self.clock_remainder = 0;
                    self.held_second = false;
                }
            }
            register => {
                let bank = usize::from(self.mode & 3);
                self.banks[bank][usize::from(register)] =
                    value & MASKS[bank][usize::from(register)];
            }
        }
    }
    /// Reset the bus/control interface while retaining battery contents.
    pub fn reset_bus(&mut self, cycles: u64) {
        self.advance_to(cycles);
        self.selected = 0;
        self.mode = 8;
        self.test = 0;
        self.reset = 0;
    }
    pub fn snapshot(&self) -> RtcSnapshot {
        RtcSnapshot {
            banks: self.banks,
            selected: self.selected,
            mode: self.mode,
            test: self.test,
            reset: self.reset,
            cycles: self.last_cycles,
            divider_ticks: self.divider,
            clock_remainder: self.clock_remainder,
            held_second: self.held_second,
            alarm_pin_high: self.alarm_pin_high(),
        }
    }
    pub fn battery_bytes(&self) -> [u8; BATTERY_BYTES] {
        std::array::from_fn(|index| self.banks[index / 13][index % 13])
    }
    pub fn load_battery(&mut self, bytes: &[u8], cycles: u64) -> Result<(), RtcError> {
        if bytes.len() != BATTERY_BYTES {
            return Err(RtcError::BatteryLength {
                actual: bytes.len(),
            });
        }
        let mut draft = Self::default();
        for (index, &value) in bytes.iter().enumerate() {
            if value & !MASKS[index / 13][index % 13] != 0 {
                return Err(RtcError::InvalidNibble { index });
            }
            draft.banks[index / 13][index % 13] = value;
        }
        draft.last_cycles = cycles;
        *self = draft;
        Ok(())
    }
    fn calendar(&self) -> Calendar {
        let time = &self.banks[0];
        let leap = self.banks[1][11] & 3;
        let month = bcd(time, 9).clamp(1, 12) as u8;
        let hour = if self.banks[1][10] != 0 {
            (bcd(time, 4) % 24) as u8
        } else {
            ((u16::from(time[4]) + 10 * u16::from(time[5] & 1)) % 12) as u8
                + if time[5] & 2 != 0 { 12 } else { 0 }
        };
        Calendar {
            second: (bcd(time, 0) % 60) as u8,
            minute: (bcd(time, 2) % 60) as u8,
            hour,
            weekday: time[6] % 7,
            day: bcd(time, 7).clamp(1, 31) as u8,
            month,
            year: (bcd(time, 11) % 100) as u8,
            leap,
        }
    }
    fn store_calendar(&mut self, time: Calendar) {
        let hour = if self.banks[1][10] != 0 {
            time.hour
        } else {
            time.hour % 12 + if time.hour >= 12 { 20 } else { 0 }
        };
        for (offset, value) in [
            (0, time.second),
            (2, time.minute),
            (4, hour),
            (7, time.day),
            (9, time.month),
            (11, time.year),
        ] {
            self.banks[0][offset] = value % 10;
            self.banks[0][offset + 1] = value / 10;
        }
        self.banks[0][6] = time.weekday;
        self.banks[1][11] = time.leap;
    }
    pub fn advance_to(&mut self, cycles: u64) {
        if cycles <= self.last_cycles {
            return;
        }
        let delta = cycles - self.last_cycles;
        self.last_cycles = cycles;
        if self.reset & 2 != 0 {
            return;
        }
        let scaled = u128::from(self.clock_remainder) + u128::from(delta) * u128::from(RTC_TICK_HZ);
        let ticks = scaled / u128::from(CLOCK_HZ);
        self.clock_remainder = (scaled % u128::from(CLOCK_HZ)) as u64;
        if ticks == 0 {
            return;
        }
        let total = u128::from(self.divider) + ticks;
        let carries = total / u128::from(RTC_TICK_HZ);
        self.divider = (total % u128::from(RTC_TICK_HZ)) as u16;
        let seconds = if self.mode & 8 != 0 {
            carries
        } else {
            if carries > 0 {
                self.held_second = true;
            }
            0
        };
        self.advance_counters(ticks, seconds);
    }
    fn advance_counters(&mut self, ticks: u128, seconds: u128) {
        if ticks == 0 && seconds == 0 {
            return;
        }
        let mut time = self.calendar();
        let original = time;
        let second_total =
            u128::from(time.second) + if self.test & 1 != 0 { ticks } else { seconds };
        let minute_total = u128::from(time.minute)
            + if self.test & 2 != 0 {
                ticks
            } else {
                second_total / 60
            };
        let hour_total = u128::from(time.hour) + minute_total / 60;
        let days = if self.test & 4 != 0 {
            ticks
        } else {
            hour_total / 24
        };
        time.second = (second_total % 60) as u8;
        time.minute = (minute_total % 60) as u8;
        time.hour = (hour_total % 24) as u8;
        time.weekday = ((u128::from(time.weekday) + days) % 7) as u8;
        if self.test & 8 != 0 {
            // TEST years replaces annual carry with an independent16kHz input. At day
            // boundaries its leap phase repeats unless TEST days is also enabled.
            let (first, period) = if self.test & 4 != 0 {
                (1, 1)
            } else if self.test & 2 != 0 {
                (
                    1440 - u128::from(original.hour) * 60 - u128::from(original.minute),
                    1440,
                )
            } else if self.test & 1 != 0 {
                (
                    86400
                        - u128::from(original.hour) * 3600
                        - u128::from(original.minute) * 60
                        - u128::from(original.second),
                    86400,
                )
            } else {
                let remainder = (u128::from(self.divider) + u128::from(RTC_TICK_HZ)
                    - ticks % u128::from(RTC_TICK_HZ))
                    % u128::from(RTC_TICK_HZ);
                (
                    (86400
                        - u128::from(original.hour) * 3600
                        - u128::from(original.minute) * 60
                        - u128::from(original.second))
                        * u128::from(RTC_TICK_HZ)
                        - remainder,
                    86400 * u128::from(RTC_TICK_HZ),
                )
            };
            advance_test_year_days(
                &mut time,
                days,
                ((u128::from(original.leap) + first - 1) % 4) as u8,
                (period % 4) as u8,
            );
            time.year = ((u128::from(original.year) + ticks) % 100) as u8;
            time.leap = ((u128::from(original.leap) + ticks) % 4) as u8;
        } else {
            advance_days(&mut time, days);
        }
        self.store_calendar(time);
    }
    /// Comparator/pulse output is diagnostic only; MSX does not wire it to INT.
    pub fn alarm_match(&self) -> bool {
        self.banks[0][2..9] == self.banks[1][2..9]
    }
    pub fn alarm_pin_high(&self) -> bool {
        !(self.mode & 4 != 0 && self.alarm_match())
            && (self.reset & 4 != 0 || (self.divider / 512).is_multiple_of(2))
            && (self.reset & 8 != 0 || self.divider < 8192)
    }
    /// Physical ADJ pin: nearest-minute adjustment, not an invented MSX port.
    pub fn adjust_seconds(&mut self, cycles: u64) {
        self.advance_to(cycles);
        let second = self.calendar().second;
        if second >= 30 {
            let test = self.test;
            self.test = 0;
            self.advance_counters(0, u128::from(60 - second));
            self.test = test;
        } else {
            let mut time = self.calendar();
            time.second = 0;
            self.store_calendar(time);
        }
        self.divider = 0;
        self.clock_remainder = 0;
        self.held_second = false;
    }
}
fn advance_days(time: &mut Calendar, mut days: u128) {
    let cycles = days / 1461;
    time.year = ((u128::from(time.year) + cycles * 4) % 100) as u8;
    days %= 1461;
    while days > 0 {
        let remaining =
            u128::from((month_days(time.month, time.leap) + 1).saturating_sub(time.day));
        if days < remaining {
            time.day += days as u8;
            break;
        }
        days -= remaining;
        time.day = 1;
        time.month += 1;
        if time.month == 13 {
            time.month = 1;
            time.year = (time.year + 1) % 100;
            time.leap = (time.leap + 1) % 4;
        }
    }
}
/// At most1488 calendar/leap states before skipping a repeated cycle.
fn advance_test_year_days(time: &mut Calendar, mut days: u128, mut leap: u8, step: u8) {
    let mut visited = [u128::MAX; 1488];
    let mut traversed = 0;
    while days > 0 {
        let index =
            (usize::from(leap) * 12 + usize::from(time.month - 1)) * 31 + usize::from(time.day - 1);
        if visited[index] != u128::MAX {
            let period = traversed - visited[index];
            if period > 0 {
                days %= period;
                if days == 0 {
                    break;
                }
            }
            visited.fill(u128::MAX);
        }
        visited[index] = traversed;
        traversed += 1;
        time.day += 1;
        if time.day > month_days(time.month, leap) {
            time.day = 1;
            time.month = time.month % 12 + 1;
        }
        leap = (leap + step) & 3;
        days -= 1;
    }
}

mod state;
