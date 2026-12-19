//! Bounded ordinary-switch input scripts for opt-in genuine-game regressions.
//! Diagnostics/checkpoints are allowed only below an explicitly owned OS-temp
//! folder. No command can patch guest RAM, registers, ROM or battery bytes.
use sony_msx::{
    diagnostics::{digest::sha256_hex, image::write_png},
    machine::Machine,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn frames(machine: &mut Machine, count: u64) {
    let target = machine
        .frames()
        .checked_add(count)
        .expect("frame budget overflow");
    assert!(target <= 500_000, "bounded per-game frame budget exceeded");
    while machine.frames() < target {
        machine.step();
    }
}
fn switch(name: &str) -> (u8, u8) {
    match name {
        "space" => (8, 0),
        "shift" => (6, 0),
        "graph" => (6, 2),
        "ctrl" => (6, 1),
        "up" => (8, 5),
        "down" => (8, 6),
        "left" => (8, 4),
        "right" => (8, 7),
        "return" => (7, 7),
        "escape" => (7, 2),
        "stop" => (7, 4),
        "f1" => (6, 5),
        "f2" => (6, 6),
        "f3" => (6, 7),
        "f4" => (7, 0),
        "f5" => (7, 1),
        "0" => (0, 0),
        "1" => (0, 1),
        "2" => (0, 2),
        "3" => (0, 3),
        "4" => (0, 4),
        "5" => (0, 5),
        "6" => (0, 6),
        "7" => (0, 7),
        "8" => (1, 0),
        "9" => (1, 1),
        _ => panic!("unknown physical key in game input script: {name}"),
    }
}
pub fn hold(machine: &mut Machine, keys: &str, count: u64) {
    let keys: Vec<_> = keys.split('+').map(switch).collect();
    assert!(keys.len() <= 8);
    for &(row, column) in &keys {
        machine.bus.keyboard.set_key(row, column, true);
    }
    frames(machine, count);
    for &(row, column) in &keys {
        machine.bus.keyboard.set_key(row, column, false);
    }
    frames(machine, 8);
}
pub fn owned_output() -> Option<PathBuf> {
    let root = std::env::var_os("MSX_ACCEPTANCE_OUTPUT").map(PathBuf::from)?;
    let root = root.canonicalize().expect("existing owned review output");
    assert!(root.starts_with(std::env::temp_dir().canonicalize().unwrap()));
    assert!(root.join("OWNER.txt").is_file());
    Some(root)
}
fn name(value: &str) -> &str {
    assert!(
        !value.is_empty()
            && value.len() <= 80
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    value
}
pub fn capture(machine: &Machine, label: &str) {
    if let Some(root) = owned_output() {
        let frame = machine
            .bus
            .vdp
            .completed_frame()
            .expect("game must render a completed frame");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(format!("{}.png", name(label))))
            .unwrap();
        write_png(&mut file, frame.width, frame.height, &frame.pixels).unwrap();
        let sram = machine.bus.cartridge(2).and_then(|c| c.sram());
        eprintln!(
            "{label}: frame={} pc={:04x} picture={} disk={:?} sram={:?}",
            machine.frames(),
            machine.cpu.regs.pc,
            sha256_hex(&frame.pixels),
            machine.bus.fdc.snapshot(),
            sram.map(|s| s.snapshot())
        );
    }
}
pub fn checkpoint(machine: &Machine, label: &str) {
    if let Some(root) = owned_output() {
        let bytes = machine
            .save_state()
            .expect("capture complete game checkpoint");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(format!("{}.msxstate", name(label))))
            .unwrap();
        std::io::Write::write_all(&mut file, &bytes).unwrap();
    }
}
pub fn script(machine: &mut Machine, path: &Path) {
    let text = fs::read_to_string(path).expect("read explicit game-input script");
    assert!(text.len() <= 64 * 1024, "input script is bounded");
    let mut commands = 0;
    for line in text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        commands += 1;
        assert!(commands <= 4096);
        let parts: Vec<_> = line.split_ascii_whitespace().collect();
        match parts.as_slice() {
            ["joy", keys] => {
                let mut state = sony_msx::peripherals::JoystickState::default();
                for key in keys.split('+') {
                    match key {
                        "up" => state.up = true,
                        "down" => state.down = true,
                        "left" => state.left = true,
                        "right" => state.right = true,
                        "a" => state.trigger_a = true,
                        "b" => state.trigger_b = true,
                        "off" => {}
                        _ => panic!("unknown joystick switch: {key}"),
                    }
                }
                assert!(
                    machine
                        .bus
                        .peripherals
                        .set_joystick(0, state, machine.cycles())
                );
            }
            ["press", keys] => {
                for key in keys.split('+') {
                    let (row, column) = switch(key);
                    machine.bus.keyboard.set_key(row, column, true);
                }
            }
            ["release", "all"] => machine.bus.keyboard.release_all(),
            ["release", keys] => {
                for key in keys.split('+') {
                    let (row, column) = switch(key);
                    machine.bus.keyboard.set_key(row, column, false);
                }
            }
            ["wait", count] => frames(machine, count.parse().unwrap()),
            ["hold", keys, count] => hold(machine, keys, count.parse().unwrap()),
            ["capture", label] => capture(machine, label),
            ["checkpoint", label] => checkpoint(machine, label),
            ["ram", label] => {
                if let Some(root) = owned_output() {
                    let mut file = fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(root.join(format!("{}.ram", name(label))))
                        .unwrap();
                    std::io::Write::write_all(&mut file, &machine.bus.ram.segments).unwrap();
                    std::io::Write::write_all(&mut file, machine.bus.ram.bytes()).unwrap();
                }
            }
            _ => panic!("invalid game-input command: {line}"),
        }
    }
}
pub fn restore(machine: &mut Machine, path: &Path) -> io::Result<()> {
    let canonical = path.canonicalize()?;
    if !canonical.starts_with(std::env::temp_dir().canonicalize()?) {
        return Err(io::Error::other(
            "review checkpoint must be an OS-temp copy",
        ));
    }
    let bytes = fs::read(canonical)?;
    machine.restore_state(&bytes).map_err(io::Error::other)
}
