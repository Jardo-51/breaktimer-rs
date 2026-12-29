use std::thread;

/// Shows a notification without waiting for it.
pub fn show(title: String, body: String) {
    thread::spawn(move || {
        if let Err(error) = super::tray::show_notification(&title, &body) {
            log::error!("Failed to show a notification: {error}");
        }
    });
}
