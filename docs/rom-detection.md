# Automatic cartridge identification

MSX Studio identifies supported Library ROMs from their contents and loads
them through the ordinary Sony boot path. Renaming a file, moving an installed
release or changing its displayed title does not select a different mapper.
The detector never patches ROM bytes or runs trial games to pick a board.

## Selection order

1. Validate the raw size against the implemented cartridge profiles.
2. Consult the existing exact SHA-256 profiles for independently checked games
   and the genuine FM-PAC, including supported large ROM conversions.
3. Resolve five exact board-specific SRAM identities to KoeiSRAM8 or
   WizardrySRAM8 before historical external aliases can select incompatible
   wiring. Other grounded unsupported hardware still blocks guessing.
4. Consult the optional local `softwaredb.xml` by exact SHA-1. This covers
   many translated and modified releases as well as original cartridges.
   Supported declared board layouts must also accept the actual ROM size.
   A known unsupported board stops further guessing.
5. Match the embedded MAME CC0 catalog using both SHA-1 and exact byte length.
   The generated source contains 2,329 identities. Its historical classification
   is retained for reproducibility; current lookup also resolves the exact
   Koei/Wizardry variants, Game Master2 and original R-Type through their
   implemented physical profiles. Board placement and SRAM wiring remain part
   of the decision. Remaining unsupported identities stop further guessing.
6. Recognize supported declared ROM-format signatures and structurally valid
   BASIC cartridges.
7. Apply the existing bounded machine-code/header analysis to unidentified
   content. Unknown or modified images can still need an explicit profile;
   size-valid candidate order never becomes a recommendation.

The embedded catalog is immutable compiled metadata. The session worker loads
the optional local database once at startup, outside device execution. The
device-level detector receives immutable metadata and performs no network,
filesystem or XML operations. The Library's download/install layer
continues to verify source and installed-media integrity with SHA-256. Historical
SHA-1 identifiers are used only for matching upstream cartridge records.

Known unsupported hardware produces an error before replacing the running
machine or mounted media. Existing save binding and transactional reboot rules
apply to every successfully identified ROM. Mapper identity does not establish
that every game in the catalog has been played to completion.

## Local database and the C++ reference

The read-only C++ reference's `src/machine/cartridge_identifier.cpp` checks a
local openMSX `softwaredb.xml` by SHA-1 before its bank-write scoring heuristic.
That local database already identifies the supplied Nekura_Hoka v1.995c English
Metal Gear translation as Konami. The initial Rust catalog omitted this
translated identity; the local database support closes that coverage gap.

Import the existing local metadata without changing the reference:

```powershell
.\tools\import-software-db.ps1
```

The tool accepts `-DatabasePath` for another user-supplied database. It copies
only metadata into `local/catalogs/softwaredb.xml`, records SHA-256 provenance
in `source-manifest.json`, verifies the source remains unchanged and refuses
to overwrite a different existing file. `tools/verify-reference.ps1` checks
this additional source/copy pair too. Database contents remain ignored local
assets; they are not embedded in or redistributed with the executable.

Restart MSX Studio after importing the database. The session reports its entry
count and any parse/read warning through Activity. Missing optional metadata
leaves the embedded catalog available. Malformed metadata produces a warning;
it does not prevent BIOS boot. The independent Rust parser has bounded input,
depth and entry counts and never fetches a DTD or resolves external entities.
Conflicting declarations cannot silently choose one board.
The checked local database contains 8,105 identities; this count includes
hardware that remains unsupported, and is not a count of tested games.

The imported database's unspecified `Mirrored` type needs header placement
resolution; it does not directly mean the core's explicit zero-origin profile.
`Mirrored4000` supplies a fixed page-one origin with the corresponding mirrors.
Explicit database start addresses remain distinct from an omitted start.
Unsupported placements are rejected before replacing a running cartridge.
The existing explicit zero-origin `Mirrored` profile retains its behavior.
The real Knightmare regression separately exercises this external-data route,
including its Mirrored4000 placement, stage entry and player movement.

The translated Metal Gear and the separately installed 512 KiB Vampire Killer
smooth-scroll patch also have independently verified exact profiles: Konami
and Konami SCC respectively. A game's original mapper does not identify an
expanded translation or conversion. No filename or Library title selects these
profiles, and changing ROM contents invalidates their exact identities.

## BASIC cartridges and 3-D Golf

The supplied 3-D Golf ROM is a BASIC cartridge with a TEXT entry at 8010h and
246 linked program lines. It needs its ROM in CPU page 2. The new `Page2`
profile maps an 8/16 KiB image only at 8000h–BFFFh; an 8 KiB image repeats within
that page. Other pages remain unmapped. Normal and Mirrored retain their
existing, different hardware behavior.

The general BASIC recognizer checks the TEXT-only header, physical placement,
leading zero, bounded increasing line links and line numbers, terminating line
bytes and end marker. Cyclic, truncated, overlapping, out-of-range and mixed
machine-code/BASIC headers cannot silently select Page2. Tokenized BASIC is
never interpreted as Z80 instructions. No Golf-specific checksum exception is
needed for this recognition path.

The TEXT-header placement is described in the
[MSX2 Technical Handbook](https://konamiman.github.io/MSX2-Technical-Handbook/md/Chapter5b.html)
and the [MSX cartridge header guide](https://www.msx.org/wiki/Develop_a_program_in_cartridge_ROM).

## Maintenance and debugging

The [catalog provenance and importer guide](../src/devices/cartridge/data/README.md)
records the reviewed MAME revision, source/output hashes, full CC0 dedication,
supported mapping rules and byte-for-byte regeneration command. The maintainer
importer is dependency-free Rust and accepts pinned local XML inputs only.
No MAME emulator code, downloaded game bytes or C++ implementation is embedded.

Session Activity records the chosen profile and detection evidence. A catalog
match identifies its source and title; structural BASIC recognition records
its TEXT address and line count. Existing bounded diagnostics remain opt-in.

Focused tests cover catalog identity/length, sorted records, SHA-1 vectors,
unsupported layouts, BASIC line corruption and Page2 boundaries. The real
[Golf regression](../crates/msx-session/tests/basic_rom.rs) uses genuine Sony
firmware, real guest key pulses and isolated battery files to exercise title,
course and shot progression while retaining FM-PAC. See
[qualified native and game results](validation.md) for the actual checks.
