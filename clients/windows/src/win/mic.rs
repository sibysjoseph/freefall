//! Push to talk: the talk keys (`GetAsyncKeyState`) and the default
//! microphone (waveIn through the wave mapper, PCM16 24 kHz mono, polled
//! with `CALLBACK_NULL`). The microphone is open only while the keys are
//! held. Decisions live in [`crate::talk`].

use std::collections::VecDeque;
use std::ptr::{addr_of, addr_of_mut};
use std::sync::atomic::{Ordering, compiler_fence};
use std::time::{Duration, Instant};

use freefall_client_core::talk::{Heard, Talk};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{
    CALLBACK_NULL, HWAVEIN, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, WHDR_DONE, waveInAddBuffer, waveInClose, waveInOpen,
    waveInPrepareHeader, waveInReset, waveInStart, waveInUnprepareHeader,
};
use windows::Win32::Media::MMSYSERR_NOERROR;
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Console::{FlushConsoleInputBuffer, GetStdHandle, STD_INPUT_HANDLE};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SPACE};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::PSTR;

use crate::talk::{self, BUFFER_BYTES, BUFFERS};

/// Whether Ctrl+Space is held now, whichever window is in front.
fn keys_held() -> bool {
    // SAFETY: reads the asynchronous key state; no pointers.
    let (ctrl, space) = unsafe {
        (
            GetAsyncKeyState(VK_CONTROL.0 as i32),
            GetAsyncKeyState(VK_SPACE.0 as i32),
        )
    };
    talk::held(talk::key_down(ctrl), talk::key_down(space))
}

/// Whether `process` runs elevated (as administrator). None when it cannot be told.
fn elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    let mut e = TOKEN_ELEVATION::default();
    let mut len = 0u32;
    // SAFETY: `token` is closed below; `e` is the size passed.
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut e as *mut TOKEN_ELEVATION as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        read.ok()?;
    }
    Some(e.TokenIsElevated != 0)
}

/// Whether the window in front belongs to an elevated process.
pub(super) fn front_elevated() -> bool {
    // SAFETY: plain queries; the process handle is closed below.
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid == 0 {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let up = elevated(process).unwrap_or(false);
        let _ = CloseHandle(process);
        up
    }
}

/// One waveIn buffer. `hdr` first and `repr(C)`, so it is aligned. The
/// buffers are made before any is queued and the Vec never grows after, so
/// every header stays at one address while the driver writes to it.
#[repr(C)]
struct Buffer {
    hdr: WAVEHDR,
    data: Vec<u8>,
}

const HDR_SIZE: u32 = std::mem::size_of::<WAVEHDR>() as u32;

/// The open microphone. Dropping it stops recording and closes it.
pub(super) struct Recorder {
    handle: HWAVEIN,
    buffers: Vec<Buffer>,
    /// Buffer indexes in the order they were queued: the driver fills them in that order.
    queued: VecDeque<usize>,
    closed: bool,
}

impl Recorder {
    pub(super) fn start(count: usize) -> Result<Recorder, String> {
        let (tag, channels, rate, avg, align, bits) = talk::wave_format();
        let format = WAVEFORMATEX {
            wFormatTag: tag,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: avg,
            nBlockAlign: align,
            wBitsPerSample: bits,
            cbSize: 0,
        };
        let mut handle = HWAVEIN::default();
        // SAFETY: `format` outlives the call; CALLBACK_NULL: no callback, the
        // buffers are polled.
        let code = unsafe { waveInOpen(Some(&mut handle), WAVE_MAPPER, &format, None, None, CALLBACK_NULL) };
        if code != MMSYSERR_NOERROR {
            return Err(talk::open_error(code));
        }
        let buffers = (0..count)
            .map(|_| {
                let mut b = Buffer {
                    hdr: WAVEHDR::default(),
                    data: vec![0; BUFFER_BYTES],
                };
                b.hdr.lpData = PSTR(b.data.as_mut_ptr());
                b.hdr.dwBufferLength = BUFFER_BYTES as u32;
                b
            })
            .collect();
        let mut r = Recorder {
            handle,
            buffers,
            queued: VecDeque::with_capacity(count),
            closed: false,
        };
        for i in 0..count {
            // SAFETY: the header and its data live in `r.buffers` until close
            // unprepares them.
            let code = unsafe { waveInPrepareHeader(r.handle, &mut r.buffers[i].hdr, HDR_SIZE) };
            if code != MMSYSERR_NOERROR {
                return Err(format!("push to talk: waveInPrepareHeader failed with code {code}"));
            }
            r.queue(i)?;
        }
        // SAFETY: an open handle.
        let code = unsafe { waveInStart(r.handle) };
        if code != MMSYSERR_NOERROR {
            return Err(format!("push to talk: waveInStart failed with code {code}"));
        }
        Ok(r)
    }

    fn queue(&mut self, i: usize) -> Result<(), String> {
        let hdr: *mut WAVEHDR = &mut self.buffers[i].hdr;
        // SAFETY: a prepared header of this handle that the driver gave back
        // (or never had); its done flag is cleared before it is queued again.
        let code = unsafe {
            let flags = addr_of!((*hdr).dwFlags).read_unaligned();
            addr_of_mut!((*hdr).dwFlags).write_unaligned(flags & !WHDR_DONE);
            addr_of_mut!((*hdr).dwBytesRecorded).write_unaligned(0);
            waveInAddBuffer(self.handle, hdr, HDR_SIZE)
        };
        if code != MMSYSERR_NOERROR {
            return Err(format!("push to talk: waveInAddBuffer failed with code {code}"));
        }
        self.queued.push_back(i);
        Ok(())
    }

    /// The PCM of every buffer the driver has filled, in order. Each goes
    /// back to the driver unless `requeue` is false.
    pub(super) fn take(&mut self, requeue: bool) -> Result<Vec<Vec<u8>>, String> {
        let mut out = Vec::new();
        while let Some(&i) = self.queued.front() {
            let hdr: *const WAVEHDR = &self.buffers[i].hdr;
            // The driver sets the flag from another thread.
            compiler_fence(Ordering::SeqCst);
            // SAFETY: the header lives in `self.buffers`; read unaligned (WAVEHDR is packed).
            let (flags, bytes) = unsafe {
                (
                    addr_of!((*hdr).dwFlags).read_unaligned(),
                    addr_of!((*hdr).dwBytesRecorded).read_unaligned(),
                )
            };
            if flags & WHDR_DONE == 0 {
                break;
            }
            self.queued.pop_front();
            let n = (bytes as usize).min(BUFFER_BYTES) & !1;
            if n > 0 {
                out.push(self.buffers[i].data[..n].to_vec());
            }
            if requeue {
                self.queue(i)?;
            }
        }
        Ok(out)
    }

    /// Stop recording: the driver hands back every buffer, the part-filled
    /// one too. Returns their PCM and closes the microphone.
    fn finish(&mut self) -> Vec<Vec<u8>> {
        if self.closed {
            return Vec::new();
        }
        // SAFETY: an open handle; reset marks every queued buffer done.
        unsafe {
            let _ = waveInReset(self.handle);
        }
        let tail = self.take(false).unwrap_or_default();
        self.close();
        tail
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        // SAFETY: reset hands every buffer back before it is unprepared;
        // the handle is closed once, after.
        unsafe {
            let _ = waveInReset(self.handle);
            for b in &mut self.buffers {
                let _ = waveInUnprepareHeader(self.handle, &mut b.hdr, HDR_SIZE);
            }
            let _ = waveInClose(self.handle);
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.close();
    }
}

/// Ctrl+Space and the default microphone.
#[derive(Default)]
pub struct WinTalk {
    recorder: Option<Recorder>,
    pending: VecDeque<Vec<u8>>,
    released: bool,
    /// Recording buffers; 0 means [`BUFFERS`].
    buffers: usize,
    /// Hands-free (after "Maverick"): records at once and stops when the
    /// user stops talking instead of when the keys are let go.
    hands_free: Option<talk::endpoint::Endpointer>,
}

impl WinTalk {
    /// A hands-free recording, started now: no keys, it ends after a pause.
    pub fn hands_free(buffers: usize) -> Result<Self, String> {
        let mut t = WinTalk {
            buffers,
            hands_free: Some(talk::endpoint::Endpointer::default()),
            ..WinTalk::default()
        };
        t.recorder = Some(Recorder::start(buffers)?);
        Ok(t)
    }

    /// A talk whose recording keeps `buffers` 40 ms buffers queued: the
    /// background listener presses before the session is up, and what is
    /// said meanwhile must wait in them (see [`talk::LISTEN_BUFFERS`]).
    pub fn with_buffers(buffers: usize) -> Self {
        WinTalk {
            buffers,
            ..WinTalk::default()
        }
    }
}

impl Talk for WinTalk {
    fn keys(&self) -> String {
        if self.hands_free.is_some() {
            talk::WAKE_WORD.into()
        } else {
            talk::KEYS.into()
        }
    }

    fn wait_press(&mut self, timeout: Duration) -> Result<bool, String> {
        // Already recording (the background listener saw the press before
        // the session started): keep that recording.
        if self.recorder.is_some() && !self.released {
            return Ok(true);
        }
        let deadline = Instant::now() + timeout;
        loop {
            if keys_held() {
                let count = if self.buffers == 0 { BUFFERS } else { self.buffers };
                self.recorder = Some(Recorder::start(count)?);
                self.pending.clear();
                self.released = false;
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn next(&mut self, timeout: Duration) -> Result<Heard, String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(pcm) = self.pending.pop_front() {
                return Ok(Heard::Pcm(pcm));
            }
            if self.released {
                return Ok(Heard::Released);
            }
            let Some(recorder) = self.recorder.as_mut() else {
                return Ok(Heard::Released);
            };
            if let Some(end) = self.hands_free.as_mut() {
                let chunks = recorder.take(true)?;
                let mut over = false;
                for c in &chunks {
                    over |= end.push(c);
                }
                self.pending.extend(chunks);
                if over {
                    self.pending.extend(recorder.finish());
                    self.recorder = None;
                    self.released = true;
                }
                if self.pending.is_empty() && !self.released {
                    if Instant::now() >= deadline {
                        return Ok(Heard::Nothing);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                continue;
            }
            if !keys_held() {
                self.pending.extend(recorder.finish());
                self.recorder = None;
                self.released = true;
                continue;
            }
            self.pending.extend(recorder.take(true)?);
            if self.pending.is_empty() {
                if Instant::now() >= deadline {
                    return Ok(Heard::Nothing);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn stop(&mut self) {
        self.recorder = None;
        self.released = true;
    }

    fn nothing_said(&self) -> bool {
        self.hands_free.as_ref().is_some_and(|e| !e.spoke())
    }

    fn notice(&mut self) -> Option<String> {
        // SAFETY: the pseudo-handle of this process needs no closing.
        let me = elevated(unsafe { GetCurrentProcess() }).unwrap_or(false);
        talk::elevated_notice(front_elevated(), me)
    }
}

/// Drop what was typed into this console while the run went on: Ctrl+Space
/// in the console window types a space, and the Start menu entry's next
/// "What should Freefall do?" would read it as a task.
pub fn flush_console_input() {
    // SAFETY: the standard input handle; failing (no console) is fine.
    unsafe {
        if let Ok(h) = GetStdHandle(STD_INPUT_HANDLE) {
            let _ = FlushConsoleInputBuffer(h);
        }
    }
}
