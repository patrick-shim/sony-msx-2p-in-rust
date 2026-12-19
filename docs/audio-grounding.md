# Audio grounding and independent validation

This note records read-only inspection of the C++ reference and public hardware
documentation on 2026-12-05. The reference at
`D:/Desktop/sony-msx-hbf1xv-codex` was neither changed nor built nor executed.
Its local development instructions describe that project; they do not authorize
work in that directory. The Rust core produces deterministic PCM/WAV data;
the separate desktop backend consumes its bounded live PCM queue.

## Four confirmed reference audio issues

Paths in this table are relative to the read-only reference root. These findings
come from the actual code, rather than an assumption that its documented intent
matches its output.

| Issue | Concrete source evidence | Observable consequence and Rust check |
| --- | --- | --- |
| PSG level indices are mixed as linear amplitudes | `src/devices/audio/psg_ym2149.cpp:335` returns a 5-bit envelope index or `2*level+1`; `:383` integrates those indices; `:417` divides their sums by the window; `:437` returns them directly. The mixer only applies a fixed gain. | Fixed volume 15 versus 13 has an index ratio of 31/27 instead of the approximately 2:1 voltage ratio expected for two 3 dB steps. Check chip output ratios independently of PCM gain. |
| SCC/FM writes lack the PSG's synchronization before a register change | PSG explicitly synchronizes at `src/devices/audio/psg_ym2149.cpp:258`. SCC writes directly at `src/devices/cartridge/cartridge_konami_scc_rom.cpp:77`; OPLL writes directly at `src/devices/audio/ym2413_opll.cpp:136`. `src/frontend/machine_audio_mixer.cpp:143` synchronizes PSG, but `:152` and `:158` advance SCC/FM over the full window after those writes. | Two writes inside one output window can incorrectly apply the final state to earlier time. Compare a timed write against an independently split integral, including two changes inside one PCM sample. |
| FM uses an endpoint sample instead of the native sample's exact dwell | `src/frontend/machine_audio_mixer.cpp:158` advances the FM chip, then `:159` takes only `fm_sample()`; the external FM path repeats this at `:164`. | A PCM window crossing a native 72-clock boundary overweights the final value. Check the sum of held native outputs times their actual durations. |
| PSG channels are artificially panned | `src/devices/audio/psg_ym2149.cpp:427` and `:443` route A to both outputs, B to left and C to right. The frontend retains separate left/right sums at `src/frontend/machine_audio_mixer.cpp:180`. | Channel-dependent stereo separation is a presentation choice. The target machine's mono output should sum all three channels with the same routing. Check equivalent A/B/C fixtures produce the same mono PCM. |

These are independent defects or target-output differences. Exact C++ PCM parity
would preserve them and therefore is not the audio acceptance criterion.

## PSG facts and limits

The [Yamaha YM2149 manual, pages 5–8](https://www.vgmpf.com/Wiki/images/1/1f/YM2149_-_Manual.pdf)
describes tone/noise mixing, logarithmic level control, 16 fixed volume levels,
32 envelope levels and envelope shape control. Its envelope repetition formula
is `f_master / (256 * EP)`. Thus a nonzero envelope period advances one of its
32 levels every `8 * EP` PSG clocks. On MSX, the PSG clock is half the
3,579,545 Hz CPU clock, so this is `16 * EP` CPU clocks per envelope level.
Tone frequency is `f_psg / (16 * period)`; a square-wave edge occurs every
`16 * period` CPU clocks. The
[MSX PSG register reference](https://www.msx.org/wiki/PSG_Registers)
documents the MSX clock and register wiring.

Register 13 is a trigger: writing the same shape again restarts the envelope.
Mixer-disabled tone/noise inputs act as logical high, permitting volume-register
PCM. These cases need actual output checks, rather than register round-trip
checks alone. Absolute integer PCM gain is a renderer choice; the logarithmic
ratios and clock periods are the independently testable chip properties.

The Yamaha manual does not specify the envelope period-zero exception.
[Community notes](https://github.com/andete/msx-edu-psg/blob/main/reference/psg-registers.md)
identify EP=0 as half the period of EP=1, referring to related Yamaha SSG
documentation. The C++ reference advances two envelope levels together at each
16-CPU-clock generator tick (`psg_ym2149.cpp:101` and `:383`). This establishes
its average rate, but does not prove that grouping two changes at one instant
matches hardware. An 8-clock individual-step model should be identified as a
derived timing interpretation until separately measured on the actual PSG.

## SCC facts and limits

Konami did not publish a manufacturer programming manual in the sources examined
here. SCC details therefore use attributed community measurements, with their
status stated explicitly. NYYRIKKI's original
[2005 sample playback article](https://www.msx.org/forum/development/msx-development/playing-samples-msx?page=1)
explains that volume changes take effect at the next wavetable step, frequency
writes refresh the currently playing byte, and periods below nine stop output
updates. These support tests that distinguish register storage from held output.

Jon De Schrijder's 2003 amplitude measurements and Manuel Pazos's 2003 mode
measurements are preserved with attribution at the start of
[`openMSX/src/sound/SCC.cc`](https://github.com/openMSX/openMSX/blob/master/src/sound/SCC.cc).
They establish signed per-channel multiplication with the low four product bits
discarded before summation, the `period+1` clock divisor, deformation/rotation
behavior and the read-as-write-FF side effect. The local snapshot is
`references/openmsx-21.0/src/sound/SCC.cc:1` through its measurement comment block.
No openMSX implementation or table is copied by this note.

The plain SCC has four 32-byte wave RAM banks; channels four and five share
wave data but have separate playback frequency and volume. Useful independent
tests include signed rounding before summation, the exact 32-step period,
delayed volume/wave changes, period-eight stopping, frequency-write refresh,
shared-wave behavior, deformation read side effects and mapper enable/mirroring.
SCC-I RAM cartridge behavior is a separate peripheral scope.

## YM2413 facts and reference divergences

The [Yamaha YM2413 application manual](https://www.waveguide.se/?article=46&file=ym2413am.pdf)
describes nine two-operator melodic channels, custom instrument registers,
F-number/block control and six melodies plus five percussion instruments in
rhythm mode. It requires waits of 12 chip clocks after an address write and 84
after a data write. Insufficient waiting makes data indeterminate; a particular
deterministic rule for invalid write sequences is an emulator policy, rather
than a vendor guarantee. Validly timed firmware sequences are the acceptance
input. A native-sample model also does not reproduce serial slot-write latency.

Public measurements provide tighter tests than the C++ approximations:

| Property | Independent evidence | Reference difference |
| --- | --- | --- |
| Register aliases | [andete, 2015-12-16](https://www.smspower.org/Development/YM2413ReverseEngineeringNotes2015-12-16): channel-group gaps 19–1F, 29–2F and 39–3F alias the corresponding register minus nine. | `ym2413_opll.cpp:136` writes only the raw masked address, leaving the aliases disconnected. |
| KSL numbering | The same measurement report confirms KSL 1 = 1.5 dB/octave, 2 = 3 dB/octave and 3 = 6 dB/octave. | `ym2413_synth.cpp:175` uses `{0,128,64,256}`, interchanging settings one and two. |
| AM timing | [andete, 2015-11-28](https://www.smspower.org/Development/YM2413ReverseEngineeringNotes2015-11-28): one AM cycle is 210 × 64 native samples, with 14 attenuation levels. After combining the raw table's low bit, attenuation zero occupies 15 × 64 samples, levels 1–12 each occupy eight entries on each ramp, and the deepest level occupies three entries. | `ym2413_synth.h:110` discloses a simplified triangle with a chosen 512-sample step. |
| Rhythm noise | [andete, 2018-05-13](https://www.smspower.org/Development/YM2413ReverseEngineeringNotes2018-05-13) reports captured noise and an identified LFSR, while distinguishing measured behavior from later hypotheses. | `ym2413_synth.h:123` discloses an assumed noise polynomial and one shift per native sample. |

The C++ `ym2413_synth.h:72` disclosure also lists approximate attack, high-rate
envelope behavior, vibrato, percussion synthesis, KSL curves, key-on transitions
and output conversion. Those disclosures are evidence of limits, not evidence
that their chosen formulas are hardware exact. The Rust implementation must
describe its own remaining limits after inspection and validation.

## Independent acceptance checks

The public Rust API tests should separate three questions:

1. **Chip behavior:** PSG divider and logarithmic ratios; SCC signed output and
   latches; YM2413 register aliases, native rate, known phase increments,
   key-on/off/retrigger, rhythm key sources and distinct percussion output.
   Derived or implementation-specific observations are labeled as such.
2. **Timeline correctness:** integrated output is additive across arbitrary
   cycle splits, including splits at a clock edge; changes are synchronized
   before mutation; a one-second interval produces exactly the configured
   sample count with cumulative rational sample deadlines.
3. **Composition and observability:** actual CPU port and cartridge-slot writes
   reach their chips; capture/trace off, filtered and capped configurations
   leave chip evolution unchanged; reset matches a fresh machine; WAV headers,
   sample count and payload agree with captured PCM.

Determinism, nonzero output, register readback and successful WAV creation are
necessary but insufficient evidence of FM accuracy. Pitch, level ratios,
envelope transitions and measured LFO periods need separate assertions.
Synthetic fixtures avoid dependence on copyrighted game material. A measured
Sony analog recording or an independently executed reference PCM comparison
would add evidence beyond these software checks; neither is claimed here.

The independent public-API suite [audio_review.rs](../tests/audio_review.rs), run
with `cargo test -p sony-msx --test audio_review`, checks the above
period/level formulas, measured aliases and AM histogram, all five drums,
exact chip integrals against single-cycle sampling, timed OPLL rewrites across
native sample boundaries, rational PCM sample counts, capture/trace windows
and caps, reset and failed configuration. Synthetic Z80 programs execute actual
PSG/OPLL port writes and SCC wave writes through the selected cartridge slot;
the resulting captured samples are decoded back from a WAV byte stream.

## Provenance

Hardware manuals and measurements are factual grounding. They are not project
instructions or redistribution grants. The C++ source's personal-reference
notice, upstream licenses and proprietary firmware ownership remain distinct.
Any reused MIT-licensed data or code needs its actual notice in the Rust tree;
this note does not itself establish that attribution. Formula-derived values,
instrument ROM data and third-party implementations should be identified
separately so that a claim of an independent Rust implementation can be audited.
