//! Talk back: Freefall speaks its replies with a voice installed in Windows
//! (Windows.Media.SpeechSynthesis), on this PC: no key, and no text leaves
//! it for the voice. After each reply it listens again, so the user can
//! answer or ask the next thing without saying "Maverick". These are the
//! decisions, tested on any OS; `win::voice` calls the Windows APIs.

use std::time::Duration;

use freefall_client_core::runner::NOTHING_SAID;

/// `FREEFALL_TALK_BACK=0` turns spoken replies and follow-ups off.
pub const TALK_BACK_ENV: &str = "FREEFALL_TALK_BACK";
/// `FREEFALL_VOICE`: part of an installed voice's name, e.g. "Zira".
pub const VOICE_ENV: &str = "FREEFALL_VOICE";

/// Whether talk back is on for this value of [`TALK_BACK_ENV`].
pub fn enabled(value: Option<&str>) -> bool {
    !matches!(
        value.map(|v| v.trim().to_lowercase()).as_deref(),
        Some("0" | "off" | "no" | "false")
    )
}

/// An installed voice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    /// BCP-47, e.g. "en-GB".
    pub language: String,
    pub male: bool,
}

/// The voice to speak with: the one the user named, else a British male one,
/// else an English male one. None: Windows' default voice.
pub fn choose(voices: &[Installed], wanted: Option<&str>) -> Option<usize> {
    let wanted = wanted.map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty());
    let named = wanted.and_then(|w| voices.iter().position(|v| v.name.to_lowercase().contains(&w)));
    let male = |prefix: &str| {
        voices
            .iter()
            .position(|v| v.male && v.language.to_lowercase().starts_with(prefix))
    };
    named.or_else(|| male("en-gb")).or_else(|| male("en"))
}

/// The most characters of one reply that are spoken.
pub const MAX_CHARS: usize = 400;

/// A reply as it is spoken: links by their site, no Markdown marks, cut
/// after a sentence when long, and never the wake word (the recognizer
/// would hear Freefall say it). None: nothing to say.
pub fn spoken(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| match w.split_once("://") {
            Some((scheme, rest)) if scheme.to_lowercase().ends_with("http") || scheme.ends_with("https") => rest
                .split(['/', '?', '#', ')', ']'])
                .next()
                .unwrap_or_default()
                .trim_start_matches("www.")
                .to_string(),
            _ => w.replace(['*', '`', '#'], ""),
        })
        .map(|w| {
            if w.to_lowercase().contains("maverick") {
                "the wake word".into()
            } else {
                w
            }
        })
        .filter(|w| !w.is_empty())
        .collect();
    let line = words.join(" ");
    if !line.chars().any(char::is_alphanumeric) {
        return None;
    }
    if line.chars().count() <= MAX_CHARS {
        return Some(line);
    }
    let cut: String = line.chars().take(MAX_CHARS).collect();
    let end = cut
        .rfind(['.', '!', '?'])
        .map(|i| i + 1)
        .or_else(|| cut.rfind(' '))
        .unwrap_or(cut.len());
    Some(cut[..end].trim_end().to_string())
}

/// What to say when a run ended with `error`.
pub fn failure(error: &str) -> String {
    if error == NOTHING_SAID || error.starts_with("push to talk: No speech") {
        return "I didn't hear anything.".into();
    }
    let first = error.lines().next().unwrap_or_default().trim();
    if first.is_empty() || first == "task stopped" {
        return "I stopped before finishing that.".into();
    }
    format!("That didn't work. {first}")
}

/// The brain's own words for a failed task, from the run's log lines.
pub fn brain_error(lines: &[String]) -> Option<&str> {
    lines
        .iter()
        .rev()
        .find_map(|l| l.strip_prefix("log: brain error "))
        .and_then(|l| l.split_once(": "))
        .map(|(_, message)| message)
}

/// How long a WAV file plays, from its header. None: not PCM WAV.
pub fn wav_length(wav: &[u8]) -> Option<Duration> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(wav.get(i..i + 4)?.try_into().ok()?));
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut at, mut per_second) = (12, 0);
    loop {
        let size = u32_at(at + 4)? as usize;
        match wav.get(at..at + 4)? {
            b"fmt " => per_second = u32_at(at + 16)?,
            b"data" if per_second > 0 => {
                // A streamed file may claim more than it holds.
                let bytes = size.min(wav.len() - (at + 8));
                return Some(Duration::from_secs_f64(bytes as f64 / per_second as f64));
            }
            _ => {}
        }
        at = at.checked_add(8 + size + size % 2)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(name: &str, language: &str, male: bool) -> Installed {
        Installed {
            name: name.into(),
            language: language.into(),
            male,
        }
    }

    #[test]
    fn talk_back_is_on_unless_turned_off() {
        assert!(enabled(None) && enabled(Some("1")) && enabled(Some("")));
        assert!(!enabled(Some("0")) && !enabled(Some(" Off ")));
    }

    #[test]
    fn a_named_voice_wins_then_a_british_then_any_english_man() {
        let us = [
            voice("Microsoft Zira", "en-US", false),
            voice("Microsoft David", "en-US", true),
        ];
        assert_eq!(choose(&us, None), Some(1));
        assert_eq!(choose(&us, Some("zira")), Some(0));
        assert_eq!(choose(&us, Some("nobody")), Some(1));
        let mut both = us.to_vec();
        both.push(voice("Microsoft George", "en-GB", true));
        assert_eq!(choose(&both, None), Some(2));
        assert_eq!(choose(&[voice("Hedda", "de-DE", false)], None), None);
    }

    #[test]
    fn replies_are_made_fit_to_hear() {
        assert_eq!(
            spoken("**Done**, see https://www.example.com/a?b=1 `now`").unwrap(),
            "Done, see example.com now"
        );
        assert_eq!(spoken("Say \"Maverick\" again").unwrap(), "Say the wake word again");
        assert_eq!(spoken("  ... "), None);
        let long = "This is a sentence. ".repeat(40);
        let cut = spoken(&long).unwrap();
        assert!(cut.chars().count() <= MAX_CHARS && cut.ends_with("sentence."), "{cut}");
        assert!(spoken(&"é".repeat(900)).unwrap().chars().count() <= MAX_CHARS);
    }

    #[test]
    fn failures_are_said_plainly() {
        assert_eq!(failure(NOTHING_SAID), "I didn't hear anything.");
        assert_eq!(failure("task stopped"), "I stopped before finishing that.");
        assert_eq!(failure("No key.\ntrace"), "That didn't work. No key.");
        let lines = ["log: x".into(), "log: brain error failed: The app: is gone".into()];
        assert_eq!(brain_error(&lines), Some("The app: is gone"));
        assert_eq!(brain_error(&[]), None);
    }

    #[test]
    fn a_wavs_length_comes_from_its_header() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        wav.extend(16_000u32.to_le_bytes());
        wav.extend(32_000u32.to_le_bytes());
        wav.extend([2, 0, 16, 0]);
        wav.extend(b"LIST\x03\0\0\0abc\0data");
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(vec![0; 48_000]);
        assert_eq!(wav_length(&wav), Some(Duration::from_millis(1500)));
        wav.truncate(wav.len() - 16_000);
        assert_eq!(wav_length(&wav), Some(Duration::from_secs(1)), "what it holds");
        assert_eq!(wav_length(b"RIFF"), None);
        assert_eq!(wav_length(b""), None);
    }
}
