use msx_disk_cli::{Command, compatibility::GRADIUS_INTERNAL_FM, execute};
use std::{fs, path::PathBuf};
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

fn command(source: PathBuf, destination: PathBuf) -> Command {
    Command::CompatibilityCopy {
        profile: GRADIUS_INTERNAL_FM.to_owned(),
        source,
        destination,
    }
}

#[test]
fn refused_copy_preserves_source_existing_destination_and_leaves_no_partial_file() {
    let temp = TempWorkspace::new("compatibility-refusal");
    fs::create_dir_all(temp.join("local/disks")).unwrap();
    let source = temp.join("source.dsk");
    let dest = temp.join("local/disks/new.dsk");
    fs::write(&source, b"truncated unknown image").unwrap();
    let mut output = Vec::new();
    assert_eq!(
        execute(
            command(source.clone(), dest.clone()),
            temp.path(),
            &mut output
        )
        .unwrap_err()
        .code,
        3
    );
    assert!(output.is_empty());
    assert!(!dest.exists());
    assert_eq!(fs::read(&source).unwrap(), b"truncated unknown image");
    fs::write(&dest, b"existing user disk").unwrap();
    assert_eq!(
        execute(
            command(source.clone(), dest.clone()),
            temp.path(),
            &mut output
        )
        .unwrap_err()
        .code,
        2
    );
    assert_eq!(fs::read(&dest).unwrap(), b"existing user disk");
    assert_eq!(
        execute(
            command(source.clone(), source.clone()),
            temp.path(),
            &mut output
        )
        .unwrap_err()
        .code,
        3
    );
    assert_eq!(fs::read(&source).unwrap(), b"truncated unknown image");
    assert_eq!(fs::read_dir(temp.join("local/disks")).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn compatibility_copy_rejects_an_output_parent_junction_outside_the_workspace() {
    use std::process::Command as Process;
    let temp = TempWorkspace::new("compatibility-link");
    let other = TempWorkspace::new("compatibility-other");
    fs::create_dir_all(temp.join("local/disks")).unwrap();
    let link = temp.join("local/disks/alias");
    let status=Process::new("powershell").args(["-NoProfile","-NonInteractive","-Command","New-Item -ItemType Junction -Path $env:LINK -Target $env:TARGET -ErrorAction Stop | Out-Null"])
        .env("LINK",scratch::shell_path(&link)).env("TARGET",scratch::shell_path(other.path())).status().unwrap();
    assert!(status.success());
    assert_eq!(
        link.canonicalize().unwrap(),
        other.path().canonicalize().unwrap()
    );
    let source = temp.join("source.dsk");
    fs::write(&source, b"not a game image").unwrap();
    let error = execute(
        command(source, link.join("never.dsk")),
        temp.path(),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert_eq!(error.code, 3);
    assert!(!other.join("never.dsk").exists());
    // Only remove our junction; TempWorkspace owns and cleans each real root.
    fs::remove_dir(link).unwrap();
}
