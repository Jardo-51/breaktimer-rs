//! Makes sure that only one instance is running, and forwards the command line
//! arguments of further ones to it.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;
use std::time::{Duration, Instant};
use std::{ptr, thread};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe, WaitNamedPipeW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

use super::dirs::config_dir;
use super::to_wide;

const TIMEOUT: Duration = Duration::from_secs(3);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const BUFFER_SIZE: u32 = 1024;

/// The running instance, which other ones can send requests to.
pub struct Primary {
    /// Only one process can have a pipe with this name.
    pipe: File,
}

pub enum Instance {
    Primary(Primary),
    /// Another instance is already running.
    Secondary,
}

/// Tries to become the only instance.
pub fn acquire() -> io::Result<Instance> {
    acquire_named(&pipe_name(&config_dir()))
}

/// Sends a request to the running instance.
pub fn send(request: &str) -> io::Result<()> {
    // The user has just started this instance, so only this one may bring windows
    // to the front, unless it allows the running one to do so.
    // SAFETY: There are no preconditions, and it's not a problem if it fails.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    send_to(&pipe_name(&config_dir()), request)
}

/// Pipes are shared by all users. The directory makes the name unique, and its
/// path can contain everything that is allowed in the name except backslashes.
fn pipe_name(dir: &Path) -> String {
    let dir = dir.to_string_lossy().replace(['\\', '/'], "_");
    format!(r"\\.\pipe\breaktimer-rs-{dir}")
}

fn acquire_named(name: &str) -> io::Result<Instance> {
    // SAFETY: The name is null-terminated. By default, only the user and
    // administrators can write to the pipe.
    let handle = unsafe {
        CreateNamedPipeW(
            to_wide(name).as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            BUFFER_SIZE,
            BUFFER_SIZE,
            0,
            ptr::null(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        // Which one it is depends on the limits of the existing pipe.
        let exists =
            is_os_error(&error, ERROR_PIPE_BUSY) || is_os_error(&error, ERROR_ACCESS_DENIED);
        return if exists {
            Ok(Instance::Secondary)
        } else {
            Err(error)
        };
    }
    // SAFETY: The handle is valid, and nothing else closes it.
    let pipe = unsafe { File::from_raw_handle(handle) };
    Ok(Instance::Primary(Primary { pipe }))
}

fn send_to(name: &str, request: &str) -> io::Result<()> {
    let mut pipe = connect(name)?;
    pipe.write_all(format!("{request}\n").as_bytes())?;
    if read_line(&mut pipe)? == "ok" {
        Ok(())
    } else {
        Err(io::Error::other("the request was not accepted"))
    }
}

fn connect(name: &str) -> io::Result<File> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let result = OpenOptions::new()
            .read(true)
            .write(true)
            // Doesn't let the other side act on behalf of the user.
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name);
        match result {
            Err(error) if is_os_error(&error, ERROR_PIPE_BUSY) && Instant::now() < deadline => {
                // SAFETY: The name is null-terminated. Failures show up when
                // trying to connect again.
                unsafe { WaitNamedPipeW(to_wide(name).as_ptr(), TIMEOUT.as_millis() as u32) };
            }
            result => return result,
        }
    }
}

impl Primary {
    /// Calls `handler` in a background thread for each request. It returns
    /// whether the request was accepted.
    pub fn listen(mut self, handler: impl Fn(&str) -> bool + Send + 'static) {
        thread::spawn(move || {
            loop {
                if let Err(error) = self.handle_next(&handler) {
                    log::warn!("Failed to handle a request of another instance: {error}");
                    // Don't use all of the CPU in case it keeps failing.
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });
    }

    fn handle_next(&mut self, handler: impl Fn(&str) -> bool) -> io::Result<()> {
        let handle = self.pipe.as_raw_handle();
        // SAFETY: The handle is valid, and the pipe isn't an overlapped one.
        if unsafe { ConnectNamedPipe(handle, ptr::null_mut()) } == 0 {
            let error = io::Error::last_os_error();
            // The other instance can connect before this one waits for it. If it's
            // already gone again, disconnecting makes the pipe usable again.
            if !is_os_error(&error, ERROR_PIPE_CONNECTED) {
                // SAFETY: The handle is valid.
                unsafe { DisconnectNamedPipe(handle) };
                return Err(error);
            }
        }
        let result = answer(&mut self.pipe, handler);
        // SAFETY: The handle is valid.
        unsafe { DisconnectNamedPipe(handle) };
        result
    }
}

fn answer(pipe: &mut File, handler: impl Fn(&str) -> bool) -> io::Result<()> {
    let accepted = handler(&read_line(pipe)?);
    pipe.write_all(if accepted { b"ok\n" } else { b"error\n" })?;
    // Disconnecting discards unread data, so wait until the other side has closed
    // the pipe, which makes this fail.
    let _ = read_line(pipe);
    Ok(())
}

/// Reading from a pipe has no timeout, so this only reads what's available.
fn read_line(pipe: &mut File) -> io::Result<String> {
    let deadline = Instant::now() + TIMEOUT;
    let mut line = Vec::new();
    while !line.ends_with(b"\n") {
        let mut available = 0;
        // SAFETY: The handle and the pointer to the size are valid, the other
        // parameters are optional.
        let success = unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                &mut available,
                ptr::null_mut(),
            )
        };
        if success == 0 {
            return Err(io::Error::last_os_error());
        }
        if available > 0 && line.len() < BUFFER_SIZE as usize {
            let mut byte = [0];
            pipe.read_exact(&mut byte)?;
            line.push(byte[0]);
        } else if Instant::now() < deadline {
            thread::sleep(POLL_INTERVAL);
        } else {
            return Err(io::ErrorKind::TimedOut.into());
        }
    }
    line.pop();
    String::from_utf8(line).map_err(io::Error::other)
}

fn is_os_error(error: &io::Error, code: u32) -> bool {
    error.raw_os_error() == Some(code as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn requests_reach_the_first_instance() {
        let dir = tempfile::tempdir().unwrap();
        let name = pipe_name(dir.path());
        assert!(send_to(&name, "settings").is_err());

        let Instance::Primary(primary) = acquire_named(&name).unwrap() else {
            panic!("expected to be the first instance");
        };
        assert!(matches!(acquire_named(&name).unwrap(), Instance::Secondary));
        // Requests can arrive before the first instance is ready for them, and
        // the sender can be gone by then.
        drop(connect(&name).unwrap());
        let early = {
            let name = name.clone();
            thread::spawn(move || send_to(&name, "settings"))
        };
        thread::sleep(Duration::from_millis(100));

        let (sender, receiver) = mpsc::channel();
        primary.listen(move |request| {
            sender.send(request.to_owned()).unwrap();
            request == "settings"
        });
        early.join().unwrap().unwrap();
        assert_eq!(receiver.recv().unwrap(), "settings");

        // Several instances can send requests at once.
        let senders: Vec<_> = (0..5)
            .map(|_| {
                let name = name.clone();
                thread::spawn(move || send_to(&name, "settings"))
            })
            .collect();
        for sender in senders {
            sender.join().unwrap().unwrap();
        }
        assert!(send_to(&name, "nope").is_err());
    }
}
