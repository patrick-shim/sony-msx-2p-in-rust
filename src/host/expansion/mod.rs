//! Host composition and persistence for external and battery-backed devices.
mod options;
mod peripherals;
mod stores;
pub use options::ExpansionOptions;
pub use peripherals::write_outputs;
pub use stores::StoreSession;

use sony_msx::{
    devices::cartridge::{Cartridge, MapperKind},
    machine::Machine,
};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

fn rom(path: &Path, kind: MapperKind, legacy: bool) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    if size > kind.max_rom_size() as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cartridge exceeds the selected mapper's ROM limit",
        )
        .into());
    }
    kind.validate_size(size as usize)?;
    if legacy && (!(32768..=524288).contains(&size) || !size.is_power_of_two()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "--scc-rom requires a power-of-two 32..512 KiB ROM",
        )
        .into());
    }
    let mut bytes = Vec::new();
    file.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(io::Error::other("ROM size changed while loading").into());
    }
    Ok(bytes)
}

pub fn configure(
    machine: &mut Machine,
    options: &ExpansionOptions,
    legacy_scc: Option<&Path>,
) -> Result<StoreSession, Box<dyn std::error::Error>> {
    options.validate()?;
    if legacy_scc.is_some() && options.carts[0].path.is_some() {
        return Err(io::Error::other("--scc-rom conflicts with --cart1").into());
    }
    peripherals::configure(machine, options)?;
    let mut stores = StoreSession::new()?;
    for slot in 1..=2u8 {
        let cart = &options.carts[usize::from(slot - 1)];
        let legacy = slot == 1 && legacy_scc.is_some();
        let path = if legacy {
            legacy_scc
        } else {
            cart.path.as_deref()
        };
        let Some(path) = path else {
            continue;
        };
        let kind = if legacy {
            MapperKind::KonamiScc
        } else {
            cart.kind
        };
        let mut candidate = Cartridge::new(kind, rom(path, kind, legacy)?)?;
        if options.cartridge_trace.is_some() {
            candidate.set_trace(Some(options.cartridge_trace_config))?;
        }
        stores.bind_cartridge(
            slot,
            &mut candidate,
            options.save_dir.as_deref(),
            cart.sram.as_deref(),
        )?;
        machine.bus.insert_cartridge(slot, candidate)?;
    }
    if let Some(directory) = &options.save_dir {
        stores.bind_machine(machine, directory)?;
    }
    Ok(stores)
}
