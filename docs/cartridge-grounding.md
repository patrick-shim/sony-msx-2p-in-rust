# Cartridge mapping and battery-file grounding

The C++ reference at `D:/Desktop/sony-msx-hbf1xv-codex` is read-only. It was
inspected, never built, executed or modified. Its project workflow documents are
context for that source, not instructions to change it. The findings below
distinguish observed code, documented hardware wiring and selected compatibility
profiles.

## Confirmed persistence defects in the reference

Paths and line numbers are relative to the reference root.

| Finding | Evidence | Rust behavior |
| --- | --- | --- |
| Oversized generic SRAM files are accepted | `src/devices/memory/battery_backed_sram.cpp:51` reads only the required count and checks `gcount`; it never verifies end-of-file. | Bounded reads check the exact requested size. Malformed files return errors rather than becoming blank stores. |
| Generic SRAM saves truncate the destination in place | `battery_backed_sram.cpp:62` opens with `std::ios::trunc` before writing. | Existing files are replaced using a synchronized unique sibling and optimistic baseline checks. Failed saves retain the previous baseline. |
| FM-PAC uses a predictable temporary filename | `src/devices/cartridge/cartridge_fmpac_rom.cpp:234` appends `.tmp` and `:237` opens it with truncation. | Staging names include process and atomic sequence identifiers and are opened with create-new semantics. |
| FM-PAC's rename fallback removes the previous save | `cartridge_fmpac_rom.cpp:251` retries a failed rename by removing the target at `:255`. A second failure can lose the original. | No delete-and-retry fallback exists. Replacement failure preserves the target; caller state remains dirty. |

No reference executable was run to establish these findings. They follow from
the concrete load/save operations. Existing reference FM-PAC loading already
recognizes the canonical header and legacy raw file; the Rust codec preserves
that useful compatibility while surfacing malformed inputs as errors.

## Mapper wiring and scope

The [MSX mapper reference](https://www.msx.org/wiki/ROM_mappers) describes ASCII
8/16 KiB bank windows, Konami variants and SRAM selection. It also notes that
address mirrors vary across real boards. A mapper name therefore identifies a
documented emulation profile, not every board ever sold under that family.
The Rust API requires an explicit mapper kind; filename guessing is not evidence
of physical wiring.

ASCII8 bank registers occupy 6000–67FF, 6800–6FFF, 7000–77FF and 7800–7FFF.
The standard ASCII16 profile uses 6000–67FF and 7000–77FF. Writes in the adjacent
half-windows must not accidentally change a bank. Konami's fixed first bank and
Konami SCC's enable/window decoding are separate profiles, rather than one
generic four-bank switcher.

SRAM selection depends on connections on the cartridge board, not SRAM size
alone. Common ASCII8 examples include Xanadu's bit 5 and Royal Blood's bit 7.
The selected Rust ASCII8 SRAM profiles infer the select bit from the supported
ROM bank count; this is a constrained compatibility rule, not universal mapper
hardware discovery.

For ASCII16, Hydlide II has 128 KiB of ROM and 2 KiB of SRAM but uses **bit 4**
to select SRAM. Inferring the selector as the next bit above its eight 16 KiB
ROM banks would incorrectly choose bit 3. A
[reported repair of a real Hydlide II PCB](https://msx.org/forum/msx-talk/software/hydlide-ii-shine-of-darkness-eprom-with-ascii-sram-mapper-question)
confirms that fixing the mapper pin wiring restored saving. The documented
profile repeats its 2 KiB RAM across the selected 16 KiB window, permits reads
through either main cartridge page, and permits writes through 8000–BFFF only.
The explicitly selected 8 KiB SRAM variant also needs its own profile; it is
not evidence that all ASCII16 boards share the same SRAM connections.

The reference ASCII8 and ASCII16 classes implement ROM banking only
(`cartridge_ascii8kb_rom.cpp:41` and `cartridge_ascii16kb_rom.cpp:53`). Adding
explicit SRAM variants expands that device coverage; it should not be described
as a proven bug in those ROM-only classes.

## FM-PAC storage and machine identity

The FM-PAC/PAC backup file is exactly a 16-byte ASCII header
`PAC2 BACKUP DATA`, without a NUL terminator, followed by 8190 SRAM bytes.
The resulting file is 8206 bytes. The two remaining addresses in the 8 KiB
window are control latches rather than saved SRAM bytes. This is documented by
[Sean Young's 2001 explanation](https://www.mail-archive.com/msx%40stack.nl/msg14879.html)
and corroborated by a
[PAC SRAM access and maintenance investigation](https://gigamix.hatenablog.com/entry/devmsx/pac-sram-access).
Unlocking requires both 5FFE=4D and 5FFF=69; clearing either disables access.

`PersistentFormat::FmPac` imports both this official container and the reference's
legacy 8192-byte raw file. The legacy control-shadow tail is discarded in memory;
the original host file remains unchanged until an explicit successful commit.
Every subsequent commit and recovery encoding uses the official container.
Wrong headers and lengths are errors, not permission to initialize over the
existing file. A missing save returns deterministic zero bytes; this is the
emulator's initial state, rather than a claim about an uninitialized physical
battery or the maintenance utility's clear pattern.

Sony's internal MSX-MUSIC BIOS/OPLL and an external FM-PAC are distinct devices.
The bare HB-F1XV's internal music hardware does not supply external cartridge
SRAM. SRAM unlocks, bank controls and an optional external OPLL belong to their
selected cartridge and slot, rather than a global built-in save area.

## Host persistence contract

`msx-disk-storage` depends on the disk-image domain but not the emulator crate.
`PersistentFile` owns only the host path, format, optional encoded baseline and
write policy. It returns decoded bytes for the caller's hardware store; it
retains no reference to that hardware. The caller owns dirty/version state and
acknowledges it only after successful commit. `encode` also constructs complete
recovery bytes without accessing a filesystem.

`WritePolicy::new` retains its disk roots: workspace `artifacts/` and
`local/disks/`. `WritePolicy::battery` separately permits `artifacts/` and
`local/saves/`. Neither grants writes to BIOS assets or the reference folder.
Both validate lexical paths and existing parent resolution, reject alternate
data streams and linked destinations, and avoid writing through hard links.
Read-only imports may be outside the writable roots and cannot commit.

Opening an absent file creates no directory or file. First commit writes and
synchronizes a unique sibling, then publishes its inode with a hard link that
fails if another creator has already installed the destination. This requires
same-filesystem hard-link support, tested on this workspace's NTFS; an unsupported
filesystem returns an error instead of using an overwriting fallback. Existing
files use atomic directory-entry replacement after two baseline comparisons.
This is optimistic conflict detection, not a cross-process lock or protection
against an adversary concurrently changing directory links.

The [storage suites](../crates/msx-disk-storage/tests/) cover exact size limits,
lazy missing files,
concurrent creation, stale baselines and retry, read-only failures, hard links,
real Windows junction escapes and FM-PAC migration. Fixtures own their temporary
files and link targets and clean them up. They never target the real reference.

## Verification boundaries

Synthetic bank-tagged ROMs and executing Z80 programs can independently establish
register windows, slot isolation, page-specific SRAM writes, mirroring and
dirty/version behavior. They do not establish compatibility with every real
cartridge PCB. Firmware boot fixtures provide separate evidence for software
paths; proprietary ROM redistribution rights are not implied by local testing.
Hardware documentation is factual grounding and upstream licenses remain
separate from the user's authorization to implement Rust modules.

The independent [cartridge_review.rs](../tests/cartridge_review.rs) suite's
executing Z80 fixtures select two different SRAM cartridges, save one store,
reopen it into a fresh machine and read the retained byte through its mapper.
They also verify independent FM-PAC memory accesses and shared-port enable
gates, and two SCC wave engines whose captured mono samples sum to 90 before
removing one connector and 30 afterward. Device tests cover decode boundaries,
Hydlide and Xanadu SRAM profiles, FM-PAC unlock/control boundaries, dirty reset
and removal guards, revision acknowledgement and bounded tracing.
