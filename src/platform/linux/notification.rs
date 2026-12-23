use std::collections::HashMap;
use std::thread;
use std::time::Duration;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{Structure, Value};

/// Some desktops ignore the timeout, so notifications are closed explicitly.
const VISIBLE_FOR: Duration = Duration::from_secs(5);

const ICON_SIZE: u32 = 64;

/// Shows a notification without waiting for it.
pub fn show(title: String, body: String) {
    thread::spawn(move || {
        if let Err(error) = show_and_close(&title, &body) {
            log::error!("Failed to show a notification: {error}");
        }
    });
}

fn show_and_close(title: &str, body: &str) -> zbus::Result<()> {
    let connection = Connection::session()?;
    let proxy = Proxy::new(
        &connection,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )?;

    let icon = crate::icon::load(ICON_SIZE);
    let size = ICON_SIZE as i32;
    // Width, height, row stride, alpha channel, bits per sample, channels, data.
    let icon = Structure::from((size, size, size * 4, true, 8, 4, icon.into_raw()));
    let hints = HashMap::from([
        ("image-data", Value::from(icon)),
        ("suppress-sound", Value::from(true)),
    ]);
    let id: u32 = proxy.call(
        "Notify",
        &(
            "BreakTimer RS",
            0u32,
            "",
            title,
            escape(body),
            Vec::<&str>::new(),
            hints,
            VISIBLE_FOR.as_millis() as i32,
        ),
    )?;

    thread::sleep(VISIBLE_FOR);
    proxy.call("CloseNotification", &(id,))
}

/// The body is interpreted as markup.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
