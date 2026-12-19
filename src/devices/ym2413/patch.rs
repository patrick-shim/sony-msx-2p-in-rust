//! Register-field decoding and the explicitly selected YM2413 preset variant.
//!
//! Preset bytes use the YM2413 set from emu2413 v1.7.0, Mitsutaka Okazaki,
//! MIT licensed, with the independently documented YM2413 snare sustain level
//! restored to 4 rather than the upstream VRC7 value 6. Attribution, pinned
//! revision and complete notice are in NOTICE.md. Melody presets are empirical.

pub(super) const ROM_PATCHES: [[u8; 8]; 19] = [
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0x71, 0x61, 0x1e, 0x17, 0xd0, 0x78, 0x00, 0x17], // Violin
    [0x13, 0x41, 0x1a, 0x0d, 0xd8, 0xf7, 0x23, 0x13], // Guitar
    [0x13, 0x01, 0x99, 0x00, 0xf2, 0xc4, 0x21, 0x23], // Piano
    [0x11, 0x61, 0x0e, 0x07, 0x8d, 0x64, 0x70, 0x27], // Flute
    [0x32, 0x21, 0x1e, 0x06, 0xe1, 0x76, 0x01, 0x28], // Clarinet
    [0x31, 0x22, 0x16, 0x05, 0xe0, 0x71, 0x00, 0x18], // Oboe
    [0x21, 0x61, 0x1d, 0x07, 0x82, 0x81, 0x11, 0x07], // Trumpet
    [0x33, 0x21, 0x2d, 0x13, 0xb0, 0x70, 0x00, 0x07], // Organ
    [0x61, 0x61, 0x1b, 0x06, 0x64, 0x65, 0x10, 0x17], // Horn
    [0x41, 0x61, 0x0b, 0x18, 0x85, 0xf0, 0x81, 0x07], // Synthesizer
    [0x33, 0x01, 0x83, 0x11, 0xea, 0xef, 0x10, 0x04], // Harpsichord
    [0x17, 0xc1, 0x24, 0x07, 0xf8, 0xf8, 0x22, 0x12], // Vibraphone
    [0x61, 0x50, 0x0c, 0x05, 0xd2, 0xf5, 0x40, 0x42], // Synth Bass
    [0x01, 0x01, 0x55, 0x03, 0xe9, 0x90, 0x03, 0x02], // Acoustic Bass
    [0x41, 0x41, 0x89, 0x03, 0xf1, 0xe4, 0xc0, 0x13], // Electric Guitar
    [0x01, 0x01, 0x18, 0x0f, 0xdf, 0xf8, 0x6a, 0x6d], // Bass Drum
    [0x01, 0x01, 0x00, 0x00, 0xc8, 0xd8, 0xa7, 0x48], // HH / SD (YM2413, not VRC7)
    [0x05, 0x01, 0x00, 0x00, 0xf8, 0xaa, 0x59, 0x55], // TOM / CYM
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Patch {
    pub am: bool,
    pub pm: bool,
    pub sustained: bool,
    pub ksr: bool,
    pub multiple: u8,
    pub ksl: u8,
    pub total_level: u8,
    pub half_sine: bool,
    pub feedback: u8,
    pub attack: u8,
    pub decay: u8,
    pub sustain_level: u8,
    pub release: u8,
}

impl Patch {
    pub fn decode(bytes: &[u8; 8], carrier: bool) -> Self {
        let lane = usize::from(carrier);
        let flags = bytes[lane];
        Self {
            am: flags & 0x80 != 0,
            pm: flags & 0x40 != 0,
            sustained: flags & 0x20 != 0,
            ksr: flags & 0x10 != 0,
            multiple: flags & 15,
            ksl: bytes[2 + lane] >> 6,
            total_level: if carrier { 0 } else { bytes[2] & 63 },
            half_sine: bytes[3] & if carrier { 0x10 } else { 8 } != 0,
            feedback: if carrier { 0 } else { bytes[3] & 7 },
            attack: bytes[4 + lane] >> 4,
            decay: bytes[4 + lane] & 15,
            sustain_level: bytes[6 + lane] >> 4,
            release: bytes[6 + lane] & 15,
        }
    }
}

/// $19..$1F are aliases of $10..$16, similarly in the $2x/$3x groups.
pub(super) fn canonical_register(register: u8) -> usize {
    let register = register & 0x3f;
    usize::from(if register >= 0x10 && register & 15 >= 9 {
        register - 9
    } else {
        register
    })
}
