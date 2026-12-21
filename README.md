# MSX Studio 1.1.1 · Sony HB-F1XV

MSX Studio is a modular Sony MSX2+ emulator written in safe Rust. It runs the
unmodified Sony firmware, Z80 programs and games through emulated hardware.
Installers include the HB-F1XV firmware and FM-PAC ROM. Packaging generates
a blank slot-2 battery. Personal games, preferences and saves stay in the
user's workspace.

The standard-library core includes V9958 graphics, WD2793 floppy commands,
deterministic PSG/SCC/SCC+/YM2413 audio, 24 cartridge profiles, battery
persistence, cassette transport and versioned whole-machine save states.
Hardware fidelity and full-game compatibility remain qualified; see
[current validation](docs/validation.md).

## Install and start

Use the installer for your processor. Studio boots to BASIC with FM-PAC
in cartridge 2. Upgrades preserve the user's data folder and its files.

| Platform | Installer |
| --- | --- |
| Windows x64 | [Setup](https://github.com/patrick-shim/sony-msx-2p-in-rust/releases/download/v1.1.1/MSX-Studio-1.1.1-windows-x64-Setup.exe) |
| Windows ARM64 | [Setup](https://github.com/patrick-shim/sony-msx-2p-in-rust/releases/download/v1.1.1/MSX-Studio-1.1.1-windows-arm64-Setup.exe) |
| macOS, Apple silicon and Intel | [Universal package](https://github.com/patrick-shim/sony-msx-2p-in-rust/releases/download/v1.1.1/MSX-Studio-1.1.1-macos-universal.pkg) |

See [packaging](packaging/README.md) for verification and signing limits.
Windows installers are unsigned. The macOS app is ad hoc signed and the
installer is unsigned. **Tools → Updates** controls automatic checks, verified
downloads and installation on a successful quit. macOS may request approval.

## Build and run

Use Rust 1.90 or newer. A prepared development workspace supplies `local/bios/`
and `roms/fmpac/`. Pass an existing installed data folder with `--workspace`
to run a fresh checkout against it. For local firmware import, the optional
`tools/import-reference.ps1` reads the reference and creates missing copies.
Never build, run or write into the C++ reference.

```powershell
cargo run --release --locked -p msx-desktop --bin sony-msx-desktop
cargo run --release --locked -- boot --type "PRINT 2+2"
```

## Use the machine

Choose **Fit 4:3** for a television-shaped picture or **Pixels** for whole zoom
steps. **Tools → Picture** shows the renderer and switches between Sharp
and Smooth filtering. The desktop uploads native frames and scales on the GPU.
Power saves media before switching off. Background execution is on by default.

| Control | Action |
| --- | --- |
| Click display / F12 | Capture / release keyboard |
| F9 / F10 / F11 | Pause / step one frame / fullscreen |
| Ctrl+PageDown / Ctrl+PageUp | Next / previous queued disk, cyclically |
| Library | Pick version, download, extract, organize and play |
| Tools → State/tape | Save/load checkpoints and mount/record/export tape |
| Tools → Diagnostics | Firmware, RAM, boot CTRL and bounded captures |

Use **Open ROM** and **Open disk** for personal files. Library recognizes
its own downloads by their manifests. It prefers English, then Japanese,
and reuses the saved catalog for seven days. **Refresh online** updates
the list on demand. Disks open protected. Create a writable copy for saves.

Read the [desktop guide](docs/desktop.md), [Library guide](docs/library.md),
[save states](docs/save-states.md) and [game coverage](docs/game-validation.md).

## Components and ownership

| Location | Responsibility |
| --- | --- |
| `src/cpu/`, `bus.rs` | Z80 semantics, bus contracts and observation |
| `src/machine/` | Sony slots, strict firmware loading, IRQ and clocks |
| `src/devices/vdp/` | Ports, VRAM, access phases, commands, sprites and raster frames |
| `src/devices/fdc/` | WD2793, drive mechanics and Sony register glue |
| `src/devices/cartridge/`, `sram.rs` | ROM, board wiring, battery revisions and sound actions |
| `src/audio/`, PSG/SCC/YM2413 devices | Integer clocks, dwell integration and PCM |
| `src/peripherals/` | Joystick, tape, printer, Ren-Sha and pause/speed signals |
| `src/state/`, component `state.rs` files | Bounded versioned codec and continuation |
| `src/diagnostics/`, `validation/`, `host/` | Traces, exercisers, CLI and execution budgets |
| `crates/msx-disk-image/`, `msx-cassette-image/` | DSK/DMK, CRC/FAT12 and CAS/WAV timelines |
| `crates/msx-disk-storage/`, `msx-disk-cli/` | Protected atomic files and standalone disk utility |
| `crates/msx-software-db/`, `msx-rom-catalog-import/` | Optional metadata reader and CC0 catalog importer |
| `crates/msx-media-library/` | Catalogs, bounded HTTPS/ZIP and immutable installs |
| `crates/msx-v9988/` | V9988 HD packs: templates, draft upscales, checks and the reference compositor |
| `crates/msx-session/` | Worker-owned machine/media, transactions and snapshots |
| `crates/msx-desktop/src/ui/` | Layout, media, Library, input routing and the CPU/GPU display paths |
| `crates/msx-desktop/src/backend/` | CPAL playback, keyboard, controllers and asynchronous Library jobs |
| `crates/msx-desktop/src/startup/`, `updates/` | Per-user bootstrap and verified installer handoff |
| `packaging/` | Windows and macOS builders, firmware resources, notices and release checks |

Devices own state and borrow collaborators per operation. They have no file,
GUI, wall-clock or owner references. The Machine advances devices at CPU bus
phases and explicit internal cycles. Bounded commands, completed frames and PCM
queues separate the worker from host rendering/audio. Unsafe Rust is forbidden
in project crates. No C/C++ emulator, SDL or ImGui is compiled or invoked.

## Debugging and verification

```powershell
cargo run --release -- boot --type "PRINT 2+2" `
  --dump-dir artifacts/session-01 `
  --trace artifacts/session-01/trace.tsv --trace-bus --trace-limit 1500 `
  --log artifacts/session-01/events.jsonl --log-level debug `
  --vdp-trace artifacts/session-01/vdp.tsv --vdp-trace-limit 10000
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo +1.90.0 check --workspace --all-targets --locked
cargo test --release --test cpu_conformance -- --ignored --nocapture
.\tools\verify-reference.ps1
```

Tracing is off by default, capped and filtered by emulated-cycle windows.
Observers record actual transfers without rereading side-effectful ports.
CPU bus TSV rows retain instruction-start timestamps plus access ordinals;
device traces use the scheduled hardware cycles. The header declares this distinction.
Diagnostic files are create-only under protected `artifacts/`; remove requested
captures after use. RAM/VRAM dumps differ from restorable `.msxstate` files.
Save failures retain dirty data and report recovery.

Tests own and clean temporary outputs, including panic paths. Explicit asset
tests fail if firmware is absent. Long exercisers, supplied-game and native/GPU
checks run separately; ignored tests are never counted as passed. Keep maintained
source, tests, manifests, guides, setup/branding and required local assets.
Preserve user data and the saved Library catalog; remove old packages, build
caches and probes. Revise guides in
place instead of accumulating run journals.

## Accuracy boundary

All documented V9958 modes, sprites and 13 bitmap commands are implemented.
Command and CPU VRAM work use measured access phases. Raster output preserves
already-scanned pixels. Pin-level timing, preceding-line sprite fetch pipelines,
analog video and active-command silicon corruption remain outside the model.

WD2793 supports raw 360/720 KiB DSK and decoded MFM DMK with physical IDs, sizes,
CRC/deleted/missing marks and write-back. FM/mixed-density DMK and flux/weak-bit
media are rejected. CAS 1200/2400 and PCM WAV load through Sony firmware;
recording exports actual guest-generated tape signal as WAV.

Audio is a deterministic integer behavioral model with box integration and a
specified DC filter. Chip-identical PCM and analog Sony calibration are not
certified. Supported profiles do not imply every historical board or catalog
title is playable. Contracts and references: [graphics](docs/v9958.md),
[floppy](docs/wd2793.md), [FDD timing](docs/fdd-timing.md), [audio](docs/audio.md),
[cartridges](docs/cartridges.md), [V9988 HD packs](docs/v9988.md), [peripherals](docs/peripherals-grounding.md),
[ROM detection](docs/rom-detection.md).
