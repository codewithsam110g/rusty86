//! The PC speaker as sound samples.
//!
//! The speaker is driven by timer 2's output, let through by port B's
//! speaker data bit. Each sample is the share of CPU clocks in its slice of
//! time that the cone was pushed out, so a tone above the sample rate comes
//! out as a level rather than as noise.

/// Samples a second.
pub const RATE: u32 = 48_000;

/// CPU clocks a second, rounded: 14.31818 MHz over 3.
const CLOCKS: u64 = 4_772_727;

/// At most a second of samples is kept for whoever plays them; older ones
/// are let go.
const MOST: usize = RATE as usize;

#[derive(Debug, Clone, Default)]
pub struct Speaker {
    /// Clocks in this sample with the speaker high, and in all.
    high: u32,
    clocks: u32,
    /// Counts up by `RATE` each clock; a sample is due when it reaches
    /// `CLOCKS`.
    phase: u64,
    samples: Vec<f32>,
    /// Samples made since power on.
    pub made: u64,
}

impl Speaker {
    pub fn new() -> Self {
        Self::default()
    }

    /// One CPU clock with the speaker at `level`.
    pub fn clock(&mut self, level: bool) {
        self.high += level as u32;
        self.clocks += 1;
        self.phase += RATE as u64;
        if self.phase >= CLOCKS {
            self.phase -= CLOCKS;
            // From 0, the cone at rest, to 1, pushed out all the time.
            let s = self.high as f32 / self.clocks as f32;
            if self.samples.len() == MOST {
                self.samples.drain(..MOST / 2);
            }
            self.samples.push(s);
            self.made += 1;
            self.high = 0;
            self.clocks = 0;
        }
    }

    /// The samples made since the last call.
    pub fn take(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.samples)
    }
}

/// Samples as a 16-bit mono WAV file.
pub fn wav(samples: &[f32]) -> Vec<u8> {
    let data = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        // A quarter of full scale: a square wave at full scale is loud.
        let v = (s.clamp(0.0, 1.0) * 8192.0) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// A rough frequency, from how often the samples cross the middle of the
/// cone's travel, for tests.
pub fn crossings_hz(samples: &[f32]) -> f64 {
    let n = samples
        .windows(2)
        .filter(|w| (w[0] < 0.5) != (w[1] < 0.5))
        .count();
    n as f64 / 2.0 / (samples.len() as f64 / RATE as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_wave_gives_its_frequency_and_silence_is_low() {
        let mut s = Speaker::new();
        // 1 kHz: high for half of each 4772.727 clocks.
        for t in 0..CLOCKS / 2 {
            s.clock((t * 2000 / CLOCKS).is_multiple_of(2));
        }
        let samples = s.take();
        assert!(samples.len().abs_diff(RATE as usize / 2) <= 1);
        let hz = crossings_hz(&samples);
        assert!((hz - 1000.0).abs() < 5.0, "{hz}");
        for _ in 0..10_000 {
            s.clock(false);
        }
        assert!(s.take().iter().all(|&v| v == 0.0));
    }

    #[test]
    fn at_most_a_second_is_kept() {
        let mut s = Speaker::new();
        for _ in 0..CLOCKS * 2 {
            s.clock(true);
        }
        assert!(s.take().len() <= RATE as usize);
        assert_eq!(s.made, 2 * RATE as u64);
    }

    #[test]
    fn the_wav_header_says_mono_16_bit_at_the_rate() {
        let w = wav(&[0.0, 1.0, 0.5]);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), RATE);
        assert_eq!(w.len(), 44 + 6);
        assert_eq!(i16::from_le_bytes([w[46], w[47]]), 8192);
    }
}
