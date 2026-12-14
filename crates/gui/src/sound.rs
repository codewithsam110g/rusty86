//! The PC speaker through the computer's own sound output.
//!
//! The PC makes samples from 0 to 1 at [`speaker::RATE`] a second, as the
//! speaker cone is pulled in or let go. [`Shaper`] turns them into samples
//! at the sound card's rate, centred on zero, with the steady part taken
//! out as a real speaker's coupling capacitor would, so a speaker left on
//! is silent rather than a held offset. [`Output`] queues them for the
//! sound card, keeping the queue short so sound stays close to the picture.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use rusty86_machine::speaker;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// How loud the speaker is: the peak of a full swing, out of 1.
const VOLUME: f32 = 0.25;
/// The most sound queued ahead, in seconds. More than this and the oldest
/// is dropped, so the sound catches up with the picture.
const MOST_QUEUED: f32 = 0.12;
/// How quickly a steady level fades to zero: the pole of a first-order high
/// pass at about 20 Hz.
const HIGH_PASS_HZ: f32 = 20.0;

/// Speaker samples in, sound card samples out.
pub struct Shaper {
    /// Speaker samples for each output sample.
    step: f64,
    /// Where the next output sample falls between `last` and the next
    /// speaker sample, from 0 to 1.
    at: f64,
    last: f32,
    /// The high pass's last input and output.
    held: (f32, f32),
    pole: f32,
}

impl Shaper {
    pub fn new(out_rate: u32) -> Shaper {
        let dt = 1.0 / out_rate as f32;
        let rc = 1.0 / (2.0 * std::f32::consts::PI * HIGH_PASS_HZ);
        Shaper {
            step: speaker::RATE as f64 / out_rate as f64,
            at: 0.0,
            last: 0.0,
            held: (0.0, 0.0),
            pole: rc / (rc + dt),
        }
    }

    /// Turn speaker samples into output samples, added to `out`.
    pub fn shape(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        for &next in samples {
            while self.at < 1.0 {
                let x = self.last + (next - self.last) * self.at as f32;
                let (x0, y0) = self.held;
                let y = self.pole * (y0 + x - x0);
                self.held = (x, y);
                out.push(y * 2.0 * VOLUME);
                self.at += self.step;
            }
            self.at -= 1.0;
            self.last = next;
        }
    }
}

/// Samples waiting for the sound card, shared with its callback.
type Queue = Arc<Mutex<VecDeque<f32>>>;

/// The computer's sound output, playing what the PC's speaker does.
pub struct Output {
    queue: Queue,
    shaper: Shaper,
    most: usize,
    scratch: Vec<f32>,
    _stream: Stream,
}

impl Output {
    /// Open the default sound output, or say why it could not be opened.
    pub fn open() -> Result<Output, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("no sound output")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let queue = Queue::default();
        let stream = match format {
            SampleFormat::F32 => stream::<f32>(&device, &config, queue.clone()),
            SampleFormat::I16 => stream::<i16>(&device, &config, queue.clone()),
            SampleFormat::U16 => stream::<u16>(&device, &config, queue.clone()),
            SampleFormat::I32 => stream::<i32>(&device, &config, queue.clone()),
            f => Err(format!("sound samples as {f} are not supported")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        let rate = config.sample_rate;
        Ok(Output {
            queue,
            shaper: Shaper::new(rate),
            most: (rate as f32 * MOST_QUEUED) as usize,
            scratch: Vec::new(),
            _stream: stream,
        })
    }

    /// Queue the speaker's samples to be played.
    pub fn play(&mut self, samples: &[f32]) {
        self.scratch.clear();
        self.shaper.shape(samples, &mut self.scratch);
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.extend(self.scratch.iter().copied());
        let over = queue.len().saturating_sub(self.most);
        queue.drain(..over);
    }

    /// Drop what is queued, as when the PC is paused.
    pub fn stop(&mut self) {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &StreamConfig,
    queue: Queue,
) -> Result<Stream, String> {
    let channels = config.channels as usize;
    let mut level = 0.0f32;
    device
        .build_output_stream(
            *config,
            move |data: &mut [T], _| {
                let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
                for frame in data.chunks_mut(channels) {
                    // When the queue runs dry, fade to silence rather than
                    // stop with a click.
                    level = queue.pop_front().unwrap_or(level * 0.99);
                    frame.fill(T::from_sample(level));
                }
            },
            |e| eprintln!("rusty86-pc: sound: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_of_speaker_makes_a_second_at_the_cards_rate() {
        for rate in [44_100, 48_000, 96_000] {
            let mut s = Shaper::new(rate);
            let mut out = Vec::new();
            s.shape(&vec![0.0; speaker::RATE as usize], &mut out);
            assert!(
                out.len().abs_diff(rate as usize) <= 1,
                "{rate}: {}",
                out.len()
            );
        }
    }

    #[test]
    fn a_held_speaker_fades_to_silence_and_a_tone_comes_through() {
        let mut s = Shaper::new(48_000);
        let mut out = Vec::new();
        // Pushed out and held there for half a second.
        s.shape(&[1.0; 24_000], &mut out);
        assert!(out[1] > VOLUME, "{}", out[1]);
        assert!(out.last().unwrap().abs() < 0.001);
        // A 1 kHz square wave: 24 samples each way.
        out.clear();
        let tone: Vec<f32> = (0..48_000).map(|i| ((i / 24) % 2) as f32).collect();
        s.shape(&tone, &mut out);
        let peak = out[24_000..].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.9 * VOLUME && peak <= 1.1 * VOLUME, "{peak}");
    }
}
