use std::path::Path;
use std::{env, fs, io};

use super::dirs::autostart_dir;

const FILE_NAME: &str = "breaktimer-rs.desktop";

/// Starts the app at login, or stops doing so.
pub fn set_enabled(enabled: bool) -> io::Result<()> {
    let dir = autostart_dir();
    let path = dir.join(FILE_NAME);
    if enabled {
        fs::create_dir_all(&dir)?;
        fs::write(path, desktop_entry(&env::current_exe()?))
    } else {
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Updates the path of the binary in an existing entry, in case it was moved.
/// Everything else is kept, because desktops can store their own values there.
pub fn refresh() -> io::Result<()> {
    refresh_file(&autostart_dir().join(FILE_NAME), &env::current_exe()?)
}

fn refresh_file(path: &Path, executable: &Path) -> io::Result<()> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let new_line = exec_line(executable);
    let mut lines: Vec<&str> = content.lines().collect();
    match lines.iter_mut().find(|line| line.starts_with("Exec=")) {
        Some(line) if *line != new_line => *line = &new_line,
        _ => return Ok(()),
    }
    fs::write(path, lines.join("\n") + "\n")
}

fn desktop_entry(executable: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=BreakTimer RS\n\
         Comment=Manage periodic breaks\n\
         {}\n\
         StartupNotify=false\n\
         Terminal=false\n",
        exec_line(executable)
    )
}

fn exec_line(executable: &Path) -> String {
    format!("Exec={}", quote(&executable.to_string_lossy()))
}

/// Quotes an argument of the `Exec` key. Backslashes are escaped twice, because
/// the escaping rules for strings are applied before those for arguments.
fn quote(argument: &str) -> String {
    let mut quoted = String::from("\"");
    for c in argument.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_is_quoted() {
        let entry = desktop_entry(Path::new("/opt/my apps/100%/break$timer"));
        assert!(
            entry.contains("\nExec=\"/opt/my apps/100%%/break\\\\$timer\"\n"),
            "{entry}"
        );
    }

    #[test]
    fn moved_binary_is_updated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let old = desktop_entry(Path::new("/old/breaktimer")) + "X-GNOME-Autostart-enabled=false\n";
        fs::write(&path, &old).unwrap();

        refresh_file(&path, Path::new("/new/breaktimer")).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            old.replace("/old/", "/new/")
        );
    }

    #[test]
    fn missing_entry_is_not_created_by_a_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        refresh_file(&path, Path::new("/new/breaktimer")).unwrap();
        assert!(!path.exists());
    }
}
