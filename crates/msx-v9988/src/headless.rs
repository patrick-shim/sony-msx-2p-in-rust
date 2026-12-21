//! Headless machine runs for capture and preview: unmodified firmware, one
//! cartridge, scripted key holds, and a callback for every sealed field.
use sony_msx::{
    devices::{
        cartridge::{MapperKind, detect_rom},
        vdp::capture::EnhancedFrame,
    },
    machine::{BiosImages, Machine},
};
use std::{path::Path, sync::Arc};

/// Hold `keys` from frame `start` up to (not including) frame `end`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyHold {
    pub start: u64,
    pub end: u64,
    pub keys: Vec<(u8, u8)>,
}

/// MSX keyboard matrix positions for the names scripts may use.
pub fn key_position(name: &str) -> Option<(u8, u8)> {
    Some(match name.to_ascii_lowercase().as_str() {
        "space" => (8, 0),
        "left" => (8, 4),
        "up" => (8, 5),
        "down" => (8, 6),
        "right" => (8, 7),
        "return" | "enter" => (7, 7),
        "esc" => (7, 2),
        "f1" => (6, 5),
        "f2" => (6, 6),
        "f3" => (6, 7),
        "f4" => (7, 0),
        "f5" => (7, 1),
        "shift" => (6, 0),
        "ctrl" => (6, 1),
        "m" => (4, 2),
        "n" => (4, 3),
        _ => return None,
    })
}

/// Parse `START-END:key+key`, e.g. `600-606:space`.
pub fn parse_hold(text: &str) -> Result<KeyHold, String> {
    let (range, keys) = text
        .split_once(':')
        .ok_or_else(|| format!("hold {text:?} must look like 600-606:space"))?;
    let (start, end) = range
        .split_once('-')
        .ok_or_else(|| format!("hold {text:?} needs a START-END frame range"))?;
    let start: u64 = start
        .parse()
        .map_err(|_| format!("bad start frame in {text:?}"))?;
    let end: u64 = end
        .parse()
        .map_err(|_| format!("bad end frame in {text:?}"))?;
    if end <= start {
        return Err(format!("hold {text:?} ends before it starts"));
    }
    let keys = keys
        .split('+')
        .map(|name| key_position(name).ok_or_else(|| format!("unknown key {name:?}")))
        .collect::<Result<_, _>>()?;
    Ok(KeyHold { start, end, keys })
}

pub fn mapper_by_name(name: &str) -> Option<MapperKind> {
    MapperKind::ALL
        .into_iter()
        .find(|kind| kind.name().eq_ignore_ascii_case(name))
}

pub struct Run<'a> {
    pub bios: &'a Path,
    pub rom: Vec<u8>,
    pub mapper: Option<MapperKind>,
    pub frames: u64,
    pub holds: Vec<KeyHold>,
}

/// Run the machine and hand every newly sealed captured field to `observe`.
pub fn run(run: Run<'_>, mut observe: impl FnMut(&Arc<EnhancedFrame>)) -> Result<(), String> {
    let images = BiosImages::load(run.bios).map_err(|e| e.to_string())?;
    let mut machine = Machine::new(images).map_err(|e| e.to_string())?;
    let mapper = match run.mapper {
        Some(kind) => kind,
        None => detect_rom(&run.rom)
            .suggested
            .ok_or("mapper not detected; pass --mapper")?,
    };
    machine
        .bus
        .load_cartridge(1, mapper, run.rom)
        .map_err(|e| e.to_string())?;
    machine.bus.vdp.set_enhanced_capture(true);
    let mut last = None;
    let mut pressed: Vec<(u8, u8)> = Vec::new();
    while machine.frames() < run.frames {
        let frame = machine.frames();
        let wanted: Vec<(u8, u8)> = run
            .holds
            .iter()
            .filter(|hold| (hold.start..hold.end).contains(&frame))
            .flat_map(|hold| hold.keys.iter().copied())
            .collect();
        if wanted != pressed {
            for &(row, column) in &pressed {
                machine.bus.keyboard.set_key(row, column, false);
            }
            for &(row, column) in &wanted {
                machine.bus.keyboard.set_key(row, column, true);
            }
            pressed = wanted;
        }
        machine.step();
        if let Some(captured) = machine.bus.vdp.enhanced_frame()
            && last != Some(captured.number)
        {
            last = Some(captured.number);
            observe(captured);
        }
    }
    Ok(())
}
