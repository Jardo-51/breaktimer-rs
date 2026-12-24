use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use super::dirs::autostart_dir;

const FILE_NAME: &str = "breaktimer-rs.desktop";

/// Starts the app at login, or stops doing so.
pub fn set_enabled(enabled: bool) -> io::Result<()> {
    let dir = autostart_dir();
    let path = dir.join(FILE_NAME);
    if enabled {
        fs::create_dir_all(&dir)?;
        fs::write(path, desktop_entry(&executable()?))
    } else {
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Updates the path of the binary in an existing entry if it was moved.
/// Everything else is kept, because users and desktops can change the entry.
pub fn refresh() -> io::Result<()> {
    refresh_file(&autostart_dir().join(FILE_NAME), &executable()?)
}

/// The file that starts the app.
fn executable() -> io::Result<PathBuf> {
    Ok(resolve_appimage(
        env::current_exe()?,
        env::var_os("APPIMAGE"),
        env::var_os("APPDIR"),
    ))
}

/// Inside of an AppImage, the binary is in a directory that only exists while
/// the app is running. `APPIMAGE` refers to the file that contains it. The
/// variables are inherited, so they can also belong to a different app that
/// started this one. The path of the binary has its symlinks resolved, `APPDIR`
/// doesn't.
fn resolve_appimage(
    binary: PathBuf,
    appimage: Option<OsString>,
    app_dir: Option<OsString>,
) -> PathBuf {
    let app_dir = app_dir.and_then(|dir| fs::canonicalize(dir).ok());
    match (appimage, app_dir) {
        (Some(appimage), Some(app_dir)) if binary.starts_with(&app_dir) => appimage.into(),
        _ => binary,
    }
}

fn refresh_file(path: &Path, executable: &Path) -> io::Result<()> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut lines: Vec<&str> = content.lines().collect();
    let Some(line) = lines.iter_mut().find(|line| line.starts_with("Exec=")) else {
        return Ok(());
    };
    let Some((program, arguments)) = split_program(&line["Exec=".len()..]) else {
        return Ok(());
    };
    let program = Path::new(&program);
    // Other commands are looked up in PATH, they don't refer to a moved binary.
    if !program.is_absolute() || program.try_exists()? {
        return Ok(());
    }
    let new_line = exec_line(executable) + arguments;
    *line = &new_line;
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

/// Splits the value of the `Exec` key into the unquoted program and the rest,
/// which stays as it is. Returns `None` if the value is invalid.
fn split_program(command: &str) -> Option<(String, &str)> {
    let command = command.trim_start();
    let quoted = command.starts_with('"');
    let mut program = String::new();
    let mut chars = command.char_indices().skip(quoted.into()).peekable();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' if quoted => return Some((program, &command[index + 1..])),
            c if c.is_whitespace() && !quoted => return Some((program, &command[index..])),
            '\\' => {
                let mut count = 1;
                while chars.next_if(|(_, c)| *c == '\\').is_some() {
                    count += 1;
                }
                // See `quote` for the number of backslashes.
                program.extend(std::iter::repeat_n('\\', count / 4));
                if count % 4 != 0 {
                    program.push(chars.next()?.1);
                }
            }
            '%' => {
                chars.next_if(|(_, c)| *c == '%')?;
                program.push('%');
            }
            c => program.push(c),
        }
    }
    (!quoted && !program.is_empty()).then_some((program, ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the entry after a refresh, with the given value of `Exec`.
    fn refreshed(command: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, format!("[Desktop Entry]\nExec={command}\nX=1\n")).unwrap();
        refresh_file(&path, Path::new("/new/breaktimer")).unwrap();
        let content = fs::read_to_string(&path).unwrap();
        let command = content
            .strip_prefix("[Desktop Entry]\nExec=")
            .and_then(|rest| rest.strip_suffix("\nX=1\n"));
        command.unwrap().to_owned()
    }

    #[test]
    fn appimage_is_used_only_for_its_own_binary() {
        let resolve = |binary: &Path, appimage: Option<&str>, app_dir: Option<&Path>| {
            resolve_appimage(
                binary.into(),
                appimage.map(Into::into),
                app_dir.map(Into::into),
            )
        };
        let dir = tempfile::tempdir().unwrap();
        let mount = fs::canonicalize(dir.path()).unwrap().join("mount");
        fs::create_dir(&mount).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&mount, &link).unwrap();

        let appimage = Some("/apps/breaktimer.AppImage");
        let mounted = &*mount.join("usr/bin/breaktimer");
        for app_dir in [&mount, &link] {
            assert_eq!(
                resolve(mounted, appimage, Some(app_dir)),
                Path::new("/apps/breaktimer.AppImage")
            );
        }
        let other = Path::new("/opt/breaktimer");
        for (binary, appimage, app_dir) in [
            (other, appimage, Some(&*mount)),
            (other, appimage, Some(Path::new(""))),
            (other, appimage, None),
            (mounted, None, Some(&*mount)),
        ] {
            assert_eq!(resolve(binary, appimage, app_dir), binary);
        }
    }

    #[test]
    fn only_a_missing_binary_is_replaced() {
        assert_eq!(refreshed("\"/old/breaktimer\""), "\"/new/breaktimer\"");
        assert_eq!(
            refreshed("/old/breaktimer --flag \"a b\""),
            "\"/new/breaktimer\" --flag \"a b\""
        );

        let existing = tempfile::NamedTempFile::new().unwrap();
        let existing = quote(&existing.path().to_string_lossy());
        for command in [
            existing.as_str(),
            "sh -c \"sleep 20; exec /old/breaktimer\"",
            "breaktimer",
            "\"/unclosed",
            "",
        ] {
            assert_eq!(refreshed(command), command);
        }
    }

    #[test]
    fn quoting_is_reversible() {
        for path in [
            "/opt/my apps/100%/break$timer",
            r"/a\b\\c/\$`d`",
            "/a\"b\"/č",
        ] {
            let command = quote(path) + " --flag";
            assert_eq!(split_program(&command), Some((path.into(), " --flag")));
        }
    }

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
