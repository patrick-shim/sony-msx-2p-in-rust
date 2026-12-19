# Whole-machine save states

Use **Tools → State/tape** to save a file or one of ten quick slots. Files live
under the selected workspace's `local/states/` as `.msxstate`. Save captures
CPU, devices, memory, raster/command phases, audio clocks, pending disk transfers,
mounted media and cassette transport. It does not require an idle floppy.
This differs from a diagnostic RAM/VRAM dump or a game's battery/disk save.

## Restore and data ownership

Load validates the complete bounded container, version, checksum, firmware and
cartridge identities before changing the live machine. ROM/BIOS bytes remain
external assets; the checkpoint binds their hashes. Mutable disk/tape data is
embedded. A corrupt, unsupported, mismatched or unwritable restore leaves the
current machine running and can be retried. Output sample rates must match.

A restored session starts **paused**. Physical keys, controllers, queued typing
and boot CTRL are released. Resume deliberately after checking the restored
screen. Core continuation is exact before this explicit host input-release event.

Every restore creates a separate timeline under `local/saves/state-<id>/` and
`local/disks/state-<id>/`. Subsequent game writes use those branches, preserving
ordinary migrated FM-PAC and writable disk saves. Read-only intent is retained.
Uninserted disk-queue entries remain read-only references. A before-restore
checkpoint preserves the departing session without forcing a partial floppy
write into its normal file.

Preparation is transactional: newly reserved branch files/directories and the
undo checkpoint are committed only after all preparation succeeds. Failure
removes only unchanged files and empty directories created by that attempt;
externally changed paths are preserved and reported. Existing user files are
never recursively cleaned. Successful saved states/branches are user data;
manage them deliberately rather than including them in artifact cleanup.

## Format and compatibility

The core uses an explicit little-endian versioned codec with fixed enum tags,
SHA-256 integrity and a 64 MiB size ceiling. The session wrapper binds host
media identities and paths. No unsafe memory image or compiler-layout dump is
used. Every component's field list is checked at compile time so a newly added
field requires an explicit codec decision. Version changes may require an
explicit migration; unknown versions fail instead of guessing.

Saving/loading is available on demand and works in a fresh worker before normal
boot, enabling session resume. There is no automatic snapshot on every close.
A state is not guaranteed portable across incompatible future core versions,
missing assets or different output sample rates.

## Regression evidence

Maintained [core continuation tests](../tests/save_states.rs) cover mid-raster
VDP commands/queued CPU VRAM, exact PCM/video/CPU continuation, partial FDC
reads/writes, DMK metadata, prefix/HALT/NMI, tape and every cartridge profile.
Real Sony BASIC with FM-PAC verifies an actual firmware/audio continuation.
Session tests cover fresh-worker resume, release/pause, source-save preservation,
branching, invalid inputs and failed preparation with a clean retry. See
[current validation](validation.md) for the latest completed checks.
