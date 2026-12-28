//! Push to talk for the headless clients, as in the macOS app: hold the talk
//! keys, say the task, let go. While the keys are held the microphone's PCM
//! (16-bit, 24 kHz, mono, little endian) goes to the brain as `audio_in`
//! media frames; letting go sends `input.audio.end`, and the brain
//! transcribes the recording with its speech-to-text and starts the task
//! (or answers `error` with code `audio`, `audio_empty` or `audio_busy`).
//!
//! The OS binary supplies the [`Talk`]: the talk keys and the microphone.
//! Nothing opens the microphone until the keys are held.

use std::collections::VecDeque;
use std::time::Duration;

/// PCM the brain takes: 24 kHz mono 16-bit.
pub const SAMPLE_RATE: u32 = 24_000;
pub const BYTES_PER_SECOND: usize = SAMPLE_RATE as usize * 2;
/// The most the brain transcribes at a time (`MAX_TALK_S` in the brain's
/// session). The client stops sending there instead of letting the brain
/// drop the whole recording.
pub const MAX_TALK_SECONDS: usize = 120;
pub const MAX_TALK_BYTES: usize = MAX_TALK_SECONDS * BYTES_PER_SECOND;
/// How long a `--voice` run waits for the talk keys before giving up.
pub const PRESS_WAIT: Duration = Duration::from_secs(60);

/// What the talk keys and microphone did since the last call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// PCM16 24 kHz mono little-endian bytes recorded while the keys were held.
    Pcm(Vec<u8>),
    /// Nothing new yet; the keys are still held.
    Nothing,
    /// The keys were let go: the recording is over (its last PCM came before).
    Released,
}

/// The talk keys and the microphone of one OS.
pub trait Talk {
    /// How the keys are named to the user, e.g. "Ctrl+Space".
    fn keys(&self) -> String;
    /// Wait up to `timeout` for the user to hold the talk keys. `Ok(true)`
    /// once they are held and the microphone records.
    fn wait_press(&mut self, timeout: Duration) -> Result<bool, String>;
    /// While recording: the next PCM, or that the keys were let go. Waits at
    /// most `timeout`.
    fn next(&mut self, timeout: Duration) -> Result<Heard, String>;
    /// Stop recording now (the client reached [`MAX_TALK_BYTES`] or the
    /// user pressed Esc twice). Dropping the talk does the same.
    fn stop(&mut self) {}
    /// The recording ended by itself and held no speech (hands-free only:
    /// with talk keys the user decides). It is then not transcribed.
    fn nothing_said(&self) -> bool {
        false
    }
    /// Something that keeps the keys from being seen right now, said once
    /// while waiting (on Windows: an app running as administrator is in
    /// front). None when nothing is in the way.
    fn notice(&mut self) -> Option<String> {
        None
    }
}

/// Talk back: speaks the brain's replies aloud and, once a request is done,
/// listens again, so the user can answer or ask the next thing in the same
/// session (the brain keeps what was said before).
pub trait Converse {
    /// Queue one line to speak. Never waits for it to be spoken.
    fn say(&mut self, text: &str);
    /// Whether a line is still being spoken or queued.
    fn speaking(&mut self) -> bool;
    /// Stop speaking now and drop what is queued.
    fn hush(&mut self);
    /// The reply was spoken: record what the user says next.
    fn listen(&mut self) -> Result<Box<dyn Talk>, String>;
}

/// A scripted talk for `--fake` runs and tests: the keys are "held" at once
/// and the given chunks are "recorded", then the keys are let go. No
/// microphone is opened.
pub struct FakeTalk {
    pub chunks: VecDeque<Vec<u8>>,
    pub pressed: bool,
    pub presses_after: u32,
}

impl FakeTalk {
    /// One second of a quiet 440 Hz tone in 40 ms chunks.
    pub fn tone() -> Self {
        let samples: Vec<i16> = (0..SAMPLE_RATE)
            .map(|i| {
                let t = i as f64 / SAMPLE_RATE as f64;
                ((t * 440.0 * std::f64::consts::TAU).sin() * 3000.0) as i16
            })
            .collect();
        let bytes = pcm16_le(&samples);
        FakeTalk::new(bytes.chunks(BYTES_PER_SECOND / 25).map(<[u8]>::to_vec).collect())
    }

    pub fn new(chunks: Vec<Vec<u8>>) -> Self {
        FakeTalk {
            chunks: chunks.into(),
            pressed: false,
            presses_after: 0,
        }
    }
}

impl Talk for FakeTalk {
    fn keys(&self) -> String {
        "Ctrl+Space".into()
    }

    fn wait_press(&mut self, _: Duration) -> Result<bool, String> {
        if self.presses_after > 0 {
            self.presses_after -= 1;
            return Ok(false);
        }
        self.pressed = true;
        Ok(true)
    }

    fn next(&mut self, _: Duration) -> Result<Heard, String> {
        Ok(match self.chunks.pop_front() {
            Some(c) => Heard::Pcm(c),
            None => Heard::Released,
        })
    }
}

/// Samples to the little-endian bytes the brain takes.
pub fn pcm16_le(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

/// Seconds of speech in `bytes` of PCM16 at 24 kHz mono.
pub fn seconds(bytes: usize) -> f64 {
    bytes as f64 / BYTES_PER_SECOND as f64
}

/// How much of `chunk` still fits under [`MAX_TALK_BYTES`] after `sent`
/// bytes, kept to whole samples.
pub fn fits(sent: usize, chunk: usize) -> usize {
    MAX_TALK_BYTES.saturating_sub(sent).min(chunk) & !1
}

/// What the terminal says for a push-to-talk error from the brain. A
/// `speech_fallback` error means the brain has no speech-to-text it may use:
/// the Mac app then transcribes on device; this client says how to name one.
pub fn explain_error(code: &str, message: &str, fallback: bool) -> String {
    let mut out = format!("push to talk: {message}");
    if code == "audio" && fallback {
        out.push_str(
            "\nThe brain has no speech-to-text it may use. Name one for it, for example with your \
             Gemini key: setx FREEFALL_STT gemini:gemini-3.5-flash-lite (or \
             openai:gpt-4o-mini-transcribe with an OpenAI key). Then close the \"Freefall brain\" \
             window and start Freefall again. You can still type the task.",
        );
    }
    out
}

/// Error codes the brain answers a push to talk with instead of starting a task.
pub const AUDIO_ERRORS: [&str; 3] = ["audio", "audio_empty", "audio_busy"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cap_matches_the_brain_and_keeps_whole_samples() {
        assert_eq!(MAX_TALK_BYTES, 120 * 48_000);
        assert_eq!(fits(0, 1920), 1920);
        assert_eq!(
            fits(MAX_TALK_BYTES - 101, 1920),
            100,
            "an odd remainder never splits a sample"
        );
        assert_eq!(fits(MAX_TALK_BYTES, 1920), 0);
        assert_eq!(fits(MAX_TALK_BYTES + 5, 1920), 0);
        assert_eq!(seconds(48_000), 1.0);
    }

    #[test]
    fn samples_go_out_little_endian() {
        assert_eq!(pcm16_le(&[1, -2, 0x1234]), [1, 0, 0xfe, 0xff, 0x34, 0x12]);
    }

    #[test]
    fn the_fake_talk_records_a_second_then_lets_go() {
        let mut t = FakeTalk::tone();
        assert!(t.wait_press(Duration::ZERO).unwrap());
        let mut bytes = 0;
        loop {
            match t.next(Duration::ZERO).unwrap() {
                Heard::Pcm(c) => {
                    assert_eq!(c.len(), 1920, "40 ms chunks");
                    bytes += c.len();
                }
                Heard::Nothing => {}
                Heard::Released => break,
            }
        }
        assert_eq!(bytes, BYTES_PER_SECOND);
    }

    #[test]
    fn a_missing_speech_to_text_says_how_to_name_one() {
        let e = explain_error("audio", "Pick a speech model in Settings > Voice.", true);
        assert!(e.starts_with("push to talk: Pick a speech model"));
        assert!(e.contains("FREEFALL_STT"), "{e}");
        let plain = explain_error("audio_empty", "No audio: hold the talk keys", false);
        assert_eq!(plain, "push to talk: No audio: hold the talk keys");
    }
}
