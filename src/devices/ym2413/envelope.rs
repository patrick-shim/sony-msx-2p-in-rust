//! Integer logarithmic envelope generator, one common sample counter for all
//! operators. Rate 13/14 patterns include the measured 16-sample irregularity.
//! The behavioral source is andete's YM2413 measurements, also expressed by
//! MIT emu2413; see NOTICE.md. This is a native-sample model, not gate logic.

use super::patch::Patch;
mod state;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeStage {
    #[default]
    Off,
    Damp,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Envelope {
    pub level: u8,
    pub stage: EnvelopeStage,
    pub key: bool,
}
impl Default for Envelope {
    fn default() -> Self {
        Self {
            level: 127,
            stage: EnvelopeStage::Off,
            key: false,
        }
    }
}

const STEPS: [[u8; 8]; 4] = [
    [0, 1, 0, 1, 0, 1, 0, 1],
    [0, 1, 0, 1, 1, 1, 0, 1],
    [0, 1, 1, 1, 0, 1, 1, 1],
    [0, 1, 1, 1, 1, 1, 1, 1],
];

/// KSR=0 depends on block only, KSR=1 also includes F-number's top bit.
pub(super) fn key_rate_scale(patch: Patch, fnum: u16, block: u8) -> u8 {
    if patch.ksr {
        block * 2 + (fnum >> 8) as u8
    } else {
        block >> 1
    }
}

fn rate_parts(parameter: u8, scale: u8) -> (u8, usize) {
    if parameter == 0 {
        (0, 0)
    } else {
        ((parameter + (scale >> 2)).min(15), usize::from(scale & 3))
    }
}

pub(super) fn decay_increment(rate: u8, select: usize, counter: u32) -> u8 {
    if rate == 0 {
        return 0;
    }
    let shift = 13u8.saturating_sub(rate);
    if counter & ((1u32 << shift) - 1) != 0 {
        return 0;
    }
    match rate {
        13 => STEPS[select][(((counter & 12) >> 1) | (counter & 1)) as usize],
        14 => 1 + STEPS[select][((counter & 12) >> 1) as usize],
        15 => 2,
        _ => STEPS[select][((counter >> shift) & 7) as usize],
    }
}

fn attack_shift(rate: u8, select: usize, counter: u32) -> u8 {
    if rate == 0 || rate == 15 {
        return 0;
    }
    let shift = if rate < 12 { 13 - rate } else { 0 };
    if counter & ((1u32 << shift) - 1) & !3 != 0 {
        return 0;
    }
    if rate >= 12 {
        16 - rate - STEPS[select][((counter & 12) >> 1) as usize]
    } else {
        STEPS[select][((counter >> shift) & 7) as usize] * 4
    }
}

impl Envelope {
    pub fn set_key(&mut self, key: bool, independent: bool) {
        if key != self.key {
            self.key = key;
            if key {
                self.stage = EnvelopeStage::Damp;
            } else if independent {
                self.stage = EnvelopeStage::Release;
            }
        }
    }

    /// Returns true exactly when damp ends, to synchronize phase reset.
    pub fn advance(
        &mut self,
        patch: Patch,
        fnum: u16,
        block: u8,
        sustain: bool,
        independent: bool,
        counter: u32,
    ) -> bool {
        if self.stage == EnvelopeStage::Off || (!independent && !self.key) {
            return false;
        }
        let scale = key_rate_scale(patch, fnum, block);
        let parameter = match self.stage {
            EnvelopeStage::Damp => 12,
            EnvelopeStage::Attack => patch.attack,
            EnvelopeStage::Decay => patch.decay,
            EnvelopeStage::Sustain => {
                if patch.sustained {
                    0
                } else {
                    patch.release
                }
            }
            EnvelopeStage::Release => {
                if sustain {
                    5
                } else if patch.sustained {
                    patch.release
                } else {
                    7
                }
            }
            EnvelopeStage::Off => 0,
        };
        let (rate, select) = rate_parts(parameter, scale);
        if self.stage == EnvelopeStage::Attack {
            let shift = attack_shift(rate, select, counter);
            if shift > 0 && self.level > 0 {
                self.level = self.level.saturating_sub((self.level >> shift) + 1);
            }
            if self.level == 0 {
                self.stage = EnvelopeStage::Decay;
            }
        } else {
            self.level = self
                .level
                .saturating_add(decay_increment(rate, select, counter))
                .min(127);
            if self.stage == EnvelopeStage::Damp {
                let shift = 13u8.saturating_sub(rate);
                if self.level >= 123 && counter & ((1u32 << shift) - 1) == 0 {
                    let (attack, _) = rate_parts(patch.attack, scale);
                    if attack == 15 {
                        self.stage = EnvelopeStage::Decay;
                        self.level = 0;
                    } else {
                        self.stage = EnvelopeStage::Attack;
                    }
                    return true;
                }
            } else if self.stage == EnvelopeStage::Decay && self.level >> 3 >= patch.sustain_level {
                self.stage = EnvelopeStage::Sustain;
            } else if self.level == 127
                && matches!(self.stage, EnvelopeStage::Release | EnvelopeStage::Sustain)
            {
                self.stage = EnvelopeStage::Off;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn high_rate_decay_patterns_preserve_measured_irregularity() {
        assert_eq!(
            (0..16)
                .map(|counter| decay_increment(13, 0, counter))
                .collect::<Vec<_>>(),
            [0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1]
        );
        assert_eq!(
            (0..16)
                .map(|counter| decay_increment(13, 1, counter))
                .collect::<Vec<_>>(),
            [0, 1, 0, 1, 0, 1, 0, 1, 1, 1, 1, 1, 0, 1, 0, 1]
        );
        assert_eq!(
            (0..16)
                .map(|counter| decay_increment(14, 1, counter))
                .sum::<u8>(),
            20
        );
        assert!((0..16).all(|counter| decay_increment(15, 3, counter) == 2));
    }
    #[test]
    fn zero_attack_stalls_and_fast_attack_waits_for_damp_synchronization() {
        let mut envelope = Envelope::default();
        envelope.set_key(true, true);
        let mut patch = Patch::default();
        for counter in 1..10000 {
            envelope.advance(patch, 0, 0, false, true, counter);
        }
        assert_eq!(
            (envelope.stage, envelope.level),
            (EnvelopeStage::Attack, 127)
        );
        let mut envelope = Envelope::default();
        envelope.set_key(true, true);
        patch.attack = 15;
        assert!(!envelope.advance(patch, 0, 0, false, true, 1));
        assert!(envelope.advance(patch, 0, 0, false, true, 2));
        assert_eq!((envelope.stage, envelope.level), (EnvelopeStage::Decay, 0));
    }
}
