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

/// A WAV file of a device's sound, which every browser plays as it is.
pub fn wav(pieces: &[Vec<u8>]) -> Vec<u8> {
    const MU_LAW: u16 = 7;
    let bytes: usize = pieces.iter().map(Vec::len).sum();
    let padding = bytes % 2; // chunks have an even length
    let word = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
    let mut file = Vec::with_capacity(58 + bytes + padding);
    file.extend(b"RIFF");
    file.extend(word(50 + bytes + padding));
    file.extend(b"WAVEfmt ");
    file.extend(word(18));
    file.extend(MU_LAW.to_le_bytes());
    file.extend(1_u16.to_le_bytes()); // channels
    file.extend(word(RATE));
    file.extend(word(RATE)); // bytes a second
    file.extend(1_u16.to_le_bytes()); // bytes a sample
    file.extend(8_u16.to_le_bytes()); // bits a sample
    file.extend(0_u16.to_le_bytes()); // nothing more about the format
    file.extend(b"fact");
    file.extend(word(4));
    file.extend(word(bytes));
    file.extend(b"data");
    file.extend(word(bytes));
    pieces.iter().for_each(|p| file.extend_from_slice(p));
    file.resize(file.len() + padding, 0xFF);
    file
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

    #[test]
    fn a_wav_file_says_how_long_it_is() {
        let file = wav(&[vec![1; 3], vec![2; 2]]);
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        assert_eq!((&file[..4], &file[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
        assert_eq!(word(4) as usize, file.len() - 8);
        assert_eq!((word(24), word(28)), (22_050, 22_050));
        assert_eq!((&file[38..42], word(46)), (&b"fact"[..], 5));
        assert_eq!((&file[50..54], word(54)), (&b"data"[..], 5));
        assert_eq!(&file[58..], [1, 1, 1, 2, 2, 0xFF]);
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
