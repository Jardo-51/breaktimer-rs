//! Watches whether the screen is locked and how long the user has been idle.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{io, mem, ptr, thread};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSActive,
    WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::breaks::SystemState;

const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Tracks the state in a background thread, because the service that knows
/// about the lock screen can take a while to respond.
pub struct SystemMonitor {
    state: Arc<Mutex<SystemState>>,
}

impl SystemMonitor {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(SystemState::default()));
        let shared = state.clone();
        thread::spawn(move || {
            let mut idle_failed = false;
            let mut lock_failed = false;
            loop {
                let state = SystemState {
                    idle_seconds: or_default("the idle time", idle_seconds(), &mut idle_failed),
                    locked: or_default("the screen lock", is_locked(), &mut lock_failed),
                };
                *shared.lock().unwrap() = state;
                thread::sleep(POLL_INTERVAL);
            }
        });
        Self { state }
    }

    pub fn state(&self) -> SystemState {
        *self.state.lock().unwrap()
    }
}

/// Only logs the first of several failures in a row, to not flood the log.
fn or_default<T: Default>(name: &str, result: io::Result<T>, failed: &mut bool) -> T {
    if let Err(error) = &result
        && !*failed
    {
        log::warn!("Failed to determine {name}: {error}");
    }
    *failed = result.is_err();
    result.unwrap_or_default()
}

/// Determines the seconds since the last input.
fn idle_seconds() -> io::Result<u64> {
    let mut info = LASTINPUTINFO {
        cbSize: mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: The struct is valid and its size is set.
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: There are no preconditions.
    let now = unsafe { GetTickCount() };
    Ok(elapsed_seconds(info.dwTime, now))
}

/// Both times are in milliseconds and start over at zero after 49 days.
fn elapsed_seconds(since: u32, now: u32) -> u64 {
    // The time of injected input can be slightly in the future, which isn't idle
    // time. This also makes more than 24 days count as none.
    let elapsed = now.wrapping_sub(since).cast_signed();
    elapsed.max(0) as u64 / 1000
}

fn is_locked() -> io::Result<bool> {
    Ok(is_lock_screen_in_front() || is_session_locked()?)
}

/// Windows can show the lock screen without locking the session, for example if
/// signing in is only required after a while. Nothing else is visible then, but
/// there's no official way to detect it.
fn is_lock_screen_in_front() -> bool {
    let mut path = [0; 1024];
    let mut length = path.len() as u32;
    // SAFETY: The pointers are valid, and the length is the one of the buffer. The
    // handle is only used if it's valid, and it's closed afterwards.
    let success = unsafe {
        let mut process_id = 0;
        // Both fail if there's no window in front.
        GetWindowThreadProcessId(GetForegroundWindow(), &mut process_id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id);
        if process.is_null() {
            return false;
        }
        let success =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut length);
        CloseHandle(process);
        success
    };
    success != 0 && is_lock_app(&String::from_utf16_lossy(&path[..length as usize]))
}

fn is_lock_app(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("LockApp.exe"))
}

/// Sessions in the background, for example after switching to another user,
/// count as locked too.
fn is_session_locked() -> io::Result<bool> {
    let mut buffer = ptr::null_mut();
    let mut size = 0;
    // SAFETY: The pointers are valid, and the buffer is freed below.
    let success = unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut size,
        )
    };
    if success == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: On success the buffer contains this struct, unless it's too small.
    // It isn't used after it was freed.
    let info = unsafe {
        let info = (size as usize >= mem::size_of::<WTSINFOEXW>())
            .then(|| buffer.cast::<WTSINFOEXW>().read_unaligned());
        WTSFreeMemory(buffer.cast());
        info
    };
    let info = info
        .filter(|info| info.Level == 1)
        .ok_or_else(|| io::Error::other("unexpected session information"))?;
    // SAFETY: The level determines which variant is used.
    let session = unsafe { info.Data.WTSInfoExLevel1 };
    Ok(session.SessionState != WTSActive || session.SessionFlags == WTS_SESSIONSTATE_LOCK as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_can_be_determined() {
        idle_seconds().unwrap();
        is_locked().unwrap();
    }

    #[test]
    fn idle_time_handles_overflows_and_future_input() {
        assert_eq!(elapsed_seconds(1_000, 4_500), 3);
        assert_eq!(elapsed_seconds(u32::MAX - 999, 2_000), 3);
        assert_eq!(elapsed_seconds(1_010, 1_000), 0);
        assert_eq!(elapsed_seconds(5, u32::MAX), 0);
    }

    #[test]
    fn lock_screen_is_recognized() {
        assert!(is_lock_app(
            r"C:\Windows\SystemApps\Microsoft.LockApp_cw5n1h2txyewy\LockApp.exe"
        ));
        assert!(!is_lock_app(r"C:\Windows\explorer.exe"));
        assert!(!is_lock_app(""));
    }
}
