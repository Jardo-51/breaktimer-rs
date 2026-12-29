use std::{io, mem, ptr};

use slint::winit_030::{EventLoopBuilder, winit};
use windows_sys::Win32::Foundation::{LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetSystemMetrics, GetWindowLongPtrW, MONITORINFOF_PRIMARY, SM_CXICON, SM_CXSMICON,
    SetWindowLongPtrW, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows_sys::core::BOOL;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::{ActiveEventLoop, DeviceEvents, EventLoop};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Icon, Window, WindowAttributes};

use super::ICON_RESOURCE;
use crate::platform::Display;

type Error = Box<dyn std::error::Error>;

pub fn event_loop_builder() -> EventLoopBuilder {
    EventLoop::with_user_event()
}

/// Returns the areas of all monitors, the primary one first.
pub fn displays() -> Result<Vec<Display>, Error> {
    unsafe extern "system" fn add_monitor(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        monitors: LPARAM,
    ) -> BOOL {
        // SAFETY: This is the pointer given to `EnumDisplayMonitors`, which only
        // calls this function before it returns.
        let monitors = unsafe { &mut *(monitors as *mut Vec<MONITORINFO>) };
        let mut info = MONITORINFO {
            cbSize: mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: The struct is valid and its size is set. This fails if the
        // monitor was just removed.
        if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
            monitors.push(info);
        }
        1
    }

    let mut monitors: Vec<MONITORINFO> = Vec::new();
    // SAFETY: The callback gets a pointer of the type that it expects.
    let success = unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(add_monitor),
            &raw mut monitors as LPARAM,
        )
    };
    if success == 0 {
        return Err(io::Error::last_os_error().into());
    }
    if monitors.is_empty() {
        return Err("there are no monitors".into());
    }
    monitors.sort_by_key(|monitor| monitor.dwFlags & MONITORINFOF_PRIMARY == 0);
    Ok(monitors
        .iter()
        .map(|monitor| {
            let area = monitor.rcMonitor;
            Display {
                x: area.left,
                y: area.top,
                width: (area.right - area.left) as u32,
                height: (area.bottom - area.top) as u32,
            }
        })
        .collect())
}

/// Sets the icons of the title bar and of the taskbar.
pub fn window_attributes(attributes: WindowAttributes) -> WindowAttributes {
    let icon = |metric| {
        // SAFETY: There are no preconditions.
        let size = unsafe { GetSystemMetrics(metric) } as u32;
        Icon::from_resource(ICON_RESOURCE, Some(PhysicalSize::new(size, size)))
            .inspect_err(|error| log::warn!("Failed to load the window icon: {error}"))
            .ok()
    };
    attributes
        .with_window_icon(icon(SM_CXSMICON))
        .with_taskbar_icon(icon(SM_CXICON))
}

/// Creates a window on the given display, without taking the focus. Each display
/// has its own scale factor, so the window has to be there from the start.
pub fn overlay_window_attributes(
    attributes: WindowAttributes,
    display: Display,
) -> WindowAttributes {
    attributes
        .with_position(PhysicalPosition::new(display.x, display.y))
        .with_active(false)
        .with_skip_taskbar(true)
}

/// Windows are already transparent until their first frame is drawn.
pub fn set_transparent_background(_: &Window) -> Result<(), Error> {
    Ok(())
}

/// Has to be called after an overlay was shown, because showing it resets these
/// styles. They keep it from taking the focus when it's clicked, and hide it when
/// switching between windows. That also means that it can't be closed with the
/// keyboard.
pub fn overlay_shown(window: &Window) -> Result<(), Error> {
    let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
        return Ok(());
    };
    let window = handle.hwnd.get() as _;
    // SAFETY: The window exists while there's a reference to it.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let added = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize;
        let removed = WS_EX_APPWINDOW as isize;
        SetWindowLongPtrW(window, GWL_EXSTYLE, (style | added) & !removed);
    }
    Ok(())
}

/// Stops the app from being woken up by all mouse and keyboard input on the
/// whole desktop. Windows still get their own input.
pub fn ignore_device_events(event_loop: &ActiveEventLoop) -> Result<(), Error> {
    event_loop.listen_device_events(DeviceEvents::Never);
    Ok(())
}
