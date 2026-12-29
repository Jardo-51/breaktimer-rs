use std::ptr;

use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
};

use super::to_wide;

/// Makes the output visible in the terminal that started the app. Windows
/// doesn't do that for apps with a graphical user interface.
pub fn attach() {
    // SAFETY: There are no preconditions. It fails if there is no terminal, or if
    // the app is already attached to it, neither of which is a problem.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Shows why the app is about to exit. Without a terminal, for example after
/// starting the app at login, this opens a message box and waits for the user.
pub fn show_error(message: &str) {
    attach();
    if has_stderr() {
        eprintln!("{message}");
        return;
    }
    // SAFETY: The strings are null-terminated and outlive the call.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            to_wide(message).as_ptr(),
            to_wide("BreakTimer RS").as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

/// Whether the error output goes to a terminal, a file or a pipe.
fn has_stderr() -> bool {
    // SAFETY: There are no preconditions. The type of missing or invalid handles
    // is unknown.
    unsafe { GetFileType(GetStdHandle(STD_ERROR_HANDLE)) != FILE_TYPE_UNKNOWN }
}
