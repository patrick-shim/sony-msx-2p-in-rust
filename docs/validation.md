# Validation and accuracy boundaries

Validation uses maintained tests, unmodified Sony firmware and supplied media.
The C++ reference and original collection are strictly read-only. Game writes,
installer lifecycles and restore experiments use isolated owned copies. Tests
must clean their outputs on success and panic; user saves are never artifacts.
This guide describes current coverage rather than a chronological run log.

## Repeatable gates

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test --workspace --release --locked
cargo +1.90.0 check --workspace --all-targets --locked
cargo test --release --test cpu_conformance -- --ignored --nocapture
.\tools\verify-reference.ps1
```

The ordinary suite covers local catalog reuse, refresh failure, downloaded
versions, shortcuts, installer bootstrap, preference migration and adapter
selection. Run the hardware-dependent checks separately.

Both complete CPU exercisers have passed all 67 groups without errors, including
a fresh run after the bus-phase changes. Each executes 5,764,169,474 instructions.
This establishes their instruction/flag coverage, not pin-level timing.
Explicit real-firmware tests fail when local assets are absent. Ignored supplied
game, live-network, GPU and physical-device checks run separately and are never
counted as passed merely because the ordinary suite skipped them.

## Maintained coverage

| Concern | Evidence |
| --- | --- |
| CPU and machine clock | `cpu_contracts`, `machine_bus_timing`, ZEXDOC/ZEXALL; opcode/operand/I/O/internal/interrupt phase accounting |
| Sony BIOS | `bios_boot`, `bios_graphics`, `bios_audio`; BASIC arithmetic/drawing/music via actual keyboard and CPU |
| V9958 | Command/mode/sprite/raster tests, measured uneven VRAM slots, CPU priority/read-ahead/overrun, exact Sony logo upload cadence |
| WD2793 | Command/drive/protocol/host suites; nominal and lost-byte timing, physical IDs/CRC/deleted marks and formatting |
| DSK/DMK persistence | Real Sony SAVE → atomic host flush → fresh LOAD/RUN; DMK physical layouts and explicit writable-copy protection |
| Audio | PSG/SCC/OPLL formula/state tests, exact dwell/chunking/PCM/WAV checks and multi-rate pitch/fundamental metrics |
| Cartridge boards | All 24 profiles, decoder holes/mirrors, SCC-I RAM/mode/SCC+, SRAM wiring and exact runtime identities |
| Automatic detection | Structural BASIC Page2, CC0 catalog, optional local metadata, real Library title/stage/input regressions and 4Gravity token placement |
| Tape/peripherals | Real CAS1200/2400/WAV BLOAD; Sony CSAVE→captured WAV→fresh CLOAD/RUN; RTC, PPI, joystick, printer and Ren-Sha |
| Whole-machine state | `save_states`, `save_states_bios`; exact partial-raster/VDP/CPU/FDC/audio/tape continuation, identity/version/corruption rejection |
| Session restore | Fresh-worker resume, paused/input release, isolated save branches, source battery preservation, failed preparation cleanup/retry and host-speed preference |
| Session/media | POWER/background/pacing, receipt transactions, queue wrapping, protected save/recovery and failed ROM replacement |
| Desktop | Preferences, scaling, input ownership, aligned controls, State/tape receipts, audio queue/device lifecycle and actual GPU rendering |
| Library | Persistent seven-day catalog, lazy network client, explicit refresh, offline fallback, exact downloaded-version status, English preference, bounded parsing/extraction and no ZIP residue |
| Installed startup | Explicit/locator/portable workspace priority, Unicode/direct launches, malformed assets and protected/reparse path rejection |
| Windows package | PE/static-runtime checks, Pascal preflight, source-fingerprint reuse gate and isolated upgrade/reinstall/uninstall preservation |

## Game and save evidence

The current inventory spans 66 paths and 57 unique images: 21 unique ROMs
(including FM-PAC) and 45 disk paths representing 36 unique disks. Aliases and
data/user disks are distinguished from independently bootable games. A full
controller read sweep consumed 26,173,440 bytes with no writes or read errors.
Before/after source hashes are checked. See [game setup and qualified results](game-validation.md).

The migrated FM-PAC has loaded inside Ys II. An isolated game save to another
slot was committed with the production PAC codec, reopened in a fresh machine
and loaded through the game's menu, recovering the visible MP/EXP/GOLD values.
The original migrated PAC and disk hashes remained unchanged. Game-specific
stage progression is a separate acceptance from machine-state continuation.
Psycho World's final boss, stage-clear SAVE and fresh game-owned DataLoad were
not completed before release wind-down and remain unverified.
No full-campaign or every-slot certification is implied by a boot/menu test.

## Desktop and release checks

```powershell
cargo test -p msx-desktop --lib render_studio_offscreen -- --ignored --nocapture
cargo test -p msx-desktop --lib fullscreen_readback -- --ignored --nocapture
cargo test -p msx-desktop --lib scaler_compiles -- --ignored --nocapture
./packaging/test-resources.ps1
```

The offscreen test renders the workbench, tools and Library through wgpu.
Its catalog and mounted media are fixtures. The readback test renders full
frames at 1080p, 4K and 8K with both filters, then checks the outermost
pixels, aspect ratio, black borders and edge interpolation. These checks
passed on an RTX 5090 through Vulkan. They do not measure sustained refresh
rates or certify other drivers. The CPU filter has separate software tests.

[Windows packaging](../packaging/windows/README.md) verifies PE architecture,
static runtime linkage, resource versions and installer inputs. The isolated
upgrade test uses a separate app ID and checks a modified battery, settings,
personal games and a writable disk through reinstall and uninstall.
[Universal macOS packaging](../packaging/README.md) needs a Mac with both
Rust targets and Apple tooling. Signing, live updates, physical gamepad input
and native operation on other GPUs need independent verification.

## Limits

The core is deterministic safe Rust with explicit ownership and bounded opt-in
tracing. Bus-phase scheduling and measured VDP slots improve fidelity, but do not
model CPU half-T pins, sprite fetch pipelines or every silicon quirk. Audio is an
integer behavioral model, not calibrated analog hardware. DMK supports decoded
MFM, not FM/mixed-density/flux/weak bits. Mapper metadata does not certify all
catalog games. Save states are versioned and asset-bound, not arbitrary future
binary snapshots. Physical hardware comparison, subjective AV and unplayed game
transitions remain unverified. Detailed sources and limits live in the device
guides rather than an ever-growing validation diary.
