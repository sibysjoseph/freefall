//! Holds Quick Write's keys while the user talks. The decisions live in
//! [`crate::quick_write`].

use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

use super::input::send;
use super::mic::{Recorder, front_elevated};
use super::monitor::{self, Monitor};
use crate::keys;
use crate::quick_write::{self, Command, End, Pause};
use crate::talk::BUFFERS;

/// The keys held down; they go up when this is dropped, however that happens.
struct Holding(Command);

impl Drop for Holding {
    fn drop(&mut self) {
        send(&quick_write::release(self.0));
    }
}

/// Hold the keys of `command` until the user stops talking or touches the
/// keyboard or mouse. `ready` runs once Quick Write has had time to start.
pub fn dictate(command: Command, ready: impl FnOnce()) -> Result<End, String> {
    if front_elevated() {
        return Err("Quick Write: the window in front runs as administrator, so Windows blocks Freefall's keys".into());
    }
    // SAFETY: GetAsyncKeyState only reads key state.
    keys::modifier_guard(&|vk| unsafe { GetAsyncKeyState(vk as i32) } < 0, &[])?;
    // Everything that can fail comes before the keys go down.
    let _monitor = Monitor::start()?;
    let touched = monitor::user_input_count();
    let press = quick_write::press(command);
    let _keys = Holding(command);
    if send(&press) < press.len() {
        return Err("Quick Write: Windows blocked the keys".into());
    }
    ready();
    let mut mic = Recorder::start(BUFFERS)?;
    let mut pause = Pause::default();
    loop {
        // Freefall's own keys are tagged and not counted.
        if monitor::user_input_count() != touched {
            return Ok(End::UserInput);
        }
        for pcm in mic.take(true)? {
            if let Some(end) = pause.push(&pcm) {
                return Ok(end);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
