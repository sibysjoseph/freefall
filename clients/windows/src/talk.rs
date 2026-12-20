//! Push to talk on Windows, as in the macOS app: hold Ctrl+Space, say the
//! task, let go. `win::mic` reads the keys with `GetAsyncKeyState` (they work
//! whichever window is in front) and records the default microphone with
//! waveIn through the wave mapper, which converts it to the PCM the brain
//! takes (16-bit, 24 kHz, mono). The microphone opens only while the keys
//! are held. These are the decisions, tested on any OS.

use freefall_client_core::talk::BYTES_PER_SECOND;

/// The talk keys, named as the macOS app's default (⌃Space).
pub const KEYS: &str = "Ctrl+Space";

/// One waveIn buffer: 40 ms, the chunk size the macOS app sends.
pub const BUFFER_BYTES: usize = BYTES_PER_SECOND / 25;
/// Buffers queued with the driver: 320 ms, enough for a busy moment.
pub const BUFFERS: usize = 8;
/// Buffers for the background listener (`--listen`): 4 s, so speech said
/// while the session starts (the brain connects, the first frame goes out)
/// waits in the driver instead of being lost.
pub const LISTEN_BUFFERS: usize = 100;

/// `GetAsyncKeyState`: the key is down when the high bit is set.
pub fn key_down(state: i16) -> bool {
    state < 0
}

/// The talk keys are held while Ctrl and Space are both down.
pub fn held(ctrl: bool, space: bool) -> bool {
    ctrl && space
}

/// The `WAVEFORMATEX` fields for PCM16 24 kHz mono: format tag, channels,
/// samples per second, bytes per second, block align, bits per sample.
pub fn wave_format() -> (u16, u16, u32, u32, u16, u16) {
    const WAVE_FORMAT_PCM: u16 = 1;
    (WAVE_FORMAT_PCM, 1, 24_000, BYTES_PER_SECOND as u32, 2, 16)
}

/// Said while waiting for the keys when an app running as administrator is
/// in front and this client is not: Windows hides that app's keys from
/// `GetAsyncKeyState` here (UIPI), as it does from the Esc-twice hooks.
pub fn elevated_notice(front_elevated: bool, self_elevated: bool) -> Option<String> {
    (front_elevated && !self_elevated).then(|| {
        format!(
            "An app running as administrator is in front: Windows hides its keys from Freefall, \
             so {KEYS} may not be seen. Click a normal window, then hold {KEYS}."
        )
    })
}

/// What a failed `waveInOpen` means for the user.
pub fn open_error(code: u32) -> String {
    let why = match code {
        // MMSYSERR_BADDEVICEID, MMSYSERR_NODRIVER
        2 | 6 => "no microphone found. Connect one, or pick one in Settings > System > Sound > Input".into(),
        // MMSYSERR_ALLOCATED
        4 => "the microphone is in use by another program".into(),
        // MMSYSERR_NOTENABLED
        3 => "the microphone is turned off".into(),
        // WAVERR_BADFORMAT
        32 => "the microphone cannot record 16-bit mono at 24 kHz".into(),
        // MMSYSERR_NOMEM
        7 => "not enough memory to open the microphone".into(),
        other => format!("waveInOpen failed with code {other}"),
    };
    format!("push to talk: {why}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_keys_must_be_held() {
        assert!(held(true, true));
        assert!(!held(true, false));
        assert!(!held(false, true));
        assert!(key_down(i16::MIN), "high bit set");
        assert!(key_down(-32767));
        assert!(!key_down(1), "low bit is only 'pressed since the last call'");
        assert!(!key_down(0));
    }

    #[test]
    fn the_format_is_what_the_brain_takes() {
        let (tag, channels, rate, avg, align, bits) = wave_format();
        assert_eq!((tag, channels, rate, bits), (1, 1, 24_000, 16));
        assert_eq!(avg, rate * align as u32);
        assert_eq!(align, channels * bits / 8);
        assert_eq!(BUFFER_BYTES, 1920, "40 ms");
        assert_eq!(BUFFER_BYTES % align as usize, 0);
    }

    #[test]
    fn an_elevated_front_app_is_named_only_when_it_hides_the_keys() {
        assert!(elevated_notice(true, false).unwrap().contains("administrator"));
        assert_eq!(elevated_notice(true, true), None, "an elevated client sees its keys");
        assert_eq!(elevated_notice(false, false), None);
    }

    #[test]
    fn open_errors_say_what_to_do() {
        assert!(open_error(2).contains("no microphone"));
        assert!(open_error(6).contains("no microphone"));
        assert!(open_error(4).contains("in use"));
        assert!(open_error(99).contains("99"));
        assert!(open_error(32).starts_with("push to talk: "));
    }
}
