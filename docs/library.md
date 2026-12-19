# Game library and FM-PAC

Open **Library** to browse the [File-Hunter archive](https://download.file-hunter.com/Games/)
or play a previous download. **Downloads** lists only releases managed by
Studio. To use your own files, close Library and choose **Open ROM** or
**Open disk** in the [desktop media tray](desktop.md). A matching filename
alone never marks a personal file as a Library download.

## Choose a release

1. In **All games**, search by title, publisher or version. Filter by MSX,
   MSX2 or MSX2+ and by ROM or DSK. Select a row to inspect the release.
2. Check **Version and language**. Studio prefers complete sets in English,
   then Japanese, then unlabelled releases and other languages. Language
   comes from explicit archive tags. Untagged games remain **Unknown language**.
3. Choose **Download & Play** to install and boot, or **Download only** to
   keep playing the current game. **Cancel** stops pending work. Closing
   the Library panel lets work continue in the background.

| Indicator | What to do |
| --- | --- |
| Downloaded | **Play local** checks this exact release and starts it offline. |
| Other version downloaded | Choose **Use downloaded version** to switch to a local translation or revision. |
| Not downloaded | Check the selected release before downloading. A different translation may already be on disk. |

Numbered disks must form a complete set of the same version and language.
Incomplete sets remain visible with downloading disabled. A single archive
can contain several images. Hover over a shortened name for the original.
In **Downloads**, **Copy folder path** copies the release directory.

## Play and swap disks

- **ROM** loads in cartridge 1 with [automatic mapper detection](rom-detection.md).
  Choose one image when a release contains several ROMs. If Studio cannot
  identify a board, it asks for a valid profile before replacing the cartridge.
- **Disk** saves outgoing writable media and cartridge batteries, clears
  cartridge 1, keeps cartridge 2 and boots the protected disk queue. Use
  **Downloads → Starting disk** before **Play** to begin on another disk.
  The remaining images follow in cyclic order. The stored order stays intact.
- **Ctrl+PageDown** and **Ctrl+PageUp** cycle forward and backward without
  rebooting. For saves on disk, use **Disk options → Create writable copy**.
  The editable copy lives under `local/disks/`.

Play starts the guest even if it was paused or powered off. Individual games
may need [boot CTRL or expanded RAM](desktop.md). A catalog entry alone
does not establish compatibility. See [game validation](game-validation.md).

## Catalog and offline use

**All games** first checks `local/catalogs/file-hunter-catalog.json`. A missing,
empty, invalid or seven-day-old list triggers a fetch. **Refresh online**
requests a new list immediately. Search and filters use the loaded list.
If a refresh fails, Studio retains the usable list and its timestamp. Hover
over the catalog status to see the last update and any warning.

**Downloads** and **Rescan files** work offline. The scanner checks managed
release folders under `roms/` and `disks/` in the active workspace. It reports
damaged releases without hiding intact ones. Keep each release's
`.msx-media.json` with its images. It records original archive names, member
paths, source URLs, version, language, sizes and SHA-256 hashes. The download
badge matches the system, media type and complete set of source URLs.
Play checks the manifest and local files again before loading.

Studio extracts validated files under portable names with stable identity
suffixes. Original bytes stay intact. Studio reuses an identical
release and refuses to replace edited files. ZIP data stays in bounded
memory. A cancelled job cleans its staging files. A release already committed
to disk stays available, and cancellation suppresses automatic launch.

## FM-PAC and personal saves

At startup, Studio mounts `roms/fmpac/fmpac.rom` in cartridge 2. You can
replace or eject it during the session. Reset respects that choice.
The [installer](../packaging/README.md) supplies a blank slot-2 battery.
Studio creates it only when the file is missing and the ROM identity matches.
An existing save takes priority. The built-in MSX-MUSIC device provides no
cartridge SRAM.

To migrate an older save manually, close Studio normally and back up the
destination. Copy a valid `roms/fmpac.rom.sram` from the read-only reference
into the active workspace using the filename below for the original FM-PAC.

```text
local/saves/cart2-FMPAC-3cfe44646b69a622656b96305f1b975f48ca018839f7946895f7a1352d9720aa.sram
```

A canonical PAC2 file is 8,206 bytes with the 16-byte `PAC2 BACKUP DATA`
header and 8,190 bytes of SRAM. Copy it unchanged and compare hashes.
Studio also accepts a legacy 8,192-byte raw image and uses its first 8,190
bytes. A bare 8,190-byte payload needs a PAC2 header. Reopen Studio and use
the matching game's **S-RAM** load option where supported.

The verified 64 KiB PAC2OPLL ROM has SHA-1
`9d789166e3caf28e4742fe933d962e99618c633d`, listed in the
[openMSX FM-PAC definition](https://github.com/openMSX/openMSX/blob/master/share/extensions/fmpac.xml).
