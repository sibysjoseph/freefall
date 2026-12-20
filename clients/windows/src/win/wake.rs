//! "Hey Freefall": Windows' own offline speech recognizer
//! (Windows.Media.SpeechRecognition) listens for the wake phrases only, with
//! a list constraint, in a continuous session. Nothing it hears leaves the
//! PC; after the phrase, the listener records the task and the brain's
//! speech-to-text (Gemini) transcribes it, as with Ctrl+Space.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Foundation::TypedEventHandler;
use windows::Media::SpeechRecognition::{
    SpeechContinuousRecognitionResultGeneratedEventArgs, SpeechContinuousRecognitionSession,
    SpeechRecognitionConfidence, SpeechRecognitionListConstraint, SpeechRecognitionResultStatus, SpeechRecognizer,
};
use windows::core::HSTRING;
use windows_collections::IIterable;

use crate::talk::WAKE_PHRASES;

/// The running recognizer. Dropping it stops listening for the phrase.
pub struct Wake {
    recognizer: SpeechRecognizer,
    session: SpeechContinuousRecognitionSession,
    fired: Arc<AtomicBool>,
}

fn err(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |e| format!("Hey Freefall: {what}: {e}")
}

impl Wake {
    /// Start listening for the wake phrases. Fails when Windows has no
    /// speech recognizer for the display language, or the microphone is off
    /// for desktop apps.
    pub fn start() -> Result<Wake, String> {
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
                "Hey Freefall: Windows speech recognition is not ready ({status:?}); \
                 add the English speech pack in Settings > Time & language > Speech"
            ));
        }
        let fired = Arc::new(AtomicBool::new(false));
        let flag = fired.clone();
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
                {
                    flag.store(true, Ordering::SeqCst);
                }
                Ok(())
            }))
            .map_err(err("session"))?;
        session.StartAsync().and_then(|op| op.join()).map_err(err("starting"))?;
        Ok(Wake {
            recognizer,
            session,
            fired,
        })
    }

    /// Whether the phrase was heard since the last call.
    pub fn take(&self) -> bool {
        self.fired.swap(false, Ordering::SeqCst)
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        let _ = self.session.CancelAsync().and_then(|op| op.join());
        let _ = self.recognizer.Close();
    }
}
