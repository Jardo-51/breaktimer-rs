use std::env;
use std::path::PathBuf;

fn config_home() -> PathBuf {
    // The specification requires relative paths to be ignored.
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".config")))
        .expect("the home directory is unknown")
}

/// The directory with the config and the logs.
pub fn config_dir() -> PathBuf {
    config_home().join("breaktimer-rs")
}

/// The config directory of the original Electron app.
pub fn legacy_config_dir() -> PathBuf {
    config_home().join("BreakTimer")
}

pub(super) fn autostart_dir() -> PathBuf {
    config_home().join("autostart")
}

/// A directory that is private to the user and ideally cleared at logout.
pub(super) fn runtime_dir() -> PathBuf {
    env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(config_dir)
}
