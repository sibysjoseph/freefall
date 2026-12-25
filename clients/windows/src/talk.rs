//! Push to talk on Windows, as in the macOS app: hold Ctrl+Space, say the
//! task, let go. `win::mic` reads the keys with `GetAsyncKeyState` (they work
//! whichever window is in front) and records the default microphone with
//! waveIn through the wave mapper, which converts it to the PCM the brain
//! takes (16-bit, 24 kHz, mono). The microphone opens only while the keys
//! are held. These are the decisions, tested on any OS.

use freefall_client_core::plan::PlannedEvent;
use freefall_client_core::talk::BYTES_PER_SECOND;

use crate::keys::{Vk, virtual_key};

/// Why a line that holds Ctrl and Space together is refused.
pub const TALK_KEYS_REFUSED: &str = "bad_command: ctrl+space is Freefall's own talk key, so a task never presses it";

/// Do `events` hold Ctrl and Space down together (counting the keys the
/// agent already holds)? Freefall listens on that chord: a task pressing it
/// would start a recording, or type into whatever has focus.
pub fn presses_talk_keys(events: &[PlannedEvent], held: &[String]) -> bool {
    let code = |k: &str| match virtual_key(k) {
        Ok(Vk::Code(c)) => Some(c),
        _ => None,
    };
    let is_ctrl = |c: u16| matches!(c, 0x11 | 0xA2 | 0xA3);
    let mut down: Vec<u16> = held.iter().filter_map(|k| code(k)).collect();
    for e in events {
        match e {
            PlannedEvent::KeyDown { key } => {
                if let Some(c) = code(key) {
                    down.push(c);
                }
                if down.iter().any(|&c| is_ctrl(c)) && down.contains(&0x20) {
                    return true;
                }
            }
            PlannedEvent::KeyUp { key } => {
                if let Some(c) = code(key) {
                    down.retain(|&d| d != c);
                }
            }
            _ => {}
        }
    }
    false
}

/// The talk keys, named as the macOS app's default (⌃Space).
pub const KEYS: &str = "Ctrl+Space";

/// One waveIn buffer: 40 ms, the chunk size the macOS app sends.
pub const BUFFER_BYTES: usize = BYTES_PER_SECOND / 25;
/// Buffers queued with the driver: 320 ms, enough for a busy moment.
pub const BUFFERS: usize = 8;
/// Buffers for the background listener (`--listen`): 4 s, so speech said
/// while the session starts (the brain connects, the first frame goes out)
/// waits in the driver instead of being lost.
pub const LISTEN_BUFFERS: usize = 100;

/// `GetAsyncKeyState`: the key is down when the high bit is set.
pub fn key_down(state: i16) -> bool {
    state < 0
}

/// The talk keys are held while Ctrl and Space are both down.
pub fn held(ctrl: bool, space: bool) -> bool {
    ctrl && space
}

/// The `WAVEFORMATEX` fields for PCM16 24 kHz mono: format tag, channels,
/// samples per second, bytes per second, block align, bits per sample.
pub fn wave_format() -> (u16, u16, u32, u32, u16, u16) {
    const WAVE_FORMAT_PCM: u16 = 1;
    (WAVE_FORMAT_PCM, 1, 24_000, BYTES_PER_SECOND as u32, 2, 16)
}

/// Said while waiting for the keys when an app running as administrator is
/// in front and this client is not: Windows hides that app's keys from
/// `GetAsyncKeyState` here (UIPI), as it does from the Esc-twice hooks.
pub fn elevated_notice(front_elevated: bool, self_elevated: bool) -> Option<String> {
    (front_elevated && !self_elevated).then(|| {
        format!(
            "An app running as administrator is in front: Windows hides its keys from Freefall, \
             so {KEYS} may not be seen. Click a normal window, then hold {KEYS}."
        )
    })
}

/// What a failed `waveInOpen` means for the user.
pub fn open_error(code: u32) -> String {
    let why = match code {
        // MMSYSERR_BADDEVICEID, MMSYSERR_NODRIVER
        2 | 6 => "no microphone found. Connect one, or pick one in Settings > System > Sound > Input".into(),
        // MMSYSERR_ALLOCATED
        4 => "the microphone is in use by another program".into(),
        // MMSYSERR_NOTENABLED
        3 => "the microphone is turned off".into(),
        // WAVERR_BADFORMAT
        32 => "the microphone cannot record 16-bit mono at 24 kHz".into(),
        // MMSYSERR_NOMEM
        7 => "not enough memory to open the microphone".into(),
        other => format!("waveInOpen failed with code {other}"),
    };
    format!("push to talk: {why}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_keys_must_be_held() {
        assert!(held(true, true));
        assert!(!held(true, false));
        assert!(!held(false, true));
        assert!(key_down(i16::MIN), "high bit set");
        assert!(key_down(-32767));
        assert!(!key_down(1), "low bit is only 'pressed since the last call'");
        assert!(!key_down(0));
    }

    #[test]
    fn the_format_is_what_the_brain_takes() {
        let (tag, channels, rate, avg, align, bits) = wave_format();
        assert_eq!((tag, channels, rate, bits), (1, 1, 24_000, 16));
        assert_eq!(avg, rate * align as u32);
        assert_eq!(align, channels * bits / 8);
        assert_eq!(BUFFER_BYTES, 1920, "40 ms");
        assert_eq!(BUFFER_BYTES % align as usize, 0);
    }

    #[test]
    fn an_elevated_front_app_is_named_only_when_it_hides_the_keys() {
        assert!(elevated_notice(true, false).unwrap().contains("administrator"));
        assert_eq!(elevated_notice(true, true), None, "an elevated client sees its keys");
        assert_eq!(elevated_notice(false, false), None);
    }

    #[test]
    fn open_errors_say_what_to_do() {
        assert!(open_error(2).contains("no microphone"));
        assert!(open_error(6).contains("no microphone"));
        assert!(open_error(4).contains("in use"));
        assert!(open_error(99).contains("99"));
        assert!(open_error(32).starts_with("push to talk: "));
    }
}

#[cfg(test)]
mod talk_chord_tests {
    use super::*;

    fn down(k: &str) -> PlannedEvent {
        PlannedEvent::KeyDown { key: k.into() }
    }
    fn up(k: &str) -> PlannedEvent {
        PlannedEvent::KeyUp { key: k.into() }
    }

    #[test]
    fn ctrl_space_is_never_pressed_by_a_task() {
        assert!(presses_talk_keys(&[down("ctrl"), down("space")], &[]));
        assert!(presses_talk_keys(
            &[down("control"), down("space"), up("space"), up("control")],
            &[]
        ));
        assert!(
            presses_talk_keys(&[down("space")], &["ctrl".into()]),
            "ctrl held from an earlier line"
        );
        assert!(!presses_talk_keys(&[down("ctrl"), up("ctrl"), down("space")], &[]));
        assert!(!presses_talk_keys(&[down("ctrl"), down("c"), up("c"), up("ctrl")], &[]));
        assert!(!presses_talk_keys(&[down("space"), up("space")], &[]));
    }
}

/// Hands-free recording (after "Maverick"): no keys to let go of, so the
/// recording ends when the user stops talking. Levels are the RMS of
/// PCM16 samples (full scale 32768).
pub mod endpoint {
    use freefall_client_core::talk::BYTES_PER_SECOND;

    /// Louder than this is speech.
    pub const SPEECH_RMS: f64 = 700.0;
    /// Quieter than this is silence (between the two: keeps the state).
    pub const SILENCE_RMS: f64 = 400.0;
    /// This much silence after speech ends the recording.
    pub const END_SILENCE_MS: u64 = 1200;
    /// No speech within this long: nothing was said.
    pub const NO_SPEECH_MS: u64 = 6000;
    /// The longest hands-free recording.
    pub const MAX_MS: u64 = 30_000;

    /// Decides when a hands-free recording is over.
    #[derive(Debug, Default)]
    pub struct Endpointer {
        total_ms: u64,
        silence_ms: u64,
        spoke: bool,
    }

    /// RMS of PCM16 little-endian samples.
    pub fn rms(pcm: &[u8]) -> f64 {
        let n = pcm.len() / 2;
        if n == 0 {
            return 0.0;
        }
        let sum: f64 = pcm
            .chunks_exact(2)
            .map(|b| {
                let s = i16::from_le_bytes([b[0], b[1]]) as f64;
                s * s
            })
            .sum();
        (sum / n as f64).sqrt()
    }

    impl Endpointer {
        /// Feed one chunk; true once the recording is over.
        pub fn push(&mut self, pcm: &[u8]) -> bool {
            let ms = (pcm.len() as u64 * 1000) / BYTES_PER_SECOND as u64;
            self.total_ms += ms;
            let level = rms(pcm);
            if level >= SPEECH_RMS {
                self.spoke = true;
                self.silence_ms = 0;
            } else if level < SILENCE_RMS {
                self.silence_ms += ms;
            }
            self.done()
        }

        pub fn done(&self) -> bool {
            self.total_ms >= MAX_MS
                || (self.spoke && self.silence_ms >= END_SILENCE_MS)
                || (!self.spoke && self.total_ms >= NO_SPEECH_MS)
        }

        /// Whether any speech was heard.
        pub fn spoke(&self) -> bool {
            self.spoke
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::talk::BUFFER_BYTES;

        fn chunk(level: i16) -> Vec<u8> {
            (0..BUFFER_BYTES / 2)
                .flat_map(|i| (if i % 2 == 0 { level } else { -level }).to_le_bytes())
                .collect()
        }

        #[test]
        fn speech_then_a_pause_ends_the_recording() {
            let mut e = Endpointer::default();
            for _ in 0..10 {
                assert!(!e.push(&chunk(100)), "quiet before speaking is not the end");
            }
            for _ in 0..25 {
                assert!(!e.push(&chunk(3000)));
            }
            // A short pause between words keeps recording.
            for _ in 0..10 {
                assert!(!e.push(&chunk(100)));
            }
            assert!(!e.push(&chunk(3000)));
            let mut n = 0;
            while !e.push(&chunk(100)) {
                n += 1;
            }
            assert_eq!((n + 1) * 40, END_SILENCE_MS as usize);
            assert!(e.spoke());
        }

        #[test]
        fn silence_alone_ends_after_the_wait_and_talking_stops_at_the_cap() {
            let mut e = Endpointer::default();
            let mut n = 0;
            while !e.push(&chunk(50)) {
                n += 1;
            }
            assert_eq!((n + 1) * 40, NO_SPEECH_MS as usize);
            assert!(!e.spoke());
            let mut e = Endpointer::default();
            let mut n = 0;
            while !e.push(&chunk(5000)) {
                n += 1;
            }
            assert_eq!((n + 1) * 40, MAX_MS as usize);
        }

        #[test]
        fn rms_of_a_square_wave_is_its_level() {
            assert!((rms(&chunk(1000)) - 1000.0).abs() < 0.5);
            assert_eq!(rms(&[]), 0.0);
        }
    }
}

/// The word that wakes the listener, as Windows' recognizer hears it. It is
/// the only way to start a voice task: no keys. The longer phrases start
/// Claude's Quick Write instead ([`crate::quick_write::command`]).
pub const WAKE_WORD: &str = "Maverick";
pub const WAKE_PHRASES: [&str; 4] = [
    "maverick",
    "maverick dictate",
    "maverick quick write",
    "maverick write for me",
];

#[cfg(test)]
mod wake_word_tests {
    #[test]
    fn maverick_is_the_only_wake_word() {
        assert!(
            super::WAKE_PHRASES
                .iter()
                .all(|p| p.split(' ').next() == Some("maverick"))
        );
        assert_eq!(super::WAKE_WORD.to_lowercase(), super::WAKE_PHRASES[0]);
    }
}
