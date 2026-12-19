//! Windows shell identity, built with the Microsoft SDK resource compiler.
//! Generated files stay in Cargo's OUT_DIR; the emulator needs no build dependency.

use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=MSX_RESOURCE_COMPILER");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    assert_eq!(
        env::var("CARGO_CFG_TARGET_ENV").as_deref(),
        Ok("msvc"),
        "Windows packaging requires a Windows MSVC target"
    );
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest.join("assets/branding/msx-studio.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    assert!(
        icon.is_file(),
        "Missing application icon: {}",
        icon.display()
    );
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let numbers: Vec<u16> = version
        .split('.')
        .map(|part| part.parse().expect("Windows version must be numeric"))
        .collect();
    assert_eq!(numbers.len(), 3, "Expected major.minor.patch version");
    let version_words = format!("{},{},{},0", numbers[0], numbers[1], numbers[2]);
    let icon_path = icon
        .to_str()
        .expect("Icon path must be Unicode")
        .replace('\\', "/");
    assert!(!icon_path.contains('"'), "Invalid icon path");
    let resource = format!(
        r#"1 ICON "{icon_path}"
1 VERSIONINFO
FILEVERSION {version_words}
PRODUCTVERSION {version_words}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "MSX Studio contributors\0"
      VALUE "FileDescription", "MSX Studio\0"
      VALUE "FileVersion", "{version}\0"
      VALUE "InternalName", "sony-msx-desktop\0"
      VALUE "OriginalFilename", "MSX Studio.exe\0"
      VALUE "ProductName", "MSX Studio\0"
      VALUE "ProductVersion", "{version}\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let source = output.join("msx-studio.rc");
    let compiled = output.join("msx-studio.res");
    // rc.exe reads UTF-16 source reliably even when the checkout has a non-ASCII path.
    let bytes: Vec<u8> = std::iter::once(0xfeff_u16)
        .chain(resource.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    fs::write(&source, bytes).expect("Write Windows resource source");
    let status = Command::new(resource_compiler())
        .arg("/nologo")
        .arg("/fo")
        .arg(&compiled)
        .arg(&source)
        .status()
        .expect("Run Microsoft rc.exe");
    assert!(status.success(), "Windows resource compilation failed");
    println!(
        "cargo:rustc-link-arg-bin=sony-msx-desktop={}",
        compiled.display()
    );
}

fn resource_compiler() -> PathBuf {
    if let Some(path) = env::var_os("MSX_RESOURCE_COMPILER") {
        let path = PathBuf::from(path);
        assert!(path.is_file(), "MSX_RESOURCE_COMPILER must point to rc.exe");
        return path;
    }
    let program_files = env::var_os("ProgramFiles(x86)")
        .expect("Install the Windows SDK, or set MSX_RESOURCE_COMPILER to rc.exe");
    let sdk = PathBuf::from(program_files).join("Windows Kits/10/bin");
    // rc.exe runs on the build host and emits architecture-independent .res.
    let compilers = match env::var("HOST").unwrap().split('-').next() {
        Some("aarch64") => ["arm64", "x64", "x86"],
        _ => ["x64", "x86", "arm64"],
    };
    let mut candidates: Vec<_> = fs::read_dir(&sdk)
        .expect("Windows SDK bin directory is missing")
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let version: Option<Vec<u32>> = entry
                .file_name()
                .to_str()?
                .split('.')
                .map(|part| part.parse().ok())
                .collect();
            let executable = compilers
                .iter()
                .map(|dir| entry.path().join(dir).join("rc.exe"))
                .find(|path| path.is_file())?;
            Some((version?, executable))
        })
        .collect();
    candidates.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    candidates
        .pop()
        .expect("Install a Windows SDK with a resource compiler for this host")
        .1
}
