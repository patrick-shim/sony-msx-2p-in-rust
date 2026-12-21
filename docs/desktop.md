# MSX Studio desktop guide

The top bar controls power, playback, sound, **Tools** and **Library**.
The media tray sits to the right of the screen or moves below it in taller
windows to leave more room for the picture. Hover over a control, lamp or
shortened filename for details.

## Start and keep your data

Run the installed application, or use Rust 1.90 or newer from a prepared
[development workspace](../README.md).

```sh
cargo run --release -p msx-desktop --bin sony-msx-desktop
```

[Installers](../packaging/README.md) include the Sony firmware, FM-PAC
and a blank slot-2 battery. Windows setup and macOS first launch provision
only missing workspace files. Existing firmware, saves, disks and preferences
stay in place. If the BIOS is missing or invalid, use
**Tools → Diagnostics → Choose BIOS folder**.

An explicit `--workspace` directory takes priority over the installer’s
remembered location. The default per-user locations are
`%LOCALAPPDATA%\MSX Studio` on Windows and
`~/Library/Application Support/MSX Studio` on macOS. Back up the whole
workspace, including `local/`, `roms/` and `disks/`. The installation
directory is separate.

## Power and shortcuts

**Power** saves writable media and batteries before switching off.
If a paused drive is busy, resume and let it finish before trying again.
Powering on starts a fresh boot with the mounted media. **Restart** also
boots from firmware and retains the previous pause setting. Save a
checkpoint first if you need to resume the running program exactly.

| Control | Action |
| --- | --- |
| Click the picture or select **Keyboard** | Send physical keys to the MSX |
| F9 | Pause or resume |
| F10 | Step one frame while paused |
| F11 | Toggle fullscreen |
| F12 | Release input and cancel a boot CTRL hold |
| Ctrl+PageDown / Ctrl+PageUp | Next or previous queued disk, wrapping at both ends |

Losing focus releases input. Execution and audio continue in the background
by default. **Tools → Input → Pause when window loses focus** changes this.
Click the picture to recapture keys after returning.

For games that require CTRL on boot, use **Tools → Diagnostics → Restart with
CTRL held**. Studio releases CTRL at guest frame 900 or when you press F12.
**Memory expansion** offers 64, 128, 256 and 512 KiB. **Apply & restart**
saves media before changing RAM.

## Picture and sound

**Fit 4:3** keeps a fixed TV-shaped frame. **Pixels** uses whole zoom steps
where space permits, based on 256 columns and 192 or 212 active rows.
A 512-dot screen keeps the same physical width. Woven 384/424-line frames
use the corresponding 192/212-line height. Both modes show the full picture.
Fullscreen hides the controls during play. Move the pointer to the top edge
for **Exit fullscreen**, or press F11.

**Tools → Picture** shows the active graphics device. Studio prioritizes
compatible hardware through Direct3D 12 or Vulkan on Windows and Metal on
macOS. Native frames scale directly to the display. When the hardware
path is unavailable, CPU scaling uses a bounded 1440×1080 intermediate
image. A software adapter or an OpenGL window must still be available.

In wider windows, press **Sharp** or **Smooth** above the screen to switch filters.
Both are always available under **Tools → Picture**.

- **Sharp** is the default. It preserves solid pixel blocks at integer
  zoom and blends edges by pixel coverage at fractional zoom.
- **Smooth** uses cubic interpolation with limited color overshoot.
- **Soft scanlines** adds a display effect. These choices leave guest
  graphics registers and timing unchanged.

**V9988 HD** in the same panel loads an HD pack folder, toggles 2.5D
lighting and records new tiles while you play. See the
[V9988 guide](v9988.md).

Select the volume percentage to open the same panel. Playback starts at
70% with 18 dB boost. Volume, mute, boost and peak limiting affect playback
only. System volume and recorded PCM remain unchanged. The level meter
shows output samples. Actual loudness depends on the audio device.

## Keyboard and controllers

F1–F5 reach the MSX function keys. F6, F7 and F8 operate CAPS, GRAPH and
KANA on the Japanese keyboard matrix. **Tools → Input** also provides
switch buttons and a BASIC command box for typing supported ASCII.

**Keyboard game controls** maps arrows and Z/X to joystick port 1 while
keyboard capture is active. The panel lists connected controllers and
assigned ports. Focus loss or disconnection releases input. Host text
fields take priority. Physical controller operation remains unverified.

## Personal media and downloads

Use **Open ROM** or **Open disk** for your own files. Drag one ROM or a set
of disk images onto the window. Mixed selections are rejected. **Library → Downloads**
contains only [Library-managed releases](library.md).

### Cartridges

Keep **Auto-detect** selected unless you know the board.
Studio checks [content identities and mapper evidence](rom-detection.md).
An ambiguous ROM prompts for a compatible profile. Successful insertion
saves outgoing media and reboots. A failed save or cancelled selection
keeps the existing machine. ROMs stay read-only. Cartridge batteries are
stored by connector, profile and ROM identity in `local/saves/`.

### Drive A

Opening a DSK or supported DMK image mounts it write protected.
Use **Restart** for a boot disk. Leave the machine running for a data swap.
**Native** is the default. Choose **Turbo** while the drive is idle to shorten
mechanical waits without speeding up the CPU. See [drive timing](fdd-timing.md).

| Disk options | Effect |
| --- | --- |
| Queue disks | Mount the first of up to 64 images in the selected order. |
| Manage disk queue | Reorder or remove entries, then apply. The current disk stays mounted. |
| Create writable copy | Save an editable copy in `local/disks/` and update its queue entry. |
| New blank 720K | Create a new FAT12 disk. |
| Save disk and battery data | Flush pending disk and battery changes. |

The queue lasts for the session. A position such as **[2/3]** changes only
after a successful swap. **[-/3]** means the mounted disk is outside the
queue. If a disk is busy, missing or cannot be saved, Studio keeps the
current mount and reports the problem.

## Checkpoints and tape

**Tools → State / tape** offers ten quick slots and separate state files.
Loading restores a paused machine with input released. Writable disks and
batteries use a separate restored timeline to preserve the originals.
See [save states](save-states.md) for asset and format requirements.

The same panel opens CAS 1200/2400 and PCM WAV tapes. Use normal Sony BASIC
tape commands to load a program. Stop recording before exporting a new WAV.

## Status lamps and diagnostics

| Lamps | Meaning |
| --- | --- |
| PWR / RUN / PAUSE | Power, execution and pause state |
| DISK / MOTOR / READ / WRITE | Disk present or busy, motor and recent transfers |
| LOCK / DIRTY | Write protection and unsaved disk or battery changes |
| ROM / SRAM / AUTO | Cartridge present, battery support and automatic identification |
| KEYS / CAPS / KANA / BOOT | Key routing, keyboard LEDs and boot CTRL |
| AUDIO / LIB / I/O | Audio available and unmuted, Library activity and host work |
| REC / ERR | Bounded tracing and a current error |

Open **Log** or **Details** for session activity. Dismissing a notice keeps
unsaved changes intact. **Tools → Diagnostics** enables bounded tracing.
**Capture** saves the frame, recent audio and enabled traces under
`artifacts/desktop/`. For playable checkpoints use **State / tape**.

## Updates

New installations check for stable GitHub releases at launch and every
24 hours. Studio verifies the matching installer's SHA-256 digest, downloads
in the background and starts setup after a successful save on normal quit.
A failed save or discarded changes prevent automatic installation. macOS
opens Installer and may require approval. Portable builds update manually.

Use **Tools → Updates** to change these choices or check immediately.
Previous preferences are preserved. On upgrades from 1.1.0, enable automatic
download and **Install after saving on quit** if needed.

The display geometry follows the doubled high-resolution dot clock in the
[Yamaha V9958 data book](https://www.vgamuseum.info/images/doc/yamaha/v9958.pdf).
See [branding credits](../crates/msx-desktop/assets/branding/ATTRIBUTION.md)
and [current validation](validation.md) for sources and compatibility limits.
