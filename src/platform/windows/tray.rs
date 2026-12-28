//! The tray icon. It has its own thread, because an open menu blocks the thread
//! that it belongs to.

use std::cell::OnceCell;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::{io, mem, ptr, thread};

use async_channel::Sender;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_LARGE_ICON, NIIF_NOSOUND,
    NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4,
    NOTIFYICONDATAW, NOTIFYICONDATAW_0, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetMessageW, GetSystemMetrics, HICON, HMENU, IMAGE_ICON, KillTimer, LR_SHARED, LoadImageW,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SM_CXICON, SM_CXSMICON, SYSTEM_METRICS_INDEX, SetForegroundWindow,
    SetTimer, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WM_APP, WM_CONTEXTMENU, WM_NULL, WM_TIMER, WNDCLASSW,
};

use super::{ICON_RESOURCE, to_wide};
use crate::command::Command;
use crate::tray_menu::MenuEntry;

const NAME: &str = "BreakTimer RS";
const ICON_ID: u32 = 1;
/// Sent to the window when the user interacts with the icon.
const ICON_MESSAGE: u32 = WM_APP;
/// The icon was selected with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT + 1;
/// Runs while the icon couldn't be added.
const RETRY_TIMER: usize = 1;
const RETRY_INTERVAL_MS: u32 = 5000;

/// The window that the tray icon belongs to, or null if there is none.
static WINDOW: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(ptr::null_mut());

thread_local! {
    static STATE: OnceCell<State> = const { OnceCell::new() };
}

struct State {
    menu: Arc<Mutex<Vec<MenuEntry>>>,
    commands: Sender<Command>,
    /// Sent to all windows when the taskbar was created, for example after
    /// Windows Explorer has crashed. All icons are gone then.
    taskbar_created: u32,
}

pub struct Tray {
    menu: Arc<Mutex<Vec<MenuEntry>>>,
}

impl Tray {
    /// Shows the tray icon. Selected menu items are sent to `commands`.
    pub fn new(commands: Sender<Command>) -> Self {
        let menu = Arc::new(Mutex::new(Vec::new()));
        let state = State {
            menu: menu.clone(),
            commands,
            // SAFETY: The name is null-terminated.
            taskbar_created: unsafe { RegisterWindowMessageW(to_wide("TaskbarCreated").as_ptr()) },
        };
        let (sender, created) = mpsc::channel();
        thread::spawn(move || {
            STATE.with(|cell| cell.set(state).ok());
            match create_window() {
                Ok(window) => {
                    WINDOW.store(window, Ordering::Release);
                    let _ = sender.send(());
                    // Don't fail if there's no taskbar yet. This is repeated until
                    // it works.
                    add_icon(window);
                    run_message_loop();
                }
                Err(error) => log::error!("Failed to create the tray icon: {error}"),
            }
        });
        // Otherwise notifications wouldn't work yet. Fails if there's no window.
        let _ = created.recv();
        Self { menu }
    }

    pub fn set_menu(&self, menu: Vec<MenuEntry>) {
        *self.menu.lock().unwrap() = menu;
    }
}

impl Drop for Tray {
    /// Without this, the icon would stay until the mouse is moved over it.
    fn drop(&mut self) {
        let window = WINDOW.swap(ptr::null_mut(), Ordering::AcqRel);
        if !window.is_null() {
            delete_icon(window);
        }
    }
}

/// Shows a notification that belongs to the tray icon.
pub(super) fn show_notification(title: &str, body: &str) -> io::Result<()> {
    let window = WINDOW.load(Ordering::Acquire);
    if window.is_null() {
        return Err(io::Error::other("there is no tray icon"));
    }
    let mut data = NOTIFYICONDATAW {
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_USER | NIIF_LARGE_ICON | NIIF_NOSOUND,
        hBalloonIcon: load_icon(SM_CXICON),
        ..icon_data(window)
    };
    copy_text(&mut data.szInfoTitle, title);
    // Without a text, nothing would be shown at all.
    copy_text(&mut data.szInfo, if body.is_empty() { " " } else { body });
    // SAFETY: The struct is valid.
    if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } == 0 {
        return Err(io::Error::other("the taskbar didn't accept it"));
    }
    Ok(())
}

/// Creates the invisible window that receives the messages of the icon. A
/// message-only window wouldn't get to know when the taskbar was created.
fn create_window() -> io::Result<HWND> {
    let class_name = to_wide("breaktimer-rs-tray");
    // SAFETY: All strings are null-terminated and outlive the calls. The window
    // procedure has the right signature.
    let window = unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            to_wide(NAME).as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(window)
}

fn run_message_loop() {
    let mut message = Default::default();
    // SAFETY: The message is valid, and it's only used after it was received.
    unsafe {
        while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    STATE.with(|state| match state.get() {
        Some(state) if message == ICON_MESSAGE => {
            // The upper half is the ID of the icon.
            if let WM_CONTEXTMENU | NIN_SELECT | NIN_KEYSELECT = lparam as u32 & 0xffff {
                show_menu(window, state, anchor_position(wparam));
            }
            0
        }
        Some(state) if message == state.taskbar_created => {
            add_icon(window);
            0
        }
        Some(_) if message == WM_TIMER && wparam == RETRY_TIMER => {
            if try_add_icon(window) {
                log::info!("No longer waiting for the taskbar");
                // SAFETY: The timer belongs to this window.
                unsafe { KillTimer(window, RETRY_TIMER) };
            }
            0
        }
        // SAFETY: Forwards the message unchanged.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    })
}

/// Adds the icon, or keeps trying in the background. Windows Explorer can be too
/// busy to answer in time, especially right after login.
fn add_icon(window: HWND) {
    if !try_add_icon(window) {
        log::warn!("The taskbar is unavailable, so there's no tray icon for now");
        // SAFETY: The window exists, and it handles the messages of the timer.
        unsafe { SetTimer(window, RETRY_TIMER, RETRY_INTERVAL_MS, None) };
    }
}

/// Returns whether there's nothing left to do, because the icon is set up or the
/// tray was dropped.
fn try_add_icon(window: HWND) -> bool {
    if is_dropped() {
        return true;
    }
    let mut data = NOTIFYICONDATAW {
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: ICON_MESSAGE,
        hIcon: load_icon(SM_CXSMICON),
        Anonymous: NOTIFYICONDATAW_0 {
            uVersion: NOTIFYICON_VERSION_4,
        },
        ..icon_data(window)
    };
    copy_text(&mut data.szTip, NAME);
    // The icon can already exist, because a call that timed out may still have
    // added it. Adding it again would fail.
    // SAFETY: The struct is valid.
    let added = unsafe {
        (Shell_NotifyIconW(NIM_MODIFY, &data) != 0 || Shell_NotifyIconW(NIM_ADD, &data) != 0)
            && Shell_NotifyIconW(NIM_SETVERSION, &data) != 0
    };
    // The other thread may have deleted the icon just before it was added.
    if is_dropped() {
        delete_icon(window);
        return true;
    }
    added
}

/// Whether the tray is gone. This thread keeps running until the app exits.
fn is_dropped() -> bool {
    WINDOW.load(Ordering::Acquire).is_null()
}

fn delete_icon(window: HWND) {
    // SAFETY: The struct is valid. It's not a problem if there's no icon.
    unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(window)) };
}

/// Contains only what's needed to identify the icon.
fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    }
}

/// Returns null if it fails. The icon doesn't have to be freed.
fn load_icon(metric: SYSTEM_METRICS_INDEX) -> HICON {
    // SAFETY: Resources are identified by a number in place of the pointer to
    // their name.
    unsafe {
        let size = GetSystemMetrics(metric);
        LoadImageW(
            GetModuleHandleW(ptr::null()),
            ICON_RESOURCE as usize as *const u16,
            IMAGE_ICON,
            size,
            size,
            LR_SHARED,
        )
    }
}

/// Extracts where the icon was selected from its message. That's the mouse, or the
/// corner of the icon when using the keyboard.
fn anchor_position(wparam: WPARAM) -> POINT {
    // Monitors can be at negative positions.
    let coordinate = |bits: usize| i32::from(bits as u16 as i16);
    POINT {
        x: coordinate(wparam),
        y: coordinate(wparam >> 16),
    }
}

/// Shows the menu at `position` and waits until it's closed.
fn show_menu(window: HWND, state: &State, position: POINT) {
    // Copied, because the app updates it while the menu is open.
    let entries = state.menu.lock().unwrap().clone();
    let mut commands = Vec::new();
    let menu = create_menu(&entries, &mut commands);
    // SAFETY: The window and the menu exist. Destroying the menu includes its
    // submenus.
    let selected = unsafe {
        // Otherwise the menu would stay open when the user clicks elsewhere.
        SetForegroundWindow(window);
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            position.x,
            position.y,
            0,
            window,
            ptr::null(),
        );
        // Recommended by the documentation of `TrackPopupMenu`.
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        selected
    };
    // Zero means that nothing was selected.
    if let Some(command) = (selected as usize)
        .checked_sub(1)
        .and_then(|index| commands.get(index))
    {
        // Only fails if the app is about to quit.
        let _ = state.commands.try_send(*command);
    }
}

/// The ID of each item is the number of `commands` once its own was added.
fn create_menu(entries: &[MenuEntry], commands: &mut Vec<Command>) -> HMENU {
    // SAFETY: The menu and its submenus exist, and all strings are null-terminated
    // and copied by the calls.
    unsafe {
        let menu = CreatePopupMenu();
        for entry in entries {
            match entry {
                MenuEntry::Label(label) => {
                    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, menu_text(label).as_ptr())
                }
                MenuEntry::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null()),
                MenuEntry::Item(label, command) => {
                    commands.push(*command);
                    AppendMenuW(menu, MF_STRING, commands.len(), menu_text(label).as_ptr())
                }
                MenuEntry::SubMenu(label, entries) => {
                    let submenu = create_menu(entries, commands);
                    AppendMenuW(menu, MF_POPUP, submenu as usize, menu_text(label).as_ptr())
                }
            };
        }
        menu
    }
}

/// Single ampersands mark access keys.
fn menu_text(label: &str) -> Vec<u16> {
    to_wide(&label.replace('&', "&&"))
}

/// Copies as many whole characters as fit, followed by a null character.
fn copy_text(target: &mut [u16], text: &str) {
    let mut length = 0;
    for c in text.chars() {
        if length + c.len_utf16() >= target.len() {
            break;
        }
        length += c.encode_utf16(&mut target[length..]).len();
    }
    target[length] = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_can_be_on_any_monitor() {
        let position = |wparam| {
            let point = anchor_position(wparam);
            (point.x, point.y)
        };
        assert_eq!(position(0x0410_0780), (1920, 1040));
        assert_eq!(position(0xfff6_ff38), (-200, -10));
    }

    #[test]
    fn long_texts_are_cut_between_characters() {
        let copied = |text| {
            let mut target = [1; 4];
            copy_text(&mut target, text);
            let end = target.iter().position(|unit| *unit == 0).unwrap();
            String::from_utf16(&target[..end]).unwrap()
        };
        assert_eq!(copied(""), "");
        assert_eq!(copied("abc"), "abc");
        assert_eq!(copied("abcd"), "abc");
        assert_eq!(copied("a😀b"), "a😀");
        assert_eq!(copied("ab😀"), "ab");
    }
}
