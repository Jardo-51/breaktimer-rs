//! Makes sure that only one instance is running, and forwards the command line
//! arguments of further ones to it.

use std::fs::{self, File, TryLockError};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::thread;
use std::time::Duration;

use super::dirs::runtime_dir;

const TIMEOUT: Duration = Duration::from_secs(3);

/// The running instance, which other ones can send requests to.
pub struct Primary {
    listener: UnixListener,
    _lock: File,
}

pub enum Instance {
    Primary(Primary),
    /// Another instance is already running.
    Secondary,
}

/// Tries to become the only instance.
pub fn acquire() -> io::Result<Instance> {
    acquire_in(&runtime_dir())
}

/// Sends a request to the running instance.
pub fn send(request: &str) -> io::Result<()> {
    send_in(&runtime_dir(), request)
}

fn acquire_in(dir: &Path) -> io::Result<Instance> {
    fs::create_dir_all(dir)?;
    let lock = File::create(dir.join("breaktimer-rs.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(Instance::Secondary),
        Err(TryLockError::Error(error)) => return Err(error),
    }

    // Holding the lock means that an existing socket is a leftover.
    let socket = dir.join("breaktimer-rs.sock");
    match fs::remove_file(&socket) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    Ok(Instance::Primary(Primary {
        listener: UnixListener::bind(socket)?,
        _lock: lock,
    }))
}

fn send_in(dir: &Path, request: &str) -> io::Result<()> {
    let mut stream = UnixStream::connect(dir.join("breaktimer-rs.sock"))?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.write_all(format!("{request}\n").as_bytes())?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    if reply == "ok\n" {
        Ok(())
    } else {
        Err(io::Error::other("the request was not accepted"))
    }
}

impl Primary {
    /// Calls `handler` in a background thread for each request. It returns
    /// whether the request was accepted.
    pub fn listen(self, handler: impl Fn(&str) -> bool + Send + 'static) {
        thread::spawn(move || {
            // Capture everything, otherwise the lock would be released here.
            let primary = self;
            for stream in primary.listener.incoming() {
                let result = stream.and_then(|stream| handle(stream, &handler));
                if let Err(error) = result {
                    log::warn!("Failed to handle a request of another instance: {error}");
                }
            }
        });
    }
}

fn handle(mut stream: UnixStream, handler: impl Fn(&str) -> bool) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    let mut request = String::new();
    BufReader::new(&stream).read_line(&mut request)?;
    let accepted = handler(request.trim_end());
    stream.write_all(if accepted { b"ok\n" } else { b"error\n" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn requests_reach_the_first_instance() {
        let dir = tempfile::tempdir().unwrap();
        assert!(send_in(dir.path(), "settings").is_err());

        // A socket left behind by a crash must not prevent the start.
        drop(UnixListener::bind(dir.path().join("breaktimer-rs.sock")).unwrap());
        let Instance::Primary(primary) = acquire_in(dir.path()).unwrap() else {
            panic!("expected to be the first instance");
        };
        let (sender, receiver) = mpsc::channel();
        primary.listen(move |request| {
            sender.send(request.to_owned()).unwrap();
            request == "settings"
        });

        assert!(matches!(
            acquire_in(dir.path()).unwrap(),
            Instance::Secondary
        ));
        send_in(dir.path(), "settings").unwrap();
        assert_eq!(receiver.recv().unwrap(), "settings");
        assert!(send_in(dir.path(), "nope").is_err());
    }
}
