//! The background listener (`freefall-windows --listen`): voice-only
//! Freefall. It runs with no console window, starts the bundled brain once
//! and keeps it, and turns every press of Ctrl+Space, in any app, into a new
//! task: hold, say it, let go. Questions come as pop-ups instead of the
//! terminal, status as Windows sounds, and what each task did goes to
//! `~/.freefall/listen.log`.
//!
//! Permission to act is asked once per start (once per sign-in when it
//! starts with Windows): Yes lets every voice task use the mouse and
//! keyboard until the listener stops; No keeps every task a practice run.
//! Esc twice and taking over with the mouse or keyboard stop a task as in
//! every other run. Starting Freefall again while it listens offers to stop
//! it. These are the decisions, tested on any OS; `win::listen` calls the
//! Windows APIs.

use std::path::{Path, PathBuf};

use freefall_client_core::runner::{self, Args};

/// The pop-ups' title.
pub const TITLE: &str = "Freefall";

/// Asked once when the listener starts, before anything is shared.
pub const DRIVE_ONCE: &str = "Freefall is listening. Say \"Maverick\", wait for the sound, then say what to do.\n\n\
     Should Freefall use your mouse and keyboard to do what you say, until it stops or you sign out?\n\n\
     Yes: every voice task clicks, types and presses keys right away.\n\
     No: every voice task is a practice run that only plans and touches nothing.\n\n\
     Freefall answers out loud, then listens for a few seconds: answer or ask the next thing right away, \
     without \"Maverick\". Stay quiet to end the conversation.\n\n\
     While a task runs, keep your hands off the mouse and keyboard: any key or click of yours takes over, \
     and Esc twice stops everything.";

/// Asked once when the listener starts, after acting was allowed: whether
/// the window in front may be read and named to the planner. No by default.
pub const WINDOW_TEXT_ONCE: &str = "Should Freefall also read the window in front and send its button names, \
     headings and text to Google Gemini with each voice task, until it stops or you sign out?\n\n\
     Yes: Gemini gets that text with the screenshot, so it can tell which window and box it is in. \
     Password fields are never read, and nothing is sent if the brain uses any service other than Gemini.\n\
     No: only the screenshot is sent, as before.";

/// Asked once, the first time the listener starts.
pub const STARTUP_QUESTION: &str = "Start Freefall voice automatically when you sign in to Windows?\n\n\
     You can turn this off later in Settings > Apps > Startup.";

/// Asked when Freefall is started while a listener already runs.
pub const ALREADY_LISTENING: &str = "Freefall is already listening: say \"Maverick\", then what to do.\n\n\
     Stop Freefall now?";

/// The Run key value name (HKCU\Software\Microsoft\Windows\CurrentVersion\Run).
pub const RUN_VALUE: &str = "Freefall";
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// After "Maverick": the listening sound plays this long before the
/// recording starts, so the task does not begin with it.
pub const WAKE_SOUND_GAP: std::time::Duration = std::time::Duration::from_millis(450);

/// Each voice task may run this long; Esc twice stops it sooner.
pub const TASK_SECONDS: u64 = 600;

/// The command the Run key starts at sign-in.
pub fn startup_command(exe: &Path) -> String {
    format!("\"{}\" --listen --mode drive", exe.display())
}

/// The terminal wording of a question, made fit for a Yes/No pop-up.
pub fn as_dialog(question: &str) -> String {
    let q = question.trim_end();
    for tail in [
        "Press Enter to accept, or type n and Enter to stop:",
        "Type y and Enter to let it, or press Enter for a practice run that only shows what it would do:",
    ] {
        if let Some(head) = q.strip_suffix(tail) {
            return format!("{}\n\nChoose Yes to accept, or No to stop.", head.trim_end());
        }
    }
    q.to_string()
}

/// A pop-up's Yes or No as the terminal answer the question expects.
/// Consent: Yes is Enter, No is n. Drive: Yes is y, No is Enter (practice).
pub fn consent_answer(yes: bool) -> Option<String> {
    Some(if yes { String::new() } else { "n".into() })
}

pub fn drive_answer(yes: bool) -> Option<String> {
    Some(if yes { "y".into() } else { String::new() })
}

/// The arguments of one voice task: the listener's own, with the brain it
/// keeps, as a plain push-to-talk run.
pub fn task_args(a: &Args, brain: &str) -> Args {
    Args {
        brain: brain.to_string(),
        listen: false,
        voice: true,
        text: None,
        seconds: if a.seconds == runner_default_seconds() {
            TASK_SECONDS
        } else {
            a.seconds
        },
        ..a.clone()
    }
}

fn runner_default_seconds() -> u64 {
    runner::parse_args(&[]).map(|d| d.seconds).unwrap_or(30)
}

/// The sound for a moment of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    /// The keys are held and the microphone records.
    Listening,
    /// The task finished.
    Done,
    /// Esc twice stopped it, or the brain stopped it, or it failed.
    Stopped,
}

/// The sound a task's end makes.
pub fn end_sound(result: &Result<(), String>, lines: &[String]) -> Sound {
    match result {
        Ok(()) if lines.iter().any(|l| l == "stopped: Esc pressed twice") => Sound::Stopped,
        Ok(()) => Sound::Done,
        Err(_) => Sound::Stopped,
    }
}

/// `~/.freefall/listen.log`.
pub fn log_path() -> Option<PathBuf> {
    Some(freefall_client_core::consent::default_path()?.with_file_name("listen.log"))
}

/// `~/.freefall/listen-startup-asked`: the startup question was answered.
pub fn startup_marker() -> Option<PathBuf> {
    Some(freefall_client_core::consent::default_path()?.with_file_name("listen-startup-asked"))
}

/// The sound file for a moment, from Windows' own media folder.
pub fn sound_file(sound: Sound) -> String {
    let windir = std::env::var("WINDIR")
        .ok()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| r"C:\Windows".into());
    let name = match sound {
        Sound::Listening => "Speech On.wav",
        Sound::Done => "Speech Off.wav",
        Sound::Stopped => "Speech Misrecognition.wav",
    };
    format!(r"{windir}\Media\{name}")
}

/// The pop-up for a step the brain wants confirmed.
pub fn confirm_question(summary: &str) -> String {
    format!(
        "Freefall wants to do this next:\n\n{summary}\n\nAllow this step? \
         No skips it and Freefall stops or finds another way."
    )
}

/// What the listener does with a step the brain wants confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    /// Approved without asking: the user allowed acting for the session and
    /// the only reason to ask is that the focused element is unknown. The
    /// client reports focus with every frame (`client.state.ax_focus`), so
    /// this is left for the moments it cannot (just after a step moved
    /// focus, an elevated window, nothing focused).
    Allow,
    /// Ask in a pop-up.
    Ask,
    /// Denied without asking: this task already asked once.
    Deny,
}

/// The suffix the brain adds to a confirmation whose only reason is
/// unknown focus (`dispatch.ask`: `press return (the focused element is
/// unknown)`).
pub const UNKNOWN_FOCUS: &str = " (the focused element is unknown)";

/// At most one pop-up per task; unknown focus alone never asks once the
/// user allowed acting.
pub fn confirm_policy(summary: &str, drive_allowed: bool, asked_this_task: bool) -> Confirm {
    if drive_allowed && summary.ends_with(UNKNOWN_FOCUS) {
        Confirm::Allow
    } else if asked_this_task {
        Confirm::Deny
    } else {
        Confirm::Ask
    }
}

/// A log line with the local time it was written.
pub fn stamped(at: [u16; 6], line: &str) -> String {
    let [y, mo, d, h, mi, s] = at;
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02} {line}")
}

/// The log starts over past this size.
pub const LOG_MAX_BYTES: u64 = 1 << 20;

#[cfg(test)]
mod tests {
    use super::*;
    use freefall_client_core::runner::DRIVE_QUESTION;

    #[test]
    fn terminal_questions_become_yes_no_popups() {
        let d = as_dialog(DRIVE_QUESTION);
        assert!(d.ends_with("Choose Yes to accept, or No to stop."), "{d}");
        assert!(!d.contains("Type y"), "{d}");
        let consent = "Freefall sends your screen to Anthropic. Press Enter to accept, or type n and Enter to stop: ";
        assert_eq!(
            as_dialog(consent),
            "Freefall sends your screen to Anthropic.\n\nChoose Yes to accept, or No to stop."
        );
        assert_eq!(as_dialog("other"), "other");
    }

    #[test]
    fn popup_answers_mean_what_the_terminal_answers_mean() {
        assert!(runner::drive_yes(drive_answer(true).as_deref()));
        assert!(!runner::drive_yes(drive_answer(false).as_deref()));
        assert_eq!(consent_answer(true).as_deref(), Some(""), "Enter accepts");
        assert_eq!(consent_answer(false).as_deref(), Some("n"));
    }

    #[test]
    fn each_task_is_a_plain_voice_run_on_the_kept_brain() {
        let a = runner::parse_args(&["--listen".into(), "--mode".into(), "drive".into()]).unwrap();
        let t = task_args(&a, "ws://127.0.0.1:8766/v1/session");
        assert!(t.voice && !t.listen && t.text.is_none());
        assert_eq!(t.brain, "ws://127.0.0.1:8766/v1/session");
        assert_eq!(t.seconds, TASK_SECONDS);
        assert_eq!(t.mode, a.mode);
        let short = runner::parse_args(&["--listen".into(), "--seconds".into(), "90".into()]).unwrap();
        assert_eq!(task_args(&short, "x").seconds, 90, "an explicit --seconds is kept");
    }

    #[test]
    fn sounds_say_how_a_task_ended() {
        assert_eq!(end_sound(&Ok(()), &[]), Sound::Done);
        assert_eq!(
            end_sound(&Ok(()), &["stopped: Esc pressed twice".into()]),
            Sound::Stopped
        );
        assert_eq!(end_sound(&Err("task stopped".into()), &[]), Sound::Stopped);
    }

    #[test]
    fn sounds_are_windows_speech_sounds() {
        let on = sound_file(Sound::Listening);
        assert!(on.ends_with(r"\Media\Speech On.wav"), "{on}");
        assert!(sound_file(Sound::Done).ends_with("Speech Off.wav"));
        assert!(sound_file(Sound::Stopped).ends_with("Speech Misrecognition.wav"));
    }

    #[test]
    fn a_confirmation_names_the_step() {
        let q = confirm_question(r#"type "hello" (the focused element is unknown)"#);
        assert!(q.contains(r#"type "hello" (the focused element is unknown)"#), "{q}");
        assert!(q.contains("Allow this step?"));
    }

    #[test]
    fn unknown_focus_never_floods_and_one_question_per_task() {
        let typed = r#"type "hello" (the focused element is unknown)"#;
        assert_eq!(confirm_policy(typed, true, false), Confirm::Allow);
        assert_eq!(confirm_policy(typed, true, true), Confirm::Allow);
        assert_eq!(
            confirm_policy(typed, false, false),
            Confirm::Ask,
            "practice runs never approve"
        );
        let send = r#"press return (the focused element is button "Send", where Return may send)"#;
        assert_eq!(confirm_policy(send, true, false), Confirm::Ask);
        assert_eq!(confirm_policy(send, true, true), Confirm::Deny);
        let held = "press return (the focused element is unknown) (held: control)";
        assert_eq!(
            confirm_policy(held, true, false),
            Confirm::Ask,
            "a held key is more than unknown focus"
        );
        assert_eq!(
            confirm_policy(r#"type "x (the focused element is unknown)""#, true, false),
            Confirm::Ask
        );
    }

    #[test]
    fn log_lines_carry_the_time() {
        assert_eq!(stamped([2026, 1, 2, 3, 4, 5], "x"), "2026-01-02 03:04:05 x");
    }

    #[test]
    fn startup_runs_the_listener_in_drive_mode() {
        let c = startup_command(Path::new(r"C:\Program Files\Freefall\bin\freefall-windows.exe"));
        assert_eq!(
            c,
            r#""C:\Program Files\Freefall\bin\freefall-windows.exe" --listen --mode drive"#
        );
        assert!(runner::parse_args(&["--listen".into(), "--mode".into(), "drive".into()]).is_ok());
    }
}
