//! Parsed expansion settings. Device protocols and filesystem access stay out
//! of argument parsing, and validation completes before configuration mutates.
use sony_msx::{
    devices::cartridge::{MapperKind, trace::CartridgeTraceConfig},
    peripherals::{Cassette, JoystickState},
};
use std::{io, path::PathBuf, str::FromStr};

#[derive(Debug, Clone)]
pub struct CartridgeOptions {
    pub path: Option<PathBuf>,
    pub kind: MapperKind,
    pub sram: Option<PathBuf>,
}
impl Default for CartridgeOptions {
    fn default() -> Self {
        Self {
            path: None,
            kind: MapperKind::Normal,
            sram: None,
        }
    }
}
#[derive(Debug, Clone)]
pub struct ExpansionOptions {
    pub carts: [CartridgeOptions; 2],
    pub save_dir: Option<PathBuf>,
    pub cartridge_trace: Option<PathBuf>,
    pub cartridge_trace_config: CartridgeTraceConfig,
    pub peripheral_trace: Option<PathBuf>,
    pub peripheral_trace_capacity: usize,
    pub printer_out: Option<PathBuf>,
    pub cassette_out: Option<PathBuf>,
    pub cassette_image: Option<PathBuf>,
    pub cassette_baud: u16,
    pub cassette_wav: Option<PathBuf>,
    pub joysticks: [JoystickState; 2],
    pub rensha_speed: u8,
    pub speed_level: u8,
    pub cassette_pattern: Option<String>,
    pub cassette_period: u64,
    pub pause_until_cycle: Option<u64>,
}
impl Default for ExpansionOptions {
    fn default() -> Self {
        Self {
            carts: std::array::from_fn(|_| CartridgeOptions::default()),
            save_dir: None,
            cartridge_trace: None,
            cartridge_trace_config: CartridgeTraceConfig {
                sram: true,
                ..Default::default()
            },
            peripheral_trace: None,
            peripheral_trace_capacity: 65_536,
            printer_out: None,
            cassette_out: None,
            cassette_image: None,
            cassette_baud: 1200,
            cassette_wav: None,
            joysticks: [JoystickState::default(); 2],
            rensha_speed: 0,
            speed_level: 0,
            cassette_pattern: None,
            cassette_period: 895,
            pause_until_cycle: None,
        }
    }
}
fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
fn decimal<T: FromStr>(flag: &str, value: &str) -> io::Result<T> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid(format!(
            "{flag} requires an unsigned decimal integer"
        )));
    }
    value
        .parse()
        .map_err(|_| invalid(format!("{flag} is out of range")))
}
fn path(value: &str) -> io::Result<PathBuf> {
    if value.is_empty() {
        Err(invalid("path must not be empty"))
    } else {
        Ok(value.into())
    }
}
fn joystick(value: &str) -> io::Result<JoystickState> {
    if value.eq_ignore_ascii_case("none") {
        return Ok(JoystickState::default());
    }
    let mut state = JoystickState::default();
    let mut seen = 0;
    for name in value.split(',') {
        let (bit, pressed) = match name.trim().to_ascii_lowercase().as_str() {
            "up" => (1, &mut state.up),
            "down" => (2, &mut state.down),
            "left" => (4, &mut state.left),
            "right" => (8, &mut state.right),
            "a" => (16, &mut state.trigger_a),
            "b" => (32, &mut state.trigger_b),
            _ => {
                return Err(invalid(
                    "joystick requires comma-separated up,down,left,right,a,b or none",
                ));
            }
        };
        if seen & bit != 0 {
            return Err(invalid("joystick button was specified twice"));
        }
        seen |= bit;
        *pressed = true;
    }
    Ok(state)
}
impl ExpansionOptions {
    /// Returns false for an unknown flag, allowing the enclosing parser to
    /// diagnose it. A failed parse leaves the selected field unchanged.
    pub fn parse_value(&mut self, flag: &str, value: &str) -> io::Result<bool> {
        match flag {
            "--cart1" => self.carts[0].path = Some(path(value)?),
            "--cart2" => self.carts[1].path = Some(path(value)?),
            "--cart1-type" => {
                self.carts[0].kind = value.parse().map_err(|error| invalid(format!("{error}")))?
            }
            "--cart2-type" => {
                self.carts[1].kind = value.parse().map_err(|error| invalid(format!("{error}")))?
            }
            "--cart1-sram" => self.carts[0].sram = Some(path(value)?),
            "--cart2-sram" => self.carts[1].sram = Some(path(value)?),
            "--save-dir" => self.save_dir = Some(path(value)?),
            "--cartridge-trace" => self.cartridge_trace = Some(path(value)?),
            "--cartridge-trace-limit" => {
                self.cartridge_trace_config.max_events = decimal(flag, value)?
            }
            "--cartridge-trace-start-cycle" => {
                self.cartridge_trace_config.start_cycle = decimal(flag, value)?
            }
            "--cartridge-trace-end-cycle" => {
                self.cartridge_trace_config.end_cycle = Some(decimal(flag, value)?)
            }
            "--peripheral-trace" => self.peripheral_trace = Some(path(value)?),
            "--peripheral-trace-limit" => self.peripheral_trace_capacity = decimal(flag, value)?,
            "--printer-out" => self.printer_out = Some(path(value)?),
            "--cassette-out" => self.cassette_out = Some(path(value)?),
            "--cassette-image" => self.cassette_image = Some(path(value)?),
            "--cassette-wav" => self.cassette_wav = Some(path(value)?),
            "--cassette-baud" => {
                let baud = decimal(flag, value)?;
                if ![1200, 2400].contains(&baud) {
                    return Err(invalid("cassette baud must be 1200 or 2400"));
                }
                self.cassette_baud = baud;
            }
            "--cassette-pattern" => {
                validate_pattern(value)?;
                self.cassette_pattern = Some(value.to_owned());
            }
            "--cassette-period" => {
                let period = decimal(flag, value)?;
                if period == 0 {
                    return Err(invalid("cassette period must be positive"));
                }
                self.cassette_period = period;
            }
            "--joystick1" => self.joysticks[0] = joystick(value)?,
            "--joystick2" => self.joysticks[1] = joystick(value)?,
            "--rensha" => {
                let speed = decimal(flag, value)?;
                if speed > 100 {
                    return Err(invalid("rensha speed must be 0..100"));
                }
                self.rensha_speed = speed;
            }
            "--speed-level" => {
                let level = decimal(flag, value)?;
                if level > 7 {
                    return Err(invalid("speed level must be 0..7"));
                }
                self.speed_level = level;
            }
            "--pause-until-cycle" => self.pause_until_cycle = Some(decimal(flag, value)?),
            _ => return Ok(false),
        }
        Ok(true)
    }
    pub fn validate(&self) -> io::Result<()> {
        if ![1200, 2400].contains(&self.cassette_baud) {
            return Err(invalid("cassette baud must be 1200 or 2400"));
        }
        if self.cassette_image.is_some() && self.cassette_pattern.is_some() {
            return Err(invalid(
                "choose a cassette image or level fixture, not both",
            ));
        }
        self.cartridge_trace_config
            .validate()
            .map_err(|error| invalid(error.to_string()))?;
        if self.peripheral_trace_capacity > 1_048_576 {
            return Err(invalid("peripheral trace limit exceeds 1048576 events"));
        }
        if self.rensha_speed > 100 || self.speed_level > 7 {
            return Err(invalid("invalid Ren-Sha or speed-controller level"));
        }
        if self.cassette_period == 0 {
            return Err(invalid("cassette period must be positive"));
        }
        if let Some(pattern) = &self.cassette_pattern {
            validate_pattern(pattern)?;
        }
        for (index, cart) in self.carts.iter().enumerate() {
            if cart.path.is_none() && (cart.sram.is_some() || cart.kind != MapperKind::Normal) {
                return Err(invalid(format!(
                    "cartridge{} mapper/SRAM settings require --cart{}",
                    index + 1,
                    index + 1
                )));
            }
            if cart.sram.is_some() && cart.kind.sram_size().is_none() {
                return Err(invalid(format!(
                    "cartridge{} mapper {} has no battery SRAM",
                    index + 1,
                    cart.kind
                )));
            }
        }
        if self.cartridge_trace.is_none()
            && (self.cartridge_trace_config.start_cycle != 0
                || self.cartridge_trace_config.end_cycle.is_some())
        {
            return Err(invalid("cartridge trace window requires --cartridge-trace"));
        }
        Ok(())
    }
}
fn validate_pattern(value: &str) -> io::Result<()> {
    if value.is_empty()
        || value.len() > Cassette::MAX_LEVELS
        || !value.bytes().all(|byte| matches!(byte, b'0' | b'1'))
    {
        return Err(invalid(format!(
            "cassette pattern must contain 1..{} binary digits",
            Cassette::MAX_LEVELS
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_are_idle_and_mapper_options_are_checked_before_use() {
        let mut options = ExpansionOptions::default();
        options.validate().unwrap();
        assert_eq!(options.cassette_period, 895);
        assert_eq!(options.joysticks, [JoystickState::default(); 2]);
        assert!(!options.parse_value("--unknown", "x").unwrap());
        options.parse_value("--cart2-type", "Ascii8Sram2").unwrap();
        assert!(options.validate().is_err());
        options.parse_value("--cart2", "local/cart.rom").unwrap();
        options
            .parse_value("--cart2-sram", "local/saves/cart.sav")
            .unwrap();
        options.validate().unwrap();
    }
    #[test]
    fn parser_validates_decimal_ranges_patterns_and_atomic_joystick_changes() {
        let mut options = ExpansionOptions::default();
        options.parse_value("--joystick1", "up,left,a").unwrap();
        assert!(
            options.joysticks[0].up && options.joysticks[0].left && options.joysticks[0].trigger_a
        );
        let before = options.joysticks[0];
        for value in ["up,,a", "none,a", "up,up", "bad", ""] {
            assert!(options.parse_value("--joystick1", value).is_err());
            assert_eq!(options.joysticks[0], before);
        }
        for (flag, value) in [
            ("--rensha", "101"),
            ("--rensha", "+1"),
            ("--speed-level", "8"),
            ("--cassette-period", "0"),
            ("--cassette-pattern", "10x1"),
            ("--pause-until-cycle", "18446744073709551616"),
        ] {
            assert!(options.parse_value(flag, value).is_err());
        }
        options.parse_value("--joystick1", "none").unwrap();
        assert_eq!(options.joysticks[0], JoystickState::default());
    }
    #[test]
    fn trace_window_and_caps_fail_validation() {
        let mut options = ExpansionOptions::default();
        options
            .parse_value("--cartridge-trace", "artifacts/cart.tsv")
            .unwrap();
        options
            .parse_value("--cartridge-trace-start-cycle", "20")
            .unwrap();
        options
            .parse_value("--cartridge-trace-end-cycle", "20")
            .unwrap();
        assert!(options.validate().is_err());
        options
            .parse_value("--cartridge-trace-end-cycle", "21")
            .unwrap();
        options.validate().unwrap();
        options.peripheral_trace_capacity = 1_048_577;
        assert!(options.validate().is_err());
    }
}
