pub mod autostart;
pub mod console;
pub mod dirs;
pub mod display;
pub mod instance;
pub mod notification;
pub mod system_state;
pub mod tray;

/// Converts text to the null-terminated UTF-16 that Windows expects.
fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The app icon in the resources of the binary, see `build.rs`.
const ICON_RESOURCE: u16 = 1;
