# User-supplied MSX software database

This independent safe-Rust, standard-library-only crate reads metadata from a
caller-supplied UTF-8 `softwaredb.xml` byte slice. It performs no file access,
HTTP, DTD resolution or ROM execution. No openMSX database, emulator code or ROM
content is redistributed with this crate. The application's host layer owns
the external file, provenance and any applicable data license.

`SoftwareDatabase::parse` supports legacy nested `software/title/dump/rom` and
`megarom` records, and modern `software title=.../rom sha1=... type=...` records.
`lookup_sha1([u8;20])` requires the exact supplied content digest. Unsupported
boards remain explicit results so callers cannot silently continue to unrelated
heuristics. Duplicate conflicting mapper/layout/size records are blocked.

The reader accepts at most 16 MiB, 65,536 unique identities and a bounded record,
event and nesting budget. XML external identifiers are ignored, never opened;
internal entity declarations and unknown entities are rejected. Malformed known
fields and hashes fail explicitly. Unrelated descriptive fields are ignored.
Ordinary tests use small authored synthetic records, never a bundled database.

Typed mapper hints describe board facts only; callers must validate actual ROM
length and placement against their own implementation. `Plain.pages` counts
consecutive 16 KiB CPU pages. The `Mirrored` hint preserves an omitted origin
separately from explicit 0000h/4000h/8000h/C000h origins. The parser never rebases
an image or assumes its caller's zero-origin mirrored profile is appropriate.
Koei8, Wizardry, ordinary ASCII8SRAM32 and other unsupported boards
are not approximated using a similar implemented board. `KoeiSRAM32` names the
distinct board with its page-1 SRAM window. The old `GenericKonami` identifier
names generic 8 KiB banking, not the fixed-first-bank Konami mapper.

Format and mapper-name facts were checked against the public
[software database schema](https://github.com/openMSX/openMSX/blob/master/share/softwaredb1.dtd)
and [mapper descriptions](https://github.com/openMSX/openMSX/blob/master/src/memory/RomInfo.cc).
The implementation and synthetic fixtures were authored independently.
