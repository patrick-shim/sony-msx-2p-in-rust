//! Unmodified Sony BIOS/BASIC acceptance through real keyboard/port execution.
use sony_msx::{
    audio::{
        capture::CaptureConfig,
        clock::MASTER_CLOCK_HZ,
        trace::{AudioTraceConfig, Chip, Event},
    },
    devices::vdp::CYCLES_PER_FRAME,
    input,
    machine::{BiosImages, Machine},
};
use std::path::Path;

fn cycles(machine: &mut Machine, count: u64) {
    let end = machine.cycles() + count;
    while machine.cycles() < end {
        machine.step();
    }
}
fn boot() -> Machine {
    let bios = BiosImages::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("local/bios"))
        .expect("run tools/import-reference.ps1 to provide the local Sony BIOS assets");
    let mut machine = Machine::new(bios).unwrap();
    for _ in 0..1800 {
        cycles(&mut machine, CYCLES_PER_FRAME);
        let screen = machine.bus.vdp.text_screen();
        if screen.contains("MSX BASIC version 3.0")
            && screen.lines().any(|line| line.trim() == "Ok")
        {
            return machine;
        }
    }
    panic!(
        "Sony BIOS failed to reach BASIC: {}",
        machine.bus.vdp.text_screen()
    );
}
fn type_line(machine: &mut Machine, text: &str) {
    for key in input::encode(text).unwrap() {
        key.set(&mut machine.bus.keyboard, true);
        cycles(machine, 3 * CYCLES_PER_FRAME);
        key.set(&mut machine.bus.keyboard, false);
        cycles(machine, 3 * CYCLES_PER_FRAME);
        if key.is_enter() {
            cycles(machine, 30 * CYCLES_PER_FRAME);
        }
    }
    let screen = machine.bus.vdp.text_screen();
    assert!(!screen.to_ascii_lowercase().contains("error"), "{screen}");
}

#[test]
fn native_basic_sound_produces_the_hardware_divider_tone_in_exactly_one_second_of_pcm() {
    let mut machine = boot();
    type_line(&mut machine, "SOUND 0,254:SOUND 1,0:SOUND 7,62:SOUND 8,15");
    assert_eq!(machine.bus.audio.psg().registers()[0], 254);
    assert_eq!(machine.bus.audio.psg().registers()[8], 15);
    let start = machine.cycles();
    machine
        .bus
        .audio
        .configure_capture(Some(CaptureConfig {
            start_cycle: start,
            end_cycle: Some(start + u64::from(MASTER_CLOCK_HZ)),
            max_samples: 48_001,
        }))
        .unwrap();
    cycles(&mut machine, u64::from(MASTER_CLOCK_HZ));
    let capture = machine.bus.audio.capture().unwrap();
    assert_eq!(capture.samples().len(), 48_000);
    assert_eq!(capture.dropped(), 0);
    let edges = capture
        .samples()
        .windows(2)
        .filter(|pair| pair[0] <= 0 && pair[1] > 0)
        .count() as u64;
    // f = CPU/(32*TP); count over exactly one second, +/- two edge phases.
    assert!(
        edges.abs_diff(u64::from(MASTER_CLOCK_HZ) / (32 * 254)) <= 2,
        "rising edges={edges}"
    );
    assert!(capture.samples().iter().copied().min().unwrap() < -500);
    assert!(capture.samples().iter().copied().max().unwrap() > 500);
    assert_eq!(machine.bus.audio.snapshot().clipped_frames, 0);
}

#[test]
fn native_msx_music_rom_keys_the_ym2413_and_generates_pcm_from_play_mode_two() {
    let mut machine = boot();
    type_line(&mut machine, "CALL MUSIC(0,0,1)");
    machine
        .bus
        .audio
        .configure_capture(Some(CaptureConfig {
            start_cycle: machine.cycles(),
            end_cycle: None,
            max_samples: 600_000,
        }))
        .unwrap();
    machine
        .bus
        .audio
        .set_trace(Some(AudioTraceConfig {
            max_events: 10_000,
            ..Default::default()
        }))
        .unwrap();
    type_line(&mut machine, "PLAY #2,\"T120V15O4L4CDEFGABO5C\"");
    cycles(&mut machine, 300 * CYCLES_PER_FRAME);
    let trace = machine.bus.audio.trace().unwrap();
    assert!(trace.events().iter().any(|entry| matches!(entry.event,Event::Write { chip:Chip::Ym2413,register:0x20..=0x28,value } if value & 0x10 != 0)),"ROM never keyed the FM hardware");
    assert_eq!(trace.dropped(), 0);
    let pcm = machine.bus.audio.capture().unwrap();
    assert_eq!(pcm.dropped(), 0);
    assert!(
        pcm.samples().iter().filter(|&&value| value != 0).count() > 20_000,
        "PLAY did not synthesize a substantial FM waveform"
    );
    assert!(pcm.samples().iter().copied().max().unwrap() > 100);
    assert!(pcm.samples().iter().copied().min().unwrap() < -100);
    assert_eq!(machine.bus.audio.snapshot().clipped_frames, 0);
}
