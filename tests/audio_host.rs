//! Real binary output/delivery regressions, separate from synthesis contracts.
#[path = "support/temp_workspace.rs"]
mod scratch;
use scratch::TempWorkspace;
use std::{path::Path, process::Command};

fn fixture() -> TempWorkspace {
    TempWorkspace::in_artifacts(Path::new(env!("CARGO_MANIFEST_DIR")), "audio-host")
}

#[test]
fn boot_failure_still_delivers_bounded_wav_and_audio_trace() {
    let directory = fixture();
    let wav = directory.join("short.wav");
    let trace = directory.join("short.tsv");
    let result = Command::new(env!("CARGO_BIN_EXE_sony-msx"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["boot", "--frames", "1", "--audio-wav"])
        .arg(&wav)
        .args(["--audio-limit", "17", "--audio-trace"])
        .arg(&trace)
        .args(["--audio-trace-samples", "--audio-trace-limit", "3"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("boot target"));
    let bytes = std::fs::read(wav).unwrap();
    assert_eq!(bytes.len(), 44 + 17 * 2);
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[22..24], &[1, 0]);
    assert_eq!(
        u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
        48_000
    );
    let trace = std::fs::read_to_string(trace).unwrap();
    assert_eq!(
        trace
            .lines()
            .filter(|line| line.starts_with("0\t") || line.contains("\tFrame"))
            .count(),
        3
    );
    assert!(trace.contains("# recorded=3 dropped="));
    assert!(String::from_utf8_lossy(&result.stderr).contains("dropped="));
}

#[test]
fn native_psg_wav_is_byte_identical_in_separate_processes_with_tracing_toggled() {
    let directory = fixture();
    let mut outputs = Vec::new();
    for traced in [false, true] {
        let wav = directory.join(if traced { "traced.wav" } else { "plain.wav" });
        let mut command = Command::new(env!("CARGO_BIN_EXE_sony-msx"));
        command
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "boot",
                "--type",
                "SOUND 0,254:SOUND 1,0:SOUND 7,62:SOUND 8,15",
                "--settle-frames",
                "300",
                "--audio-start-cycle",
                "60000000",
                "--audio-end-cycle",
                "85000000",
                "--audio-limit",
                "400000",
                "--audio-wav",
            ])
            .arg(&wav);
        if traced {
            command
                .arg("--audio-trace")
                .arg(directory.join("events.tsv"))
                .args(["--audio-trace-samples", "--audio-trace-limit", "19"]);
        }
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        outputs.push(std::fs::read(wav).unwrap());
    }
    assert_eq!(outputs[0], outputs[1]);
    assert!(
        outputs[0][44..].iter().filter(|&&byte| byte != 0).count() > 50_000,
        "capture must contain a substantial tone"
    );
}

#[test]
fn invalid_audio_options_fail_before_boot_and_outputs_cannot_target_source_files() {
    for args in [
        &["boot", "--audio-rate", "0"][..],
        &["boot", "--audio-rate", "192001"],
        &["boot", "--audio-limit", "64000001"],
        &["boot", "--audio-start-cycle", "2", "--audio-end-cycle", "1"],
        &["boot", "--audio-trace-samples"],
        &["boot", "--audio-trace-reads"],
        &["boot", "--audio-trace-limit", "1000001"],
        &["boot", "--audio-wav", "Cargo.toml"],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_sony-msx"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(args)
            .output()
            .unwrap();
        assert!(!result.status.success(), "{args:?}");
        assert!(
            !String::from_utf8_lossy(&result.stderr).contains("boot: Sony"),
            "{args:?}"
        );
    }
}
