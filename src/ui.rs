//! The code generated from the Slint files, and helpers for using it.

use std::cell::Cell;

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::WindowAttributes;
use slint::{Color, ComponentHandle, PlatformError};

use crate::platform;
use crate::settings::{format_hex_color, parse_hex_color};

slint::include_modules!();

thread_local! {
    static CREATING_OVERLAY: Cell<bool> = const { Cell::new(false) };
}

/// The windows created by `create` become overlays, see
/// `platform::display::overlay_window_attributes`.
pub fn create_overlay<T>(create: impl FnOnce() -> T) -> T {
    CREATING_OVERLAY.set(true);
    let result = create();
    CREATING_OVERLAY.set(false);
    result
}

/// Slint calls this for each new window. At that time none of the properties of
/// the window are known, not even its title.
pub fn window_attributes(attributes: WindowAttributes) -> WindowAttributes {
    let attributes = platform::display::window_attributes(attributes);
    if CREATING_OVERLAY.get() {
        platform::display::overlay_window_attributes(attributes)
    } else {
        attributes
    }
}

/// Shows a window, or brings it to the front if it's already visible.
pub fn show_in_front(component: &impl ComponentHandle) -> Result<(), PlatformError> {
    component.show()?;
    let window = component.window();
    window.set_minimized(false);
    window.with_winit_window(|window| window.focus_window());
    Ok(())
}

/// Returns `fallback` if the text isn't a valid color.
pub fn color_from_hex(text: &str, fallback: &str) -> Color {
    let [r, g, b] = parse_hex_color(text)
        .or_else(|| parse_hex_color(fallback))
        .unwrap_or_default();
    Color::from_rgb_u8(r, g, b)
}

pub fn color_to_hex(color: Color) -> String {
    format_hex_color([color.red(), color.green(), color.blue()])
}
