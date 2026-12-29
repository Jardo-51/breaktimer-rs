/// Makes the output visible in the terminal that started the app. On Linux it
/// always is.
pub fn attach() {}

/// Shows why the app is about to exit.
pub fn show_error(message: &str) {
    eprintln!("{message}");
}
