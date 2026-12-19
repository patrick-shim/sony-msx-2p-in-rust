# Game launch and coverage

The supplied inventory spans **66 paths / 57 unique images**: 21 unique ROMs
(including FM-PAC) and 45 disk paths / 36 unique disks. Aliases and data/user
disks are distinct from independently bootable games. All disk cylinders,
sides and sectors have a lossless WD2793 read sweep: 26,173,440 bytes, zero
writes or read errors. The collection harness verifies before/after hashes.
Boot/scene checks do not certify every stage, save slot or full campaign.

Original media, the C++ reference and current user saves are read-only inputs.
Guest writes use owned in-memory/temporary copies. Captures, logs, checkpoint
probes and installers under test are not repository/release contents.
Maintained tests are linked in [current validation](validation.md).

## Launch and media ownership

Library Play or Open ROM uses Auto-detect and the ordinary Sony boot path.
Exact identities apply to those bytes, including conversions and patches; a
renamed filename never determines hardware. Unknown modified dumps may need a
manual profile. Slot 2 retains FM-PAC. Click the display to capture keys; F12
releases them. F1–F5 reach the guest. Keyboard game controls maps arrows/Z/X
to joystick port 1. Physical-gamepad testing was declined.

Disks open protected. Use **Create writable copy** for setup/save writes. Boot
the boot disk, then swap the requested data/user disk without restarting.
Ctrl+PageDown/PageUp cycles the ordered queue. Busy swaps fail while retaining
the mounted image. Data/save disks need not boot independently. DMK retains
decoded MFM physical track metadata; raw DSK cannot invent missing protection.

Preserved writable copies remain under `local/disks/`, including Laydock pilot,
Rune Worth User C, Ys II user, Ultima character, Sangokushi user, configured
Gradius III and Native-validation disks. Profiles/settings, the migrated FM-PAC,
its pre-import backup and provenance remain user data and are never cleanup targets.

## Cartridge families and actual input flows

| Images / group | Automatic board and observed behavior |
| --- | --- |
| Aleste 2 2 MiB conversion | KonamiSCCExtended; Area 1 shooting, enemies, weapons and HUD |
| Firebird 139264 | KonamiSCC; jungle play; bank16 must not be trimmed |
| King's Valley II | KonamiSCC; confirm NORMAL after title, allow pyramid introduction, then Stage01 movement |
| Original / English Metal Gear | Konami; original radio advances with Return, translated radio with Space; wait for the entrance walk before movement checks |
| Metal Gear 2 | KonamiSCC; opening radio/infiltration graphics; fresh manual mission controls were not certified by this collection run |
| Space Manbow | KonamiSCC; scrolling combat, enemies and HUD |
| Sangokushi II cartridge | KoeiSRAM32; current new/load menu and battery wiring; earlier scenario/ruler/strategy evidence is separate |
| Lode Runner+ | ASCII8; title acknowledgements then ladder/gold/player stage; right/left scroll the map around the centered player |
| Patched R-Type / original Aleste | ASCII16; actual completed title/start sequence before first-stage checks |
| English Aleste / 1942 | Konami / ASCII8; translated opening and aircraft/terrain play |
| Ghostly Manor / Digital Invader | ASCII8 / Normal; active room and shooter scene |
| Vampire Killer 512 KiB smooth-scroll patch | KonamiSCC; manual stage start and movement |
| Knightmare / Gradius2 | Normal or metadata-resolved Mirrored4000 / KonamiSCC; stage input or opening/attract coverage |
| 3-D Golf | Page2 BASIC cartridge; real firmware title, course and shot progression |
| 4Gravity | Normal; automatic content identity, red then yellow tokens placed through normal numeric input |
| FM-PAC | Verified banked firmware; slot2 startup, genuine audio and in-game battery load |

Reviewed movement cases use their actual title/menu sequence. A generic late Space
can restart a game or select a transition. Monochrome stage announcements,
radio dialogues and game-over screens are not by themselves blank-renderer
failures. Maintained movement/map/ship oracles distinguish actual input from
an uncontrolled attract sequence. No ROM patch, BIOS trap or game-RAM edit is
used to obtain the tested scenes.

## Disk sets

| Set | Launch and qualified coverage |
| --- | --- |
| F1 / racing | Current circuit selector; earlier GameA/GameB transfers and queue wraps; do not boot data disks independently |
| Gradius III Legends | 512 KiB; explicit internal-FM compatibility copies derived from both original/configured disks pass the real title, first stage and ship movement with FM-PAC in slot2; supplied originals have the external-FM calling defect described below |
| Laydock2 | Current mission graphics; earlier New Data/names, both control choices, Game Start → 1 Player and pilot save/fresh Data Load |
| Load Runner | Boot disk; ladder/gold/player stage |
| Psycho World | Space → Down(Start) → Space → Yes; first stage, movement/score, complete HUD; stage-clear persistence is a separate acceptance |
| Rune Worth | Current rw-d4/DD → rw-d1/GameA → User Disc prompt; earlier UserC/GameB, world/inn save/fresh load |
| Sangokushi II disk | Current new/load/user-disk menu after CTRL for900 guest frames; earlier B/data, D/user and scenario/development/save/fresh load |
| Ultima IV (folder ultima_5) | Current title/options and alternate boot; earlier creation/Journey Onward, Data/Britain exchanges, world/Q-save/fresh load |
| Undeadline | Allow longer disk loader; forest play |
| Ys II | Boot disk1; INSERT DATADISK IN DRIVE A-RET → disk2 +Return; room/town/dialog and disk/SRAM load |
| AntiAir / Feedback | Active shooter scenes and ordinary start/input |
| 3 Wishes D1 | Japanese opening dialogue; later progression and saves unverified |

Racing disks2/3 alias F1 disks2/3; strategy disks1/2 alias Sangokushi A/B. Rune
Worth's fourth image is its boot disk. The Native/Turbo Psycho comparison checks
identical consumed bytes and the complete six-row black gap above its HUD;
no crop, fake border or game-specific rendering patch hides the split.

Gradius III's supplied driver initializes external FM-PAC from page1 RAM that
the firmware then unmaps. The genuine Sony CALSLT behavior exposes this guest
error. The explicit `gradius-iii-internal-fm` disk-utility profile creates a new
copy selecting the Sony's internal `APRLOPLL` firmware. It verifies four complete
driver hashes and FAT ownership, changes exactly 12 bytes, preserves game/config
data and emits JSON provenance. It never patches a running machine or its BIOS.
Both original-derived and configured-derived copies reach the actual title and
stage; Up/Down moves the ship from y95 to71 to120. The retained
`local/disks/gradius-iii-legends-internal-fm.dsk` derives from the user's configured
copy. Select **512 KiB RAM** before booting it; preferences remain unchanged.
Use a writable copy for subsequent game writes. External-only FM machines and
unknown/modified driver versions are outside this explicit profile.

## Save evidence

Earlier retained game workflows survived host flush and a fresh Machine:
Laydock pilot `rustsave`, Rune Worth inn (gold50022/HP355), Ys II disk slot1,
Ultima IV character/world and Sangokushi II development (gold950/land71).
These are specific workflows, not complete campaigns.

The current migrated FM-PAC additionally loaded inside **Ys II** through
F1 → LOAD → S-RAM. The visible record recovered MP103/230, EXP41522 and GOLD52176.
F4 → SAVE → S-RAM wrote another slot on a copy; the production PAC codec flushed
it, and a fresh machine loaded that slot with matching HUD values. The ordinary
migrated PAC and original disk stayed byte-for-byte unchanged. The copy preserves
all other PAC pages. A dirty SRAM revision alone is not proof of a successful
save: some games probe and restore battery bytes during startup.

Psycho World stage-clear SAVE/fresh DataLoad is **unverified** in this release;
the final boss was not defeated before the requested wind-down. Ordinary
checkpoint save states do not substitute for this game-owned path.
State restores always branch their mutable files; see [save states](save-states.md).

## Native and fidelity limits

Core/worker collection testing is distinct from native GUI testing of every
path. Earlier native sessions established BASIC input, Library play, both queue
wraps, POWER/background and idle Native/Turbo changes. The operator confirmed
full HUDs and stable motion. Still images cannot establish temporal flicker;
callback output cannot establish subjective loudness. Analog hardware capture,
physical gamepad and unplayed later transitions remain unverified.
