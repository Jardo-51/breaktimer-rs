use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

/// Makes the output visible in the terminal that started the app. Windows
/// doesn't do that for apps with a graphical user interface.
pub fn attach() {
    // SAFETY: There are no preconditions. It fails if there is no terminal, or if
    // the app is already attached to it, neither of which is a problem.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
