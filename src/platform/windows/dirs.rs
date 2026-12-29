use std::env;
use std::path::PathBuf;

fn app_data() -> PathBuf {
    env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join("AppData").join("Roaming")))
        .expect("the home directory is unknown")
}

/// The directory with the config and the logs.
pub fn config_dir() -> PathBuf {
    app_data().join("breaktimer-rs")
}

/// The config directory of the original Electron app.
pub fn legacy_config_dir() -> PathBuf {
    app_data().join("BreakTimer")
}
