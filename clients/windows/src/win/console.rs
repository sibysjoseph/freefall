//! The client's own console window while the agent drives: minimized once
//! the request is taken, so the agent neither sees it in a frame nor types
//! into it, and restored when the task ends. Only a window this module
//! minimized is restored; one the user minimized stays as it was.

use windows::Win32::System::Console::GetConsoleWindow;
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SW_MINIMIZE, SW_RESTORE, SetForegroundWindow, ShowWindow};

/// The runner's `step_aside` hook for this process's console window. No
/// console (started without one): nothing to move.
pub fn step_aside() -> Box<dyn FnMut(bool)> {
    let mut minimized = false;
    Box::new(move |aside| {
        // SAFETY: plain window calls on this process's own console window;
        // a null handle (no console) is checked first.
        unsafe {
            let h = GetConsoleWindow();
            if h.0.is_null() {
                return;
            }
            if aside {
                if !IsIconic(h).as_bool() {
                    // Windows activates the next window: usually the app the
                    // task is about.
                    let _ = ShowWindow(h, SW_MINIMIZE);
                    minimized = true;
                }
            } else if minimized {
                let _ = ShowWindow(h, SW_RESTORE);
                // Refused when another app took the foreground: the window
                // is still restored on the taskbar.
                let _ = SetForegroundWindow(h);
                minimized = false;
            }
        }
    })
}
