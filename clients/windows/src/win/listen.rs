//! The background listener's Windows side: one instance per sign-in (a
//! named mutex; a second start offers to stop the first through a named
//! event), no console window (`FreeConsole`), Yes/No pop-ups
//! (`MessageBoxW`), status sounds (`MessageBeep`), the sign-in start (the
//! HKCU Run key) and the loop that turns each Ctrl+Space press into a task.
//! The decisions live in [`crate::listen`].

use std::fs::OpenOptions;
use std::io::Write;
use std::time::Duration;

use freefall_client_core::consent::{self, Gate};
use freefall_client_core::protocol::Mode;
use freefall_client_core::runner::Args;
use freefall_client_core::talk::Talk;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
use windows::Win32::System::Console::FreeConsole;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONASTERISK, MB_ICONERROR, MB_ICONHAND, MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
    MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::brain;
use crate::handoff;
use crate::listen::{self, Sound};
use crate::talk::LISTEN_BUFFERS;
use crate::{Ui, disclosure, real_with};

use super::mic::WinTalk;

/// A Yes/No pop-up in front of every window. True for Yes.
pub fn ask_yes_no(question: &str) -> bool {
    popup(question, MB_YESNO | MB_ICONQUESTION) == IDYES.0
}

/// Say `error` in a pop-up (the listener has no console to print it in).
pub fn show_error(error: &str) {
    popup(&format!("Freefall stopped listening:\n\n{error}"), MB_OK | MB_ICONERROR);
}

fn popup(text: &str, style: MESSAGEBOX_STYLE) -> i32 {
    // SAFETY: the strings outlive the call; no owner window.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(listen::TITLE),
            style | MB_TOPMOST | MB_SETFOREGROUND,
        )
        .0
    }
}

fn beep(sound: Sound) {
    // A Windows speech sound, loud enough to hear over work; the plain
    // system beep (often "Windows Background") is a fallback.
    let file = HSTRING::from(listen::sound_file(sound));
    // SAFETY: the path outlives the call; SND_ASYNC copies what it needs.
    let played = unsafe { PlaySoundW(&file, None, SND_ASYNC | SND_FILENAME | SND_NODEFAULT) }.as_bool();
    if played {
        return;
    }
    let style = match sound {
        Sound::Listening => MB_OK,
        Sound::Done => MB_ICONASTERISK,
        Sound::Stopped => MB_ICONHAND,
    };
    // SAFETY: plays a system sound; failing is fine.
    unsafe {
        let _ = MessageBeep(style);
    }
}

/// A handle closed when dropped.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: a handle this process opened and closes once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

const INSTANCE: PCWSTR = w!("Local\\FreefallListen");
const STOP: PCWSTR = w!("Local\\FreefallListenStop");

/// The log of every task, `~/.freefall/listen.log` (started over past 1 MB).
struct Log(Option<std::fs::File>);

impl Log {
    fn open() -> Log {
        let Some(path) = listen::log_path() else {
            return Log(None);
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let big = std::fs::metadata(&path).is_ok_and(|m| m.len() > listen::LOG_MAX_BYTES);
        let file = OpenOptions::new()
            .create(true)
            .append(!big)
            .write(true)
            .truncate(big)
            .open(&path)
            .ok();
        Log(file)
    }

    fn line(&mut self, line: &str) {
        if let Some(f) = &mut self.0 {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Run the listener until it is told to stop (Freefall started again and
/// the user chose to stop it).
pub fn run(a: &Args) -> Result<(), String> {
    // SAFETY: named kernel objects of this sign-in session; the handles are
    // closed by `Owned`.
    let (_instance, stop) = unsafe {
        let instance = CreateMutexW(None, false, INSTANCE).map_err(|e| format!("listener: {e}"))?;
        let already = GetLastError() == ERROR_ALREADY_EXISTS;
        let instance = Owned(instance);
        if already {
            if ask_yes_no(listen::ALREADY_LISTENING)
                && let Ok(stop) = OpenEventW(EVENT_MODIFY_STATE, false, STOP)
            {
                let stop = Owned(stop);
                let _ = SetEvent(stop.0);
            }
            return Ok(());
        }
        let stop = Owned(CreateEventW(None, true, false, STOP).map_err(|e| format!("listener: {e}"))?);
        // No console window while it listens.
        let _ = FreeConsole();
        (instance, stop)
    };
    let mut log = Log::open();
    log.line("listener started");
    ask_startup(&mut log);

    // Permission to act, once for this listener.
    let drive = a.mode == Mode::Drive && ask_yes_no(listen::DRIVE_ONCE);
    log.line(if drive {
        "drive: allowed for every voice task until the listener stops"
    } else {
        "practice runs: voice tasks only plan"
    });
    // Window text for Gemini, once for this listener, only when it may act.
    let window_text = drive && ask_yes_no(listen::WINDOW_TEXT_ONCE);
    log.line(if window_text {
        "window text: shared with Gemini for every voice task until the listener stops"
    } else {
        "window text: not shared (screenshots only)"
    });

    // Building work and "Claude, ..." go to Claude Code: asked the first
    // time only, then remembered.
    let claude = ask_handoff(&mut log);

    // "Hey Freefall", recognized on this PC; Ctrl+Space works either way.
    super::init()?;
    let wake = match super::wake::Wake::start() {
        Ok(w) => {
            log.line("listening for \"Hey Freefall\" (Windows speech recognition, on this PC)");
            Some(w)
        }
        Err(e) => {
            log.line(&format!("{e}; Ctrl+Space still works"));
            None
        }
    };

    let exe = std::env::current_exe().unwrap_or_default();
    let mut kept: Option<brain::Ensured> = None;
    loop {
        // The bundled brain, started once and kept (again if it exited).
        if kept
            .as_mut()
            .is_some_and(|k| k.started.as_mut().is_some_and(|b| b.exited().is_some()))
        {
            log.line("the brain exited: starting it again");
            kept = None;
        }
        if kept.is_none() {
            kept = Some(brain::ensure(&a.brain, &exe, brain::START_WAIT)?);
        }
        let ensured = kept.as_ref().expect("set above");

        // Wait for "Hey Freefall" or Ctrl+Space, anywhere, or for the stop.
        // A phrase heard while the last task ran does not count.
        if let Some(w) = &wake {
            w.take();
        }
        let mut talk = WinTalk::with_buffers(LISTEN_BUFFERS);
        loop {
            // SAFETY: an event handle this process owns.
            if unsafe { WaitForSingleObject(stop.0, 0) } == WAIT_OBJECT_0 {
                log.line("listener stopped");
                return Ok(());
            }
            if wake.as_ref().is_some_and(|w| w.take()) {
                // The sound first, so the recording does not start with it.
                beep(Sound::Listening);
                std::thread::sleep(listen::WAKE_SOUND_GAP);
                log.line("heard \"Hey Freefall\": recording until you pause");
                talk = WinTalk::hands_free(LISTEN_BUFFERS)?;
                break;
            }
            if talk.wait_press(Duration::from_millis(200))? {
                beep(Sound::Listening);
                break;
            }
        }

        let mut task = listen::task_args(a, &ensured.url);
        task.window_text = window_text;
        let asked = std::rc::Rc::new(std::cell::Cell::new(false));
        let notes = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let task_notes = notes.clone();
        let mut lines = Vec::new();
        let ui = Ui {
            consent: Gate::new(
                consent::default_path(),
                false,
                Box::new(|q: &str| listen::consent_answer(ask_yes_no(&listen::as_dialog(q)))),
            )
            .sharing(disclosure(&task)),
            drive_ask: Box::new(move |_: &str| listen::drive_answer(drive)),
            talk: Some(Box::new(talk) as Box<dyn Talk>),
            step_aside: None,
            // A step the brain's safety gate holds back: unknown focus alone
            // passes once acting is allowed; anything else asks, once per task.
            confirm: Some(Box::new(move |summary: &str| {
                let yes = match listen::confirm_policy(summary, drive, asked.get()) {
                    listen::Confirm::Allow => true,
                    listen::Confirm::Deny => false,
                    listen::Confirm::Ask => {
                        asked.set(true);
                        ask_yes_no(&listen::confirm_question(summary))
                    }
                };
                notes.borrow_mut().push(format!("confirm {yes}: {summary}"));
                yes
            })),
            handoff: claude.then(|| {
                Box::new(|h: &freefall_client_core::protocol::Handoff| {
                    crate::handoff::start(&h.text).inspect_err(|e| show_notice(e))
                }) as _
            }),
        };
        let result = real_with(&task, ensured.owner_token.clone(), |l| lines.push(l), ui);
        for l in task_notes.borrow().iter().chain(&lines) {
            log.line(l);
        }
        if let Err(e) = &result {
            log.line(&format!("error: {e}"));
        }
        beep(listen::end_sound(&result, &lines));
    }
}

/// Whether requests may go to Claude Code: the remembered answer, else ask
/// once and remember it (`~/.freefall/claude-handoff`).
fn ask_handoff(log: &mut Log) -> bool {
    let marker = handoff::asked_marker();
    let known = marker
        .as_ref()
        .and_then(|m| std::fs::read_to_string(m).ok())
        .and_then(|t| handoff::remembered(Some(&t)));
    let yes = known.unwrap_or_else(|| {
        let yes = ask_yes_no(handoff::FIRST_TIME_QUESTION);
        if let Some(m) = &marker {
            let _ = std::fs::write(m, if yes { "yes" } else { "no" });
        }
        yes
    });
    log.line(if yes {
        "Claude Code: building work and \"Claude, ...\" requests open Claude Code"
    } else {
        "Claude Code: off (every request stays with Freefall)"
    });
    yes
}

/// A notice that is not a question (Claude Code could not start).
fn show_notice(text: &str) {
    popup(text, MB_OK | MB_ICONASTERISK);
}

/// The first time: ask whether to start with Windows (the HKCU Run key).
fn ask_startup(log: &mut Log) {
    let Some(marker) = listen::startup_marker() else { return };
    if marker.exists() {
        return;
    }
    let _ = std::fs::write(&marker, b"asked\n");
    if !ask_yes_no(listen::STARTUP_QUESTION) {
        return;
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let command = listen::startup_command(&exe);
    match set_run_value(&command) {
        Ok(()) => log.line(&format!("starts at sign-in: {command}")),
        Err(e) => log.line(&format!("cannot start at sign-in: {e}")),
    }
}

fn set_run_value(command: &str) -> Result<(), String> {
    let data: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();
    // SAFETY: a key of the current user, opened for writing one value and
    // closed; `data` is a NUL-terminated UTF-16 string.
    unsafe {
        let mut key = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(listen::RUN_KEY),
            None,
            KEY_SET_VALUE,
            &mut key,
        )
        .ok()
        .map_err(|e| e.to_string())?;
        let bytes = std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 2);
        let set = RegSetValueExW(key, &HSTRING::from(listen::RUN_VALUE), None, REG_SZ, Some(bytes));
        let _ = RegCloseKey(key);
        set.ok().map_err(|e| e.to_string())
    }
}
