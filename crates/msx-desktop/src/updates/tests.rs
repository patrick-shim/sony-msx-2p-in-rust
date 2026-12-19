use super::*;
use release::Platform::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;

mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

const BYTES: &[u8] = b"test installer";

fn fixture() -> Value {
    let entries = [
        "windows-x64-Setup.exe",
        "windows-arm64-Setup.exe",
        "macos-universal.pkg",
    ];
    let assets: Vec<_> = entries.into_iter().enumerate().map(|(index,suffix)| {
        let name = format!("MSX-Studio-1.10.0-{suffix}");
        json!({
            "id":index+1, "name":name, "size":BYTES.len(), "state":"uploaded",
            "browser_download_url":format!("https://github.com/patrick-shim/sony-msx-2p-in-rust/releases/download/v1.10.0/{name}"),
            "digest": format!("sha256:{:x}", Sha256::digest(BYTES))
        })
    }).collect();
    json!({"tag_name":"v1.10.0", "draft":false, "prerelease":false, "assets":assets})
}

fn select(fixture: &Value, platform: Platform) -> Result<Option<Release>, &'static str> {
    release::select(fixture.to_string().as_bytes(), platform, "1.9.0")
}

fn release() -> Release {
    select(&fixture(), WindowsX64).unwrap().unwrap()
}

#[test]
fn setup_receives_the_existing_workspace_as_one_plain_windows_path() {
    for (workspace, expected) in [
        (r"\\?\D:\게임 개발\MSX 2+", r"/DATADIR=D:\게임 개발\MSX 2+"),
        (
            r"\\?\UNC\home\projects\data",
            r"/DATADIR=\\home\projects\data",
        ),
        (r"C:\My MSX", r"/DATADIR=C:\My MSX"),
    ] {
        assert_eq!(
            installer::windows_data_argument(Path::new(workspace)).unwrap(),
            expected
        );
    }
}

#[test]
fn selects_the_exact_native_installer_by_semantic_version() {
    let json = fixture();
    for (index, platform) in [WindowsX64, WindowsArm, MacUniversal]
        .into_iter()
        .enumerate()
    {
        let release = select(&json, platform).unwrap().unwrap();
        assert_eq!(release.filename, json["assets"][index]["name"]);
        assert_eq!(release.id.get(), index as u64 + 1);
        assert_eq!(release.sha256, <[u8; 32]>::from(Sha256::digest(BYTES)));
    }
    for installed in ["1.10.0", "2.0.0"] {
        assert!(
            release::select(json.to_string().as_bytes(), WindowsArm, installed)
                .unwrap()
                .is_none()
        );
    }
    let bare = json.to_string().replace("v1.10.0", "1.10.0");
    assert!(
        release::select(bare.as_bytes(), WindowsArm, "1.9.0")
            .unwrap()
            .is_some()
    );
}

#[test]
fn rejects_drafts_prereleases_and_ambiguous_installers() {
    for (key, value) in [
        ("prerelease", json!(true)),
        ("draft", json!(true)),
        ("tag_name", json!("v1.10.0-rc.1")),
        ("tag_name", json!("v1.10.0+build")),
    ] {
        let mut candidate = fixture();
        candidate[key] = value;
        assert!(select(&candidate, WindowsX64).unwrap().is_none());
    }
    for (key, value) in [
        ("name", json!("other.exe")),
        ("id", json!(0)),
        ("id", json!("../latest")),
        ("size", json!(0)),
        ("size", json!(256 * 1024 * 1024 + 1)),
        ("state", json!("new")),
        ("digest", Value::Null),
        ("digest", json!("sha256:bad")),
        ("digest", json!(format!("sha256:{}", "z".repeat(64)))),
        (
            "browser_download_url",
            json!("https://github.com/other/owner/releases/download/v1.10.0/same.exe"),
        ),
    ] {
        let mut candidate = fixture();
        candidate["assets"][0][key] = value;
        assert!(select(&candidate, WindowsX64).is_err(), "{key}");
    }
    let mut duplicate = fixture();
    duplicate["assets"][1] = duplicate["assets"][0].clone();
    assert!(select(&duplicate, WindowsX64).is_err());
}

#[test]
fn redirects_only_reach_github_asset_hosts_over_https() {
    for url in [
        "https://release-assets.githubusercontent.com/release-assets/15/data?sig=a+b%3D",
        "https://objects.githubusercontent.com/object",
    ] {
        assert!(network::allowed_redirect(url));
    }
    for url in [
        "http://objects.githubusercontent.com/file",
        "https://release-assets.githubusercontent.com.example.org/file",
        "https://release-assets.githubusercontent.com:8080/file",
        "https://objects.githubusercontent.com@evil.example/file",
        "https://objects.githubusercontent.com/file#fragment",
        "https://objects.githubusercontent.com/path\\evil",
        "https://objects.githubusercontent.com/path\r\nbad",
        "/relative",
    ] {
        assert!(!network::allowed_redirect(url), "{url}");
    }
}

#[test]
fn failed_aborted_and_abandoned_downloads_leave_no_unsafe_installer() {
    let root = TempWorkspace::new("update-download");
    let dir = root.path();
    let before = fs::read_dir(dir).unwrap().count();
    let transfer = Transfer::default();
    for data in [
        b"short".as_slice(),
        b"test installer+extra",
        b"evil installer",
    ] {
        assert!(Installer::receive(dir, release(), data, &transfer).is_err());
        assert_eq!(fs::read_dir(dir).unwrap().count(), before);
    }
    transfer.cancelled.store(true, Ordering::Relaxed);
    assert!(Installer::receive(dir, release(), BYTES, &transfer).is_err());
    assert_eq!(fs::read_dir(dir).unwrap().count(), before);
    transfer.cancelled.store(false, Ordering::Relaxed);
    let installer = Installer::receive(dir, release(), BYTES, &transfer).unwrap();
    assert_eq!(
        transfer.received.load(Ordering::Relaxed),
        BYTES.len() as u64
    );
    drop(installer.recheck().unwrap());
    let staged = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|path| path.is_dir())
        .unwrap()
        .join(release().filename);
    fs::write(&staged, b"evil installer").unwrap();
    assert!(installer.recheck().is_err());
    drop(installer);
    assert_eq!(fs::read_dir(dir).unwrap().count(), before);
}

#[test]
fn successful_download_needs_explicit_install_and_save() {
    let root = TempWorkspace::new("update-install");
    let mut center = UpdateCenter::new(root.path(), false);
    let installer =
        Installer::receive(root.path(), release(), BYTES, &Transfer::default()).unwrap();
    center.spawn("fake", move || Ok(Completion::Downloaded(installer)));
    while center.worker.is_some() {
        thread::yield_now();
        center.poll();
    }
    assert!(!center.take_quit_request());
    center.launch_after_save();
    assert!(center.installer.is_some());
    center.install = Install::Requested;
    assert!(center.take_quit_request());
    assert!(!center.take_quit_request());
    center.cancel_install();
    center.launch_after_save();
    assert!(center.installer.is_some());
}

#[test]
fn once_per_day_opt_out_and_stale_settings_are_persistent() {
    let root = TempWorkspace::new("update-settings");
    let mut store = Store::open(root.path()).unwrap();
    let mut prefs = store.settings;
    assert!(prefs.due(100));
    assert!(prefs.background_download());
    assert!(prefs.install_on_exit);
    prefs.last_attempt = 100;
    prefs.download = true;
    store.save(prefs).unwrap();
    let stale = Store::open(root.path()).unwrap().settings;
    assert!(stale.background_download());
    assert!(!stale.due(100 + 86399));
    assert!(stale.due(100 + 86400));
    assert!(stale.due(99));
    let mut other = Store::open(root.path()).unwrap();
    prefs.automatic = false;
    store.save(prefs).unwrap();
    assert!(
        !Store::open(root.path())
            .unwrap()
            .settings
            .background_download()
    );
    assert!(other.save(stale).is_err());
    assert!(!Store::open(root.path()).unwrap().settings.due(u64::MAX));
    let path = root.path().join("local/settings/updates.json");
    fs::write(&path, b"malformed").unwrap();
    assert!(Store::open(root.path()).is_err());
    assert_eq!(fs::read(path).unwrap(), b"malformed");
}

#[test]
fn managed_setup_waits_for_the_saving_process_and_never_closes_other_sessions() {
    let mut command = std::process::Command::new("test-installer.exe");
    installer::configure_windows(&mut command, Path::new("temporary workspace"), true).unwrap();
    let args: Vec<_> = command
        .get_args()
        .map(|arg| arg.to_str().unwrap())
        .collect();
    for flag in [
        "/SILENT",
        "/NORESTART",
        "/NOCLOSEAPPLICATIONS",
        "/NORESTARTAPPLICATIONS",
    ] {
        assert!(args.contains(&flag));
    }
    assert!(args.contains(&format!("/UPDATEPID={}", std::process::id()).as_str()));
    assert!(args.iter().all(|arg| !arg.starts_with("/DATADIR")));
    let mut manual = std::process::Command::new("test-installer.exe");
    installer::configure_windows(&mut manual, Path::new("game workspace"), false).unwrap();
    assert!(!manual.get_args().any(|arg| arg == "/SILENT"));
    assert!(
        manual
            .get_args()
            .any(|arg| arg == "/DATADIR=game workspace")
    );
}

#[test]
fn automated_setup_requires_managed_install_and_fresh_consent_on_saved_quit() {
    let root = TempWorkspace::new("update-on-quit");
    let mut center = UpdateCenter::new(root.path(), false);
    center.managed = false;
    center.installer =
        Some(Installer::receive(root.path(), release(), BYTES, &Transfer::default()).unwrap());
    center.prepare_shutdown(false);
    assert!(center.install == Install::Idle);
    center.managed = true;
    assert!(!center.take_quit_request());
    center.prepare_shutdown(false);
    assert!(center.install == Install::Saving { automatic: true });
    center.cancel_install();
    assert!(center.install == Install::Idle);
    center.prepare_shutdown(true);
    assert!(center.install == Install::Idle);
    center.prepare_shutdown(false);
    let mut second = Store::open(root.path()).unwrap();
    let mut settings = second.settings;
    settings.install_on_exit = false;
    second.save(settings).unwrap();
    assert!(!center.settings_current());
    center.launch_after_save();
    assert!(center.installer.is_some());
    center.store = Some(second);
    center.prepare_shutdown(false);
    assert!(center.install == Install::Idle);
}

#[test]
fn old_settings_do_not_grant_new_unattended_install_permissions() {
    let previous: settings::Settings =
        serde_json::from_str(r#"{"automatic":true,"download":true,"last_attempt":123}"#).unwrap();
    assert!(previous.background_download());
    assert!(!previous.install_on_exit);
}
