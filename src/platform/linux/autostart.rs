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

fn desktop_entry(executable: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=BreakTimer RS\n\
         Comment=Manage periodic breaks\n\
         Exec={}\n\
         StartupNotify=false\n\
         Terminal=false\n",
        quote(&executable.to_string_lossy())
    )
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
}
