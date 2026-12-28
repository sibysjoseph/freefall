//! The command line both client binaries share.
//!
//! ```text
//! freefall-windows --fake [--brain ws://127.0.0.1:8765/v1/session] [--text "..."]
//!                  [--mode dry-run|background|drive] [--private NAME] [--seconds N]
//!                  [--voice]
//! ```
//!
//! Dry-run is the default. `--fake` uses the fake backends (fixture frame,
//! scripted accessibility tree, input recorder): nothing on this machine is
//! captured or touched. Without `--fake` the OS backends are used once they
//! exist. A headless client denies every confirmation. `--voice` takes the
//! request by push to talk instead of `--text` (see [`crate::talk`]).

use std::time::{Duration, Instant};

use crate::backend::Backends;
use crate::consent;
use crate::disclosure;
use crate::fakes;
use crate::owner;
use crate::privacy::{CaptureScope, TargetBinding, private_display};
use crate::protocol::{BrainEvent, DEFAULT_BRAIN_URL, Handoff, Mode};
use crate::session::{ANOTHER_FREEFALL, Client, ClientConfig, UserMonitor};
use crate::talk::{self, Converse, Heard, Talk};
use crate::transport::{Transport, WsTransport};

#[derive(Debug, Clone, PartialEq)]
pub struct Args {
    pub brain: String,
    pub text: Option<String>,
    pub mode: Mode,
    pub private: Option<String>,
    pub fake: bool,
    pub seconds: u64,
    /// Accept the recipients the run names without being asked (real runs
    /// ask in the terminal before the first frame).
    pub yes: bool,
    /// Say the request by push to talk (hold the talk keys) instead of `--text`.
    pub voice: bool,
    /// Keep listening in the background: every press of the talk keys is a
    /// new task (the Windows client's voice-only mode; implies `--voice`).
    pub listen: bool,
    /// Full screen on Windows: also send the names and text of the window
    /// in front (never a password field), only to Google Gemini.
    pub window_text: bool,
}

pub fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut a = Args {
        brain: DEFAULT_BRAIN_URL.into(),
        text: None,
        mode: Mode::DryRun,
        private: None,
        fake: false,
        seconds: 30,
        yes: false,
        voice: false,
        listen: false,
        window_text: false,
    };
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--brain" => a.brain = value()?,
            "--text" => a.text = Some(value()?),
            "--mode" => a.mode = Mode::parse(&value()?).ok_or("mode is dry-run, background, guide or drive")?,
            "--private" => a.private = Some(value()?),
            "--seconds" => a.seconds = value()?.parse().map_err(|_| "seconds must be a number")?,
            "--fake" => a.fake = true,
            "--yes" => a.yes = true,
            "--window-text" => a.window_text = true,
            "--voice" => a.voice = true,
            "--listen" => {
                a.listen = true;
                a.voice = true;
            }
            "--help" | "-h" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    // Drive (real mouse and keyboard) is no longer refused here: a real run
    // asks the user in the terminal before every task (`RunHooks::drive_ask`,
    // never remembered and never answered by --yes); a no keeps that task a
    // practice run (dry-run), and a client that cannot ask (no terminal, the
    // Linux client) refuses drive. The drive fixes from the #55 review (held keys left out
    // of the modifier guard and released on Esc twice, takeover, a cut-short
    // SendInput and exit; takeover while a batch runs; Private-mode points
    // and keys kept on the target) are tested with fakes and by
    // tests/e2e_windows.rs on the Windows runner.
    // Background acts only on a bound app, and only --private binds one: a full
    // screen session would answer every acting line with no_target_app (#1155).
    if a.mode == Mode::Background && a.private.is_none() {
        return Err("background mode acts on one app: add --private APP, for example --private notepad".into());
    }
    if a.text.as_ref().is_some_and(|text| text.trim().is_empty()) {
        return Err("--text needs a non-empty request".into());
    }
    if a.listen && a.text.is_some() {
        return Err("--listen takes every task by voice: leave out --text".into());
    }
    if a.voice && a.text.is_some() {
        return Err("--voice says the request by push to talk: leave out --text".into());
    }
    Ok(a)
}

pub const USAGE: &str = "usage: --fake [--brain URL] [--text TEXT] [--mode dry-run|background|guide|drive] [--private NAME] [--seconds N] [--yes] [--voice] [--listen] [--window-text]";

/// The question a real drive run asks before every task. Only `y` or `yes`
/// lets the agent use the mouse and keyboard; anything else (Enter alone
/// too) keeps the run a practice run.
pub const DRIVE_QUESTION: &str = "Freefall will use your mouse and keyboard on this PC for this task: it clicks, types, \
     scrolls and presses keys as the plan says. Keep your hands off the mouse and keyboard while it works: \
     any key or click of yours takes over and stops what is left, and Esc twice stops everything. \
     This window is minimized while it works. \
     Type y and Enter to let it, or press Enter for a practice run that only shows what it would do: ";

/// Printed when the user kept the run a practice run.
pub const DRIVE_DECLINED: &str = "practice run: nothing will be clicked or typed (you did not type y)";

/// Is `answer` the yes the drive question asks for?
pub fn drive_yes(answer: Option<&str>) -> bool {
    answer.is_some_and(|a| matches!(a.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

/// How long the client's window gets to minimize before the next frame.
const STEP_ASIDE_SETTLE: Duration = Duration::from_millis(400);

/// The mode this run uses. Drive asks the user first in a real run with a
/// request ([`DRIVE_QUESTION`], every task, `--yes` does not answer it); a
/// no keeps the run a practice run (dry-run). `--fake` runs touch nothing
/// and drive without asking. A real run with no one to ask refuses drive.
fn drive_or_practice(a: &Args, hooks: &mut RunHooks, output: &mut impl FnMut(String)) -> Result<Mode, String> {
    if a.mode != Mode::Drive || a.fake || (a.text.is_none() && !a.voice) {
        return Ok(a.mode);
    }
    let Some(ask) = &mut hooks.drive_ask else {
        return Err("drive mode needs your yes before every task, and this client cannot ask for it".into());
    };
    let answer = ask(DRIVE_QUESTION);
    if answer.is_none() {
        return Err(
            "drive mode needs your yes before every task, and no one could answer (no terminal). \
                    Run it in a terminal."
                .into(),
        );
    }
    if drive_yes(answer.as_deref()) {
        output("drive: you allowed mouse and keyboard for this task".into());
        Ok(Mode::Drive)
    } else {
        output(DRIVE_DECLINED.into());
        Ok(Mode::DryRun)
    }
}

/// Starts Claude Code with a handed-over request; Ok says what it started.
pub type HandoffStart = Box<dyn FnMut(&Handoff) -> Result<String, String>>;

/// The fake app instance `--private` binds to in fake runs.
pub const FAKE_TARGET: TargetBinding = TargetBinding {
    pid: 4242,
    start_time: 1,
};
const TASK_TIMEOUT: &str = "timed out before the task ended";
/// A `handoff` to a client that never said it could take one.
const NO_HANDOFF: &str = "the brain handed this request to Claude Code, which this client cannot start";
/// Brain errors that refuse the request itself: the model has no key, or a
/// scripted demo model was asked to act outside dry-run.
const REFUSED_REQUEST: [&str; 2] = ["missing_key", "dry_run_only"];
/// What a run without `--text` prints: it captured nothing.
pub const NO_SCREEN_SENT: &str = "connected, no screen sent (no --text: connection check only)";
/// Printed for a brain this launch did not start: it holds no token we
/// gave it, so it cannot prove what it is.
pub const NOT_VERIFIED: &str = "brain not verified: this launch did not start the brain";

/// The binaries' exit code for a run: 0 when the task finished (or there was
/// no task, only a connection check), 3 when another Freefall's brain refused
/// the run, 1 with the reason on stderr otherwise.
/// Lines already went to stdout, so a failed task still shows its results.
pub fn exit_code(result: Result<(), String>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            if e.starts_with(ANOTHER_FREEFALL) {
                ANOTHER_FREEFALL_EXIT
            } else {
                1
            }
        }
    }
}

/// The exit code when another Freefall's brain refused this run: the Start
/// menu entry tells the user to close that Freefall instead of starting a
/// second brain that cannot get the port.
pub const ANOTHER_FREEFALL_EXIT: i32 = 3;

pub fn main(client_name: &str, real: fn() -> Result<Backends, String>) -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a = match parse_args(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let backends = if a.fake {
        fakes::backends(a.private.as_ref().map(|_| FAKE_TARGET)).0
    } else {
        match real() {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        }
    };
    let mut hooks = RunHooks::fake();
    if !a.fake {
        hooks.consent = Some(consent::Gate::terminal(a.yes));
    }
    exit_code(run_with_output(client_name, &a, backends, hooks, |line| {
        println!("{line}")
    }))
}

/// What an OS binary adds to [`run`]: the real Private-mode target and the
/// user-input monitor (low-level hooks on Windows).
pub struct RunHooks {
    /// The app instance `--private NAME` binds to.
    pub target: TargetBinding,
    /// User input from the OS monitor. The session owns it and polls it
    /// between brain messages and before every command (Esc twice stops
    /// everything, other input takes over).
    pub user_events: UserMonitor,
    /// The consent step before the first frame. None only for `--fake`
    /// runs, which send the fixture frame, never this computer's screen.
    pub consent: Option<consent::Gate>,
    /// The owner token of the brain this run started itself (Windows starts
    /// the bundled brain). None: the token a launcher put in the environment
    /// for this brain URL, if any (`owner::from_env`).
    pub owner_token: Option<String>,
    /// Push to talk for `--voice`: the talk keys and the microphone. None:
    /// this client cannot take a spoken request.
    pub talk: Option<Box<dyn Talk>>,
    /// The drive question ([`DRIVE_QUESTION`]), asked before every real
    /// drive task; None: no one can be asked, so a real run refuses drive.
    /// `--fake` runs touch nothing and are not asked.
    pub drive_ask: Option<consent::Ask>,
    /// Moves the client's own window out of the way while the agent drives
    /// (`true`, after the request is taken) and back afterwards (`false`), so
    /// the agent neither sees nor types into it. None: nothing to move.
    pub step_aside: Option<Box<dyn FnMut(bool)>>,
    /// Asks the user about each step the brain's safety gate wants
    /// confirmed (the background listener's pop-up). None: every
    /// confirmation is denied, as a headless client must.
    pub confirm: Option<crate::session::Confirmer>,
    /// Starts Claude Code with a request the brain handed over (`handoff`)
    /// and says what it started. Some: the session tells the brain it can
    /// (capability `handoff`). None: building work is planned on screen.
    pub handoff: Option<HandoffStart>,
    /// Talk back for `--voice`: speaks the replies and listens for the next
    /// request until the user stays quiet. None: one request, text replies.
    pub converse: Option<Box<dyn Converse>>,
}

impl RunHooks {
    /// The hooks of a `--fake` run: the fake target, no user input, no
    /// consent step.
    pub fn fake() -> Self {
        RunHooks {
            target: FAKE_TARGET,
            user_events: Box::new(Vec::new),
            consent: None,
            owner_token: None,
            talk: None,
            drive_ask: None,
            step_aside: None,
            confirm: None,
            handoff: None,
            converse: None,
        }
    }
}

/// Connect, send one request, answer the brain until the task ends or time is up.
/// A timeout or a task the brain stopped is an error; its lines are dropped
/// (the binaries use [`run_with_output`], which prints them first).
pub fn run(client_name: &str, a: &Args, backends: Backends) -> Result<Vec<String>, String> {
    run_with(client_name, a, backends, RunHooks::fake())
}

/// [`run`] with a real target and a user-input monitor.
pub fn run_with(client_name: &str, a: &Args, backends: Backends, hooks: RunHooks) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    run_with_output(client_name, a, backends, hooks, |line| lines.push(line))?;
    Ok(lines)
}

/// [`run_with`] that hands each line to `output` as it comes, so command
/// results and replies stay visible even when the task fails.
pub fn run_with_output(
    client_name: &str,
    a: &Args,
    backends: Backends,
    mut hooks: RunHooks,
    mut output: impl FnMut(String),
) -> Result<(), String> {
    // Don't submit a task the client would abandon at once.
    if (a.text.is_some() || a.voice) && a.seconds == 0 {
        return Err(TASK_TIMEOUT.into());
    }
    if a.listen {
        return Err("--listen runs in the Windows client only: use --voice".into());
    }
    if a.voice && hooks.talk.is_none() {
        return Err("push to talk is not available in this client: use --text".into());
    }
    let mut cfg = ClientConfig::new(client_name);
    // A brain this launch started proves its token before anything is sent
    // (Session::start fails otherwise); any other brain is named unverified.
    cfg.owner_token = hooks.owner_token.clone().or_else(|| owner::from_env(&a.brain));
    let verified = cfg.owner_token.is_some();
    cfg.mode = drive_or_practice(a, &mut hooks, &mut output)?;
    cfg.drive_consent = cfg.mode == Mode::Drive;
    // Windows, full screen, only when the user said yes to sharing window
    // text (`--window-text`; the listener asks once when it starts). The
    // session turns it off again unless the brain sends only to Gemini.
    cfg.handoff = hooks.handoff.is_some();
    cfg.front_tables = a.window_text && a.private.is_none() && cfg.platform.as_deref() == Some("windows");
    let driving = cfg.mode == Mode::Drive && !a.fake;
    if let Some(name) = &a.private {
        // Select once. Capture still checks the bound instance on every frame.
        let display = if cfg.platform.as_deref() == Some("windows") {
            match backends.capture.displays().as_slice() {
                [] => return Err("no display".into()),
                [only] => only.id,
                displays => private_display(hooks.target, displays, &backends.capture.windows())
                    .ok_or_else(|| format!("no visible window of {name:?} on any display"))?,
            }
        } else {
            1
        };
        cfg.scope = CaptureScope::Private {
            display,
            binding: hooks.target,
            name: name.clone(),
        };
    }
    let t = WsTransport::connect(&a.brain, Duration::from_secs(5))?;
    let mut c = Client::new(cfg, t, backends);
    c.set_user_monitor(hooks.user_events);
    if let Some(confirm) = hooks.confirm.take() {
        c.set_confirmer(confirm);
    }
    c.converse = hooks.converse.take();
    let created = c.start(Duration::from_secs(5))?;
    output(format!("session {} with {}", created.session, created.brain));
    if verified {
        output("brain verified: it is the brain this launch started".into());
    } else {
        output(format!("{NOT_VERIFIED} at {}", a.brain));
    }
    output(disclosure::line(&created, &disclosure::env_base_url));
    // No request, no frame: a bare launch (the Linux menu entry, the Windows
    // Start menu check) only checks the connection and sends no frame. The
    // binaries give such a run the fake backends, so no screen backend (on
    // Wayland, the screen-share dialog) is even opened.
    if a.text.is_none() && !a.voice {
        output(NO_SCREEN_SENT.into());
        return Ok(());
    }
    // Real runs: the user accepts the recipients before the first frame.
    if let Some(gate) = &mut hooks.consent {
        // A brain on another machine receives the screen itself.
        let mut recipients = disclosure::recipients(&created, &disclosure::env_base_url);
        recipients.extend(disclosure::brain_recipient(&a.brain));
        gate.check(&recipients, &mut output)?;
    }
    let sent = c.capture_once()?;
    for line in log_lines("capture", c.log.drain(..)) {
        output(line);
    }
    if !sent {
        // A refused first capture (Private-mode plan or guard) used to leave
        // no trace: the run exited 0 with nothing on screen (#793).
        output("first capture sent no frame".into());
    }
    let asked = match (&a.text, hooks.talk.as_deref_mut()) {
        (Some(text), _) => c.send_text(text).map(|_| true),
        (None, Some(t)) => push_to_talk(&mut c, t, talk::PRESS_WAIT, &mut output),
        (None, None) => Err("no request".into()),
    };
    // Dropping the talk closes the microphone before the task runs.
    hooks.talk = None;
    let outcome = match asked {
        Ok(true) => {
            let start = Instant::now();
            let stepped = driving && hooks.step_aside.is_some();
            if stepped && let Some(aside) = &mut hooks.step_aside {
                // Out of the agent's way before it plans from the screen:
                // a fresh frame without this window, after the minimize.
                aside(true);
                std::thread::sleep(STEP_ASIDE_SETTLE);
            }
            let first = if stepped { c.capture_once().map(|_| ()) } else { Ok(()) };
            let waited = first
                .and_then(|_| wait_for_task(&mut c, Duration::from_secs(a.seconds), || start.elapsed(), &mut output));
            if stepped && let Some(aside) = &mut hooks.step_aside {
                aside(false);
            }
            waited
        }
        Ok(false) => Ok(()), // Esc twice before anything was said
        Err(e) => Err(e),
    };
    // Talk back: speak the result and take the next request, until the user
    // stays quiet or a request fails.
    let mut outcome = outcome;
    while outcome.is_ok() && c.converse.is_some() && c.handoffs.is_empty() && !c.stopped() {
        match next_request(&mut c, &mut output) {
            Ok(true) => {
                let start = Instant::now();
                outcome = wait_for_task(&mut c, Duration::from_secs(a.seconds), || start.elapsed(), &mut output);
            }
            Ok(false) => break,
            Err(e) => outcome = Err(e),
        }
    }
    if c.stopped()
        && let Some(v) = c.converse.as_mut()
    {
        v.hush();
    }
    // Building work the brain handed to Claude Code: start it now.
    let outcome = match (outcome, c.handoffs.pop()) {
        (Ok(()), Some(h)) => match hooks.handoff.as_mut() {
            Some(start) => start(&h).map(|said| output(format!("handoff: {said}"))),
            None => Err(NO_HANDOFF.into()),
        },
        (outcome, _) => outcome,
    };
    // Exit: let go of anything the agent still holds (the Drop does it too,
    // for error paths; this one reports what was released).
    let released = c.release_input();
    for r in &c.results {
        output(format!(
            "{} ok={} {}",
            r.cmd_id,
            r.ok,
            r.error.as_deref().unwrap_or_default()
        ));
    }
    for s in &c.said {
        output(format!("say: {s}"));
    }
    if c.stopped() {
        output("stopped: Esc pressed twice".into());
    }
    if !released.is_empty() {
        output(format!("released: {}", released.join(", ")));
    }
    // Windows Background input refusals, one hint per command (public #900).
    for hint in c.refusal_hints() {
        output(hint);
    }
    // The rest of the session log: capture refusals, brain errors,
    // confirmations and release failures (public #907, #806).
    for line in log_lines("log", c.log.drain(..)) {
        output(line);
    }
    outcome
}

/// The hands-free recording held no speech, so it was not transcribed.
pub const NOTHING_SAID: &str = "nothing was said";

/// Talk back between two requests: finish speaking the last reply, then
/// record the next request and send it. `Ok(false)`: the user stayed quiet
/// or pressed Esc twice, and the conversation is over.
fn next_request<T: Transport>(c: &mut Client<T>, output: &mut impl FnMut(String)) -> Result<bool, String> {
    let summary = c.summary.take();
    let Some(voice) = c.converse.as_mut() else {
        return Ok(false);
    };
    // Every `say` line was spoken as it came. A task that said nothing ends
    // with its summary instead.
    if !std::mem::take(&mut c.said_this_task)
        && let Some(s) = summary.filter(|s| s != "done" && s != "asked")
    {
        voice.say(&s);
        output(format!("said: {s}"));
    }
    while c.converse.as_mut().is_some_and(|v| v.speaking()) {
        c.poll_user()?;
        if c.stopped() {
            return Ok(false);
        }
        keep_up(c)?;
        std::thread::sleep(Duration::from_millis(20));
    }
    // The screen as it is now: the brain plans the next request from it.
    c.capture_once()?;
    let Some(mut talk) = c.converse.as_mut().map(|v| v.listen()).transpose()? else {
        return Ok(false);
    };
    match push_to_talk(c, talk.as_mut(), talk::PRESS_WAIT, output) {
        Err(e) if e == NOTHING_SAID => {
            output("conversation over: nothing more was said".into());
            Ok(false)
        }
        other => other,
    }
}

/// Wait for the talk keys, stream the microphone while they are held, and
/// send `input.audio.end` when they are let go. `Ok(false)`: the user pressed
/// Esc twice first, so nothing was sent. Frames keep going out once a second
/// while waiting, so the brain plans from the screen as it is when the user
/// speaks.
fn push_to_talk<T: Transport>(
    c: &mut Client<T>,
    t: &mut dyn Talk,
    wait: Duration,
    output: &mut impl FnMut(String),
) -> Result<bool, String> {
    output(format!(
        "Hold {} and say what Freefall should do. Let go to send.",
        t.keys()
    ));
    let start = Instant::now();
    let mut last_frame = Instant::now();
    let mut noticed: Option<String> = None;
    loop {
        c.poll_user()?;
        if c.stopped() {
            return Ok(false);
        }
        keep_up(c)?;
        let notice = t.notice();
        if notice != noticed {
            if let Some(n) = &notice {
                output(n.clone());
            }
            noticed = notice;
        }
        if t.wait_press(Duration::from_millis(100))? {
            break;
        }
        if start.elapsed() >= wait {
            return Err(format!(
                "push to talk: {} was not held within {} s",
                t.keys(),
                wait.as_secs()
            ));
        }
        if last_frame.elapsed() >= Duration::from_secs(1) {
            c.capture_once()?;
            last_frame = Instant::now();
        }
    }
    output("listening... let go to send".into());
    let mut sent = 0;
    loop {
        c.poll_user()?;
        if c.stopped() {
            t.stop();
            return Ok(false);
        }
        keep_up(c)?;
        match t.next(Duration::from_millis(50))? {
            Heard::Pcm(chunk) => {
                let n = talk::fits(sent, chunk.len());
                c.send_audio(&chunk[..n])?;
                sent += n;
                if talk::fits(sent, 2) == 0 {
                    t.stop();
                    output(format!(
                        "push to talk stops at {} s: sending what was said",
                        talk::MAX_TALK_SECONDS
                    ));
                    break;
                }
            }
            Heard::Nothing => {}
            Heard::Released => break,
        }
    }
    if t.nothing_said() {
        return Err(NOTHING_SAID.into());
    }
    c.end_audio()?;
    output(format!("sent {:.1} s of speech to the brain", talk::seconds(sent)));
    Ok(true)
}

/// Read what the brain sent while the user waits or talks, without
/// blocking: the socket keeps answering the brain's pings (unread, the brain
/// dropped the connection after about 50 s), and a brain that refuses the
/// request ends the wait with its words.
fn keep_up<T: Transport>(c: &mut Client<T>) -> Result<(), String> {
    while let Some(event) = c.pump(Duration::ZERO)? {
        if let BrainEvent::Error(e) = event
            && REFUSED_REQUEST.contains(&e.code.as_str())
        {
            return Err(e.message);
        }
    }
    Ok(())
}

/// Session log lines for the terminal, each with `prefix`. A run whose
/// target stays hidden logs the same refusal on every capture, so repeats
/// in a row print once with a count.
pub fn log_lines(prefix: &str, log: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut runs: Vec<(String, usize)> = Vec::new();
    for line in log {
        match runs.last_mut() {
            Some((last, n)) if *last == line => *n += 1,
            _ => runs.push((line, 1)),
        }
    }
    runs.into_iter()
        .map(|(line, n)| match n {
            1 => format!("{prefix}: {line}"),
            n => format!("{prefix}: {line} (x{n})"),
        })
        .collect()
}

/// Answer the brain until the task ends. `Ok` when it is done or the user
/// pressed Esc twice (their own stop, reported as a line); an error when the
/// brain stopped it or `budget` ran out. Polls take the remaining budget, so a
/// huge `--seconds` never overflows an `Instant`.
fn wait_for_task<T: Transport>(
    c: &mut Client<T>,
    budget: Duration,
    mut elapsed: impl FnMut() -> Duration,
    output: &mut impl FnMut(String),
) -> Result<(), String> {
    let mut last_frame = Duration::ZERO;
    let mut named = false;
    loop {
        let remaining = budget.saturating_sub(elapsed());
        if remaining.is_zero() {
            break;
        }
        c.poll_user()?;
        if c.stopped() {
            return Ok(());
        }
        let event = c.pump(remaining.min(Duration::from_millis(100)))?;
        if c.stopped() {
            return Ok(()); // Esc twice while a batch ran
        }
        // The request as the brain took it, once: for push to talk, what it heard.
        if let Some(BrainEvent::TaskUpdated(t)) = &event
            && !named
            && !t.title.is_empty()
        {
            named = true;
            output(format!("task: {}", t.title));
        }
        match event {
            // The request went to Claude Code: the run starts it.
            Some(BrainEvent::Handoff(_)) => return Ok(()),
            Some(BrainEvent::TaskUpdated(t)) => match t.state.as_str() {
                "done" => return Ok(()),
                "stopped" => return Err("task stopped".into()),
                _ => {}
            },
            // The brain refused the request before any task existed: no task
            // will ever end, so stop now with its words instead of waiting
            // out --seconds and saying "timed out".
            Some(BrainEvent::Error(e)) if REFUSED_REQUEST.contains(&e.code.as_str()) => return Err(e.message),
            // Push to talk: nothing was heard, the speech-to-text failed or
            // none may be used. No task will start.
            Some(BrainEvent::Error(e)) if talk::AUDIO_ERRORS.contains(&e.code.as_str()) => {
                return Err(talk::explain_error(
                    &e.code,
                    &e.message,
                    e.speech_fallback == Some(true),
                ));
            }
            _ => {}
        }
        // A read can cross both the refresh interval and the task timeout.
        let now = elapsed();
        if now >= budget {
            break;
        }
        if now.saturating_sub(last_frame) >= Duration::from_secs(1) {
            c.capture_once()?;
            last_frame = elapsed();
        }
    }
    Err(TASK_TIMEOUT.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines_prefix_each_line_and_count_repeats() {
        // public #907: a hidden Private-mode target logs one refusal per
        // capture; the exit print says it once with a count.
        let log = [
            "no frame: NoTargetWindow",
            "no frame: NoTargetWindow",
            "brain error x: y",
            "no frame: NoTargetWindow",
        ];
        assert_eq!(
            log_lines("log", log.map(String::from)),
            [
                "log: no frame: NoTargetWindow (x2)",
                "log: brain error x: y",
                "log: no frame: NoTargetWindow",
            ]
        );
        assert!(log_lines("capture", Vec::new()).is_empty());
    }

    #[test]
    fn a_session_with_an_owner_token_needs_the_brains_matching_proof() {
        use crate::protocol::{encode, ev};
        use crate::transport::{Incoming, mem_pair};
        use serde_json::{Value, json};

        let token = "k".repeat(64);
        // `answer`: what the brain puts in owner_proof for the nonce it got.
        let start = |answer: fn(&str, &str) -> Option<String>| {
            let (transport, mut brain) = mem_pair();
            let brain_token = token.clone();
            let brain_side = std::thread::spawn(move || {
                let Ok(Some(Incoming::Text(create))) = brain.recv(Duration::from_secs(5)) else {
                    panic!("no session.create");
                };
                let create: Value = serde_json::from_str(&create).unwrap();
                let data = &create["data"];
                let nonce = data["owner_nonce"].as_str().unwrap().to_string();
                assert_eq!(nonce.len(), 64);
                assert_eq!(
                    data["owner_proof"].as_str().unwrap(),
                    owner::proof(&brain_token, owner::Role::App, &nonce),
                    "the client proves the token, never sends it"
                );
                assert!(!create.to_string().contains(&brain_token));
                let mut created = json!({"session": "s_1", "brain": "test"});
                if let Some(p) = answer(&brain_token, &nonce) {
                    created["owner_proof"] = p.into();
                }
                brain
                    .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
                    .unwrap();
            });
            let mut cfg = ClientConfig::new("test");
            cfg.owner_token = Some(token.clone());
            let mut c = Client::new(cfg, transport, fakes::backends(None).0);
            let result = c.start(Duration::from_secs(5)).map(|_| ());
            brain_side.join().unwrap();
            result
        };
        assert_eq!(start(|t, n| Some(owner::proof(t, owner::Role::Brain, n))), Ok(()));
        let not_ours = Err(crate::session::NOT_OURS.to_string());
        assert_eq!(start(|_, _| None), not_ours, "a brain without the token");
        // The app's proof sent back (a replay) is not the brain's.
        assert_eq!(start(|t, n| Some(owner::proof(t, owner::Role::App, n))), not_ours);
    }

    #[test]
    fn nothing_the_brain_sends_before_its_proof_is_acted_on() {
        use crate::protocol::{encode, ev};
        use crate::transport::{Incoming, mem_pair};
        use serde_json::{Value, json};

        let token = "k".repeat(64);
        let (transport, mut brain) = mem_pair();
        let brain_token = token.clone();
        let brain_side = std::thread::spawn(move || {
            let Ok(Some(Incoming::Text(create))) = brain.recv(Duration::from_secs(5)) else {
                panic!("no session.create");
            };
            let create: Value = serde_json::from_str(&create).unwrap();
            let nonce = create["data"]["owner_nonce"].as_str().unwrap().to_string();
            // Before session.created: a click, an element query and a
            // confirmation. A brain that is not ours must not get any of them run.
            let click = json!({"cmds": [{"cmd_id": "c_1", "line": "click 10 10", "mode": "background"}]});
            brain
                .send_text(encode(ev::COMMANDS, Some("s_1"), 0.0, 1, &click))
                .unwrap();
            let query = json!({"query_id": "q_1"});
            brain
                .send_text(encode(ev::AX_QUERY, Some("s_1"), 0.0, 2, &query))
                .unwrap();
            let confirm = json!({"confirm_id": "k_1", "summary": "send it", "countdown_s": 5.0});
            brain
                .send_text(encode(ev::CONFIRM_REQUEST, Some("s_1"), 0.0, 3, &confirm))
                .unwrap();
            let proof = owner::proof(&brain_token, owner::Role::Brain, &nonce);
            let created = json!({"session": "s_1", "brain": "test", "owner_proof": proof});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 4, &created))
                .unwrap();
            // Everything the client sent after its session.create.
            let mut sent = Vec::new();
            while let Ok(Some(Incoming::Text(t))) = brain.recv(Duration::from_millis(300)) {
                sent.push(t);
            }
            sent
        });
        let (backends, h) = fakes::backends(Some(FAKE_TARGET));
        let mut cfg = ClientConfig::new("test");
        cfg.owner_token = Some(token);
        cfg.mode = Mode::Background;
        cfg.confirm = crate::safety::ConfirmPolicy::Approve;
        let mut c = Client::new(cfg, transport, backends);
        let created = c.start(Duration::from_secs(5)).unwrap();
        assert_eq!(created.session, "s_1");
        drop(c);
        let sent = brain_side.join().unwrap();
        assert!(sent.is_empty(), "nothing went back to the brain: {sent:?}");
        assert!(h.posted.borrow().is_empty(), "no input was posted");
        assert!(h.ax_reads.borrow().is_empty(), "no element table was read");
    }

    #[test]
    fn a_brain_that_serves_another_freefall_is_named_plainly() {
        use crate::session::ANOTHER_FREEFALL;
        assert_eq!(exit_code(Err(ANOTHER_FREEFALL.into())), ANOTHER_FREEFALL_EXIT);
        assert_eq!(exit_code(Err("cannot reach the brain: refused".into())), 1);
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    /// What a stub brain received: frames, and the kinds of text messages.
    struct Received {
        frames: usize,
        kinds: Vec<String>,
        /// The session.create message as sent.
        create: Option<serde_json::Value>,
    }

    /// A WebSocket brain on a free loopback port that answers
    /// `session.created` with `created` and ends any task at once.
    fn stub_brain(created: serde_json::Value) -> (String, std::thread::JoinHandle<Received>) {
        use crate::protocol::{encode, ev};
        use tungstenite::Message;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/v1/session", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let mut got = Received {
                frames: 0,
                kinds: Vec::new(),
                create: None,
            };
            while let Ok(msg) = ws.read() {
                match msg {
                    Message::Binary(_) => got.frames += 1,
                    Message::Text(text) => {
                        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
                        let kind = v["type"].as_str().unwrap_or_default().to_string();
                        if kind == ev::SESSION_CREATE {
                            got.create = Some(v.clone());
                        }
                        let reply = match kind.as_str() {
                            ev::SESSION_CREATE => Some(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created)),
                            ev::INPUT_TEXT_APPEND => {
                                let task = serde_json::json!({"task_id": 1, "state": "done", "title": "t"});
                                Some(encode(ev::TASK_UPDATED, Some("s_1"), 1.0, 2, &task))
                            }
                            _ => None,
                        };
                        got.kinds.push(kind);
                        if let Some(reply) = reply {
                            ws.send(Message::text(reply)).unwrap();
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            got
        });
        (url, handle)
    }

    fn anthropic_brain() -> serde_json::Value {
        serde_json::json!({
            "session": "s_1", "brain": "freefall/0.2",
            "provider": "anthropic:claude-sonnet-5", "decider": "local", "stt": "off", "voice_local": false
        })
    }

    /// The hooks of a real run, with a consent gate that answers `answers`
    /// in order and records each question.
    fn real_hooks(
        path: &std::path::Path,
        answers: &[Option<&str>],
    ) -> (RunHooks, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = asked.clone();
        let mut answers: Vec<Option<String>> = answers.iter().rev().map(|a| a.map(String::from)).collect();
        let gate = consent::Gate::new(
            Some(path.to_path_buf()),
            false,
            Box::new(move |q: &str| {
                log.borrow_mut().push(q.to_string());
                answers.pop().flatten()
            }),
        );
        let hooks = RunHooks {
            consent: Some(gate),
            ..RunHooks::fake()
        };
        (hooks, asked)
    }

    fn consent_file(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("freefall-runner-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join(consent::FILE)
    }

    #[test]
    fn a_bare_launch_connects_and_sends_no_frame() {
        // The Linux menu entry runs `freefall` with no arguments: it used to
        // send one full-screen frame before looking at --text.
        let (url, brain) = stub_brain(anthropic_brain());
        let a = parse_args(&s(&["--brain", &url])).unwrap();
        let path = consent_file("bare");
        let (hooks, asked) = real_hooks(&path, &[]);
        let mut out = Vec::new();
        run_with_output("test", &a, fakes::backends(None).0, hooks, |l| out.push(l)).unwrap();
        let got = brain.join().unwrap();
        assert_eq!(got.frames, 0, "{out:?}");
        assert_eq!(got.kinds, [crate::protocol::ev::SESSION_CREATE]);
        assert!(
            out.iter().any(|l| l.starts_with("connected, no screen sent")),
            "{out:?}"
        );
        assert!(asked.borrow().is_empty(), "nothing to consent to");
    }

    #[test]
    fn a_real_run_names_the_recipients_and_waits_for_a_yes_before_the_first_frame() {
        let path = consent_file("ask");
        let args = |url: &str| parse_args(&s(&["--brain", url, "--text", "hi", "--seconds", "5"])).unwrap();

        // No one answers (no terminal): no frame, no request.
        let (url, brain) = stub_brain(anthropic_brain());
        let (hooks, asked) = real_hooks(&path, &[None]);
        let err = run_with_output("test", &args(&url), fakes::backends(None).0, hooks, |_| {}).unwrap_err();
        let got = brain.join().unwrap();
        assert!(err.starts_with("no screen sent"), "{err}");
        assert_eq!(got.frames, 0);
        assert_eq!(got.kinds, [crate::protocol::ev::SESSION_CREATE]);
        assert!(asked.borrow()[0].contains("to Anthropic"), "{:?}", asked.borrow());
        assert!(!path.exists());

        // Enter: the frame and the request go out, and the yes is kept.
        let (url, brain) = stub_brain(anthropic_brain());
        let (hooks, _) = real_hooks(&path, &[Some("\n")]);
        let mut out = Vec::new();
        run_with_output("test", &args(&url), fakes::backends(None).0, hooks, |l| out.push(l)).unwrap();
        let got = brain.join().unwrap();
        assert!(got.frames >= 1, "{out:?}");
        assert!(out.contains(&"consent: accepted for Anthropic".to_string()), "{out:?}");

        // The same recipients on the next run: no question.
        let (url, brain) = stub_brain(anthropic_brain());
        let (hooks, asked) = real_hooks(&path, &[]);
        run_with_output("test", &args(&url), fakes::backends(None).0, hooks, |_| {}).unwrap();
        assert!(brain.join().unwrap().frames >= 1);
        assert!(asked.borrow().is_empty());

        // A hosted safety check adds OpenAI: ask again before any frame.
        let mut more = anthropic_brain();
        more["decider"] = "openai:gpt-6-luna".into();
        let (url, brain) = stub_brain(more);
        let (hooks, asked) = real_hooks(&path, &[Some("n\n")]);
        let err = run_with_output("test", &args(&url), fakes::backends(None).0, hooks, |_| {}).unwrap_err();
        assert_eq!(err, "no screen sent: you did not accept");
        assert_eq!(brain.join().unwrap().frames, 0);
        assert!(asked.borrow()[0].contains("OpenAI is new"), "{:?}", asked.borrow());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    type Shared<T> = std::rc::Rc<std::cell::RefCell<Vec<T>>>;

    /// Hooks of a real run whose recipients were accepted before, whose
    /// drive question answers `answer`, and that record each step aside.
    fn drive_hooks(name: &str, answer: Option<&str>) -> (RunHooks, Shared<String>, Shared<bool>) {
        let path = consent_file(name);
        let (mut hooks, _) = real_hooks(&path, &[Some("\n")]);
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = asked.clone();
        let answer = answer.map(String::from);
        hooks.drive_ask = Some(Box::new(move |q: &str| {
            log.borrow_mut().push(q.to_string());
            answer.clone()
        }));
        let moves = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = moves.clone();
        hooks.step_aside = Some(Box::new(move |aside| seen.borrow_mut().push(aside)));
        (hooks, asked, moves)
    }

    #[test]
    fn drive_asks_before_every_task_and_only_y_lets_it_act() {
        let args = |url: &str, extra: &[&str]| {
            let mut v = vec!["--brain", url, "--text", "hi", "--seconds", "5", "--mode", "drive"];
            v.extend_from_slice(extra);
            parse_args(&s(&v)).unwrap()
        };

        // y: a drive session with consent, the window steps aside and back.
        let (url, brain) = stub_brain(anthropic_brain());
        let (hooks, asked, moves) = drive_hooks("drive-y", Some("y\n"));
        let mut out = Vec::new();
        run_with_output("test", &args(&url, &[]), fakes::backends(None).0, hooks, |l| {
            out.push(l)
        })
        .unwrap();
        let create = brain.join().unwrap().create.unwrap();
        assert_eq!(create["data"]["mode"], "drive", "{create}");
        assert_eq!(create["data"]["drive_consent"], true, "{create}");
        assert_eq!(asked.borrow().as_slice(), [DRIVE_QUESTION]);
        assert_eq!(moves.borrow().as_slice(), [true, false], "{out:?}");
        assert!(out.iter().any(|l| l.starts_with("drive: you allowed")), "{out:?}");

        // Enter alone, or --yes with n: a practice run, nothing steps aside.
        for (answer, extra) in [("\n", &[][..]), ("n\n", &["--yes"][..])] {
            let (url, brain) = stub_brain(anthropic_brain());
            let (hooks, asked, moves) = drive_hooks("drive-n", Some(answer));
            let mut out = Vec::new();
            run_with_output("test", &args(&url, extra), fakes::backends(None).0, hooks, |l| {
                out.push(l)
            })
            .unwrap();
            let create = brain.join().unwrap().create.unwrap();
            assert_eq!(create["data"]["mode"], "dry-run", "{create}");
            assert!(
                create["data"].get("drive_consent").is_none_or(|c| c.is_null()),
                "{create}"
            );
            assert_eq!(asked.borrow().len(), 1, "--yes never answers the drive question");
            assert!(moves.borrow().is_empty());
            assert!(out.contains(&DRIVE_DECLINED.to_string()), "{out:?}");
        }

        // No one to answer, or no question at all: refused before connecting.
        let (hooks, _, _) = drive_hooks("drive-none", None);
        let err = run_with_output(
            "test",
            &args("ws://127.0.0.1:9/x", &[]),
            fakes::backends(None).0,
            hooks,
            |_| {},
        )
        .unwrap_err();
        assert!(err.contains("no terminal"), "{err}");
        let (mut hooks, _, _) = drive_hooks("drive-none", Some("y"));
        hooks.drive_ask = None;
        let err = run_with_output(
            "test",
            &args("ws://127.0.0.1:9/x", &[]),
            fakes::backends(None).0,
            hooks,
            |_| {},
        )
        .unwrap_err();
        assert!(err.contains("cannot ask"), "{err}");
        for name in ["drive-y", "drive-n", "drive-none"] {
            let _ = std::fs::remove_dir_all(consent_file(name).parent().unwrap());
        }
    }

    #[test]
    fn drive_yes_takes_only_y_or_yes() {
        for a in ["y", "Y\n", " yes \r\n", "YES"] {
            assert!(drive_yes(Some(a)), "{a:?}");
        }
        for a in ["", "\n", "n", "no", "yy", "ok"] {
            assert!(!drive_yes(Some(a)), "{a:?}");
        }
        assert!(!drive_yes(None));
    }

    #[test]
    fn listen_takes_every_task_by_voice() {
        let a = parse_args(&s(&["--listen", "--mode", "drive"])).unwrap();
        assert!(a.listen && a.voice && a.mode == Mode::Drive);
        assert!(parse_args(&s(&["--listen", "--text", "hi"])).is_err());
        let err = run_with_output("test", &a, fakes::backends(None).0, RunHooks::fake(), |_| {}).unwrap_err();
        assert!(err.contains("Windows client only"), "{err}");
    }

    #[test]
    fn yes_is_a_flag() {
        assert!(parse_args(&s(&["--yes"])).unwrap().yes);
        assert!(!parse_args(&s(&[])).unwrap().yes);
    }

    #[test]
    fn a_refused_request_ends_at_once_with_the_brains_words() {
        use crate::protocol::{encode, ev};
        use crate::transport::mem_pair;
        use serde_json::json;

        let cases = [
            (
                "freefall-windows/0.2",
                "missing_key",
                "No key for OpenRouter. Run setx OPENROUTER_API_KEY <your key> in a terminal, then start Freefall again.",
            ),
            (
                "freefall-linux/0.2",
                "missing_key",
                "No key for OpenRouter. Run export OPENROUTER_API_KEY=<your key>, then start Freefall from that terminal.",
            ),
            (
                "freefall-linux/0.2",
                "dry_run_only",
                "The demo model only runs in dry run.",
            ),
        ];
        for (client, code, message) in cases {
            let (transport, mut brain) = mem_pair();
            let mut c = Client::new(ClientConfig::new(client), transport, fakes::backends(None).0);
            let created = json!({"session": "s_1", "brain": "test"});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
                .unwrap();
            c.start(Duration::from_secs(1)).unwrap();
            let error = json!({"code": code, "message": message});
            brain.send_text(encode(ev::ERROR, Some("s_1"), 1.0, 2, &error)).unwrap();
            // The clock stands still for a few reads: without the fix the
            // loop waits out the whole budget and says "timed out".
            let budget = Duration::from_secs(30);
            let mut clock = [0, 0, 0, 0].into_iter().map(Duration::from_secs);
            let outcome = wait_for_task(&mut c, budget, || clock.next().unwrap_or(budget), &mut |_| {});
            assert_eq!(outcome, Err(message.to_string()), "{client} {code}");
        }
    }

    #[test]
    fn a_handoff_ends_the_wait_and_says_the_capability() {
        use crate::protocol::{HANDOFF_CAPABILITY, encode, ev};
        use crate::transport::{Incoming, mem_pair};
        use serde_json::{Value, json};

        let (transport, mut brain) = mem_pair();
        let mut cfg = ClientConfig::new("freefall-windows/0.3");
        cfg.handoff = true;
        let mut c = Client::new(cfg, transport, fakes::backends(None).0);
        let created = json!({"session": "s_1", "brain": "test"});
        brain
            .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
            .unwrap();
        c.start(Duration::from_secs(1)).unwrap();
        let Ok(Some(Incoming::Text(create))) = brain.recv(Duration::from_secs(1)) else {
            panic!("no session.create");
        };
        let create: Value = serde_json::from_str(&create).unwrap();
        assert!(
            create["data"]["capabilities"]
                .as_array()
                .unwrap()
                .contains(&json!(HANDOFF_CAPABILITY)),
            "{create}"
        );
        let h = json!({"task_id": 3, "to": "claude-code", "text": "make a video about the fireplace"});
        brain.send_text(encode(ev::HANDOFF, Some("s_1"), 1.0, 2, &h)).unwrap();
        let budget = Duration::from_secs(30);
        let mut clock = [0, 0, 0].into_iter().map(Duration::from_secs);
        let outcome = wait_for_task(&mut c, budget, || clock.next().unwrap_or(budget), &mut |_| {});
        assert_eq!(outcome, Ok(()), "no waiting out the budget");
        assert_eq!(c.handoffs.len(), 1);
        assert_eq!(c.handoffs[0].text, "make a video about the fireplace");
        assert_eq!(c.handoffs[0].to, "claude-code");
    }

    #[test]
    fn voice_streams_audio_then_ends_it_and_names_what_was_heard() {
        use crate::media::{self, MediaKind};
        use crate::protocol::{encode, ev};
        use crate::talk::FakeTalk;
        use crate::transport::{Incoming, mem_pair};
        use serde_json::{Value, json};

        let (transport, mut brain) = mem_pair();
        let mut c = Client::new(ClientConfig::new("test"), transport, fakes::backends(None).0);
        let created = json!({"session": "s_1", "brain": "test"});
        brain
            .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
            .unwrap();
        c.start(Duration::from_secs(1)).unwrap();
        // Two polls without the keys, then a second of speech.
        let mut talk = FakeTalk::tone();
        talk.presses_after = 2;
        let mut lines = Vec::new();
        let asked = push_to_talk(&mut c, &mut talk, Duration::from_secs(60), &mut |l| lines.push(l));
        assert_eq!(asked, Ok(true));
        assert!(lines[0].contains("Hold Ctrl+Space"), "{lines:?}");
        assert_eq!(lines.last().unwrap(), "sent 1.0 s of speech to the brain");
        let mut audio = Vec::new();
        let mut seqs = Vec::new();
        let mut ended = false;
        while let Ok(Some(m)) = brain.recv(Duration::from_millis(50)) {
            match m {
                Incoming::Binary(b) => {
                    let (kind, _, seq, pcm) = media::decode(&b).unwrap();
                    assert_eq!(kind, MediaKind::AudioIn);
                    assert!(!ended, "no audio after input.audio.end");
                    seqs.push(seq);
                    audio.extend_from_slice(pcm);
                }
                Incoming::Text(t) => {
                    let v: Value = serde_json::from_str(&t).unwrap();
                    if v["type"] == ev::INPUT_AUDIO_END {
                        ended = true;
                    }
                }
                Incoming::Closed => break,
            }
        }
        assert!(ended, "input.audio.end follows the audio");
        assert_eq!(audio.len(), crate::talk::BYTES_PER_SECOND);
        assert_eq!(seqs, (1..=25).collect::<Vec<u32>>(), "40 ms frames, in order");

        // The brain heard it and started the task: the terminal names it once.
        for (i, state) in ["active", "done"].iter().enumerate() {
            let task = json!({"task_id": 1, "state": state, "title": "open notepad"});
            brain
                .send_text(encode(ev::TASK_UPDATED, Some("s_1"), 1.0, i as u64 + 2, &task))
                .unwrap();
        }
        let budget = Duration::from_secs(30);
        let mut clock = [0, 0, 0].into_iter().map(Duration::from_secs);
        let mut out = Vec::new();
        let outcome = wait_for_task(&mut c, budget, || clock.next().unwrap_or(budget), &mut |l| out.push(l));
        assert_eq!(outcome, Ok(()));
        assert_eq!(out, ["task: open notepad"]);
    }

    #[test]
    fn waiting_for_the_talk_keys_keeps_reading_the_brain() {
        // public: unread, the socket left the brain's pings unanswered and the
        // brain dropped it before the 60 s wait ended (os error 10053).
        use crate::protocol::{encode, ev};
        use crate::talk::FakeTalk;
        use crate::transport::mem_pair;
        use serde_json::json;

        let (transport, mut brain) = mem_pair();
        let mut c = Client::new(ClientConfig::new("test"), transport, fakes::backends(None).0);
        let created = json!({"session": "s_1", "brain": "test"});
        brain
            .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
            .unwrap();
        c.start(Duration::from_secs(1)).unwrap();
        let error = json!({"code": "missing_key", "message": "No key for Gemini."});
        brain.send_text(encode(ev::ERROR, Some("s_1"), 1.0, 2, &error)).unwrap();
        let mut talk = FakeTalk::tone();
        talk.presses_after = u32::MAX;
        let asked = push_to_talk(&mut c, &mut talk, Duration::from_secs(60), &mut |_| {});
        assert_eq!(asked, Err("No key for Gemini.".into()));
        assert!(!talk.pressed, "read before the keys were held");
    }

    #[test]
    fn a_push_to_talk_error_ends_the_run_with_its_words() {
        use crate::protocol::{encode, ev};
        use crate::transport::mem_pair;
        use serde_json::json;

        let (transport, mut brain) = mem_pair();
        let mut c = Client::new(ClientConfig::new("test"), transport, fakes::backends(None).0);
        let created = json!({"session": "s_1", "brain": "test"});
        brain
            .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
            .unwrap();
        c.start(Duration::from_secs(1)).unwrap();
        let error = json!({"code": "audio", "message": "Voice is off. See Settings.", "speech_fallback": true});
        brain.send_text(encode(ev::ERROR, Some("s_1"), 1.0, 2, &error)).unwrap();
        let budget = Duration::from_secs(30);
        let mut clock = [0, 0, 0].into_iter().map(Duration::from_secs);
        let outcome = wait_for_task(&mut c, budget, || clock.next().unwrap_or(budget), &mut |_| {});
        let e = outcome.unwrap_err();
        assert!(e.starts_with("push to talk: Voice is off."), "{e}");
        assert!(e.contains("FREEFALL_STT"), "{e}");
    }

    #[test]
    fn voice_and_text_do_not_mix() {
        assert!(parse_args(&s(&["--voice"])).unwrap().voice);
        assert!(parse_args(&s(&["--voice", "--text", "hi"])).is_err());
    }

    #[test]
    fn refresh_only_while_the_task_is_pending() {
        use crate::protocol::{encode, ev};
        use crate::transport::mem_pair;
        use serde_json::json;

        let check = |states: &[&str], seconds, expected, frames| {
            let (transport, mut brain) = mem_pair();
            let (backends, h) = fakes::backends(Some(FAKE_TARGET));
            let mut cfg = ClientConfig::new("test");
            cfg.scope = CaptureScope::Private {
                display: 1,
                binding: FAKE_TARGET,
                name: "Fixture".into(),
            };
            let mut c = Client::new(cfg, transport, backends);
            let created = json!({"session": "s_1", "brain": "test"});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
                .unwrap();
            c.start(Duration::from_secs(1)).unwrap();
            c.capture_once().unwrap();
            for (i, state) in states.iter().enumerate() {
                let task = json!({"task_id": 1, "state": state, "title": "test"});
                brain
                    .send_text(encode(ev::TASK_UPDATED, Some("s_1"), 1.0, i as u64 + 2, &task))
                    .unwrap();
            }
            // The first read reaches the one-second refresh boundary.
            let budget = Duration::from_secs(seconds);
            let mut clock = [0, 1, 1, 1].into_iter().map(Duration::from_secs);
            let outcome = wait_for_task(&mut c, budget, || clock.next().unwrap_or(budget), &mut |_| {});
            assert_eq!(outcome, expected);
            assert_eq!(*h.grabs.borrow(), frames);
            assert_eq!(h.ax_reads.borrow().len(), frames as usize);
        };
        check(&["done"], u64::MAX, Ok(()), 1);
        check(&["stopped"], 2, Err("task stopped".into()), 1);
        check(&["active"], 1, Err(TASK_TIMEOUT.into()), 1);
        check(&["active", "done"], 2, Ok(()), 2);
    }

    #[test]
    fn dry_run_is_the_default_and_drive_parses() {
        let a = parse_args(&s(&["--fake", "--text", "hi"])).unwrap();
        assert_eq!(
            (a.mode, a.fake, a.brain.as_str()),
            (Mode::DryRun, true, DEFAULT_BRAIN_URL)
        );
        assert!(parse_args(&s(&["--text", "  "])).is_err());
        assert_eq!(parse_args(&s(&["--mode", "drive"])).unwrap().mode, Mode::Drive);
        assert!(
            parse_args(&s(&["--mode", "background"]))
                .unwrap_err()
                .contains("--private"),
            "full screen binds no app, so background could never act"
        );
        for mode in ["dry-run", "guide"] {
            assert!(parse_args(&s(&["--mode", mode])).is_ok(), "{mode} needs no --private");
        }
        assert!(parse_args(&s(&["--mode"])).is_err());
        assert!(parse_args(&s(&["--bogus"])).is_err());
        assert_eq!(
            parse_args(&s(&["--mode", "background", "--private", "FixtureApp"]))
                .unwrap()
                .private
                .as_deref(),
            Some("FixtureApp")
        );
    }
}
