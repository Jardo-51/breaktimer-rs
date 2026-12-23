use slint::winit_030::winit;
use winit::platform::x11::WindowAttributesExtX11;
use winit::window::WindowAttributes;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt;

use crate::platform::Display;

type Error = Box<dyn std::error::Error>;

/// Returns the areas of all monitors, the primary one first.
pub fn displays() -> Result<Vec<Display>, Error> {
    let (connection, screen) = x11rb::connect(None)?;
    let screen = &connection.setup().roots[screen];
    let mut monitors = connection
        .randr_get_monitors(screen.root, true)?
        .reply()?
        .monitors;
    monitors.sort_by_key(|monitor| !monitor.primary);
    let mut displays: Vec<_> = monitors
        .iter()
        .map(|monitor| Display {
            x: monitor.x.into(),
            y: monitor.y.into(),
            width: monitor.width.into(),
            height: monitor.height.into(),
        })
        .collect();
    if displays.is_empty() {
        displays.push(Display {
            x: 0,
            y: 0,
            width: screen.width_in_pixels.into(),
            height: screen.height_in_pixels.into(),
        });
    }
    Ok(displays)
}

/// Sets the name of the app that desktops show for its windows.
pub fn window_attributes(attributes: WindowAttributes) -> WindowAttributes {
    WindowAttributesExtX11::with_name(attributes, "BreakTimer RS", "breaktimer")
}

/// Makes a window stay above all others on all workspaces, without taking the
/// focus. The window manager doesn't get to control such windows at all.
pub fn overlay_window_attributes(attributes: WindowAttributes) -> WindowAttributes {
    attributes.with_override_redirect(true).with_active(false)
}
