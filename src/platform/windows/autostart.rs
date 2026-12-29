use std::path::{Path, PathBuf};
use std::{env, io};

use windows_registry::{CURRENT_USER, Key};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Contains the entries that the user has disabled in the Windows settings or in
/// the task manager.
const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE_NAME: &str = "BreakTimer RS";

/// Starts the app at login, or stops doing so.
pub fn set_enabled(enabled: bool) -> io::Result<()> {
    let run_key = CURRENT_USER.create(RUN_KEY)?;
    if enabled {
        run_key.set_string(VALUE_NAME, command_line(&env::current_exe()?))?;
    } else {
        remove_value(&run_key)?;
    }
    // Otherwise an entry that was disabled there would stay disabled.
    remove_value(&CURRENT_USER.create(APPROVED_KEY)?)
}

/// Updates the path of the binary in an existing entry if it was moved.
/// Everything else is kept, because users can change the entry. That includes
/// programs without quotes, which the app itself never writes.
pub fn refresh() -> io::Result<()> {
    refresh_in(&CURRENT_USER.create(RUN_KEY)?, &env::current_exe()?)
}

fn refresh_in(run_key: &Key, executable: &Path) -> io::Result<()> {
    let command = match run_key.get_string(VALUE_NAME).map_err(io::Error::from) {
        Ok(command) => command,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let Some((program, arguments)) = split_program(&command) else {
        return Ok(());
    };
    // Other commands are looked up in PATH, they don't refer to a moved binary.
    if !program.is_absolute() || program.try_exists()? {
        return Ok(());
    }
    run_key.set_string(VALUE_NAME, command_line(executable) + arguments)?;
    Ok(())
}

fn remove_value(key: &Key) -> io::Result<()> {
    match key.remove_value(VALUE_NAME).map_err(io::Error::from) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Paths can't contain quotes, so there's nothing to escape.
fn command_line(executable: &Path) -> String {
    format!("\"{}\"", executable.display())
}

/// Splits a command line into the program, without its quotes, and the rest,
/// which stays as it is. Returns `None` if the program isn't quoted, because its
/// path can contain spaces, so it's ambiguous where it ends.
fn split_program(command: &str) -> Option<(PathBuf, &str)> {
    let (program, arguments) = command.trim_start().strip_prefix('"')?.split_once('"')?;
    (!program.is_empty()).then(|| (program.into(), arguments))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_split_from_their_arguments() {
        let split = |command| {
            split_program(command)
                .map(|(program, arguments)| (program.to_str().unwrap().to_owned(), arguments))
        };
        assert_eq!(
            split(r#""C:\My Apps\a.exe" settings"#),
            Some((r"C:\My Apps\a.exe".into(), " settings"))
        );
        assert_eq!(split(r#""a.exe""#), Some(("a.exe".into(), "")));
        assert_eq!(split(r"C:\My Apps\a.exe -x"), None);
        assert_eq!(split(r#""C:\a.exe"#), None);
        assert_eq!(split(""), None);
    }

    #[test]
    fn only_paths_of_missing_binaries_are_updated() {
        // Not the real key, so that the tests don't affect the autostart.
        let path = format!(r"Software\breaktimer-rs-test-{}", std::process::id());
        let key = CURRENT_USER.create(&path).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let new = Path::new(r"C:\new dir\breaktimer.exe");
        let refreshed = |command: &str| {
            key.set_string(VALUE_NAME, command).unwrap();
            refresh_in(&key, new).unwrap();
            key.get_string(VALUE_NAME).unwrap()
        };

        let missing = command_line(&dir.path().join("old.exe")) + " settings";
        let updated = refreshed(&missing);
        let existing = command_line(&env::current_exe().unwrap());
        let kept = refreshed(&existing);
        let looked_up = refreshed(r#""breaktimer.exe""#);
        let unquoted = refreshed(r"C:\Program Files\BreakTimer\breaktimer.exe");

        remove_value(&key).unwrap();
        remove_value(&key).unwrap();
        refresh_in(&key, new).unwrap();
        let removed = key.get_string(VALUE_NAME).is_err();
        CURRENT_USER.remove_tree(&path).unwrap();

        assert_eq!(updated, r#""C:\new dir\breaktimer.exe" settings"#);
        assert_eq!(kept, existing);
        assert_eq!(looked_up, r#""breaktimer.exe""#);
        assert_eq!(unquoted, r"C:\Program Files\BreakTimer\breaktimer.exe");
        assert!(removed);
    }
}
