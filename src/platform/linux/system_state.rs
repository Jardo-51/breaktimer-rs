//! Watches whether the screen is locked and how long the user has been idle.

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::screensaver::ConnectionExt;
use x11rb::rust_connection::RustConnection;
use zbus::blocking::{Connection, Proxy, connection};

use crate::breaks::SystemState;

const POLL_INTERVAL: Duration = Duration::from_secs(1);
const DBUS_TIMEOUT: Duration = Duration::from_secs(2);

type Error = Box<dyn std::error::Error>;

/// Polls the state in a background thread, because the involved services can
/// take a while to respond.
pub struct SystemMonitor {
    state: Arc<Mutex<SystemState>>,
}

impl SystemMonitor {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(SystemState::default()));
        let shared = state.clone();
        thread::spawn(move || {
            let mut idle = Source::new("the idle time", IdleTime::connect, IdleTime::seconds);
            let mut lock = Source::new("the screen lock", ScreenLock::connect, ScreenLock::locked);
            loop {
                let new_state = SystemState {
                    locked: lock.read(),
                    idle_seconds: idle.read(),
                };
                *shared.lock().unwrap() = new_state;
                thread::sleep(POLL_INTERVAL);
            }
        });
        Self { state }
    }

    pub fn state(&self) -> SystemState {
        *self.state.lock().unwrap()
    }
}

/// Reads a value from a connection, which is reestablished after errors.
struct Source<C, T> {
    name: &'static str,
    connect: fn() -> Result<C, Error>,
    read: fn(&C) -> Result<T, Error>,
    connection: Option<C>,
    failed: bool,
}

impl<C, T: Default> Source<C, T> {
    fn new(
        name: &'static str,
        connect: fn() -> Result<C, Error>,
        read: fn(&C) -> Result<T, Error>,
    ) -> Self {
        Self {
            name,
            connect,
            read,
            connection: None,
            failed: false,
        }
    }

    /// Returns the default value if the actual one isn't available.
    fn read(&mut self) -> T {
        match self.try_read() {
            Ok(value) => {
                self.failed = false;
                value
            }
            Err(error) => {
                // Don't flood the log, this is retried every second.
                if !self.failed {
                    log::warn!("Failed to determine {}: {error}", self.name);
                }
                self.failed = true;
                self.connection = None;
                T::default()
            }
        }
    }

    fn try_read(&mut self) -> Result<T, Error> {
        let connection = match &mut self.connection {
            Some(connection) => connection,
            slot => slot.insert((self.connect)()?),
        };
        (self.read)(connection)
    }
}

struct IdleTime {
    connection: RustConnection,
    root: u32,
}

impl IdleTime {
    fn connect() -> Result<Self, Error> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection.setup().roots[screen].root;
        Ok(Self { connection, root })
    }

    fn seconds(&self) -> Result<u64, Error> {
        let info = self.connection.screensaver_query_info(self.root)?.reply()?;
        Ok(u64::from(info.ms_since_user_input) / 1000)
    }
}

/// The lock state as tracked by logind, which desktops keep up to date.
struct ScreenLock {
    session: Proxy<'static>,
}

impl ScreenLock {
    fn connect() -> Result<Self, Error> {
        let connection: Connection = connection::Builder::system()?
            .method_timeout(DBUS_TIMEOUT)
            .build()?;
        // "auto" is the session of the caller. It falls back to the graphical
        // session of the user for processes started by the service manager.
        let session = zbus::blocking::proxy::Builder::new(&connection)
            .destination("org.freedesktop.login1")?
            .path("/org/freedesktop/login1/session/auto")?
            .interface("org.freedesktop.login1.Session")?
            // Changes are signalled for the real path of the session only.
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()?;
        Ok(Self { session })
    }

    fn locked(&self) -> Result<bool, Error> {
        Ok(self.session.get_property("LockedHint")?)
    }
}
