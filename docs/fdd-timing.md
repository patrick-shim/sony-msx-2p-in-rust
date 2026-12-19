# Native and Turbo floppy timing

`FddMode::Native` is the default hardware timing profile. Explicit `Turbo`
shortens mechanical command waits to one thirty-second of Native duration,
rounding up to an emulated cycle. It changes no CPU frequency, wall-clock
pacing, BIOS code, guest memory or disk bytes.

Turbo scales seek intervals, head settling, sector/address ID search,
verification search, record-not-found timeout and future motor-off holds.
Changing profiles retains an already pending motor deadline. The physical
300 RPM index signal, Force Interrupt index edges, full-track framing and
complete Read/Write Track streams retain Native timing. Turbo is a sector-load
convenience profile, not a physically faster spindle model.

Both profiles use Native rational 114/115-cycle byte cadence. First-sector-write
service expires after eight byte periods; first-track-write after three. CRC
tails, DRQ deadlines, lost data, protection, accepted write prefixes and
persistence share the same implementation. Turbo does not hide errors or
invent bytes when the CPU misses service.

`Fdc::set_mode(mode, now)` synchronizes time and rejects a different profile
while BUSY. Same-mode requests are harmless. Idle changes preserve mounted
media, dirty data and CPU state/clocks without rebooting or saving. If BUSY
while paused, choose Resume, wait for activity to finish and retry.
Device reset and media swaps retain the profile; a new Machine defaults Native.

The worker exposes `SessionConfig.fdd_mode`, `Snapshot.fdd_mode` and
`Command::SetFddMode`. It commits configuration only after acceptance and applies
it to fresh candidates for reset, ROM insertion, RAM changes and power cycles.
Desktop preferences retain the acknowledged choice; CPU transport speed is
separate. Implementation: [timing](../src/devices/fdc/timing.rs),
[controller](../src/devices/fdc/controller.rs),
[drive](../src/devices/fdc/drive.rs) and
[worker](../crates/msx-session/src/runtime.rs).

## Retained regression contracts

[Public controller tests](../tests/fdd_mode.rs) compare read bytes, complete
written images, CRC metadata, native read/write deadlines, BUSY refusal, seek
and timeout scaling, full-track/index behavior, motor deadline retention and
bounded traces. [Worker tests](../crates/msx-session/tests/fdd_mode.rs) cover live
configuration without reset, BUSY rejection, reboot/RAM retention and a real
guest seek completing earlier under Turbo.

[Sony BIOS comparison](../tests/fdd_bios_turbo.rs) saves `10 PRINT 2468`, flushes,
reopens in a fresh Machine, LOAD/RUNs `2468`, and refuses protected SAVE in both
profiles. Each writes nine sectors. The extracted 16-byte logical file has
CRC32 `24c03992`. Whole-image differences are allowed only for live FAT timestamps
and unused allocated-cluster slack; the test rejects differences elsewhere.
Raw FDC tests require complete image equality for identical CPU byte input.

Command issue-to-completion comparisons exclude fixed keyboard/display waits.
They are emulator measurements, not physical-drive benchmarks.

## Actual game comparison and limits

The maintained [opt-in game regression](../tests/fdd_game.rs) loads the supplied
Psycho World disk read-only with the real local Sony BIOS. Set
`MSX_PSYCHO_WORLD_DISK` if the image is stored elsewhere. Missing assets or a
different dump fail explicitly. The bounded test writes no files:

```powershell
cargo test --release -p sony-msx --test fdd_game -- --ignored --nocapture
```

It compares the exact consumed read stream, stable terrain/HUD anchors at guest
frame 10200, visible hero movement from real RIGHT input, zero disk writes and
unchanged in-memory/original disk hashes. This is a core regression, not native
desktop input validation.

The supplied Psycho World image consumed the same first 122880 disk bytes in
both profiles, ending at the following idle controller. The read stream's
CRC32 was `0678d28a`; guest disk writes were zero and the original hash stayed
unchanged. Both reached the first playable scene using ordinary
Space/Down/Space/Space input.

| Game loading checkpoint | Native | Turbo |
| --- | ---: | ---: |
| Emulated cycles | 123211566 | 74202240 |
| Seconds at 3579545 Hz | 34.421013 | 20.729517 |

That path was about 1.66 times faster, a 40% reduction in emulated elapsed time.
It does not establish the same gain or compatibility for every title, disk
transition or later stage. Protected/flux tracks remain outside the raw-sector
image model. General bounds and game-save coverage are in
[current validation](validation.md) and [game coverage](game-validation.md).
