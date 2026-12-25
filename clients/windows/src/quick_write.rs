//! Claude's Quick Write, started by voice. Quick Write is the Claude desktop
//! app's dictation: hold a key, speak, and the words go into the text box in
//! front. It has no API, so Freefall holds that key for the user:
//!
//! - "Maverick dictate" (or "Maverick quick write") holds Right Ctrl: what
//!   the user says is typed, cleaned up by Claude.
//! - "Maverick write for me" holds Right Ctrl + Right Shift: Claude writes
//!   what the user asks for, or changes the selected text.
//!
//! The key goes up when the user stops talking ([`Pause`]) or touches the
//! keyboard or mouse. Freefall opens the microphone meanwhile only to
//! measure loudness: it keeps and sends none of it, and the brain and Gemini
//! are not involved. The Claude app sends the speech, and for "write for me"
//! the selected text, to Anthropic, which the listener asks about once
//! ([`FIRST_TIME_QUESTION`]).
//!
//! These are the decisions, tested on any OS; `win::quick_write` presses the
//! keys. They are Quick Write's default keys on Windows (Claude's Settings >
//! Desktop app > Quick write).

use std::path::PathBuf;

use freefall_client_core::talk::BYTES_PER_SECOND;

use crate::keys::{KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, Record};
use crate::talk::endpoint::{SILENCE_RMS, SPEECH_RMS, rms};

/// Asked the first time the listener starts (then remembered in
/// [`asked_marker`]).
pub const FIRST_TIME_QUESTION: &str = "Freefall can start Quick Write, the Claude app's dictation, by voice:\n\n\
     \"Maverick dictate\" types what you say into the box you are in.\n\
     \"Maverick write for me\" has Claude write it, or change the text you selected.\n\n\
     The Claude app sends what you say to Anthropic, and for \"write for me\" the text you selected too. \
     Freefall itself sends nothing. Quick Write must be on in Claude: Settings > Desktop app > Quick write.\n\n\
     Use Quick Write by voice from now on?";

/// What a wake phrase asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// "Maverick" alone: a Freefall task.
    Task,
    /// Type what the user says.
    Dictate,
    /// Claude writes what the user asks for.
    WriteForMe,
}

/// The wake phrase `heard` (as Windows' recognizer reports it) as a command.
pub fn command(heard: &str) -> Option<Command> {
    match heard.trim().to_lowercase().as_str() {
        "maverick" => Some(Command::Task),
        "maverick dictate" | "maverick quick write" => Some(Command::Dictate),
        "maverick write for me" => Some(Command::WriteForMe),
        _ => None,
    }
}

const VK_RSHIFT: u16 = 0xA1;
const VK_RCONTROL: u16 = 0xA3;
const RIGHT_CTRL: Record = Record::Key {
    vk: VK_RCONTROL,
    scan: 0x1D,
    flags: KEYEVENTF_EXTENDEDKEY,
};
const RIGHT_SHIFT: Record = Record::Key {
    vk: VK_RSHIFT,
    scan: 0x36,
    flags: 0,
};

/// The keys that start `command`, in the order they go down. Empty for a
/// Freefall task.
pub fn press(command: Command) -> Vec<Record> {
    match command {
        Command::Task => Vec::new(),
        Command::Dictate => vec![RIGHT_CTRL],
        Command::WriteForMe => vec![RIGHT_CTRL, RIGHT_SHIFT],
    }
}

/// The same keys going up, last one first.
pub fn release(command: Command) -> Vec<Record> {
    let mut up = press(command);
    up.reverse();
    for r in &mut up {
        if let Record::Key { flags, .. } = r {
            *flags |= KEYEVENTF_KEYUP;
        }
    }
    up
}

/// This much silence after speech ends the dictation: longer than for a
/// task, since people stop to think while they dictate.
pub const END_SILENCE_MS: u64 = 2500;
/// No speech within this long: nothing was said.
pub const NO_SPEECH_MS: u64 = 8000;
/// Quick Write stops by itself after two minutes: let go just before.
pub const MAX_MS: u64 = 115_000;

/// Why the keys went up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Paused,
    NoSpeech,
    TooLong,
    /// The user pressed a key, clicked or scrolled.
    UserInput,
}

/// Decides from the microphone's loudness when the user is done.
#[derive(Debug, Default)]
pub struct Pause {
    total_ms: u64,
    silence_ms: u64,
    spoke: bool,
}

impl Pause {
    /// Feed one chunk of PCM16; Some once the keys should go up.
    pub fn push(&mut self, pcm: &[u8]) -> Option<End> {
        let ms = pcm.len() as u64 * 1000 / BYTES_PER_SECOND as u64;
        self.total_ms += ms;
        let level = rms(pcm);
        if level >= SPEECH_RMS {
            self.spoke = true;
            self.silence_ms = 0;
        } else if level < SILENCE_RMS {
            self.silence_ms += ms;
        }
        if self.spoke && self.silence_ms >= END_SILENCE_MS {
            Some(End::Paused)
        } else if !self.spoke && self.total_ms >= NO_SPEECH_MS {
            Some(End::NoSpeech)
        } else if self.total_ms >= MAX_MS {
            Some(End::TooLong)
        } else {
            None
        }
    }
}

/// `~/.freefall/claude-quick-write`: the answer to [`FIRST_TIME_QUESTION`].
pub fn asked_marker() -> Option<PathBuf> {
    Some(freefall_client_core::consent::default_path()?.with_file_name("claude-quick-write"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::{BUFFER_BYTES, WAKE_PHRASES};

    fn chunk(level: i16) -> Vec<u8> {
        (0..BUFFER_BYTES / 2)
            .flat_map(|i| (if i % 2 == 0 { level } else { -level }).to_le_bytes())
            .collect()
    }

    /// Feeds `level` until the end; the milliseconds it took and why.
    fn run(p: &mut Pause, level: i16) -> (u64, End) {
        let mut ms = 0;
        loop {
            ms += 40;
            if let Some(end) = p.push(&chunk(level)) {
                return (ms, end);
            }
        }
    }

    #[test]
    fn every_wake_phrase_is_a_command() {
        for p in WAKE_PHRASES {
            assert!(command(p).is_some(), "{p}");
        }
        assert_eq!(command("Maverick"), Some(Command::Task));
        assert_eq!(command("Maverick dictate"), Some(Command::Dictate));
        assert_eq!(command("maverick quick write"), Some(Command::Dictate));
        assert_eq!(command("Maverick write for me "), Some(Command::WriteForMe));
        assert_eq!(command("dictate"), None);
    }

    #[test]
    fn the_keys_are_quick_writes_defaults_and_all_come_up() {
        assert_eq!(press(Command::Dictate), [RIGHT_CTRL]);
        assert_eq!(press(Command::WriteForMe), [RIGHT_CTRL, RIGHT_SHIFT]);
        assert!(press(Command::Task).is_empty() && release(Command::Task).is_empty());
        assert_eq!(
            release(Command::WriteForMe),
            [
                Record::Key {
                    vk: VK_RSHIFT,
                    scan: 0x36,
                    flags: KEYEVENTF_KEYUP
                },
                Record::Key {
                    vk: VK_RCONTROL,
                    scan: 0x1D,
                    flags: KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP
                },
            ]
        );
    }

    #[test]
    fn a_thinking_pause_keeps_dictating_and_a_long_one_ends_it() {
        let mut p = Pause::default();
        for _ in 0..25 {
            assert_eq!(p.push(&chunk(3000)), None);
        }
        for _ in 0..50 {
            assert_eq!(p.push(&chunk(100)), None, "two seconds to think");
        }
        assert_eq!(p.push(&chunk(3000)), None);
        assert_eq!(run(&mut p, 100), (END_SILENCE_MS.next_multiple_of(40), End::Paused));
    }

    #[test]
    fn silence_and_endless_talk_both_end() {
        assert_eq!(run(&mut Pause::default(), 50), (NO_SPEECH_MS, End::NoSpeech));
        assert_eq!(run(&mut Pause::default(), 5000), (MAX_MS, End::TooLong));
    }
}
