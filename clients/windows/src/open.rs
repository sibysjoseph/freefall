//! `open "name"` on Windows: what may be opened and how. `win::input` asks
//! the shell (`ShellExecuteW`) first; when the shell does not know a plain
//! app name ("Calculator", a Store app), drive mode types it into the Start
//! menu search and presses Enter, as a person would. These are the
//! decisions, tested on any OS.

use freefall_client_core::plan::PlannedEvent;

/// What an `open` target is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An app by name ("Notepad", "notepad.exe", "Calculator").
    App(String),
    /// An http or https address.
    Web(String),
    /// A folder by full path (`C:\Users\me\Downloads`); the caller checks
    /// that it is a folder.
    Folder(String),
}

/// Extensions that run code: never opened by path or name.
const RUNS_CODE: [&str; 14] = [
    "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "msi", "scr", "com", "hta", "lnk",
];

/// Sort `name` into what may be opened. Refused: an empty name, shell
/// syntax (quotes, `&`, `|`, `<`, `>`, `^`, `%`), arguments, scripts, and any
/// path that is not a full folder path.
pub fn classify(name: &str) -> Result<Target, String> {
    let n = name.trim();
    let refuse = || {
        Err(format!(
            "bad_command: open takes an app name, a folder or a web address, not {n:?}"
        ))
    };
    if n.is_empty() || n.len() > 260 || n.chars().any(|c| c.is_control() || "\"&|<>^%`".contains(c)) {
        return refuse();
    }
    let lower = n.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return if n.contains(char::is_whitespace) {
            refuse()
        } else {
            Ok(Target::Web(n.to_string()))
        };
    }
    if n.contains(':') || n.contains('\\') || n.contains('/') {
        // Only a full folder path, like C:\Users\me\Downloads.
        let b = n.as_bytes();
        let full = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
        let ext = n.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        if full && !n[2..].contains(':') && !ext.is_some_and(|e| RUNS_CODE.contains(&e.as_str()) || e == "exe") {
            return Ok(Target::Folder(n.to_string()));
        }
        return refuse();
    }
    let ext = n.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    if ext.as_deref().is_some_and(|e| RUNS_CODE.contains(&e)) {
        return refuse();
    }
    // An app name: words only, no arguments smuggled after a switch.
    if n.split_whitespace().any(|w| w.starts_with('-') || w.starts_with('/')) {
        return refuse();
    }
    Ok(Target::App(n.to_string()))
}

/// What the shell is given for an app name: "Notepad" and "notepad.exe"
/// both run notepad.exe; a name with spaces is passed as is (it can only
/// match through the Start menu then).
pub fn shell_name(app: &str) -> String {
    app.trim().to_string()
}

/// The shell's own windows: Start, its search and the task view. While one
/// of them is in front, the app being opened is not.
pub const SHELL_HOSTS: [&str; 4] = [
    "searchhost.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "searchapp.exe",
];

/// Is the window in front, by its executable path, the opened app at last
/// (not the window that was in front before, not Start or its search)?
pub fn opened_in_front(front_changed: bool, front_image: Option<&str>) -> bool {
    let shell = front_image.is_some_and(|p| {
        let file = p.rsplit(['\\', '/']).next().unwrap_or(p).to_ascii_lowercase();
        SHELL_HOSTS.contains(&file.as_str())
    });
    front_changed && !shell
}

/// How long `open` waits for the app to come to the front, and the pause
/// after it does (its window draws and takes keys).
pub const FRONT_WAIT_MS: u64 = 6000;
pub const FRONT_SETTLE_MS: u64 = 400;

/// Wait for the Start menu to open, and for its search to find the app.
pub const START_OPEN_MS: u64 = 700;
pub const SEARCH_MS: u64 = 900;

/// The Start menu search for `app`: Windows key, the name, Enter.
pub fn start_menu_events(app: &str) -> Vec<PlannedEvent> {
    let key = |k: &str, down: bool| {
        if down {
            PlannedEvent::KeyDown { key: k.into() }
        } else {
            PlannedEvent::KeyUp { key: k.into() }
        }
    };
    vec![
        key("cmd", true),
        key("cmd", false),
        PlannedEvent::Sleep { ms: START_OPEN_MS },
        PlannedEvent::Unicode {
            text: app.trim().to_string(),
        },
        PlannedEvent::Sleep { ms: SEARCH_MS },
        key("return", true),
        key("return", false),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_folders_and_web_addresses_are_opened() {
        assert_eq!(classify("Notepad"), Ok(Target::App("Notepad".into())));
        assert_eq!(classify(" notepad.exe "), Ok(Target::App("notepad.exe".into())));
        assert_eq!(classify("Microsoft Edge"), Ok(Target::App("Microsoft Edge".into())));
        assert_eq!(
            classify("https://example.com/a?b=1"),
            Ok(Target::Web("https://example.com/a?b=1".into()))
        );
        assert_eq!(
            classify(r"C:\Users\me\Downloads"),
            Ok(Target::Folder(r"C:\Users\me\Downloads".into()))
        );
    }

    #[test]
    fn scripts_paths_arguments_and_shell_syntax_are_refused() {
        for bad in [
            "",
            "  ",
            "evil.bat",
            "x.PS1",
            "setup.msi",
            r"C:\tools\run.exe",
            r"C:\tools\run.cmd",
            r"\\server\share",
            r"..\up",
            "cmd /c del",
            "powershell -enc AAAA",
            "notepad & calc",
            "a|b",
            "\"quoted\"",
            "%TEMP%",
            "file:///C:/x",
            "javascript:alert(1)",
            "ms-settings:privacy",
            "https://a b",
            r"C:\x:stream",
        ] {
            assert!(classify(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn open_waits_for_the_app_not_start_or_its_search() {
        assert!(opened_in_front(true, Some(r"C:\Windows\System32\notepad.exe")));
        assert!(
            !opened_in_front(false, Some(r"C:\Windows\System32\notepad.exe")),
            "the same window as before"
        );
        assert!(!opened_in_front(
            true,
            Some(r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe")
        ));
        assert!(!opened_in_front(true, Some("StartMenuExperienceHost.exe")));
        assert!(
            opened_in_front(true, None),
            "an elevated app's path cannot be read: still a new window"
        );
    }

    #[test]
    fn the_start_menu_search_types_the_name_and_presses_enter() {
        let e = start_menu_events(" Calculator ");
        assert_eq!(e.len(), 7);
        assert_eq!(e[0], PlannedEvent::KeyDown { key: "cmd".into() });
        assert_eq!(
            e[3],
            PlannedEvent::Unicode {
                text: "Calculator".into()
            }
        );
        assert_eq!(e[6], PlannedEvent::KeyUp { key: "return".into() });
        assert!(crate::keys::virtual_key("cmd").is_ok() && crate::keys::virtual_key("return").is_ok());
    }
}
