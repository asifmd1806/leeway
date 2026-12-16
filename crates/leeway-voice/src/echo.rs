//! Echo cancelling: takes Leeway's own voice out of what the microphone hears, so the person can talk over a reply.
//!
//! [`Echo`] runs WebRTC's AEC3 (in Rust) at 16 kHz mono on 10 ms frames. It is handed what the speaker played (the
//! far end) and what the microphone heard (the near end); it learns how the room carries one into the other, delay
//! included, and gives back the near end with the speaker's sound taken out.
//!
//! It takes a few seconds of the speaker talking to learn the room, and can let some of the speaker through until it
//! has ([`Echo::learnt`]). So one canceller is kept from one listen to the next for as long as the app runs.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use sonora::config::{EchoCanceller, HighPassFilter};
use sonora::{AudioProcessing, Config, StreamConfig};

use crate::engine::RATE;

/// Samples in one 10 ms frame.
const FRAME: usize = RATE / 100;
/// The most played sound kept waiting for the microphone to catch up; older sound is dropped.
const FAR_LONGEST: usize = RATE / 2;
/// Frames of the speaker talking before the room is learnt (2 s).
const LEARNT: usize = 200;
/// A frame louder than this (-60 dBFS, as mean square) has the speaker talking.
const TALKING: f32 = 1e-6;

/// The canceller kept between listens.
fn kept() -> &'static Mutex<Option<Echo>> {
    static K: OnceLock<Mutex<Option<Echo>>> = OnceLock::new();
    K.get_or_init(Default::default)
}

pub(crate) struct Echo {
    apm: AudioProcessing,
    /// Played sound not yet matched with heard sound.
    far: VecDeque<f32>,
    /// Heard sound short of a whole frame.
    near: Vec<f32>,
    /// Frames heard while the speaker was talking, up to [`LEARNT`].
    talked: usize,
}

impl Echo {
    pub(crate) fn new() -> Echo {
        let config = Config {
            high_pass_filter: Some(HighPassFilter::default()),
            echo_canceller: Some(EchoCanceller::default()),
            ..Default::default()
        };
        let stream = StreamConfig::new(RATE as u32, 1);
        let apm = AudioProcessing::builder().config(config).capture_config(stream).render_config(stream).build();
        Echo { apm, far: VecDeque::new(), near: vec![], talked: 0 }
    }

    /// The canceller kept from the last listen, or a new one.
    pub(crate) fn take() -> Echo {
        let kept = kept().lock().unwrap_or_else(|p| p.into_inner()).take();
        let mut echo = kept.unwrap_or_else(Echo::new);
        echo.far.clear();
        echo.near.clear();
        echo
    }

    /// Keep this canceller for the next listen.
    pub(crate) fn keep(self) {
        *kept().lock().unwrap_or_else(|p| p.into_inner()) = Some(self);
    }

    /// Whether it has heard the speaker long enough to have learnt the room.
    pub(crate) fn learnt(&self) -> bool {
        self.talked >= LEARNT
    }

    /// What the speaker just played, at 16 kHz mono.
    pub(crate) fn played(&mut self, samples: &[f32]) {
        self.far.extend(samples);
        if self.far.len() > FAR_LONGEST {
            let extra = self.far.len() - FAR_LONGEST;
            self.far.drain(..extra);
        }
    }

    /// What the microphone just heard, at 16 kHz mono: the same, less the speaker's sound, a frame at a time.
    pub(crate) fn heard(&mut self, samples: &[f32]) -> Vec<f32> {
        self.near.extend_from_slice(samples);
        let whole = self.near.len() / FRAME * FRAME;
        let mut out = vec![0.0; whole];
        let mut far = [0.0f32; FRAME];
        let mut silent = [0.0f32; FRAME];
        for (i, frame) in self.near[..whole].chunks_exact(FRAME).enumerate() {
            // The speaker's sound for this frame; silence when nothing was played.
            for v in far.iter_mut() {
                *v = self.far.pop_front().unwrap_or(0.0);
            }
            if self.talked < LEARNT && far.iter().map(|x| x * x).sum::<f32>() / FRAME as f32 > TALKING {
                self.talked += 1;
            }
            let _ = self.apm.process_render_f32(&[&far], &mut [&mut silent]);
            let dest = &mut out[i * FRAME..(i + 1) * FRAME];
            if self.apm.process_capture_f32(&[frame], &mut [dest]).is_err() {
                dest.copy_from_slice(frame);
            }
        }
        self.near.drain(..whole);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sound with speech's rough shape: noise, louder and quieter in turns.
    fn voice_like(n: usize, seed: u32) -> Vec<f32> {
        let mut x = seed;
        let mut last = 0.0f32;
        (0..n)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let white = (x >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                last = 0.7 * last + 0.3 * white;
                let syllable = (i as f32 / RATE as f32 * 2.0 * std::f32::consts::PI * 3.0).sin().abs();
                last * syllable * 0.6
            })
            .collect()
    }

    fn energy(s: &[f32]) -> f32 {
        s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32
    }

    #[test]
    fn the_speakers_sound_is_taken_out() {
        let n = RATE * 8;
        let far = voice_like(n, 7);
        let person = voice_like(n, 99);
        // The room: the speaker heard 40 ms late at half strength, with a weaker bounce at 90 ms.
        let echo: Vec<f32> = (0..n)
            .map(|i| 0.5 * i.checked_sub(640).map_or(0.0, |j| far[j]) + 0.2 * i.checked_sub(1440).map_or(0.0, |j| far[j]))
            .collect();
        // The person talks in the last two seconds only.
        let near: Vec<f32> = (0..n).map(|i| echo[i] + if i >= RATE * 6 { person[i] } else { 0.0 }).collect();
        let mut aec = Echo::new();
        let mut out = vec![];
        for (f, h) in far.chunks(320).zip(near.chunks(320)) {
            aec.played(f);
            out.extend(aec.heard(h));
        }
        assert_eq!(out.len(), n);
        // Once it has learnt the room, little of the speaker is left.
        let left = energy(&out[RATE * 4..RATE * 6]) / energy(&echo[RATE * 4..RATE * 6]);
        assert!(left < 0.05, "echo left: {left}");
        // The person still comes through.
        let kept = energy(&out[RATE * 6 + RATE / 2..]) / energy(&person[RATE * 6 + RATE / 2..]);
        assert!(kept > 0.3, "person kept: {kept}");
    }

    #[test]
    fn without_a_speaker_the_sound_goes_through() {
        let person = voice_like(RATE * 3, 5);
        let mut aec = Echo::new();
        let out = aec.heard(&person);
        let kept = energy(&out[RATE..]) / energy(&person[RATE..]);
        assert!(kept > 0.3, "person kept: {kept}");
    }
}

