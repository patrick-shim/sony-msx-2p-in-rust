//! Preferences and path-policy fixtures are automatically cleaned OS-temp files.
use msx_desktop::preferences::{MAX_RECENTS, Preferences, PreferencesStore};
use msx_disk_storage::WritePolicy;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

#[test]
fn background_default_and_legacy_upgrade_allow_explicit_later_pause() {
    assert!(!Preferences::default().pause_on_focus_loss);
    let legacy = Preferences::decode(
        b"SONY_MSX_DESKTOP_PREFERENCES_V1\npause_on_focus_loss=true\nvolume=0.375\n",
    )
    .unwrap();
    assert!(!legacy.pause_on_focus_loss);
    assert_eq!(legacy.volume, 0.375);
    let opted_in = Preferences {
        pause_on_focus_loss: true,
        ..legacy
    };
    assert!(
        Preferences::decode(&opted_in.encode().unwrap())
            .unwrap()
            .pause_on_focus_loss
    );
}

#[test]
fn floppy_turbo_is_opt_in_and_roundtrips_strictly() {
    assert!(!Preferences::default().fdd_turbo);
    let prefs = Preferences {
        fdd_turbo: true,
        ..Preferences::default()
    };
    assert!(
        Preferences::decode(&prefs.encode().unwrap())
            .unwrap()
            .fdd_turbo
    );
    assert!(Preferences::decode(b"SONY_MSX_DESKTOP_PREFERENCES_V2\nfdd_turbo=fast\n").is_err());
}

#[test]
fn legacy_preferences_get_calibrated_boost_and_invalid_boost_is_rejected() {
    let old = b"SONY_MSX_DESKTOP_PREFERENCES_V1\nvolume=0.7\nmute=false\n";
    let prefs = Preferences::decode(old).unwrap();
    assert_eq!(prefs.boost_db, 18.0);
    let encoded = Preferences {
        boost_db: 12.0,
        ..prefs
    }
    .encode()
    .unwrap();
    assert_eq!(Preferences::decode(&encoded).unwrap().boost_db, 12.0);
    for value in ["NaN", "inf", "-1", "31"] {
        assert!(
            Preferences::decode(
                format!("SONY_MSX_DESKTOP_PREFERENCES_V1\nboost_db={value}\n").as_bytes()
            )
            .is_err()
        );
    }
}

#[test]
fn memory_presets_roundtrip_and_legacy_files_remain_stock_memory() {
    assert_eq!(
        Preferences::decode(b"SONY_MSX_DESKTOP_PREFERENCES_V1\n")
            .unwrap()
            .ram_bytes,
        65536
    );
    for ram_bytes in [65536, 131072, 262144, 524288] {
        let prefs = Preferences {
            ram_bytes,
            ..Preferences::default()
        };
        assert_eq!(
            Preferences::decode(&prefs.encode().unwrap())
                .unwrap()
                .ram_bytes,
            ram_bytes
        );
    }
    for bytes in [0, 512, 1048576] {
        assert!(
            Preferences::decode(
                format!("SONY_MSX_DESKTOP_PREFERENCES_V1\nram_bytes={bytes}\n").as_bytes()
            )
            .is_err()
        );
    }
}

struct Fixture {
    _scratch: TempWorkspace,
    workspace: PathBuf,
    protected: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let scratch = TempWorkspace::new("preferences");
        let root = scratch.path();
        let workspace = root.join("workspace");
        let protected = root.join("protected-reference");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&protected).unwrap();
        Self {
            workspace,
            protected,
            _scratch: scratch,
        }
    }
    fn path(&self) -> PathBuf {
        self.workspace
            .join("local/settings/desktop-preferences.txt")
    }
    fn write(&self, bytes: &[u8]) {
        let path = self.path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}
fn custom() -> Preferences {
    let mut prefs = Preferences {
        volume: 0.375,
        mute: true,
        integer_scale: false,
        scanlines: true,
        pause_on_focus_loss: false,
        show_inspector: true,
        bios_dir: PathBuf::from("D:/게임개발/BIOS % = \\ 日本語"),
        ..Default::default()
    };
    prefs.remember(PathBuf::from("D:/자료/ロム%20=파일.rom"));
    prefs.remember(PathBuf::from("D:/newline\nreturn\rtab\t.rom"));
    prefs
}

#[test]
fn versioned_codec_roundtrips_unicode_and_escaped_delimiters() {
    let prefs = custom();
    let bytes = prefs.encode().unwrap();
    assert!(std::str::from_utf8(&bytes).unwrap().contains("%25"));
    assert!(std::str::from_utf8(&bytes).unwrap().contains("%0A"));
    assert_eq!(Preferences::decode(&bytes).unwrap(), prefs);
    assert_eq!(
        Preferences::decode(&prefs.encode().unwrap())
            .unwrap()
            .encode()
            .unwrap(),
        bytes
    );
}

#[test]
fn keyboard_capture_is_a_session_action_and_is_never_restored() {
    let prefs = Preferences {
        keyboard_capture: true,
        ..Default::default()
    };
    let bytes = prefs.encode().unwrap();
    assert!(
        !String::from_utf8(bytes.clone())
            .unwrap()
            .contains("keyboard_capture")
    );
    assert!(!Preferences::decode(&bytes).unwrap().keyboard_capture);
    let mut legacy = bytes;
    legacy.extend_from_slice(b"keyboard_capture=true\n");
    assert!(!Preferences::decode(&legacy).unwrap().keyboard_capture);
}

#[test]
fn codec_rejects_nonfinite_volume_duplicate_keys_unknown_versions_and_bad_paths() {
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.1, 1.1] {
        assert!(
            Preferences {
                volume: value,
                ..Default::default()
            }
            .encode()
            .is_err()
        );
    }
    let head = "SONY_MSX_DESKTOP_PREFERENCES_V1\n";
    for tail in [
        "volume=NaN\n",
        "volume=inf\n",
        "volume=2\n",
        "mute=yes\n",
        "mute=true\nmute=false\n",
        "unknown=true\n",
        "broken-line\n",
        "bios_dir=%\n",
        "bios_dir=%FQ\n",
        "bios_dir=%FF\n",
        "bios_dir=%00\n",
        "bios_dir=\n",
    ] {
        assert!(
            Preferences::decode(format!("{head}{tail}").as_bytes()).is_err(),
            "{tail:?}"
        );
    }
    assert!(Preferences::decode(b"SONY_MSX_DESKTOP_PREFERENCES_V4\n").is_err());
    assert!(Preferences::decode(&[0xff]).is_err());
}

#[test]
fn recent_paths_are_deduplicated_and_bounded_without_growing_the_settings_file() {
    let mut prefs = Preferences::default();
    for index in 0..50 {
        prefs.remember(format!("roms/{index}.rom"));
    }
    assert_eq!(prefs.recents.len(), MAX_RECENTS);
    assert_eq!(prefs.recents[0], Path::new("roms/49.rom"));
    prefs.remember("roms/45.rom");
    assert_eq!(prefs.recents[0], Path::new("roms/45.rom"));
    assert_eq!(
        prefs
            .recents
            .iter()
            .filter(|path| **path == Path::new("roms/45.rom"))
            .count(),
        1
    );
    prefs.recents.push("extra.rom".into());
    assert!(prefs.encode().is_err());
    let text = format!(
        "SONY_MSX_DESKTOP_PREFERENCES_V1\n{}",
        (0..MAX_RECENTS + 1)
            .map(|index| format!("recent={index}.rom\n"))
            .collect::<String>()
    );
    assert!(Preferences::decode(text.as_bytes()).is_err());
}

#[test]
fn opening_missing_preferences_uses_defaults_without_creating_any_directories() {
    let f = Fixture::new();
    let (store, prefs) = PreferencesStore::open(&f.workspace).unwrap();
    assert_eq!(prefs, Preferences::default());
    assert!(store.warning().is_none());
    assert_eq!(
        store.path(),
        WritePolicy::settings(&f.workspace)
            .unwrap()
            .validate(&f.path())
            .unwrap()
    );
    assert!(!f.workspace.join("local").exists());
}

#[test]
fn explicit_save_publishes_and_reopens_the_complete_preferences() {
    let f = Fixture::new();
    let (mut store, _) = PreferencesStore::open(&f.workspace).unwrap();
    let prefs = custom();
    assert!(store.save(&prefs).unwrap());
    assert!(!store.save(&prefs).unwrap());
    let (reopened, loaded) = PreferencesStore::open(&f.workspace).unwrap();
    assert!(reopened.warning().is_none());
    assert_eq!(loaded, prefs);
    assert_eq!(fs::read(f.path()).unwrap(), prefs.encode().unwrap());
    assert!(
        fs::read_dir(f.path().parent().unwrap())
            .unwrap()
            .all(|entry| entry.unwrap().file_name() == "desktop-preferences.txt")
    );
}

#[test]
fn malformed_existing_preferences_warn_and_cannot_be_automatically_overwritten() {
    let f = Fixture::new();
    let original = b"volume=oops\nnot our settings";
    f.write(original);
    let (mut store, prefs) = PreferencesStore::open(&f.workspace).unwrap();
    assert_eq!(prefs, Preferences::default());
    assert!(
        store
            .warning()
            .unwrap()
            .contains("original file is preserved")
    );
    assert!(store.save(&custom()).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), original);
}

#[test]
fn oversized_existing_preferences_warn_without_loading_unbounded_data_or_replacing_it() {
    let f = Fixture::new();
    let original = vec![b'X'; 256 * 1024 + 10];
    f.write(&original);
    let (mut store, _) = PreferencesStore::open(&f.workspace).unwrap();
    assert!(store.warning().is_some());
    assert!(store.save(&custom()).is_err());
    assert_eq!(fs::metadata(f.path()).unwrap().len(), original.len() as u64);
}

#[test]
fn concurrent_first_save_never_overwrites_another_session() {
    let f = Fixture::new();
    let (mut first, _) = PreferencesStore::open(&f.workspace).unwrap();
    let (mut second, _) = PreferencesStore::open(&f.workspace).unwrap();
    first.save(&custom()).unwrap();
    assert_eq!(
        second.save(&Preferences::default()).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(f.path()).unwrap(), custom().encode().unwrap());
}

#[test]
fn failed_conflict_save_preserves_the_baseline_for_retry_even_when_local_values_are_unchanged() {
    let f = Fixture::new();
    let original = Preferences::default();
    f.write(&original.encode().unwrap());
    let (mut store, _) = PreferencesStore::open(&f.workspace).unwrap();
    let external = Preferences {
        volume: 0.1,
        ..Default::default()
    };
    f.write(&external.encode().unwrap());
    assert!(store.save(&original).is_err());
    assert!(store.save(&custom()).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), external.encode().unwrap());
    f.write(&original.encode().unwrap());
    assert!(store.save(&custom()).unwrap());
    assert_eq!(fs::read(f.path()).unwrap(), custom().encode().unwrap());
}

#[test]
fn settings_policy_does_not_expand_disk_battery_or_reference_write_roots() {
    let f = Fixture::new();
    let settings = WritePolicy::settings(&f.workspace).unwrap();
    let disk = WritePolicy::new(&f.workspace).unwrap();
    let battery = WritePolicy::battery(&f.workspace).unwrap();
    assert!(
        settings
            .validate(Path::new("local/settings/state.txt"))
            .is_ok()
    );
    for policy in [&disk, &battery] {
        assert!(
            policy
                .validate(Path::new("local/settings/state.txt"))
                .is_err()
        );
    }
    for path in [
        "local/disks/a.txt",
        "local/saves/a.txt",
        "local/bios/a.txt",
        "../a.txt",
        "local/settings/a.txt:stream",
    ] {
        assert!(settings.validate(Path::new(path)).is_err(), "{path}");
    }
}

#[test]
fn replacing_a_settings_hard_link_preserves_the_owned_protected_reference() {
    let f = Fixture::new();
    let source = f.protected.join("protected.txt");
    let original = Preferences::default().encode().unwrap();
    fs::write(&source, &original).unwrap();
    fs::create_dir_all(f.path().parent().unwrap()).unwrap();
    fs::hard_link(&source, f.path()).unwrap();
    let (mut store, _) = PreferencesStore::open(&f.workspace).unwrap();
    store.save(&custom()).unwrap();
    assert_eq!(fs::read(source).unwrap(), original);
    assert_eq!(fs::read(f.path()).unwrap(), custom().encode().unwrap());
}

#[cfg(windows)]
fn directory_link(link: &Path, target: &Path) {
    let output=std::process::Command::new("powershell.exe").args(["-NoLogo","-NoProfile","-NonInteractive","-Command",
        "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:MSX_PREF_LINK -Target $env:MSX_PREF_TARGET | Out-Null"])
        .env("MSX_PREF_LINK",scratch::shell_path(link)).env("MSX_PREF_TARGET",scratch::shell_path(target)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
#[cfg(unix)]
fn directory_link(link: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn a_settings_directory_junction_cannot_redirect_loading_or_saving_outside_the_workspace() {
    let f = Fixture::new();
    let original = Preferences::default().encode().unwrap();
    fs::write(f.protected.join("desktop-preferences.txt"), &original).unwrap();
    fs::create_dir_all(f.workspace.join("local")).unwrap();
    let link = f.workspace.join("local/settings");
    directory_link(&link, &f.protected);
    assert_eq!(
        link.canonicalize().unwrap(),
        f.protected.canonicalize().unwrap()
    );
    assert_eq!(
        fs::read(link.join("desktop-preferences.txt")).unwrap(),
        original
    );
    assert!(PreferencesStore::open(&f.workspace).is_err());
    assert_eq!(
        fs::read(f.protected.join("desktop-preferences.txt")).unwrap(),
        original
    );
}

#[cfg(windows)]
#[test]
fn read_only_destination_failure_preserves_original_and_baseline_until_retry() {
    let f = Fixture::new();
    let original = Preferences::default().encode().unwrap();
    f.write(&original);
    let (mut store, _) = PreferencesStore::open(&f.workspace).unwrap();
    let permissions = fs::metadata(f.path()).unwrap().permissions();
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(f.path(), readonly).unwrap();
    assert!(store.save(&custom()).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), original);
    fs::set_permissions(f.path(), permissions).unwrap();
    assert!(store.save(&custom()).unwrap());
    assert_eq!(fs::read(f.path()).unwrap(), custom().encode().unwrap());
}

#[test]
fn gpu_scaling_migrates_previous_preferences_and_preserves_an_explicit_choice() {
    let mut prefs=Preferences::decode(b"SONY_MSX_DESKTOP_PREFERENCES_V2\ninteger_scale=true\npause_on_focus_loss=true\nvolume=0.25\n").unwrap();
    assert!(!prefs.smooth_scaling && prefs.integer_scale && prefs.pause_on_focus_loss);
    assert_eq!(prefs.volume, 0.25);
    prefs.smooth_scaling = true;
    assert_eq!(
        Preferences::decode(&prefs.encode().unwrap()).unwrap(),
        prefs
    );
    assert!(
        Preferences::decode(b"SONY_MSX_DESKTOP_PREFERENCES_V3\nsmooth_scaling=fast\n").is_err()
    );
}
