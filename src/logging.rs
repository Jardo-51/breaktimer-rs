use std::fs::{self, OpenOptions};
use std::path::Path;
use std::{io, panic};

use simplelog::{
    ColorChoice, CombinedLogger, ConfigBuilder, LevelFilter, SharedLogger, TermLogger,
    TerminalMode, WriteLogger,
};

const MAX_SIZE: u64 = 1024 * 1024;

/// Logs to the terminal and to a file in `dir`, including the panics of all
/// threads.
pub fn init(dir: &Path) {
    let mut builder = ConfigBuilder::new();
    builder
        .set_time_format_rfc3339()
        .add_filter_allow_str(env!("CARGO_CRATE_NAME"));
    // Fails if the time zone is unknown, UTC is used in that case.
    let _ = builder.set_time_offset_to_local();
    let config = builder.build();

    let mut loggers: Vec<Box<dyn SharedLogger>> = vec![TermLogger::new(
        LevelFilter::Info,
        config.clone(),
        TerminalMode::Stderr,
        ColorChoice::Auto,
    )];
    let file_error = match open_log_file(dir) {
        Ok(file) => {
            loggers.push(WriteLogger::new(LevelFilter::Info, config, file));
            None
        }
        Err(error) => Some(error),
    };
    CombinedLogger::init(loggers).expect("the logger is only initialized once");
    if let Some(error) = file_error {
        log::warn!("Failed to open a log file in {}: {error}", dir.display());
    }
    log_panics();
}

/// By default panics only go to the terminal, which doesn't always exist.
fn log_panics() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        log::error!("{info}");
        previous(info);
    }));
}

/// Keeps the previous log file once the current one gets too large.
fn open_log_file(dir: &Path) -> io::Result<fs::File> {
    fs::create_dir_all(dir)?;
    let path = dir.join("main.log");
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > MAX_SIZE) {
        fs::rename(&path, dir.join("main.old.log"))?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}
