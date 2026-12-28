# Freefall for Windows

The Windows client: the shared Rust core (`../core`) plus real Windows
backends. One binary, `freefall-windows`, talks to the brain over the loopback
WebSocket like the macOS app does.

```
freefall-windows [--brain ws://127.0.0.1:8765/v1/session] [--text "..." | --voice]
                 [--mode dry-run|background|guide|drive] [--private APP] [--seconds N]
freefall-windows --fake ...      # fake backends, any OS: nothing captured or touched
```

Dry-run is the default. `--mode drive` uses the real mouse and keyboard
(see "Drive: real clicks and typing" below); the Start menu entry runs every
task in drive mode and asks first. Full screen is the default capture scope; `--private
APP` (the executable name, e.g. `notepad`) binds the session to the topmost
running instance of that app (pid plus process creation time). Background
mode needs `--private APP`: it only acts on the bound app, and a full-screen
session binds none. The client prints what it shares before the first
frame, and Windows draws its yellow capture border around it while the run
lasts. `--private WindowsTerminal` is refused: its tabs can hold other
programs, so the agent could see or type into the wrong one. Start a shell in
a console window of its own (`conhost.exe powershell`) and name the shell.
A Store app is found by its own executable (`Notepad`, `CalculatorApp`), not by
ApplicationFrameHost, which draws every Store app's frame:
`--private ApplicationFrameHost` is refused for that reason. When no window
matches, the error lists the visible windows it considered (title, executable
file name, and why each did not count); titles can name your files, so edit
them before sharing that list.
Esc twice stops everything.

## Voice only: the background listener

`freefall-windows --listen --mode drive` is voice-only Freefall, and what
the Start menu entry runs. It closes its console window, starts the bundled
brain with no window of its own and keeps it, and waits for the word
"Maverick": say it, wait for the sound, say the task. Each "Maverick" is a
new task. There is no key to press.

- **Asking.** Questions come as Yes/No pop-ups instead of the terminal. When
  it starts it asks once whether it may use the mouse and keyboard. Yes:
  every voice task acts right away until the listener stops (or you sign
  out); No: every task is a practice run. The first start also asks whether
  to start with Windows (an HKCU `Run` entry, which Settings > Apps >
  Startup can turn off), and the first task asks the recipients consent as
  every real run does (kept in `~/.freefall/client-consent.json`).
- **Window text, only for Gemini.** After acting is allowed, a second
  pop-up asks once per listener start whether Freefall may also read the
  window in front and send its button names, headings and text to Google
  Gemini with each task (`--window-text`; No by default). Password fields
  are never read. Even after Yes, nothing is read unless every hosted
  service the brain names (planner, safety check, speech-to-text) is Google
  or stays on this PC; otherwise `listen.log` says "window text off".
- **Steps the brain holds back.** When the brain's safety gate wants a step
  confirmed (typing where the focused element is unknown, a risky shortcut),
  a pop-up names the step: Yes runs it, No skips it. At most one pop-up
  per task; later ones in the same task are skipped. Once acting is
  allowed, a step whose only reason is "the focused element is unknown" runs
  without asking. The client reports the focused element with every frame
  (`client.state.ax_focus`: role and name, never what is typed in it), so
  the brain usually knows; it is unknown just after a step moved focus, in
  an elevated window, or when nothing is focused. For 1.5 s after a pop-up is answered, input other than Esc is
  the hand coming off it, not a takeover. Terminal runs still deny every
  confirmation.
- **The talk key is Freefall's.** No task may press Ctrl+Space (drive or
  background): the planner once copied the instructions it saw on screen
  and pressed it.
- **Status.** Windows' own speech sounds from `%WINDIR%\Media`: "Speech On"
  when it starts listening to you, "Speech Off" when a task is done,
  "Speech Misrecognition" when it stopped or failed (the system beep if a
  file is missing). What each task did goes to
  `~/.freefall/listen.log` (started over past 1 MB).
- **Stopping.** Esc twice stops a task, and any key or click of yours takes
  over, as in every run. Start Freefall again while it listens and it offers
  to stop listening.
- **Recording.** The microphone records the task once "Maverick" is heard,
  before the session to the brain is up; 4 s of buffers hold what is said
  meanwhile. Nothing is captured or sent while it only waits for the word.
- Each task may run 600 s unless `--seconds` says otherwise.

### "Maverick"

The listener wakes only on the word "Maverick" (and the Quick Write phrases
below, which start with it), recognized on this PC by Windows' own offline
speech recognizer (Windows.Media.SpeechRecognition with a list constraint of
only those phrases; nothing it hears leaves the PC). Ctrl+Space
and "Hey Freefall" no longer start a task. After the word it plays the
listening sound, records what you say next and stops after 1.2 s of silence
(6 s with no speech: nothing was said; 30 s at most), then the brain's
speech-to-text (Gemini) transcribes it. It needs the English speech pack
(Settings > Time & language > Speech) and the microphone allowed for desktop
apps; without them the listener cannot take tasks, so it stops and says why
in a pop-up. The word heard while a task runs is ignored. The
silence thresholds (`talk::endpoint`) are tuned for a normal desk
microphone.

If Windows ends the recognition session, the listener starts it again.
`listen.log` says so, says when the microphone first hears sound and speech,
and notes a "Maverick" that was heard too unsurely to act on.

### Talk back

Freefall speaks its replies: each `say` line as it comes, else the task's
summary when it is done, and why when it failed. The voice is one installed in
Windows (Windows.Media.SpeechSynthesis): the text is not sent anywhere to be
spoken. After a reply it plays the listening sound and records again, so you
can answer or ask the next thing without "Maverick"; the brain keeps the
conversation. 6 s with no speech ends it, and that silence is not transcribed.
Anything said in those seconds is taken as a request, so it can also pick up
other people in the room. Say "Maverick" over a reply to cut it short. Esc
twice stops the task and the voice.

`FREEFALL_VOICE` names a voice (part of its name, such as `Zira`); without it a
British male voice is used if installed, then an English male one, then the
Windows default. More voices: Settings > Time & language > Speech.
`FREEFALL_TALK_BACK=0` turns talk back and follow-ups off. Both are read when
the listener starts.

### Dictating with Claude's Quick Write

[Quick Write](https://support.claude.com/en/articles/18981055-use-quick-write-in-claude-desktop)
is the Claude desktop app's dictation. It has no API: it runs while a key is
held, so Freefall holds that key for you. Click into a text box, then say it
in one breath:

- **"Maverick dictate"** (or "Maverick quick write") types what you say next,
  cleaned up by Claude. Freefall holds Right Ctrl.
- **"Maverick write for me"** has Claude write what you ask for, or change
  the text you selected. Freefall holds Right Ctrl + Right Shift.

Speak after the listening sound. The keys go up after 2.5 s of silence, after
8 s with no speech, just before Quick Write's own two-minute limit, or as
soon as you press a key, click or scroll. Freefall measures only how loud the
microphone is meanwhile; the words go from the Claude app to Anthropic, not
through the brain or Gemini. The first time, the listener asks once whether to
allow this (`~/.freefall/claude-quick-write` remembers yes or no; delete it to
be asked again). It presses keys, so it is off when the listener only does
practice runs.

Quick Write must be on in Claude (Settings > Desktop app > Quick write), with
its default Windows keys and the app running. It does not type into terminals
or password fields, and Windows blocks the keys while a window running as
administrator is in front.

### Handing work to Claude Code

Building work goes to Claude Code instead of being done on screen:

- anything that starts with Claude: "Claude, make a short video about my
  trip", "ask Claude to fix the build", "Claude Code, add captions to the
  fireplace video" (also as speech-to-text often writes it: "Cloud code",
  "Clawed");
- a request to make something Claude Code builds, without naming it:
  "make a 30 second video about ...", "build me a website for ...",
  "write a Python script that ...". Requests about what is on screen
  ("make this video full screen", "click play") and anything that starts
  with "Freefall, ..." stay with Freefall. `FREEFALL_HANDOFF_AUTO=0` (brain
  environment) turns this half off; naming Claude still works.

The brain decides from the words alone, before planning: nothing is sent
to the planner for such a request, and no screenshot or window text goes
with it. The listener opens a PowerShell window titled "Claude Code (from
Freefall)" in the work folder and starts `claude` with what you said plus a
short note (speech-to-text can mishear, so ask before big work; use the
fitting skills; say where the result is). Keep talking to it in that
window. The first time the listener starts it asks once whether to hand
such requests over (`~/.freefall/claude-handoff` remembers yes or no;
delete it to be asked again).

- **Work folder:** `FREEFALL_CLAUDE_DIR`, else `Documents\Claude` (made on
  first use).
- **Permissions:** `FREEFALL_CLAUDE_PERMISSIONS` = `acceptEdits` (default:
  edits files without asking, asks before commands), `default` (asks before
  every edit) or `plan`. Skipping permissions is never passed on.
- **Where `claude` is:** `FREEFALL_CLAUDE`, else `claude.exe` or
  `claude.cmd` on PATH, in `%USERPROFILE%\.local\bin` or `%APPDATA%\npm`.
  Without it a pop-up says how to install it.
- The prompt goes through a file in `~/.freefall` that the new window reads
  and deletes, never through a command line.
- Add `Claude` to `FREEFALL_STT_WORDS` so speech-to-text spells it right.

The Start menu entry's typed prompt is still there: `freefall.cmd --typed`.

## Opening apps, folders and web pages

`open "Notepad"` (what the brain sends for "open Notepad") works in drive
and background mode. The client asks the shell first (`ShellExecuteW`):
an app it knows by name (`notepad`, `mspaint`, `notepad.exe`), a full folder
path (`C:\Users\me\Downloads`) or an http(s) address. When the shell does
not know the name (a Store app such as Calculator, a display name with
spaces), drive mode opens the Start menu, types the name and presses Enter,
as a person would. Refused: scripts and installers (`.bat`, `.cmd`, `.ps1`,
`.msi`, ...), any other path, arguments after the name, and shell syntax.
In Private mode only the bound app may be opened.

With capability `open` in `session.create`, the brain's planner prompt
lists `open "Name"` for this client and tells it never to go through the
Start menu (through Start, a `type` on the next line landed in the search box
while the app was still starting). In drive mode `open` answers only once a
new window other than Start or its search is in front (up to 6 s, then
0.4 s for it to draw), so the next line types into the app.

### Testing a branch on an installed Freefall

The MSI's brain is a package in its own Python
(`<install>\brain\python\Lib\site-packages\freefall`), and a client built
from a branch talks to it: a change on both sides (a capability, a prompt)
needs the brain replaced too. In an elevated PowerShell, from the checkout:

```powershell
cargo build --release --manifest-path clients\Cargo.toml -p freefall-windows
.\clients\windows\packaging\update-brain.ps1 -Client clients\target\release\freefall-windows.exe
```

It stops Freefall, keeps the shipped brain once as `freefall.before-update`,
copies `src\freefall` over it and checks that it imports. `-Restore` puts the
shipped brain back; so does reinstalling the MSI.

## Push to talk

`--voice` takes the task by voice instead of `--text`, as the macOS app does:
hold **Ctrl+Space**, say the task, let go. In the Start menu entry, press
Enter on an empty "What should Freefall do?" line to talk.

While the keys are held the client records the default microphone (waveIn
through the wave mapper, which converts it to 16-bit 24 kHz mono) and
streams it to the brain as `audio_in` frames; letting go sends
`input.audio.end`. The brain transcribes the recording with its
speech-to-text and runs the task, which the client prints as `task: ...`.
The microphone is open only while the keys are held, a recording stops at
120 s (the most the brain transcribes at a time), and Esc twice cancels it.
The client waits 60 s for the keys. The keys are read with
`GetAsyncKeyState`, so they work whichever window is in front; Ctrl+Space
also reaches that window (in most apps it does nothing), and what it types
into Freefall's own console is dropped when the run ends. While it waits, the
client keeps reading the brain's connection, so the brain's keep-alive pings
are answered. Like Esc twice, the keys are hidden from Freefall while an app
running as administrator is in front; the client says so while it waits.

The brain the client or the Start menu entry starts uses a hosted
speech-to-text only when one is named (see "Keys and hosted services"
below). Name one once, for example with the Gemini key you already use for
the planner, then close the "Freefall brain" window and start Freefall again:

```powershell
setx FREEFALL_STT gemini:gemini-3.5-flash-lite
```

`openai:gpt-4o-mini-transcribe` works with an OpenAI key. Without one the
brain answers that voice is off and the client says how to name one; typing
still works. Windows must let desktop apps use the microphone (Settings >
Privacy & security > Microphone), or the recording is silent and the brain
answers "No speech heard". `--voice --fake` sends a second of tone from a
scripted talk instead of the microphone.

Command results and replies go to stdout. The exit status is 0 when the task
is done, when you stopped it with Esc twice, or when there was no `--text`
(a connection check); 1 when the brain stopped the task, `--seconds` ran out
first or the run failed (no brain, for one), with the reason on stderr; 2 for bad arguments, including a blank
`--text`. The Linux client (`freefall-linux`) shares this runner.

If every build script fails on Windows with `LNK1104: cannot open file
...build_script_build-*.exe`, the checkout path is too long: files under
`clients\target` add about 130 characters, and the linker cannot open paths
over 260. Clone to a shorter path, or point Cargo at a short folder for the
session:

```powershell
$env:CARGO_TARGET_DIR = "C:\ft"
```

## What each part does

| Part | Windows API | Decisions (tested on any OS) |
|---|---|---|
| Process identity, window list | `OpenProcess` + `GetProcessTimes` (exited processes refused), `EnumWindows`, `IsWindowVisible`, `IsIconic`, `DWMWA_CLOAKED`, `DWMWA_EXTENDED_FRAME_BOUNDS` | `winlist.rs` |
| Capture, full screen | Windows.Graphics.Capture monitor item, D3D11 staging readback, WIC JPEG | `frame.rs` (crop, fit the longer edge to 1920) |
| Capture, Private mode | one capture item per top-level window of the target, composited on black; no window or a failed window capture means no frame; `Frame.owner` is the target | `frame.rs` (composite), `winlist.rs` (paint order) |
| Accessibility | `IUIAutomation`, `ElementFromHandleBuildCache` on the target's windows, one cache request (control view, subtree) | `uia.rs` (`to_ax`, rect mapping, re-locating an element) |
| Focus report | `GetFocusedElement` with each frame: role and name (else help text) for `client.state.ax_focus`, with `GetCursorPos` and the foreground app; in Private mode only when the focused element is the target's (pid and start time); never a value | `uia.rs` (`focus_read`) |
| Headings | `HeadingLevel` cached (Windows 10 1809+; an older system just has no headings): a text element with level 1 to 9 is listed as `heading`, in reading order among the controls, so "the first result" is the link under the Results heading. A window with more than 150 elements keeps up to 20 text items ("Display is 42") so the brain can see a step worked | `uia.rs` (`is_heading`), core `privacy.rs` (`element_table`) |
| Secure fields | `IsPassword` cached; the value is never in the cache request and is read afterwards for plain fields only, never for a password field or under one; a password field is never acted on by element | `uia.rs` (`reads_value`, `plan_act`) |
| Act, background | `InvokePattern`, `TogglePattern`, `SelectionItemPattern`, `ExpandCollapsePattern`, `ValuePattern.SetValue`, `SetFocus`; raw lines as messages posted to the target's own windows (`WindowFromPoint` checked against the target; keys go to the target thread's focus window, or, when Windows reports none because the app is in the background, its caret window, active window, then topmost window). The pointer never moves. Shortcuts with modifiers need drive mode. | `uia.rs` (`plan_act`), `background.rs`, `winlist.rs` (`first_window`) |
| Act, drive | `SendInput`, every record tagged `EVENT_TAG` in `dwExtraInfo`; typed text goes one character per call with a 15 ms pause at every length (one burst lost and repeated characters in Windows 11 Notepad, and squeezing long lines down to 6 ms still corrupted 2,000-character runs, public #939); the brain refuses a Drive `type` line over 1,000 characters (about 15 s) and tells the model to split it; before each character after the first, a user key or button press, a scroll, lost hooks, a held modifier or another window in front stops the line and lets go of held keys; refused while the user holds left or right Shift, Ctrl, Alt or Win (keys the agent holds itself are left out); in Private mode every point and press must be on the target's window and keys go out only while it is in front; punctuation through `VkKeyScanExW` on the foreground layout | `keys.rs` (`drive`, `pace_typing`, `modifier_guard`, `require_on_target`) |
| Held keys and buttons | what the agent holds (`hold control`, `hold mouse`) is tracked and let go of on Esc twice, takeover, `release all`, a `SendInput` that Windows cuts short (including a character left half typed) and exit; `computer.input.nack` lists what was released | core `plan::Held`, `Input::release_all`; `keys.rs` |
| Push to talk | `GetAsyncKeyState` (Ctrl and Space), `waveInOpen` on `WAVE_MAPPER` with `CALLBACK_NULL`, 40 ms buffers polled for `WHDR_DONE` and queued again, `waveInReset` on release; `FlushConsoleInputBuffer` after the run | `talk.rs` (keys, format, open errors), core `talk.rs` (cap, errors), `runner.rs` (`push_to_talk`) |
| Esc twice, takeover | `WH_KEYBOARD_LL` and `WH_MOUSE_LL` on their own thread, never swallowing input; the session polls them between brain messages and before every command; if the hook loop fails (`GetMessageW` returns -1) the session stops as if Esc was pressed twice | `hooks.rs`, core `safety.rs`, `session.rs` (`poll_user`) |

Esc twice stops the session in every mode. Takeover (user input interrupting
the agent) applies while commands run or the agent holds a key or button,
and not in background or guide mode, as in the macOS app: the rest of the
batch never runs and held keys are let go.

Esc twice may not reach Freefall while a window running as administrator
has focus: Windows does not pass input meant for an elevated window to a
non-elevated process's hooks. Click a normal window first, or close the
terminal running `freefall-windows`. The client says so before the first frame.

## Drive: real clicks and typing

`--mode drive` lets the agent use the real mouse and keyboard (`SendInput`,
see "Act, drive" above), as the macOS app does. Before every task the client
asks in the terminal:

```
Freefall will use your mouse and keyboard on this PC for this task ...
Type y and Enter to let it, or press Enter for a practice run that only shows what it would do:
```

- Only `y` or `yes` lets it act, for that one task. Enter alone (or anything
  else) runs the task as a practice run (dry-run): it plans and shows what it
  would do and touches nothing. The answer is never remembered, and `--yes`
  (which accepts the recipients of the screen) does not answer it.
- With no terminal to ask (a pipe, a scheduled task), drive is refused.
- Once the task is taken, the client minimizes its own console window, so
  the agent neither sees it nor types into it, and restores it when the task
  ends. The next frame the brain plans from is taken after the minimize.
- Every safety check of the other modes still holds: Esc twice stops
  everything and lets go of held keys; any key, click or scroll of yours
  takes over and the rest of the batch never runs; a key or button you hold
  (Shift, Ctrl, Alt, Win) refuses the next action; `--private APP` keeps
  every click and key on that app's windows; the brain's safety gate checks
  shortcuts and typed text, and the headless client answers no to every
  confirmation the brain asks for (a risky step is skipped, not done).
- Only the brain that this launch started (or the Start menu entry
  started) accepts drive: the client proves it holds the brain's owner
  token. A brain started some other way refuses the session ("drive
  requires explicit app consent") unless its config sets `drive_allowed`.
- `--seconds` still bounds the task (30 s by default); the Start menu entry
  gives each task 600 s.

The drive fixes are tested with fakes on any OS and, on the Windows runner,
by `tests/e2e_windows.rs`. Try it on a harmless app first (Notepad), with
`--private notepad` to keep it on that app:

```powershell
freefall-windows --mode drive --private notepad --text "type hello world"
```

The session sends `platform: "windows"` in `session.create`, so the brain plans
ctrl shortcuts (`cmd` is the Windows key there), the safety gate confirms
Shift+Delete and checks other combos for risk, and typed text goes through
the Windows shell deny rules.

Coordinates: the client is per-monitor DPI aware (v2), so global points are
physical pixels and every display reports scale 1. Full-screen capture uses
the primary monitor (display 1). At startup, `--private APP` picks the monitor
showing the largest part of the app's topmost visible window. It stays on
that monitor for the session. If you move the app to another monitor, start
a new session there.

## Tests

```
make test-windows      # every decision above, on any OS
make check-windows     # the real backends type-check for x86_64-pc-windows-msvc, warnings denied
make test-clients      # plus the real brain: tests/brain_platform.rs checks ctrl is planned for this client
```

`tests/e2e_windows.rs` runs on a real Windows desktop only (the
`windows-latest` CI job sets `FREEFALL_WINDOWS_E2E=1`): it starts the brain
with a scripted fake model and the fixture app (`src/bin/fixture.rs`: a Name
field, a Password field holding a known secret, a button), binds to the
fixture in Private mode, types into the field and presses the button through
UI Automation, and checks that the fixture saw the press, the secret never
appeared in any tree, every read and frame was the fixture's, a full-screen
frame is a JPEG of the primary display, and the hooks turn the user's Esc
twice into a stop while ignoring the agent's own tagged Esc.

## Windows CI coverage

The [CI workflow](../../.github/workflows/ci.yml) runs Clippy and the Rust
client tests on a Windows runner, then the desktop end-to-end tests against
the fixture app: capture, UI Automation and the hooks. The separate `msi` job
builds the installer, then installs, checks and removes it.

Try the release on your own setup and report differences, especially for
particular apps, Windows versions and display configurations.

## Packaging

`packaging/build-msi.ps1` builds `Freefall-<version>-x64.msi` (WiX 5, pinned):
the release client in `bin\` (added to PATH), the python.org Windows
embeddable Python in `brain\python\` (version and SHA-256 pinned in the
script), the brain and its dependencies next to it, `freefall-brain.cmd`
to start it on loopback, and `freefall.cmd`, the Start menu entry. Only
`bin\` goes on PATH, so `bin\freefall-brain.cmd` runs the brain launcher one
folder up: `freefall-brain.cmd` (arguments pass through, e.g. `--port 8799`)
and `freefall-windows` both work by name in a new terminal (public #1105).

- **Started by hand.** `freefall-windows` run from a terminal, without
  `--fake`, starts the bundled brain itself when nothing listens at `--brain`
  (public #1213: it used to stop at "connection refused"). It finds the brain
  one folder above its own `bin\` (`brain\python\python.exe`), runs it the
  way `freefall-brain.cmd` does on the `--brain` port, waits up to a minute
  for it to listen, prints its notes (a missing model key, for one), and
  stops it when the run ends; the brain also exits when the client's pipe to
  it closes. If the brain exits before it listens, never listens, or dies
  during the run, the error ends with the brain's own output, one `brain:`
  line each. `--fake` never starts one (it is the Start menu entry's check),
  and a client outside an install adds how to start a brain to "cannot reach
  the brain".

- **The brain proves it is ours.** A brain the client or the Start menu entry
  starts gets a fresh 32-byte owner token in `FREEFALL_OWNER_TOKEN` (the
  entry makes it with the bundled Python). Every client run sends a fresh
  nonce and HMAC-SHA256(token, "freefall owner app\n" + nonce) in
  `session.create` and needs HMAC-SHA256(token, "freefall owner brain\n" +
  nonce) back in `session.created`: the Mac app's handshake. Until then the
  client acts on nothing the brain sends (no command, element table or
  confirmation reply), and without it the run stops with "brain not
  verified" before any frame. The token never crosses the socket. If another
  program (not a Freefall brain) holds the asked port, the client starts its
  brain on the next free one, up to 10 ports on. A brain started by hand
  (`freefall-brain.cmd`, no token) is used as it is, and the run prints
  "brain not verified: this launch did not start the brain".

- **A second launch.** A brain started with a token serves only the
  Freefall that started it. A second Start menu launch, or
  `freefall-windows` in a terminal, while that brain runs is refused by
  it: the client says "another Freefall is running ... Close that Freefall
  first (on Windows, the "Freefall brain" window on the taskbar)" and exits
  3, and the Start menu entry prints "Freefall is already running" at once
  instead of waiting a minute for a second brain that cannot get the port.
  If the first launch's brain window was closed, `freefall-windows` starts
  its own brain with a fresh token.

- **Keys and hosted services.** The brain the client or the Start menu entry
  starts keeps the keys set in the shell (that is where the planner's key
  lives on Windows), but runs with `serve --only-named-hosted`: the safety
  check and speech-to-text use a hosted model only when you named one
  (`decider` / `stt` in the brain's config file, `FREEFALL_DECIDER` /
  `FREEFALL_STT`, or `--decider` / `--stt` to `freefall-brain.cmd`).
  Otherwise the safety check is the offline `local` checker and push to talk
  is off, even with `OPENAI_API_KEY` set, and the brain prints a `note:`
  saying so (public #1250). Every run then prints which hosted services the
  brain sends the screen, text or audio to, from its `session.created`, for
  example `hosted services the brain sends screen, text or audio to:
  Anthropic (planner)`. A self-hosted server is named when its
  `FREEFALL_<VENDOR>_BASE_URL` in this shell is not loopback; an
  OpenAI-compatible server without one is named as "set in the brain's
  config". `freefall-brain.cmd` run by hand does not add the flag.

- **What a user sees.** The installer shows the license, its progress and a
  last page that says where Freefall was installed and that it is in the
  Start menu (WiX's UI extension, pinned to the WiX version). The Start menu
  entry "Freefall" (all users) runs `freefall.cmd`, which starts the
  background listener (`freefall-windows --listen --mode drive`, see "Voice
  only") and closes. `freefall.cmd --typed` keeps the typed prompt: it first
  says that Freefall can click and type for you and asks before each task. It starts the brain in its own minimized window through
  `freefall-brain.cmd`, unless a brain already answers. It waits up to a
  minute for the connection check to pass (`freefall-windows --fake` with no
  task: fake backends, so the check installs no input hooks and captures no
  screen), then asks for tasks and runs each one with `freefall-windows --mode
  drive --seconds 600`, which asks before each task: `y` acts, Enter alone is
  a practice run. `cmd.exe` runs both launchers, so no new program ships for them;
  the build writes them with CRLF line ends. Apps and features lists Freefall
  with links to the project and its issues, and removes it.
- **Package check.** Before installing anything, the `msi` CI job and the
  release job run `scripts/ci/check_msi.py tables` on the built MSI. It reads
  the MSI's own database and fails unless it ships `freefall.cmd`, both
  `freefall-brain.cmd` copies, the client, the brain's `python.exe` and
  `LICENSE.txt`, the Start menu entry running `freefall.cmd`, the PATH entry,
  the setup pages and the upgrade code. The v0.2.0 MSI had no launchers, no
  Start menu entry and no setup pages (public #1440, #1462). The same script
  runs locally with msitools: `python3 scripts/ci/check_msi.py tables <msi>`.
- **No Visual C++ runtime needed.** The client links the C runtime in
  (`+crt-static`): a clean Windows has no Visual C++ runtime, and the
  v0.2.0 client needed `VCRUNTIME140.dll`. The CI runners have that runtime,
  so the build checks the client's imports (`check_msi.py imports`) instead.
- **Install check.** The `msi` CI job and the release job run
  `packaging/check-msi.ps1` on the runner after the build. It installs the
  MSI silently and checks the Apps and features entry (name, version,
  publisher, uninstall command), the Start menu entry and its target, the
  installed files, that the installed brain imports, and, with the PATH a
  new terminal gets, that `freefall-brain.cmd` and `freefall-windows` are
  found by name and the brain starts by name. Then it uninstalls
  and checks that the entry, the Start menu entry and the folder are gone.

- **Signed Python.** Windows Smart App Control, which runs only signed or
  reputable code, blocked the unsigned `_asyncio.pyd` and `_overlapped.pyd` of
  the earlier standalone CPython, so the brain could not start (public #810).
  python.org's embeddable Python is signed, and the build fails unless every
  `.exe`, `.dll` and `.pyd` in it has a valid signature from an exact,
  expected signer, matched by certificate thumbprint and common name: the
  Python Software Foundation for everything except `vcruntime140.dll` and
  `vcruntime140_1.dll`, which are Microsoft's: their own signature ("Microsoft
  Windows Software Compatibility Publisher"), or the Windows system catalog's
  ("Microsoft Windows"), which Windows can report instead because it ships the
  same DLLs. The SHA-256 pin on the archive fixes the files themselves. A
  failed check lists every file that did not match.
- **Hash-locked dependencies,** as the macOS DMG does: every dependency is an
  exact pin in `pyproject.toml` (with `pywin32`, mcp's Windows-only
  dependency, under a `sys_platform == 'win32'` marker), installed from
  `scripts/brain-lock-windows.txt` (`python3 scripts/dmg_brain.py lock`
  regenerates it with `uv pip compile --python-platform x86_64-pc-windows-msvc
  --generate-hashes`) with `--require-hashes --no-deps`, wheels only, from
  PyPI only, with `PIP_CONFIG_FILE` set to the null device and no `PIP_*`
  variable from the build machine. The build fails if the lock and the pins
  differ or if pip installed anything that is not an exact pin. The embeddable
  Python has no pip, so a host Python of the same minor version installs into
  its `Lib\site-packages` through a throwaway build venv, and the brain itself
  is built offline (`--no-build-isolation --no-index`) with the locked
  setuptools.
- **Only what the brain runs,** as the macOS DMG does (`PRUNE_SITE` in
  `scripts/dmg_brain.py`). setuptools is left out after the build: its
  unsigned launchers would ship, and its `distutils-precedence.pth` would run
  at every brain start. Of pywin32 only what mcp imports stays: `pywintypes`,
  `win32api`, `win32con` and `win32job` (with `_win32sysloader` and the
  pywintypes DLL). Pythonwin, COM, ISAPI, the service host, the demos, tests,
  headers and the other extension modules are left out. The build, and the
  install check on the installed copy, import these modules and fail if they
  do not load.
- **Still unsigned:** the client and the compiled parts of some dependency
  wheels (cffi, cryptography, msgpack, pillow, pydantic-core, pywin32,
  rpds-py, websockets). The build prints them; Smart App Control judges those
  by reputation.
- **Isolated brain:** `freefall-brain.cmd` runs `python.exe -I -B`, so user
  site-packages, `PYTHONPATH` and `PYTHONUSERBASE` cannot load code into it.
- **No build-machine paths:** the client is built with `--remap-path-prefix`
  for the checkout and the cargo home, pip installs with `--no-compile`,
  `direct_url.json` and the console-script launchers are removed, byte-code is
  compiled once with
  `python -B -m compileall -f -s <stage> -p brain\python --invalidation-mode unchecked-hash`,
  and the build fails if any staged file still names the checkout, the stage
  folder or the cargo home.

It builds a file; it does not sign, upload or publish. The `msi` CI job runs it
on every pull request, with Python 3.13 as the host.

```
pwsh clients/windows/packaging/build-msi.ps1 -HostPython python
```
