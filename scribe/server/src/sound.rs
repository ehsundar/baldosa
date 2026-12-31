//! The sound a device sends: G.711 µ-law, one channel, 22,050 samples a second, because its microphone shares the
//! clock of its speaker. The recognition wants 16,000 numbers a second.

/// Samples a second from the device. One byte each.
pub const RATE: usize = 22_050;
/// Samples a second for the recognition.
pub const HEARD_RATE: usize = tinyasr::SAMPLE_RATE as usize;

/// 441 samples of the device last exactly as long as 320 for the recognition (20 ms).
const BLOCK: usize = 441;
const HEARD_BLOCK: usize = 320;
/// Sound on both sides that the filter looks at, in blocks.
const AROUND: usize = 1;

/// One µ-law byte as a sample from -1 to 1.
fn from_mu_law(byte: u8) -> f32 {
    let b = !byte;
    let magnitude = (((i32::from(b & 0x0F) << 3) + 132) << ((b >> 4) & 7)) - 132;
    let sample = if b & 0x80 == 0 { magnitude } else { -magnitude };
    #[allow(clippy::cast_precision_loss)] // 16 bits fit
    let sample = sample as f32;
    sample / 32_768.0
}

/// Turns pieces of a device's sound into what the recognition wants, without clicks between the pieces. It is 20 ms
/// behind, so [`Resampler::finish`] at the end.
#[derive(Default)]
pub struct Resampler {
    /// Whole blocks from [`AROUND`] before what comes next, then what is not a whole block yet.
    input: Vec<f32>,
    started: bool,
}

impl Resampler {
    pub fn push(&mut self, piece: &[u8]) -> Vec<f32> {
        if !self.started {
            self.started = true;
            self.input = vec![0.0; AROUND * BLOCK];
        }
        self.input.extend(piece.iter().map(|b| from_mu_law(*b)));
        let blocks = self.input.len() / BLOCK;
        if blocks <= 2 * AROUND {
            return Vec::new();
        }
        let ready = blocks - 2 * AROUND;
        let all = tinyasr::lid::resample(
            &self.input[..blocks * BLOCK],
            RATE as u32,
            HEARD_RATE as u32,
        );
        let out = all[AROUND * HEARD_BLOCK..(AROUND + ready) * HEARD_BLOCK].to_vec();
        self.input.drain(..ready * BLOCK);
        out
    }

    /// The last 20 ms, and ready for another sound.
    pub fn finish(&mut self) -> Vec<f32> {
        let silence = vec![0xFF; (AROUND + 1) * BLOCK];
        let out = self.push(&silence);
        *self = Self::default();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mu_law_is_g711() {
        assert_eq!(from_mu_law(0xFF), 0.0);
        assert_eq!(from_mu_law(0x7F), 0.0);
        assert_eq!(from_mu_law(0x80), 32_124.0 / 32_768.0);
        assert_eq!(from_mu_law(0x00), -32_124.0 / 32_768.0);
    }

    /// As the device does it (box_microphone.c).
    pub fn to_mu_law(sample: f32) -> u8 {
        let s = (sample * 32_768.0) as i32;
        let sign = if s < 0 { 0x80 } else { 0 };
        let s = s.abs().min(32_635) + 132;
        let exponent = (7 - (s.leading_zeros() as i32 - 17)).clamp(0, 7);
        !(sign | (exponent << 4) as u8 | ((s >> (exponent + 3)) & 0x0F) as u8)
    }

    #[test]
    fn a_tone_keeps_its_pitch_across_pieces() {
        let tone = |rate: usize, i: usize| {
            0.5 * (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin()
        };
        let sound: Vec<u8> = (0..RATE).map(|i| to_mu_law(tone(RATE, i))).collect();
        let mut r = Resampler::default();
        let mut heard = Vec::new();
        for piece in sound.chunks(5_000) {
            heard.extend(r.push(piece));
        }
        heard.extend(r.finish());
        assert!((HEARD_RATE..HEARD_RATE + 2 * HEARD_BLOCK).contains(&heard.len()));
        for (i, s) in heard.iter().enumerate().take(HEARD_RATE - 400).skip(400) {
            assert!((s - tone(HEARD_RATE, i)).abs() < 0.03, "sample {i}: {s}");
        }
    }
}
