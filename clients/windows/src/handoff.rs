//! Requests the brain hands to Claude Code (`handoff` events): building
//! work such as "make a 30 second video about ...", or anything that starts
//! with "Claude, ...". The listener starts Claude Code in a window of its
//! own, in the work folder, with the request as its first prompt, so the
//! user can watch it, answer its questions and keep talking to it there.
//!
//! What Claude Code gets is the user's words and the short note below,
//! nothing read from the screen or the windows. Claude Code itself sends
//! them to Anthropic, which the listener asks about once
//! ([`FIRST_TIME_QUESTION`]).
//!
//! The prompt never goes on a command line: it is written to a file in
//! `~/.freefall`, which the new PowerShell window reads into a variable,
//! deletes, and passes to `claude` as one argument. These are the
//! decisions, tested on any OS; [`start`] starts the process on Windows.

use std::path::{Path, PathBuf};

/// Asked the first time a request goes to Claude Code (then remembered in
/// [`asked_marker`]).
pub const FIRST_TIME_QUESTION: &str = "Freefall can hand building work to Claude Code: requests that start with \
     \"Claude\" (\"Claude, make a short video about my trip\"), and requests to make a video, an app, a website, \
     a script or code.\n\n\
     Claude Code opens in a window of its own with what you said, and sends your words to Anthropic as it works, \
     like any Claude Code session. Freefall sends it nothing from your screen or windows. It works in your \
     Claude folder and asks before it runs commands.\n\n\
     Hand such requests to Claude Code from now on?\n\n\
     No: they stay with Freefall, which does them on screen.";

/// The note after the user's words: what makes the result as accurate as a
/// typed request (misheard words are asked about, the right skills used).
pub const NOTE: &str = "(Spoken to Freefall, the voice control on this Windows PC, and passed to you as said. \
     Speech-to-text can mishear names and words: if a name or detail looks misheard, or the request is unclear, \
     ask me before doing big work. Work in this folder unless I named another one. Use the skills, plugins and \
     tools you have that fit the job, for video your video skills, ffmpeg or Remotion. When you finish, tell me \
     where the result is.)";

/// The window title of the Claude Code window.
pub const WINDOW_TITLE: &str = "Claude Code (from Freefall)";

/// Claude Code's permission modes this client passes on
/// (`FREEFALL_CLAUDE_PERMISSIONS`). "default" asks before every edit and
/// command; "acceptEdits" edits files in the folder without asking and
/// still asks before commands.
pub const PERMISSION_MODES: [&str; 3] = ["default", "acceptEdits", "plan"];
pub const DEFAULT_PERMISSION_MODE: &str = "acceptEdits";

/// The prompt Claude Code starts with: one line (a `claude.cmd` shim goes
/// through cmd.exe, where a line break ends the command), no double quotes
/// (PowerShell does not escape them for native programs) and no `%` (cmd
/// would expand `%NAME%`).
pub fn prompt(request: &str) -> String {
    format!("{} {NOTE}", clean(request))
}

/// One line, without the characters a shell would read.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' | '\u{201C}' | '\u{201D}' => out.push('\''),
            '%' => out.push_str(" percent"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The permission mode from `FREEFALL_CLAUDE_PERMISSIONS`, else the default.
/// An unknown value is the default too ("bypassPermissions" is never passed
/// on: a spoken request must not run commands unasked).
pub fn permission_mode(env: Option<&str>) -> &'static str {
    let wanted = env.map(str::trim).unwrap_or_default();
    PERMISSION_MODES
        .iter()
        .find(|m| m.eq_ignore_ascii_case(wanted))
        .copied()
        .unwrap_or(DEFAULT_PERMISSION_MODE)
}

/// The folder Claude Code works in: `FREEFALL_CLAUDE_DIR` when it names an
/// existing folder, else `Documents\Claude` in the user's profile (made if
/// missing), else the profile itself.
pub fn work_folder(env: Option<&str>, profile: Option<&Path>, exists: impl Fn(&Path) -> bool) -> Option<WorkFolder> {
    if let Some(dir) = env.map(str::trim).filter(|d| !d.is_empty()) {
        let dir = PathBuf::from(dir);
        return exists(&dir).then_some(WorkFolder { path: dir, make: false });
    }
    let profile = profile?;
    let docs = profile.join("Documents");
    if exists(&docs) {
        return Some(WorkFolder {
            path: docs.join("Claude"),
            make: true,
        });
    }
    Some(WorkFolder {
        path: profile.to_path_buf(),
        make: false,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkFolder {
    pub path: PathBuf,
    /// Create it first (the default folder on first use).
    pub make: bool,
}

/// Where Claude Code is: `FREEFALL_CLAUDE` when set, else `claude.exe`
/// (the native installer) or `claude.cmd` (npm) on PATH, in
/// `%USERPROFILE%\.local\bin` or in `%APPDATA%\npm`.
pub fn find_claude(
    env: Option<&str>,
    path: Option<&str>,
    profile: Option<&Path>,
    appdata: Option<&Path>,
    is_file: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(exe) = env.map(str::trim).filter(|e| !e.is_empty()) {
        let exe = PathBuf::from(exe);
        return is_file(&exe).then_some(exe);
    }
    let mut dirs: Vec<PathBuf> = path
        .unwrap_or_default()
        .split(';')
        .map(|d| d.trim().trim_matches('"'))
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect();
    dirs.extend(profile.map(|p| p.join(".local").join("bin")));
    dirs.extend(appdata.map(|a| a.join("npm")));
    for name in ["claude.exe", "claude.cmd"] {
        if let Some(found) = dirs.iter().map(|d| d.join(name)).find(|p| is_file(p)) {
            return Some(found);
        }
    }
    None
}

/// Said when Claude Code is not installed.
pub const NOT_INSTALLED: &str = "Claude Code is not installed for this Windows user, so Freefall could not hand \
     this request to it. Install it (https://claude.com/claude-code), sign in once in a terminal, and start Freefall \
     again; or set FREEFALL_CLAUDE to the full path of claude.exe.";

/// A path in a PowerShell single-quoted string.
pub fn ps_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "''"))
}

/// The PowerShell command of the new window: title, read the prompt file,
/// delete it, start Claude Code with the prompt as one argument. The prompt
/// itself is never part of this command.
pub fn powershell_command(claude: &Path, prompt_file: &Path, mode: &str) -> String {
    let file = ps_quote(prompt_file);
    format!(
        "$Host.UI.RawUI.WindowTitle = {title}; \
         $p = (Get-Content -Raw -Encoding UTF8 -LiteralPath {file}).Trim(); \
         Remove-Item -LiteralPath {file} -ErrorAction SilentlyContinue; \
         & {exe} --permission-mode {mode} $p",
        title = ps_quote(Path::new(WINDOW_TITLE)),
        exe = ps_quote(claude),
    )
}

/// The prompt file's name: one per request, never reused.
pub fn prompt_file_name(stamp_ms: u128, pid: u32) -> String {
    format!("claude-request-{stamp_ms}-{pid}.txt")
}

/// What the listener logs and says once Claude Code started.
pub fn started_line(folder: &Path, mode: &str) -> String {
    format!("Claude Code started in {} ({mode})", folder.display())
}

/// Start Claude Code in a new console window with `request`.
#[cfg(windows)]
pub fn start(request: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let profile = var("USERPROFILE").map(PathBuf::from);
    let claude = find_claude(
        var("FREEFALL_CLAUDE").as_deref(),
        var("PATH").as_deref(),
        profile.as_deref(),
        var("APPDATA").map(PathBuf::from).as_deref(),
        |p| p.is_file(),
    )
    .ok_or(NOT_INSTALLED)?;
    let folder = work_folder(var("FREEFALL_CLAUDE_DIR").as_deref(), profile.as_deref(), |p| {
        p.is_dir()
    })
    .ok_or("no folder for Claude Code: set FREEFALL_CLAUDE_DIR to an existing folder")?;
    if folder.make {
        std::fs::create_dir_all(&folder.path).map_err(|e| format!("{}: {e}", folder.path.display()))?;
    }
    let mode = permission_mode(var("FREEFALL_CLAUDE_PERMISSIONS").as_deref());

    let dir = freefall_client_core::consent::default_path()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or("no home folder for the request file")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let file = dir.join(prompt_file_name(stamp, std::process::id()));
    std::fs::write(&file, prompt(request)).map_err(|e| format!("{}: {e}", file.display()))?;

    let windir = var("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
    let powershell = PathBuf::from(windir).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let spawned = Command::new(&powershell)
        .args(["-NoLogo", "-NoExit", "-Command"])
        .arg(powershell_command(&claude, &file, mode))
        .current_dir(&folder.path)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn();
    if let Err(e) = spawned {
        let _ = std::fs::remove_file(&file);
        return Err(format!("could not start Claude Code: {e}"));
    }
    Ok(started_line(&folder.path, mode))
}

/// `~/.freefall/claude-handoff`: "yes" or "no", the answer to
/// [`FIRST_TIME_QUESTION`].
pub fn asked_marker() -> Option<PathBuf> {
    Some(freefall_client_core::consent::default_path()?.with_file_name("claude-handoff"))
}

/// The remembered answer: Some(true) yes, Some(false) no, None not asked.
pub fn remembered(marker: Option<&str>) -> Option<bool> {
    match marker.map(str::trim) {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_is_the_words_then_the_note_on_one_safe_line() {
        let p = prompt("make a 30 second video about \"Zeta\"\nwith 100% calm music");
        assert!(
            p.starts_with("make a 30 second video about 'Zeta' with 100 percent calm music (Spoken"),
            "{p}"
        );
        assert!(!p.contains('"') && !p.contains('%') && !p.contains('\n'), "{p}");
        assert!(p.contains("ask me before doing big work"));
        assert!(p.ends_with("where the result is.)"));
    }

    #[test]
    fn permission_mode_never_bypasses() {
        assert_eq!(permission_mode(None), "acceptEdits");
        assert_eq!(permission_mode(Some("default")), "default");
        assert_eq!(permission_mode(Some("PLAN")), "plan");
        assert_eq!(permission_mode(Some("bypassPermissions")), DEFAULT_PERMISSION_MODE);
        assert_eq!(permission_mode(Some("acceptEdits; rm")), DEFAULT_PERMISSION_MODE);
    }

    #[test]
    fn the_work_folder_is_the_named_one_or_documents_claude() {
        let profile = Path::new(r"C:\Users\me");
        let named = work_folder(Some(r"C:\AI Activities\Video Editing"), Some(profile), |_| true).unwrap();
        assert_eq!(named.path, PathBuf::from(r"C:\AI Activities\Video Editing"));
        assert!(!named.make);
        assert_eq!(work_folder(Some(r"C:\missing"), Some(profile), |_| false), None);
        let default = work_folder(None, Some(profile), |_| true).unwrap();
        assert_eq!(default.path, profile.join("Documents").join("Claude"));
        assert!(default.make);
        assert_eq!(work_folder(None, Some(profile), |_| false).unwrap().path, profile);
    }

    #[test]
    fn claude_is_found_on_path_then_in_the_install_folders() {
        let profile = Path::new("/u");
        let appdata = Path::new("/a");
        let on_path = find_claude(None, Some("/x;/bin"), Some(profile), Some(appdata), |p| {
            p == Path::new("/bin/claude.cmd")
        });
        assert_eq!(on_path, Some(PathBuf::from("/bin/claude.cmd")));
        let native = find_claude(None, Some("/bin"), Some(profile), Some(appdata), |p| {
            p == profile.join(".local").join("bin").join("claude.exe") || p == Path::new("/bin/claude.cmd")
        });
        assert_eq!(
            native,
            Some(profile.join(".local").join("bin").join("claude.exe")),
            "exe first"
        );
        let npm = find_claude(None, None, Some(profile), Some(appdata), |p| {
            p == appdata.join("npm").join("claude.cmd")
        });
        assert_eq!(npm, Some(appdata.join("npm").join("claude.cmd")));
        assert_eq!(find_claude(None, None, Some(profile), Some(appdata), |_| false), None);
        assert_eq!(find_claude(Some("/opt/claude.exe"), None, None, None, |_| false), None);
    }

    #[test]
    fn the_powershell_command_never_holds_the_prompt() {
        let c = powershell_command(
            Path::new(r"C:\Users\o'neil\.local\bin\claude.exe"),
            Path::new(r"C:\Users\o'neil\.freefall\claude-request-1-2.txt"),
            "acceptEdits",
        );
        assert!(
            c.contains(r"& 'C:\Users\o''neil\.local\bin\claude.exe' --permission-mode acceptEdits $p"),
            "{c}"
        );
        assert!(
            c.contains(r"-LiteralPath 'C:\Users\o''neil\.freefall\claude-request-1-2.txt'"),
            "{c}"
        );
        assert!(c.contains("Remove-Item"));
        assert!(!c.contains('"'), "{c}");
    }

    #[test]
    fn the_first_time_answer_is_remembered() {
        assert_eq!(remembered(Some("yes\n")), Some(true));
        assert_eq!(remembered(Some("no")), Some(false));
        assert_eq!(remembered(Some("")), None);
        assert_eq!(remembered(None), None);
        assert!(FIRST_TIME_QUESTION.contains("nothing from your screen"));
    }
}
