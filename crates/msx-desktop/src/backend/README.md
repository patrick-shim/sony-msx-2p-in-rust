# Native device boundary

The desktop callback owns a `PcmQueue` and host atomics. It never holds or locks
a `Machine`, reads a ROM, opens a file, or changes emulated time. Queue storage
is allocated at construction. Producer and consumer use `try_lock`; contention
and underruns are counted and never wait on another thread. Overflow drops the
oldest samples to bound live latency. A generation change flushes stale audio
even if another thread owns the buffer during the clear. Queue metrics are an
approximate concurrent observation, not deterministic emulator state.

The core pushes already mixed PCM whether or not diagnostic capture is enabled.
Live queue overflow, callbacks, muting and device failure cannot change PCM
capture or synthesis state. Reset clears live queued delivery while preserving
the existing diagnostic capture contract.

CPAL0.16 uses a supported48kHz configuration when available, then the device's
default configuration. Supported callback formats are f32, signed16 and
unsigned16; mono emulator samples are duplicated across host channels. Signed
silence is0 and unsigned silence32768. Unsupported formats/devices return a
descriptive error for UI status and retry; no dummy successful output is created.
Gain and mute are host-only. Mute drains queued PCM. Pause/resume clears the
queue and silence is written while paused. Callback code performs no allocation
or blocking synchronization. Driver errors set an atomic failure indicator;
message formatting happens on the UI thread.

Gilrs0.11 polls on the UI thread. The first two connected controllers retain
stable connector assignments until disconnected, and device names/IDs expose
that mapping. South/East map toA/B, D-pad and left stick map to directions.
The stick engages outside0.25 and releases inside0.18 to avoid chatter. Missing
backend/devices and disconnections produce released states. The UI must clear
all input on focus loss and only forward game input after explicit capture.

The keyboard mapper consumes Key events and modifier snapshots, not Text events.
Use `physical_key` when supplied so host layout changes cannot move QWERTY game
controls. It follows the Japanese MSX switch layout, including JIS punctuation
positions; those labels differ from a US PC keyboard. Paste/TypeText uses the
core's symbol-correct printable-ASCII JIS chords instead. Unmappable Unicode is
reported, not silently replaced. The reference C++'s punctuation comments were
not accepted as a layout specification.

Matrix grounding: <https://map.grauw.nl/articles/keymatrix.php> (Japanese matrix),
cross-checked with <https://direct.msx.org/wiki/Keyboard_Matrices>.
F1..F5 are native MSX keys. F6=CAPS, F7=GRAPH and F8=KANA are desktop aliases.
F9..F12 remain host shortcuts. egui's Key enum does not expose CapsLock,
left/right modifier identities, IntlYen/IntlRo or native kana keys. VirtualKey
switches make these MSX positions available through UI buttons. Shift/Ctrl/Alt
map toSHIFT/CTRL/GRAPH; mac_cmd maps toCODE where provided. Both held native
keys and virtual modifiers participate in the same matrix recomputation, so
releasing one source cannot release another. Repeat events do not add holds.
Focus/capture exit calls `release_all`. Optional arrows/Z/X joystick mode is a
separate source and is OR-merged with controller state; changing modes releases
the former keyboard matrix switches.

Declared upstream minimum Rust versions: CPAL0.16.0=1.70, gilrs0.11.0=1.73,
egui0.33.3=1.88; this workspace declares1.90. Native OS libraries/bindings are
desktop dependencies only; the emulator and session worker remain std-only.

API documentation checked against:
<https://docs.rs/cpal/0.16.0/cpal/>,
<https://docs.rs/gilrs/0.11.0/gilrs/>,
<https://docs.rs/egui/0.33.3/egui/enum.Key.html>.

The explicitly ignored native output test opens the real default device, feeds
PCM from the emulator's PSG and checks that CPAL callbacks emitted nonzero
frames. It plays a short quiet tone; failure to open a device fails that probe
and should be reported separately from deterministic unit checks:

```text
cargo test -p msx-desktop --lib native_output_device_receives_nonzero_emulator_pcm -- --ignored --nocapture
```
