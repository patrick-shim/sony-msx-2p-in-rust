# Cartridges, battery persistence and peripherals

The cartridge subsystem implements 24 explicit profiles, including fixed ROM
placements, the reference mapper families, board-specific SRAM, SCC-I sound
cartridges, Game Master2 and original R-Type wiring. Both external connectors
route through the Sony slot system. It uses safe Rust; the C++ reference is
read only and is never modified, built or executed.

## Ownership

| Component | Responsibility |
| --- | --- |
| `devices/cartridge/kind.rs` | Explicit profile names, ROM limits and board capabilities |
| `devices/cartridge/mod.rs` | Owned immutable ROM, bank/control decode, SRAM mapping and audio actions |
| `devices/cartridge/trace.rs` | Optional bounded bank/control/SRAM/audio/error events |
| `devices/sram.rs` | Battery bytes, exact import, changed-byte dirty tracking and revision acknowledgements |
| `machine/cartridges.rs` | Connector 1/2 routing, transactional insertion/removal and audio composition |
| `audio/` | Independent SCC and FM-PAC synthesizers for both slots, internal PSG/FM and driven-C7 click |
| `peripherals/` | Joystick, cassette, printer, Ren-Sha and pause/speed protocols |
| `devices/firmware.rs`, `chipset.rs`, `rtc.rs` | Halnote SRAM, S1985 backup RAM and calendar/CMOS registers |
| `msx-disk-storage/persistent.rs` | Host raw/PAC codecs, bounded reads and explicit commit transactions |
| `host/expansion/` | Arguments, ROM loading, battery-file binding, peripheral configuration and diagnostics |

Cartridges contain neither audio devices nor filesystem references. Memory
writes return explicit sound actions, and the machine synchronizes the correct
chip before applying them. Slot 1 and slot 2 are unexpanded primary connectors;
all CPU accesses still pass through the Sony primary/secondary slot routing.
The memory mapper and built-in firmware remain separate devices.

## Explicit mapper profiles

| CLI name | Behavior |
| --- | --- |
| `Normal` | Fixed dump placement: 8/16/32 KiB at 4000; 48/64 KiB at 0000. An 8 KiB image repeats within its 16 KiB window. Unmapped pages return FF. |
| `Page2` | Fixed 8/16 KiB ROM at 8000–BFFF, including BASIC cartridges. An 8 KiB image repeats within this page; other pages return FF. |
| `Mirrored` | Reference's explicit zero-origin whole-bank mirror convention across the full address space; distinct from Normal. |
| `Mirrored4000` | Fixed image origin at 4000h with full-address-space mirrors, up to 48 KiB. Supports the page-one placement of ordinary mirrored cartridge dumps without changing explicit zero-origin Mirrored. |
| `8kB`, `16kB` | Generic independently writable 8/16 KiB bank decoders, including initially unmapped pages. |
| `ASCII8`, `ASCII16` | Four 8 KiB or two 16 KiB windows, exact mapper control ranges and holes. |
| `Konami` | Fixed first bank, three switchable banks, five physical bank lines and board-specific ROM mirrors. |
| `KonamiSCC` | Four switchable banks, distinct mirrors, masked 3F SCC enable and actual 9800..9FFF chip window. |
| `KonamiSCCExtended` | Eight ROM bank lines for supported large SCC conversions, including the supplied 2 MiB Aleste 2 image; classic SCC limits remain separate. |
| `Snatcher`, `SDSnatcher`, `SCCI128` | Explicit 64/64/128 KiB volatile sound RAM, bank/mode registers, SCC and SCC+ layouts with an independent fifth waveform. No battery save is invented for this RAM. |
| `GameMaster2` | Exact 128 KiB ROM, 8 KiB SRAM, ROM/SRAM window selection and 4 KiB SRAM-bank mirrors. |
| `RType` | Original 384 KiB board: fixed page-one bank and the page-two selector's extended bank range. Expanded patches may use another profile. |
| `FMPAC` | Page-one ROM bank/control, two-byte SRAM unlock, 8190 real SRAM bytes, control shadows and local/shared FM access. |
| `ASCII8SRAM2`, `ASCII8SRAM8` | Explicit 2/8 KiB SRAM profiles; selection line above the ROM bank bits and upper-page write enable. |
| `KoeiSRAM32` / `ASCII8SRAM32` | Four independent 8 KiB SRAM banks, including the board's 4000h SRAM window; exact 32768-byte persistence. |
| `KoeiSRAM8`, `WizardrySRAM8` | Distinct 8 KiB boards: Koei's page-one write window and Wizardry's fixed 80h SRAM-enable line are not aliases of generic ASCII8SRAM8. |
| `ASCII16SRAM2`, `ASCII16SRAM8` | Explicit 2/8 KiB SRAM profiles; fixed SRAM select bit 4, small-RAM mirroring and upper-page write enable. |

Mapper names are case insensitive and invalid names are errors. The low-level
constructor requires an explicit kind; desktop Auto-detect reports its evidence
and asks for a choice when ambiguous. ROM-size constraints are profile specific and rejected
before replacement; images are not padded. Normal accepts its five listed dump
sizes. ASCII SRAM variants identify particular wiring profiles, not every
vendor board with a similar name. Their constraints and independent hardware
evidence are in [cartridge-grounding.md](cartridge-grounding.md).
The [automatic identification guide](rom-detection.md) covers the offline
checksum catalog and structural BASIC-ROM detection used by Library Play.

The original `--scc-rom` convenience remains slot-one-only, with its original
power-of-two 32..512 KiB restriction. `--cart1` conflicts with that flag. Generic
`KonamiSCC` loads can use the wider explicit whole-bank profile. Disabled SCC
register windows keep their chip running. Both connectors can contain SCCs;
both can instead contain FM-PACs. Memory-mapped FM writes affect only the selected
cartridge. Shared 7C/7D writes reach the internal OPLL and each FM-PAC whose I/O
enable bit is set, independent of memory-slot selection.

Insertion validates a candidate before replacing a live cartridge. Dirty SRAM
prevents silent replacement/ejection. Reset changes mapper/audio state while
preserving battery bytes, dirty state and revisions. The explicit domain APIs
permit a caller to acknowledge an intentional discard; normal host code only
acknowledges a matching revision after a successful save.

## Battery files and failure behavior

Cartridge SRAM is saved automatically under workspace `local/saves/` unless
`--save-dir` or a per-connector `--cart1-sram`/`--cart2-sram` path selects another
permitted destination. Automatic names include connector, profile and complete
ROM SHA-256, so different games and two identical cartridges remain distinct.
ROM identity uses fixed SHA-256, not a compiler-dependent or randomized hasher.
An explicitly shared destination for independent stores is rejected.

`--save-dir` additionally binds these machine stores:

- Halnote's 16 KiB SRAM, keyed by the firmware image SHA-256.
- S1985's 16-byte backup SRAM.
- RTC's 52-byte bank-major unpacked, masked nibbles. Bus/mode/test/reset state,
  subsecond phase and host time are not serialized. The RTC uses emulated time.

In the CLI, omitting that option leaves internal battery stores as deterministic
volatile session data; the desktop binds its workspace stores automatically. A missing file does not create directories or a blank save.
Existing malformed files are errors before firmware execution, never treated as
blank data. The RTC retains its deterministic initial calendar when no file
exists. SRAM writes only mark dirty when a byte actually changes; mapper reset
does not erase batteries.

FM-PAC writes the official 16-byte `PAC2 BACKUP DATA` header followed by 8190
bytes. Legacy raw 8192-byte saves are accepted, retaining the first 8190 bytes;
the trailing bytes were register shadows. Migration only reaches the file after
a real dirty commit. All other SRAM stores are exact-length raw bytes. A corrupt
header, truncated/oversized data, or invalid RTC nibble fails without overwriting
the original. The storage library also exposes explicit read-only imports.

Writes must remain in workspace `artifacts/` or `local/saves/`. The older disk
policy still independently allows only `artifacts/`/`local/disks/`. Source code,
ROM assets, the original C++ folder, path escapes, alternate data streams and
junction escapes cannot be save destinations. New-file publication uses a
synchronized sibling staging file and an atomic create-new link; existing files
use synchronized staging, baseline comparison and directory-entry replacement.
Hard-link referents are preserved, and a concurrent creator cannot be clobbered.
The filesystem must support the required publication operation or the commit
fails explicitly. This is optimistic conflict detection, not an interprocess
locking protocol.

After execution stops, all bound stores are attempted even when another save,
logging, diagnostics or the boot budget failed. Dirty revisions are acknowledged
only after successful commit. A failed save preserves the target, leaves memory
dirty and attempts a separate correctly encoded copy in
`artifacts/sram-recovery/`; the error includes the recovery path. Recovery errors
are also explicit. Abrupt process termination cannot perform a shutdown flush.

## Peripheral scope and clocks

Two digital joystick ports implement active-low switches, port selection,
strobe/common pins and open-collector trigger outputs through PSG R14/R15.
Ren-Sha gates SPACE and trigger A using emulated time, including while the CPU
is physically paused. Input APIs do not inject BIOS RAM.

The 8255 mode-zero model implements B/C direction, BSR and mode-set latch reset.
The integrated S1985 primary-slot latch is an explicit MSX exception, preserved
across mode changes. C7 drives the click DAC only while upper port C is configured
as output; input pull-up readback does not drive the speaker model. Click edges
use the same exact dwell integration as the other audio components.

Centronics captures accepted data on falling strobe, with externally supplied
busy/disconnect state and a bounded byte buffer. Cassette transport accepts
bounded CAS at 1200/2400 baud and integer-PCM WAV, exposing the timed input
signal through PSG R14. Motor-off pauses position; guest BIOS performs the
actual FSK decoding. Recording captures motor/output transitions and can export
a PCM WAV; stopping recording fixes its end time. `--cassette-pattern` remains
a synthetic signal fixture. Analog deck circuitry, weak tape signals, printer
bidirectional extensions and mouse protocols are not claimed.

The physical pause controller skips CPU execution without changing registers,
refresh, bare CPU T-states or reading memory. VDP/FDC/audio/cassette clocks keep
running, VSYNC advances speed control, and pending IRQ is serviced on resume.
CPU tracing emits `wait` rows with zero CPU T-states. The eight-frame speed
curve is a disclosed reference-compatible policy, not measured gate timing.
The F4 boot flag remains separate from pause.

RTC adds bounded arithmetic through maximum timestamps and TEST modes, 12/24-hour
calendar, independent leap counter, alarm/reset diagnostics and atomic battery
import. Its documented uncertain cases, the mode-one/two 8255 boundary and other
physical limits are detailed in [peripherals-grounding.md](peripherals-grounding.md).

## Running and tracing

```powershell
cargo run --release -- boot --cart1 local/cartridges/game.rom --cart1-type ASCII8
cargo run --release -- boot --cart1 local/cartridges/fmpac.rom --cart1-type FMPAC `
  --cart2 local/cartridges/other.rom --cart2-type KonamiSCC --save-dir local/saves `
  --cartridge-trace artifacts/expansion-01/carts.tsv `
  --peripheral-trace artifacts/expansion-01/ports.tsv

cargo run --release -- boot --type 'LPRINT "RUST"' `
  --printer-out artifacts/print-01/bytes.bin

$program = "10 PRINT 42`nCSAVE ""RUST"""
cargo run --release -- boot --type $program --settle-frames 1200 `
  --cassette-out artifacts/tape-01/edges.tsv

cargo run --release -- boot --joystick1 up,a --rensha 50 --speed-level 2 `
  --pause-until-cycle 10000 --cassette-pattern 0101 --cassette-period 895
```

All tracing is optional and bounded. Cartridge events have bank/control/SRAM/
audio/error filters, cycle windows and an event cap; CLI options include
`--cartridge-trace-limit`, `--cartridge-trace-start-cycle` and
`--cartridge-trace-end-cycle`. The combined TSV identifies the physical connector
and its profile. Events are merged by cycle then connector/local order, without
claiming a reconstructed total ordering for same-cycle events.

`--peripheral-trace` captures actual values once, without rereading side-effectful
ports. Its capacity uses `--peripheral-trace-limit`; lower-level library callers
can filter generic I/O. Truncation is reported through dropped counts. Printer
captures are capped at 65,536 bytes; cassette captures at 1,048,576 edges. Files use protected
create-new diagnostics under `artifacts/`. State dumps contain bank/control,
SRAM dirty/revision, RTC, audio-slot and peripheral snapshots, plus raw local
battery-byte dumps.

## Verification

Public tests exercise all profiles, decoder boundaries/holes/mirrors, odd bank
counts, SRAM selection lines/lock/reset, tracing, dirty media guards, two-slot
Z80 programs and independent sound instances. Storage tests cover real files,
conflicts, first-creator races, read-only failures, malformed containers,
Windows junctions, hard links and recovery acknowledgements. Separate native
CLI processes execute a generated cartridge through the unmodified Sony BIOS,
increment an SRAM counter, persist it, and increment it again after reload.
A boot-budget failure still saves accepted cartridge writes.

The maintained [host fixtures](../tests/cartridge_host.rs) create cartridge
initializers that copy code to RAM, update real mapped SRAM, relock and return
to Sony BIOS. They verify save/reload without redistributing game assets.
[Machine peripheral tests](../tests/peripherals_machine.rs) exercise actual
LPRINT strobes and cassette transport. Missing Sony assets fail explicit asset
tests. Generic board compatibility and electrical pin fidelity remain separate;
see [current validation](validation.md).
