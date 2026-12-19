//! Worker-side tape files. Decoding finishes before live transport replacement;
//! recording output uses the existing battery/no-overwrite host boundary.
use msx_cassette_image::{Baud, MAX_INPUT_BYTES, TapeImage};
use msx_disk_storage::WritePolicy;
use sony_msx::machine::Machine;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct TapeSnapshot {
    pub path: Option<PathBuf>,
    pub position_cycles: u64,
    pub duration_cycles: u64,
    pub motor_on: bool,
    pub recording: bool,
    pub recorded_edges: usize,
    pub dropped: u64,
}
#[derive(Default)]
pub(crate) struct CassetteHost {
    path: Option<PathBuf>,
}
type Result<T> = std::result::Result<T, String>;
impl CassetteHost {
    pub(crate) fn for_restored_path(path: Option<PathBuf>) -> Self {
        Self { path }
    }
    pub fn mount(&mut self, vm: &mut Machine, path: &Path, baud: u16) -> Result<()> {
        let baud = match baud {
            1200 => Baud::B1200,
            2400 => Baud::B2400,
            _ => return Err("Cassette baud must be 1200 or 2400".into()),
        };
        let path = path
            .canonicalize()
            .map_err(|error| format!("Open cassette: {error}"))?;
        let file = File::open(&path).map_err(|error| format!("Open cassette: {error}"))?;
        let mut bytes = Vec::new();
        file.take(MAX_INPUT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("Read cassette: {error}"))?;
        if bytes.len() > MAX_INPUT_BYTES {
            return Err("Cassette exceeds 64 MiB".into());
        }
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        let image = if extension.eq_ignore_ascii_case("cas") {
            TapeImage::from_cas(&bytes, baud)
        } else if extension.eq_ignore_ascii_case("wav") {
            TapeImage::from_wav(&bytes)
        } else {
            return Err("Select a .cas or integer PCM .wav cassette image".into());
        }
        .map_err(|error| error.to_string())?;
        let now = vm.cycles();
        vm.bus.peripherals.cassette_mut().load_image(image, now);
        self.path = Some(path);
        Ok(())
    }
    pub fn eject(&mut self, vm: &mut Machine) {
        let now = vm.cycles();
        vm.bus.peripherals.cassette_mut().eject(now);
        self.path = None;
    }
    pub fn rewind(&mut self, vm: &mut Machine) {
        let now = vm.cycles();
        vm.bus.peripherals.cassette_mut().rewind(now);
    }
    pub fn start_recording(&mut self, vm: &mut Machine) -> Result<()> {
        vm.bus
            .peripherals
            .cassette_mut()
            .set_capture(Some(1_048_576))
            .map_err(str::to_owned)
    }
    pub fn stop_recording(&mut self, vm: &mut Machine) {
        vm.bus.peripherals.cassette_mut().stop_capture();
    }
    pub fn save_recording(&self, vm: &Machine, path: &Path, workspace: &Path) -> Result<()> {
        if !path
            .extension()
            .is_some_and(|value| value.eq_ignore_ascii_case("wav"))
        {
            return Err("Cassette recordings must use a .wav filename".into());
        }
        let image = vm
            .bus
            .peripherals
            .cassette()
            .recorded_image(vm.cycles())
            .map_err(|error| error.to_string())?;
        let bytes = image.to_wav(48000).map_err(|error| error.to_string())?;
        WritePolicy::battery(workspace)
            .and_then(|policy| policy.create_atomic_bytes(path, &bytes))
            .map_err(|error| error.to_string())
    }
    pub fn snapshot(&self, vm: &Machine) -> TapeSnapshot {
        let tape = vm.bus.peripherals.cassette();
        TapeSnapshot {
            path: tape.loaded().then(|| self.path.clone()).flatten(),
            position_cycles: tape.position_cycles(),
            duration_cycles: tape.image().map_or(0, TapeImage::duration_cycles),
            motor_on: tape.motor_on(),
            recording: tape.recording(),
            recorded_edges: tape.samples().len(),
            dropped: tape.dropped(),
        }
    }
}
