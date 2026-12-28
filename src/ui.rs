//! The code generated from the Slint files, and helpers for using it.

use std::cell::Cell;

use slint::winit_030::winit::event_loop::ActiveEventLoop;
use slint::winit_030::winit::window::WindowAttributes;
use slint::winit_030::{CustomApplicationHandler, EventResult, WinitWindowAccessor};
use slint::{Color, ComponentHandle, PlatformError};

use crate::platform::{self, Display};
use crate::settings::{format_hex_color, parse_hex_color};

slint::include_modules!();

thread_local! {
    static OVERLAY_DISPLAY: Cell<Option<Display>> = const { Cell::new(None) };
}

/// The windows created by `create` become overlays on `display`, see
/// `platform::display::overlay_window_attributes`.
pub fn create_overlay<T>(display: Display, create: impl FnOnce() -> T) -> T {
    OVERLAY_DISPLAY.set(Some(display));
    let result = create();
    OVERLAY_DISPLAY.set(None);
    result
}

/// Slint calls this for each new window. At that time none of the properties of
/// the window are known, not even its title.
pub fn window_attributes(attributes: WindowAttributes) -> WindowAttributes {
    let attributes = platform::display::window_attributes(attributes);
    match OVERLAY_DISPLAY.get() {
        Some(display) => platform::display::overlay_window_attributes(attributes, display),
        None => attributes,
    }
}

/// Adjusts the event loop when it starts.
pub struct EventLoopSetup;

impl CustomApplicationHandler for EventLoopSetup {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) -> EventResult {
        if let Err(error) = platform::display::ignore_device_events(event_loop) {
            log::warn!("Failed to ignore the input of other apps: {error}");
        }
        EventResult::Propagate
    }
}

/// Shows a window, or brings it to the front if it's already visible.
pub fn show_in_front(component: &(impl ComponentHandle + 'static)) -> Result<(), PlatformError> {
    component.show()?;
    component.window().set_minimized(false);
    // A new window is only created later by the event loop. On Windows, it then
    // appears behind the active window unless it's focused explicitly.
    let component = component.clone_strong();
    slint::spawn_local(async move {
        match component.window().winit_window().await {
            Ok(window) => window.focus_window(),
            Err(error) => log::warn!("Failed to bring a window to the front: {error}"),
        }
    })
    .map_err(|error| PlatformError::Other(error.to_string()))?;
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
