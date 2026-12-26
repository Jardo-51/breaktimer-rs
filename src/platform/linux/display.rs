use std::ptr;

use slint::winit_030::{EventLoopBuilder, winit};
use winit::event_loop::{ActiveEventLoop, DeviceEvents, EventLoop};
use winit::platform::x11::{EventLoopBuilderExtX11, WindowAttributesExtX11};
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::WindowAttributes;
use x11_dl::xinput2::{XIAllMasterDevices, XIEventMask, XInput2};
use x11_dl::xlib::Xlib;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt;

use crate::platform::Display;

type Error = Box<dyn std::error::Error>;

/// Always uses X11, which is XWayland in Wayland sessions. Wayland itself doesn't
/// let apps place their windows, but winit would prefer it if it's available.
pub fn event_loop_builder() -> EventLoopBuilder {
    let mut builder = EventLoop::with_user_event();
    builder.with_x11();
    builder
}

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

/// Stops the app from being woken up by all mouse and keyboard input on the
/// whole desktop. Windows still get their own input.
pub fn ignore_device_events(event_loop: &ActiveEventLoop) -> Result<(), Error> {
    // This only takes effect once a window gains or loses the focus. Until then
    // winit keeps the events selected that it selects when it starts.
    event_loop.listen_device_events(DeviceEvents::Never);

    let RawDisplayHandle::Xlib(handle) = event_loop.display_handle()?.as_raw() else {
        return Ok(());
    };
    let display = handle.display.ok_or("the display is unknown")?.as_ptr();
    let xlib = Xlib::open()?;
    let xinput = XInput2::open()?;
    let mut mask = XIEventMask {
        deviceid: XIAllMasterDevices,
        mask_len: 0,
        mask: ptr::null_mut(),
    };
    // SAFETY: The display stays open while the event loop exists. An empty mask
    // is allowed to be null, and it's only read during the call.
    unsafe {
        let root = (xlib.XDefaultRootWindow)(display.cast());
        (xinput.XISelectEvents)(display.cast(), root, &mut mask, 1);
        (xlib.XFlush)(display.cast());
    }
    Ok(())
}
