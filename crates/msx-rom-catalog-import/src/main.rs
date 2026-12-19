//! Maintainer-only, offline regeneration. XML inputs must match reviewed pins.
use msx_rom_catalog_import::generate;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

fn read_bounded(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(io::Error::other("XML exceeds 4 MiB limit"));
    }
    Ok(bytes)
}

fn run() -> io::Result<()> {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if arguments.len() != 3
        || !["--check", "--write"]
            .iter()
            .any(|flag| arguments[0] == *flag)
    {
        return Err(io::Error::other(
            "usage: msx-rom-catalog-import --check|--write MSX1_CART.XML MSX2_CART.XML",
        ));
    }
    let generated = generate(
        &read_bounded(Path::new(&arguments[1]))?,
        &read_bounded(Path::new(&arguments[2]))?,
    )
    .map_err(io::Error::other)?;
    // Fixed in this checkout: arbitrary output paths and reference-tree writes
    // are deliberately not part of this tool's interface.
    let directory =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../src/devices/cartridge/data");
    let files = [
        ("mame-msx.bin", generated.records.as_slice()),
        ("mame-msx.strings", generated.strings.as_slice()),
        ("mame-msx.provenance", generated.manifest.as_bytes()),
    ];
    if arguments[0] == "--check" {
        for (name, expected) in files {
            if fs::read(directory.join(name))? != expected {
                return Err(io::Error::other(format!(
                    "generated catalog differs: {name}"
                )));
            }
        }
    } else {
        fs::create_dir_all(&directory)?;
        if files.iter().any(|(name, _)| directory.join(name).exists()) {
            return Err(io::Error::other(
                "refusing to overwrite generated files; use --check or review/remove the three old outputs before regeneration",
            ));
        }
        for (name, bytes) in files {
            let mut file = File::options()
                .write(true)
                .create_new(true)
                .open(directory.join(name))?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
    }
    writeln!(
        io::stdout().lock(),
        "catalog: {} entries, {} supported, {} explicitly unsupported; {}",
        generated.entries,
        generated.supported,
        generated.unsupported,
        arguments[0].to_string_lossy()
    )
}

fn main() {
    if let Err(error) = run() {
        eprintln!("catalog import: {error}");
        std::process::exit(1);
    }
}
