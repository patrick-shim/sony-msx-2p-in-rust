# Deterministic PSG, SCC and YM2413 audio

The audio subsystem implements synthesis and reproducible mono PCM delivery. It
is safe Rust using the standard library; it does not build, link or execute a
C/C++ sound library. The original C++ reference remains strictly read only.
FM preset data provenance and its MIT notice are retained in
[`NOTICE.md`](../src/devices/ym2413/NOTICE.md).

## Component ownership

| Location | Concern |
| --- | --- |
| `src/devices/psg.rs` | YM2149 register bus, tone/noise/envelope clocks and nominal logarithmic DAC |
| `src/devices/scc/` | SCC/SCC+ wave RAM, five independent counters, output latches and deformation modes |
| `src/devices/ym2413/mod.rs` | Native FM clock, operators, feedback, channel/rhythm synthesis and key routing |
| `ym2413/envelope.rs`, `patch.rs`, `tables.rs` | Envelope transitions/rates, register/instrument decoding, integer mathematical tables |
| `src/devices/cartridge/` | ROM/RAM banking and SCC/SCC-I memory-window decoding |
| `src/audio/clock.rs` | Rational output sample deadlines |
| `src/audio/mixer.rs` | Integer gains, mono summing, DC blocker and PCM saturation |
| `src/audio/capture.rs`, `trace.rs` | Separate optional bounded recording sinks |
| `src/audio/mod.rs` | Owns PSG/internal OPLL, independent SCC/FM-PAC engines in both connectors, click mixing and the PCM clock |
| `src/machine/` | Sony slot/port routing and bus-cycle clock advancement |
| `src/diagnostics/audio.rs`, `src/host/audio.rs` | WAV encoding, protected files, read-only cartridge loading and delivery |

`AudioSystem` owns its chips. Mapper logic owns immutable ROM storage and
address decoding. The machine temporarily borrows each component per access;
there are no owner references, sound callbacks into the CPU, shared mutable
graphs, global loggers or host-clock-driven synthesis. The core never accesses
files or audio-driver APIs.

## Clock and output contract

All chip time is expressed in the machine's 3,579,545 cycles/second, including
S1985 opcode waits. A chip's `advance(cycles)` returns an exact signed integer
integral of held output level times dwell cycles. The completing cycle belongs
to the old level; the new level applies after the edge. A zero advance has no
effect. Integrals and chip state are independent of how an interval is split.

Every sound-affecting register write/read first advances synthesis to its
CPU bus-transfer timestamp, after the applicable memory or I/O cycles. This
includes SCC deformation reads and cartridge replacement/removal. Internal CPU
cycles and opcode waits also advance audio; remaining instruction tail clocks
are paid once. Turning capture or tracing off does not stop the chips or change PCM.

PCM sample `n` ends at `ceil(n * 3579545 / sample_rate)`. The exact cycle
integrals for that window are averaged with symmetric nearest-integer rounding,
half away from zero. This avoids frame-rounded budgets, fractional sample drift,
and sampling only the final FM native value. One emulated second produces
exactly 48,000 output frames at the default rate, or the requested count at
44.1/96 kHz and other supported rates.

Mixing is mono, matching the machine's output. Presentation gains use Q8
integers: PSG=256, SCC=4096, YM2413=256, master=128. These align integer output
scales and provide headroom; they are not a measured Sony analog gain calibration.
The deterministic optional DC blocker uses Q16 state and
`a = floor(65536 * fs / (fs+126))`, approximately a 20 Hz high-pass corner.
`--audio-no-dc` disables it for digital-level probes. Conversion saturates at
signed 16-bit limits and counts clipped frames instead of wrapping.

Output rate and gain configuration are validated transactionally before time
advances. Capture/tracing can be changed later. `reset(now)` advances first,
resets chip/filter state and preserves the monotonic output clock, previously
recorded samples, and the earlier dwell of any current PCM window. A fresh
`AudioSystem` starts a new time epoch. Cold SCC reset and the separate hardware
control-latch reset are explicit operations.

## Chip coverage

| Chip | Implemented and tested |
| --- | --- |
| YM2149 PSG | Three 12-bit tone periods, MSX half-clock division, five-bit noise period and 17-bit LFSR, all sixteen 32-level envelope shapes/retriggering, mixer gates, fixed/envelope volume, logarithmic DAC, equal channel weight, MSX register/joystick direction wiring |
| Plain Konami SCC | Five signed 32-sample voices, shared channel 4/5 waveform, 12-bit period plus one divider, stop at periods 0..8, four-bit volumes, per-channel truncation, output latches, enabled/disabled counter continuity, mirrors, rotation/read-only/frequency deformation and side-effectful test reads |
| YM2413/OPLL | Nine two-operator voices, 19-bit phase, multiplier table, one custom and fifteen preset instruments, live custom patch changes, damp/attack/decay/sustain/release, feedback, key-rate/level scaling, AM/PM, half-sine selection, five rhythm voices/noise/phase relations, volume nibbles and measured register aliases |

YM2413 produces a held native sample every 72 master cycles. The implementation
uses constant integer logarithmic sine/exponential tables, integer phase and
envelope state and measured LFO patterns; it has no runtime `sin`, `pow`, libm
or floating-point initialization. Tests check 640 combinations of frequency,
block and multiplier, an A440 carrier, envelope/key behavior, AM histogram,
rhythm uniqueness, and partial native-sample integration. The sine quantization
oracle permits at most 4/2048 error against the mathematical waveform.

Both unexpanded cartridge connectors support independent SCC or FM-PAC engines.
SCC bank/control mirrors and masked `3F` enable decoding are handled by the
cartridge; the chip map occupies 9800..9FFF, not the low ROM mirror. Disabling
that mapped window does not mute voices or stop phase. Classic/extended SCC
and other supported boards have separate profiles; see [cartridges](cartridges.md).
SCC-I sound cartridges support their independent fifth waveform and SCC+
register layout. Their volatile RAM and mode registers are distinct from battery
SRAM. Arbitrary RAM-cartridge boards remain outside these explicit profiles.
The legacy `--scc-rom`
shortcut retains its slot-one, power-of-two 32..512 KiB restriction.

## Host controls and artifacts

Run from the workspace and choose new output names:

```powershell
cargo run --release -- boot `
  --type "SOUND 0,254:SOUND 1,0:SOUND 7,62:SOUND 8,15" `
  --audio-wav artifacts/psg-01/audio.wav `
  --audio-rate 48000 --audio-limit 1440000 `
  --audio-trace artifacts/psg-01/events.tsv

$music = "CALL MUSIC(0,0,1)`nPLAY #2,""T120V15O4L4CDEFGABO5C"""
cargo run --release -- boot --type $music --settle-frames 300 `
  --audio-wav artifacts/fm-01/audio.wav --audio-limit 2400000 `
  --audio-trace artifacts/fm-01/events.tsv

cargo run --release -- boot --scc-rom local/cartridges/game.rom `
  --audio-wav artifacts/scc-01/audio.wav

```

`--audio-wav` enables bounded PCM capture. The default cap is 1,440,000 samples
(30 seconds at 48 kHz); the hard maximum is 64,000,000. Start/end cycles are
controlled by `--audio-start-cycle`/`--audio-end-cycle`. The start is inclusive
and the end exclusive, based on PCM frame-end timestamps. `--audio-rate` accepts
8,000..192,000 Hz. Rate changes the output clock, not chip clocks. Reaching a
cap stops storing samples and increments the reported dropped count; synthesis
continues. A recording may be empty if execution never reaches its window.

`--audio-trace` records timestamped chip selection/register writes, SCC bank
changes/attachment and reset. `--audio-trace-reads` includes reads, and
`--audio-trace-samples` includes each PCM frame with individual chip averages,
mixed PCM and clipping. Independent cycle windows and caps use
`--audio-trace-start-cycle`, `--audio-trace-end-cycle`, `--audio-trace-limit`.
The cap defaults to 10,000 events with a maximum of 1,000,000. Optional categories
do not consume the cap when filtered out. The footer reports recorded/dropped
counts. Tracing never repeats hardware reads or suppresses their side effects.

WAV is little-endian RIFF, mono signed-16-bit PCM. File/flush errors are explicit.
Both WAV and trace delivery are attempted even after a boot budget failure;
disk write-back still takes precedence. Diagnostic destinations use protected
create-new outputs under workspace `artifacts/`, never the read-only reference.
Cartridge files are read only and have bounded, size-checked loading. State
dumps include all chip/sampler snapshots. Maintained chip and host tests generate
their own synthetic inputs without needing copyrighted game assets.

## Corrections and limits

The C++ source's linear-index PSG output is replaced by a logarithmic DAC.
SCC/FM accesses synchronize before changes instead of retroactively applying
new registers to a whole output window. FM partial native samples are integrated
instead of point sampled. Physical mono replaces pseudo stereo channel panning.
YM2413 measured aliases, key scaling, AM patterns and rhythm details also improve
the source approximations. Independent evidence and exact reference locations
are recorded in [audio-grounding.md](audio-grounding.md).

This is a deterministic behavioral model, not a guarantee of chip-identical
PCM. Register accesses use CPU bus-cycle timestamps, while OPLL synthesis
updates at native sample boundaries. The physical 18-slot pipeline and forced
12/84-clock write rejection are not modeled. The selected
empirical MIT melody patches are not claimed to be a verified Yamaha mask-ROM
dump. Analog DAC multiplexing/nonlinearity, serial test-port readout and output
circuits are not modeled. PSG DAC values are nominal; the zero-period envelope
fine phase is a disclosed assumption. SCC C0-mode bus noise and uncertain live
period-change rotation phase are not hardware-certified. Actively driven PPI
click is mixed; cassette audio monitoring remains outside the sound path.

Window integration is a box filter with a sinc response. It reduces ultrasonic
aliasing but is not an ideal band-limited resampler; high harmonics may alias.
The output DC blocker is a specified digital delivery filter, not a Sony analog
circuit simulation. Independently clocked SCC/FM-PAC devices occupy both
connectors and actively driven PPI C7 click audio. PCM frame fields aggregate
SCC voices and OPLL voices respectively; snapshots retain each external chip.
Host output and pacing belong to the separate [desktop](desktop.md) backend,
which consumes a bounded PCM queue without changing chip evolution.

## Verification

The suite includes formula/level/state oracles, all PSG shapes, noise and reset,
SCC latching/truncation/deformation/mapping, FM envelopes/LFO/rhythm, bulk versus
one-cycle integration, exact sample counts, capture bounds, tracing equivalence,
and PCM/WAV payload checks. Real Z80 programs access all three devices through
actual CPU ports and cartridge slots. Separate CLI processes produce identical
WAV bytes with tracing on/off and retain bounded outputs after a boot failure.

Real-asset acceptance executes the original Sony ROMs: BASIC SOUND produces
the expected CPU/(32*254) tone over exactly one second of PCM; CALL MUSIC and
PLAY mode 2 key the YM2413 and generate a substantial unclipped FM waveform.
Missing assets fail explicitly. These tests do not substitute CPU/BIOS traps or
preload register values on behalf of the firmware.

Maintained checks are [chip/composition review](../tests/audio_review.rs),
[host WAV delivery](../tests/audio_host.rs), [Sony BASIC audio](../tests/bios_audio.rs)
and [live queue contracts](../tests/live_pcm.rs). The
[signal metrics](../tests/audio_signal_metrics.rs) measure PCM pitch and
fundamental amplitude at 8, 44.1, 48 and 96 kHz against independent clock/level
formulas. They account for the output box-filter aperture, OPLL native-sample
hold and signed SCC product levels; OPLL writes observe the documented 12/84
clock waits. These checks do not establish analog recording equivalence.
Native callback tests remain
separate from deterministic synthesis and subjective listening; see
[current validation](validation.md).
