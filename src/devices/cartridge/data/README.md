# Offline mapper catalog

This directory contains factual cartridge identities derived from MAME's
`hash/msx1_cart.xml` and `hash/msx2_cart.xml`, dedicated to the public domain under
CC0-1.0. MAME's [COPYING](https://github.com/mamedev/mame/blob/bd2c71cdf156f12fe63316caa682548df1855327/COPYING)
explicitly applies CC0 to its hash directory; both source XML files also declare
CC0-1.0. The legal text is in [CC0-1.0.txt](CC0-1.0.txt). Credit: MAMEdev and the
software-list contributors. No ROM bytes or MAME emulator implementation are
included. The openMSX software database is **not embedded or imported into this
catalog**. A separately supplied local `softwaredb.xml` can be loaded at runtime
by the independent [host metadata reader](../../../../crates/msx-software-db/README.md);
that external file retains its own license and provenance and is not compiled
into these generated assets.

The reviewed source revision is
`bd2c71cdf156f12fe63316caa682548df1855327`:

| Source | Bytes | SHA-256 |
| --- | ---: | --- |
| [msx1_cart.xml](https://raw.githubusercontent.com/mamedev/mame/bd2c71cdf156f12fe63316caa682548df1855327/hash/msx1_cart.xml) | 1069746 | `1243c1b1732b9eb0214331223bdfc6e04eb9d9fca90fbfb3a8885768d580a016` |
| [msx2_cart.xml](https://raw.githubusercontent.com/mamedev/mame/bd2c71cdf156f12fe63316caa682548df1855327/hash/msx2_cart.xml) | 191828 | `0000e7afe0137393da5b7fead960676ad914dfffc81f3f621a468a30d2fa586f` |

`mame-msx.provenance` records the source pins, output hashes and exact counts.
`mame-msx.bin` contains sorted 36-byte records: SHA-1 (20 bytes), raw length
(little-endian u32), title-pool offset (u32), reason-pool offset (u32), mapper
code (u8), optional start page (255 means absent), then two reserved zero bytes.
`mame-msx.strings` contains deduplicated NUL-terminated UTF-8 text. Runtime lookup
does a binary search of the immutable bytes. It reads no files, parses no XML
and makes no network requests.

Every accepted identity requires **both SHA-1 and exact raw file length**.
SHA-1 is used to match the upstream historical content identifiers, not as a
signature, authentication mechanism or trust boundary for downloaded files.
The Library separately verifies its installed media using SHA-256.

## Mapping policy

Explicit ASCII8, ASCII16, Konami, Konami SCC and FM-PAC board metadata can select
their corresponding size-valid profiles. ASCII8 SRAM requires the declared
8 KiB or 32 KiB SRAM capacity; ASCII16 SRAM requires 2 KiB. SRAM capacity is
never guessed from ROM length. A plain ROM also requires a compatible physical
placement: page 1 with 8/16/32 KiB selects Normal; page 0 with 48/64 KiB selects
Normal; page 2 with 8/16 KiB selects Page2. A 64 KiB region drives all four pages,
so an absent start page is immaterial for that particular size. Complete,
contiguous repetition across all 64 KiB can select Mirrored. Partial mirroring,
odd lengths and unsupported page layouts do not select a similar-looking
profile.

The broad MAME `ascii8_sram` slot label does not establish every SRAM signal.
Four pinned LZ93A13/8 KiB records require Koei8 page-one writes; the pinned
`wizardry` record requires enable bit80h rather than the line derived from its
ROM size. Runtime lookup maps these five exact SHA-1/length identities to the
implemented KoeiSRAM8/WizardrySRAM8 profiles before coarse external aliases.
The generated binary retains its original classification and provenance, so
regeneration remains byte exact. Runtime also resolves the size-checked
Game Master2 and original R-Type board records. Other generated exclusions
remain blocking rather than selecting a similar board.

The 14 LZ93A13/32 KiB identities use KoeiSRAM32 with its page-one SRAM window
and four banks. Other classic 8 KiB SRAM records retain their separate profile.
Hardware distinctions are documented in
[openMSX's board description](https://github.com/openMSX/openMSX/blob/master/src/memory/RomAscii8_8.cc);
only hardware facts were consulted, with no implementation or database copied.
Bundled hashes, chip names and software identifiers come from the CC0 pin.
MAME's `supported="no"` flag is not itself a rejection rule: it can describe
that emulator's implementation rather than the underlying board.

Unknown boards, unsupported placements, split/interleaved ROM operations,
multi-chip component hashes, and conflicting records are preserved as blocking
identities. A known unsupported identity must **not** fall through to mapper
heuristics or an unrelated manual recommendation. Missing placement is distinct
from page zero. A merged multi-chip image cannot be identified from component
hashes alone; no merged hash is invented.

These are upstream hardware facts, not a claim that every listed game has been
played or every board independently redumped. Existing independently verified
SHA-256 identities take precedence. The five exact SRAM wiring
identities select their precise implemented boards ahead of incompatible
historical external metadata. Other unresolved metadata can be resolved
by a compatible exact match in the separately supplied database; structural
heuristics cannot override a blocking catalog result. Unknown and modified
dumps still use the conservative detector. This index does not add support for
exotic boards.

## Reproduce or update

The maintainer tool is dependency-free safe Rust and accepts local XML inputs
only. It does not download ROMs, XML or other files. Obtain the two exact pinned
CC0 XML files separately, outside the repository, then run:

```text
cargo run -p msx-rom-catalog-import -- --check /path/msx1_cart.xml /path/msx2_cart.xml
```

`--check` regenerates in memory and compares all three outputs byte for byte.
`--write` creates the three fixed outputs in this directory and refuses to
overwrite any existing output. It has no arbitrary output-directory option.
To update, review the new upstream revision/license, update the source pins in
the importer, inspect any board/type changes, and review/remove the three old
generated outputs before `--write`. Run the importer, catalog, detector and
mapper tests, then `--check`. Keep source XML and temporary build output outside
the repository. Ordinary tests are offline and do not regenerate artifacts.
