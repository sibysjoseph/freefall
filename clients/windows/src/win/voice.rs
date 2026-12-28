//! Speaks with an installed Windows voice, on a thread of its own: each line
//! is synthesized to a WAV in memory and played with `PlaySoundW`. Lines
//! play in order; `hush` stops the one playing and drops the rest. The
//! decisions live in [`crate::voice`].

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows::Media::SpeechSynthesis::{SpeechSynthesizer, VoiceGender};
use windows::Storage::Streams::DataReader;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::{HSTRING, PCWSTR};

use crate::voice::{self, Installed};

/// The room and the sound card finish a little after the last sample.
const TAIL: Duration = Duration::from_millis(200);

#[derive(Default)]
struct Shared {
    /// Lines queued or playing.
    pending: AtomicUsize,
    /// Goes up with each `hush`: older lines are dropped.
    hushed: AtomicUsize,
}

/// The speaking thread's handle. Clones speak through the same thread; it
/// ends when the last one is dropped.
#[derive(Clone)]
pub struct Voice {
    lines: Sender<(usize, String)>,
    shared: Arc<Shared>,
}

impl Voice {
    /// Start the thread; the voice's name, or why Windows cannot speak.
    pub fn start(wanted: Option<String>) -> Result<(Voice, String), String> {
        let (lines, queue) = channel();
        let (ready, started) = channel();
        let shared = Arc::new(Shared::default());
        let theirs = shared.clone();
        std::thread::Builder::new()
            .name("freefall-voice".into())
            .spawn(move || {
                let synth = super::init().and_then(|_| synthesizer(wanted.as_deref()).map_err(|e| e.to_string()));
                match synth {
                    Ok((synth, name)) => {
                        let _ = ready.send(Ok(name));
                        speak_all(&synth, &queue, &theirs);
                    }
                    Err(e) => {
                        let _ = ready.send(Err(e));
                    }
                }
            })
            .map_err(|e| format!("voice: {e}"))?;
        let name = started
            .recv()
            .map_err(|_| "voice: the speaking thread ended".to_string())?
            .map_err(|e| format!("voice: {e}"))?;
        Ok((Voice { lines, shared }, name))
    }

    pub fn say(&self, text: &str) {
        let Some(line) = voice::spoken(text) else { return };
        self.shared.pending.fetch_add(1, Ordering::SeqCst);
        let turn = self.shared.hushed.load(Ordering::SeqCst);
        if self.lines.send((turn, line)).is_err() {
            self.shared.pending.fetch_sub(1, Ordering::SeqCst);
        }
    }

    pub fn speaking(&self) -> bool {
        self.shared.pending.load(Ordering::SeqCst) > 0
    }

    /// Stop now, and wait (briefly) until the line playing has ended.
    pub fn hush(&self) {
        self.shared.hushed.fetch_add(1, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_millis(500);
        while self.speaking() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn synthesizer(wanted: Option<&str>) -> windows::core::Result<(SpeechSynthesizer, String)> {
    let synth = SpeechSynthesizer::new()?;
    let all = SpeechSynthesizer::AllVoices()?;
    let mut voices = Vec::new();
    for i in 0..all.Size()? {
        let v = all.GetAt(i)?;
        voices.push(Installed {
            name: v.DisplayName()?.to_string_lossy(),
            language: v.Language()?.to_string_lossy(),
            male: v.Gender()? == VoiceGender::Male,
        });
    }
    if let Some(i) = voice::choose(&voices, wanted) {
        synth.SetVoice(&all.GetAt(i as u32)?)?;
    }
    let name = synth.Voice()?.DisplayName()?.to_string_lossy();
    Ok((synth, name))
}

fn speak_all(synth: &SpeechSynthesizer, queue: &Receiver<(usize, String)>, shared: &Shared) {
    while let Ok((turn, line)) = queue.recv() {
        let hushed = || shared.hushed.load(Ordering::SeqCst) != turn;
        if !hushed()
            && let Ok(wav) = synthesize(synth, &line)
            && !hushed()
        {
            play(&wav, hushed);
        }
        shared.pending.fetch_sub(1, Ordering::SeqCst);
    }
}

fn synthesize(synth: &SpeechSynthesizer, line: &str) -> windows::core::Result<Vec<u8>> {
    let stream = synth.SynthesizeTextToStreamAsync(&HSTRING::from(line))?.join()?;
    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let loaded = reader.LoadAsync(size)?.join()?;
    let mut wav = vec![0; loaded as usize];
    reader.ReadBytes(&mut wav)?;
    Ok(wav)
}

/// Play `wav` to its end, or until `hushed`.
fn play(wav: &[u8], hushed: impl Fn() -> bool) {
    let Some(length) = voice::wav_length(wav) else { return };
    // SAFETY: with SND_MEMORY the "name" is the WAV itself, whose header
    // `wav_length` checked. It must outlive the sound: this function stops
    // the sound before it returns.
    let played = unsafe {
        PlaySoundW(
            PCWSTR(wav.as_ptr().cast()),
            None,
            SND_ASYNC | SND_MEMORY | SND_NODEFAULT,
        )
    }
    .as_bool();
    let end = Instant::now() + length + TAIL;
    while played && Instant::now() < end && !hushed() {
        std::thread::sleep(Duration::from_millis(10));
    }
    // SAFETY: no name stops whatever this process plays.
    unsafe {
        let _ = PlaySoundW(PCWSTR::null(), None, SND_ASYNC);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real Windows voice, synthesized to memory. No sound is played.
    #[test]
    fn windows_speaks_a_line_into_a_wav() {
        super::super::init().unwrap();
        if SpeechSynthesizer::AllVoices().and_then(|v| v.Size()).unwrap_or(0) == 0 {
            eprintln!("skipped: no voice installed");
            return;
        }
        let (synth, name) = synthesizer(None).unwrap();
        let wav = synthesize(&synth, "Notepad is open. What should I type?").unwrap();
        let length = voice::wav_length(&wav).expect("PCM WAV");
        println!("{name}: {length:?}");
        assert!(
            length > Duration::from_millis(800) && length < Duration::from_secs(15),
            "{length:?}"
        );
    }
}
