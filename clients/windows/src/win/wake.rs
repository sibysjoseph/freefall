//! "Maverick": Windows' own offline speech recognizer
//! (Windows.Media.SpeechRecognition) listens for the wake phrases only,
//! with a list constraint, in a continuous session. Nothing it hears leaves the
//! PC; after the word, the listener records the task and the brain's
//! speech-to-text (Gemini) transcribes it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::SpeechRecognition::{
    SpeechContinuousRecognitionCompletedEventArgs, SpeechContinuousRecognitionResultGeneratedEventArgs,
    SpeechContinuousRecognitionSession, SpeechRecognitionConfidence, SpeechRecognitionListConstraint,
    SpeechRecognitionResultStatus, SpeechRecognizer,
};
use windows::core::HSTRING;
use windows_collections::IIterable;

use crate::quick_write::{self, Command};
use crate::talk::WAKE_PHRASES;

/// The running recognizer. Dropping it stops listening for the phrase.
pub struct Wake {
    recognizer: SpeechRecognizer,
    session: SpeechContinuousRecognitionSession,
    heard: Arc<Mutex<Option<Command>>>,
    /// Windows ended the session (`Completed`).
    ended: Arc<AtomicBool>,
    retry_at: Option<Instant>,
}

/// Asked of Windows: this much silence before it ends the session. It is
/// started again whenever it ends.
const SILENCE: TimeSpan = TimeSpan {
    Duration: 24 * 60 * 60 * 10_000_000,
};
/// Between two failed tries to start the session again.
const RETRY: Duration = Duration::from_secs(5);

fn err(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |e| format!("Maverick: {what}: {e}")
}

impl Wake {
    /// Start listening for the wake phrases. Fails when Windows has no
    /// speech recognizer for the display language, or the microphone is off
    /// for desktop apps.
    pub fn start() -> Result<Wake, String> {
        Wake::start_with(Some(SILENCE))
    }

    fn start_with(silence: Option<TimeSpan>) -> Result<Wake, String> {
        let recognizer = SpeechRecognizer::new().map_err(err("no speech recognizer"))?;
        let phrases: Vec<HSTRING> = WAKE_PHRASES.iter().map(|p| HSTRING::from(*p)).collect();
        let list = SpeechRecognitionListConstraint::Create(&IIterable::<HSTRING>::from(phrases))
            .map_err(err("phrase list"))?;
        recognizer
            .Constraints()
            .and_then(|c| c.Append(&list))
            .map_err(err("phrase list"))?;
        let compiled = recognizer
            .CompileConstraintsAsync()
            .and_then(|op| op.join())
            .map_err(err("compiling the phrases"))?;
        let status = compiled.Status().map_err(err("compiling the phrases"))?;
        if status != SpeechRecognitionResultStatus::Success {
            return Err(format!(
                "Maverick: Windows speech recognition is not ready ({status:?}); \
                 add the English speech pack in Settings > Time & language > Speech"
            ));
        }
        let heard = Arc::new(Mutex::new(None));
        let slot = heard.clone();
        let session = recognizer.ContinuousRecognitionSession().map_err(err("session"))?;
        session
            .ResultGenerated(&TypedEventHandler::<
                SpeechContinuousRecognitionSession,
                SpeechContinuousRecognitionResultGeneratedEventArgs,
            >::new(move |_, args| {
                if let Some(args) = args.as_ref()
                    && let Ok(result) = args.Result()
                    && result.Status() == Ok(SpeechRecognitionResultStatus::Success)
                    && matches!(
                        result.Confidence(),
                        Ok(SpeechRecognitionConfidence::High | SpeechRecognitionConfidence::Medium)
                    )
                    && let Ok(text) = result.Text()
                    && let Some(command) = quick_write::command(&text.to_string_lossy())
                    && let Ok(mut slot) = slot.lock()
                {
                    *slot = Some(command);
                }
                Ok(())
            }))
            .map_err(err("session"))?;
        // Windows ends a session after a while without speech, and nothing
        // is heard after that: ask for a long while, and see `keep`.
        if let Some(limit) = silence {
            let _ = session.SetAutoStopSilenceTimeout(limit);
        }
        let ended = Arc::new(AtomicBool::new(false));
        let flag = ended.clone();
        session
            .Completed(&TypedEventHandler::<
                SpeechContinuousRecognitionSession,
                SpeechContinuousRecognitionCompletedEventArgs,
            >::new(move |_, _| {
                flag.store(true, Ordering::SeqCst);
                Ok(())
            }))
            .map_err(err("session"))?;
        session.StartAsync().and_then(|op| op.join()).map_err(err("starting"))?;
        Ok(Wake {
            recognizer,
            session,
            heard,
            ended,
            retry_at: None,
        })
    }

    /// Start listening again if Windows ended the session. Some: a line for
    /// the log.
    pub fn keep(&mut self) -> Option<String> {
        if !self.ended.load(Ordering::SeqCst) || self.retry_at.is_some_and(|t| Instant::now() < t) {
            return None;
        }
        // Cleared first: an end right after the start is not lost.
        self.ended.store(false, Ordering::SeqCst);
        if self.session.StartAsync().and_then(|op| op.join()).is_ok() {
            self.retry_at = None;
            return Some("Windows ended its speech session: listening again".into());
        }
        // This recognizer is spent: a new one.
        match Wake::start() {
            Ok(new) => {
                *self = new;
                Some("Windows ended its speech session: listening again with a new recognizer".into())
            }
            Err(e) => {
                self.ended.store(true, Ordering::SeqCst);
                let first = self.retry_at.is_none();
                self.retry_at = Some(Instant::now() + RETRY);
                first.then(|| format!("not listening, trying again every {} s: {e}", RETRY.as_secs()))
            }
        }
    }

    /// The phrase heard since the last call, if any.
    pub fn take(&self) -> Option<Command> {
        self.heard.lock().ok()?.take()
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        let _ = self.session.CancelAsync().and_then(|op| op.join());
        let _ = self.recognizer.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens the microphone for Windows' own offline recognizer; nothing is
    /// recorded or sent: `cargo test -p freefall-windows -- --ignored --nocapture ends_by_itself`.
    #[test]
    #[ignore = "needs a microphone, a speech pack and a quiet minute"]
    fn a_session_that_ends_by_itself_starts_again() {
        super::super::init().unwrap();
        let mut wake = Wake::start_with(None).unwrap();
        let limit = SILENCE;
        println!(
            "silence limit accepted: {:?}",
            wake.session.SetAutoStopSilenceTimeout(limit)
        );
        drop(wake);
        wake = Wake::start_with(None).unwrap();
        println!("Windows' own limit: {:?}", wake.session.AutoStopSilenceTimeout());
        let start = Instant::now();
        while !wake.ended.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(90) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(wake.ended.load(Ordering::SeqCst), "still listening after 90 s");
        println!("Windows ended the session after {:?}", start.elapsed());
        println!("{:?}", wake.keep());
        std::thread::sleep(Duration::from_secs(1));
        assert!(!wake.ended.load(Ordering::SeqCst), "listening again");
    }
}
