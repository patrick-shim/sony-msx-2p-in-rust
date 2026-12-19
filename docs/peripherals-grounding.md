# Peripheral protocols and accuracy boundaries

All timing uses the emulated 3,579,545 Hz master clock. Device and peripheral
modules perform no filesystem I/O and consult no host wall clock. The C++ tree
was read as reference material; its documents do not authorize project actions.

## Joysticks and Ren-Sha Turbo

PSG R14 bits0..5 report up/down/left/right/triggerA/triggerB, active low.
R15 bit6 selects port2 when set. R14 bit6 is the Japanese JIS layout line;
bit7 is the cassette input. R15 bits0..3 drive the two ports' pin6/7 outputs;
bits4/5 drive their pin8 common/strobe. The standard passive MSX joystick is
read with its pin6/7 outputs high and its pin8 common low. A driven-low output
dominates a released switch. The port model includes these physical gates,
which the reference C++ omitted. A controller wired to permanent ground rather
than pin8 is a different wiring variant and is not selectable here. Mouse,
paddle, touchpad and serial-controller protocols are not implemented.

Sources: [Yamaha/MSX PSG register map](https://www.msx.org/wiki/PSG_Registers),
[MSX joystick wiring and BIOS programming](https://www.msx.org/wiki/Joystick/joypad_controller).
The former clearly gives bit6=1 for port2; an opposite sentence on the latter
page conflicts with its own diagram and is not followed.

Ren-Sha gates only an already-pressed SPACE (keyboard row8 bit0) or joystick
triggerA. It periodically releases the input and never invents a press.
One shared square wave uses the Sony HB-F1XV calibration of47..221 NTSC
interrupts per50 complete periods. With speed `s=1..100`, the integer model is:

```text
interrupts = 221 - floor(174*s/100)
half_period = floor(3579545*interrupts/6000) master cycles
release = floor(cycle/half_period) mod2
```

Speed0 disables it. Calibration scalars come from the measured Sony machine
configuration documented by the reference; no external emulator algorithm or
precomputed GPL data table is included. Integer half-period rounding and phase
anchoring to master-cycle0 are deterministic model choices. The physical
slider's analog tolerance is not reproduced.

## Cassette and printer

PPI C4 is active-low cassette motor enable and C5 is the output level. Digital
tape fixtures supply one level per specified number of master cycles. The
transport cursor advances only while the motor is enabled; stopping and
restarting preserves its fractional position. End of tape reads idle high.
Recorded output changes include both motor and level, timestamped at the
actual CPU bus-write phase. Capture is optional, bounded and reports drops.
The separate `msx-cassette-image` crate decodes CAS at 1200/2400 baud and PCM
8/16-bit mono/stereo WAV into a motor-paused signal timeline. Recorded digital
output exports to WAV. Real Sony BLOAD and CSAVE→WAV→CLOAD/RUN tests cover this
path. Analog deck electronics and a physical cassette backend are not modeled.

Printer ports90/94 hold strobe in bit0 and report busy in bit1;91/95 hold data.
Only a high-to-low strobe accepts the data byte. Busy/disconnected printers do
not accept it. The default is an attached, ready capture printer, matching the
reference configuration. Other status bits read0, data/unused registers readFF.
Capture retains the first bounded bytes and counts later drops without changing
the hardware busy line. Port93/97 bidirectional direction control and printer
rendering languages are not implemented, matching the reference's explicit
scope. Host output is a separate action.

Source: [MSX2 Technical Handbook, cassette and printer interfaces](https://konamiman.github.io/MSX2-Technical-Handbook/md/Chapter5a.html),
[printer port assignments](https://direct.msx.org/wiki/Printer_programming).

## PPI, hardware pause and key-click

PPI B/C implement MSX mode0 directions and per-bit BSR without changing the mode
word. A mode-set clears B/C output latches. Input C nibbles resolve high, so row
selection and cassette/click consumers use effective pins rather than hidden
output latches. The dedicated S1985 primary-slot latch is separate: reset0,
A8 reads/writes its value, and generic portA direction/BSR/mode changes do not
unmap the boot ROM by replacing it withFF. This preserves the reference's
integrated-slot behavior; detailed S1985 direction experiments are still absent.
The existing integrated control-word readback remains available. Full strobed
8255 modes1/2 and their handshake pins are not implemented; `mode_supported()`
exposes that condition rather than claiming handshake emulation.

Source: [Intel 8255A datasheet](https://pulsar-cad.com/datasheets/65/05/00000000565.pdf),
pp3..4: mode definitions, directions, BSR and output-latch clearing. The generic
Intel portA input and write-only-control behavior are not used as an invented
replacement for the existing integrated S1985 slot/control surface.

PPI C7 changes feed the machine's separate one-bit audio DAC. The hub does not
allocate an audio edge queue or synthesize audio itself.

The Sony hardware PAUSE is an external execution gate, not the Z80 HALT
instruction and not the F4 boot flag. Machine wiring freezes CPU execution
while devices continue receiving emulated cycles. The button toggles the gate.
The speed-controller model pauses `level` of every8 VBlank frames (level0..7),
ORed with the button. That curve and toggle debounce behavior are the disclosed
reference policy, not measured MB670836 electrical timing. Interrupts do not
release the physical gate. F4 remains the Sony non-inverted reset/system flag.

Source: [Sony HB-F1XV hardware inventory](https://direct.msx.org/wiki/Sony_HB-F1XV)
and the read-only reference's MB670836 hardware notes. DRAM address multiplexing
and analog pause-switch dynamics remain outside this protocol model.

## RP5C01 clock and battery data

The four 13-nibble banks implement the time, alarm/control and 26 CMOS nibbles.
Time is BCD with a separate modulo4 leap counter in bank1 registerB. The leap
counter, not the visible year modulo4, chooses February29. It increments on
annual carry. The two-digit year wraps at100; there is no Gregorian century
exception in this hardware. MSX interprets year00 relative to1980. The default
is1988-01-01 Friday, chosen for deterministic startup, with the BIOS valid-CMOS
markerA in bank2 register0.

24-hour mode is bank1 registerA bit0=1. Otherwise hour tens bit1 is PM and the
hour counter is0..11. Noon is20h and midnight00h in the unpacked digit encoding.
The divider is emulated at16,384 internal ticks/second with exact rational
master-clock conversion and128-bit intermediate arithmetic. Normal calendar
jumps reduce complete1461-day cycles, then examine at most48 months. Combined
TEST/year/day jumps detect repeats among at most1488 date/leap states. No loop
scales with an untrusted elapsed timestamp. All16 TEST combinations are tested
for whole-versus-split equivalence through u64::MAX.

The four TEST bits independently replace seconds/minutes/days/years carry
inputs with the16,384 Hz internal clock. This reproduces the reference's
diagnostic contract. The accelerated-seconds rate is independently documented
in [the clock-chip timing discussion](https://www.msx.org/es/node/65158); the
Ricoh short datasheet labels TEST bits without explaining their complete
interaction. Simultaneous TEST details are a deterministic counter model,
not a claim to measured gate-level diagnostic behavior.

TimerEN0 stops second-and-higher counters while the lower divider keeps running.
Subsecond pauses therefore keep oscillator phase. One pending second carry is
retained across a longer stop and consumed on re-enable; the translated Ricoh
wording about a held carry is ambiguous, so this single-carry rule is explicit
policy. Elapsed stopped seconds are never queued without bound. RESET bit0
clears only the seven alarm digits. RESET bit1 clears and holds the divider
until released. Bits2/3 disable16/1 Hz outputs when set. The physical ADJ helper
rounds seconds to the nearest minute; no new MSX port is assigned to it.

The alarm pin diagnostic combines exact minute/hour/weekday/day digit equality
with enabled16/1 Hz outputs as an active-low open-drain line. It is not routed
to a Z80 interrupt. Detailed analog output and undocumented all-zero alarm
latching quirks have not been hardware validated. Reads of write-only TEST/
RESET returnFF as the MSX bus/reference policy.

Primary source: [Ricoh RP/RF5C01A datasheet](https://map.grauw.nl/resources/rtc/ricoh_rp5c01.pdf),
pp5..7: masks,12/24 format, leap counter, TimerEN, RESET and output controls.
Illegal software-written BCD has undefined hardware behavior; this model keeps
the masked nibble visible and normalizes fields on the next counter advance,
avoiding overflow, zero-day underflow and unbounded month loops.

`battery_bytes()` exports exactly52 bytes: bank0 registers0..12, then banks1..3,
one low nibble per byte. `load_battery(bytes, cycle)` preflights exact length and
all physical register masks before replacing any state. Raw masked BCD is
retained, including a software's partially programmed calendar. Bus selection,
mode/test/reset, subsecond phase and host wall time are excluded; imports reset
those controls at the caller's cycle epoch. This is a versionless domain payload
for the host's separately versioned NVRAM container, not a native OS RTC file.
No offline wall-clock catch-up is performed. `reset_bus()` preserves all battery
nibbles. Malformed files and atomic persistence are handled by the host layer.

## Trace and validation

The hub trace is disabled by default and bounded when enabled. Completed bus
read values are supplied by the caller, avoiding extra I/O reads. Capacity
exhaustion counts dropped events without changing protocol behavior. Trace
configuration survives reset; entries and drop counters clear. Printer and
cassette payload capture have independent bounded buffers.

Independent pure tests cover joystick electrical gates, strobe edge detection,
busy/disconnect, motor-paused digital transport, bounded capture, Ren-Sha release
invariants, PPI direction/BSR, pause duty, all month boundaries,12-hour edges,
leap-counter independence, calendar wrap, RTC reset/alarm/TEST, exact battery
roundtrip and atomic failure, illegal BCD and maximum-time chunk invariance.
Machine/BIOS integration tests are maintained separately in
[peripherals_machine.rs](../tests/peripherals_machine.rs); pure protocol and
calendar checks remain in [peripherals.rs](../tests/peripherals.rs) and
[rtc.rs](../tests/rtc.rs).
