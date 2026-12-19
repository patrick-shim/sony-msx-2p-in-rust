//! Structured event logging with explicit ownership and an emulated-cycle clock.
use std::io::{self, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}
impl Level {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "error" => Some(Self::Error),
            "warn" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }
}
fn json_string(value: &str) -> String {
    let mut escaped = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            control if control < ' ' => escaped.push_str(&format!("\\u{:04x}", control as u32)),
            other => escaped.push(other),
        }
    }
    escaped.push('"');
    escaped
}

pub struct EventLog<W: Write> {
    writer: W,
    maximum_level: Level,
}
impl<W: Write> EventLog<W> {
    pub fn new(writer: W, maximum_level: Level) -> Self {
        Self {
            writer,
            maximum_level,
        }
    }
    pub fn event(
        &mut self,
        level: Level,
        cycle: u64,
        event: &str,
        message: &str,
    ) -> io::Result<()> {
        if level > self.maximum_level {
            return Ok(());
        }
        writeln!(
            self.writer,
            "{{\"cycle\":{cycle},\"level\":\"{}\",\"event\":{},\"message\":{}}}",
            level.name(),
            json_string(event),
            json_string(message)
        )
    }
    pub fn finish(mut self) -> io::Result<W> {
        self.writer.flush()?;
        Ok(self.writer)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn level_filter_and_json_escaping_preserve_one_event_per_line() {
        let mut log = EventLog::new(Vec::new(), Level::Info);
        log.event(Level::Debug, 0, "hidden", "omitted").unwrap();
        log.event(Level::Info, 42, "boot", "a\"b\nc\\d\t\u{1}")
            .unwrap();
        let output = String::from_utf8(log.finish().unwrap()).unwrap();
        assert_eq!(output.lines().count(), 1);
        assert!(output.contains("\"cycle\":42"));
        assert!(output.contains("a\\\"b\\nc\\\\d\\t\\u0001"));
        assert!(!output.contains("hidden"));
    }
}
