//! Watches whether the screen is locked and how long the user has been idle.

use std::cell::Cell;
use std::convert::Infallible;
use std::env;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::screensaver::ConnectionExt;
use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::{Connection, MessageIterator, Proxy, connection, proxy};
use zbus::proxy::CacheProperties;

use crate::breaks::SystemState;

const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(1);
const MIN_RETRY_DELAY: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(60);
const DBUS_TIMEOUT: Duration = Duration::from_secs(2);

/// Signals after which the screen might be locked or unlocked. That includes
/// restarts of logind, which can lose the state without any other signal.
const LOCK_SIGNALS: [&str; 2] = [
    "type='signal',sender='org.freedesktop.login1'",
    "type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',\
     arg0='org.freedesktop.login1'",
];

type Error = Box<dyn std::error::Error>;

/// Tracks the state in background threads, because the involved services can
/// take a while to respond.
pub struct SystemMonitor {
    state: Arc<Mutex<SystemState>>,
}

impl SystemMonitor {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(SystemState::default()));
        let shared = state.clone();
        thread::spawn(move || {
            let update = |seconds| shared.lock().unwrap().idle_seconds = seconds;
            watch("the idle time", update, watch_idle_time)
        });
        let shared = state.clone();
        thread::spawn(move || {
            let update = |locked| shared.lock().unwrap().locked = locked;
            watch("the screen lock", update, watch_screen_lock)
        });
        Self { state }
    }

    pub fn state(&self) -> SystemState {
        *self.state.lock().unwrap()
    }
}

/// Keeps `run` running, which passes each value it determines to `update`.
/// While it fails, the default value is used. The delay between retries grows,
/// because some desktops never provide the value.
fn watch<T: Default>(
    name: &str,
    update: impl Fn(T),
    run: fn(&dyn Fn(T)) -> Result<Infallible, Error>,
) {
    let retry_delay = Cell::new(MIN_RETRY_DELAY);
    loop {
        let Err(error) = run(&|value| {
            retry_delay.set(MIN_RETRY_DELAY);
            update(value);
        });
        let delay = retry_delay.get();
        // Don't flood the log, only the first of several failures is relevant.
        if delay == MIN_RETRY_DELAY {
            log::warn!("Failed to determine {name}: {error}");
        }
        update(T::default());
        retry_delay.set(MAX_RETRY_DELAY.min(delay * 2));
        thread::sleep(delay);
    }
}

/// Determines the seconds since the last input.
fn watch_idle_time(update: &dyn Fn(u64)) -> Result<Infallible, Error> {
    // XWayland only knows about the input of X11 apps, if it provides the idle
    // time at all.
    if env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty()) {
        watch_idle_time_gnome(update)
    } else {
        watch_idle_time_x11(update)
    }
}

/// There's no common way for all Wayland desktops, this one is specific to GNOME.
fn watch_idle_time_gnome(update: &dyn Fn(u64)) -> Result<Infallible, Error> {
    let connection = connection::Builder::session()?
        .method_timeout(DBUS_TIMEOUT)
        .build()?;
    let monitor: Proxy = proxy::Builder::new(&connection)
        .destination("org.gnome.Mutter.IdleMonitor")?
        .path("/org/gnome/Mutter/IdleMonitor/Core")?
        .interface("org.gnome.Mutter.IdleMonitor")?
        .cache_properties(CacheProperties::No)
        .build()?;
    loop {
        let milliseconds: u64 = monitor.call("GetIdletime", &())?;
        update(milliseconds / 1000);
        thread::sleep(IDLE_POLL_INTERVAL);
    }
}

fn watch_idle_time_x11(update: &dyn Fn(u64)) -> Result<Infallible, Error> {
    let (connection, screen) = x11rb::connect(None)?;
    let root = connection.setup().roots[screen].root;
    loop {
        let info = connection.screensaver_query_info(root)?.reply()?;
        update(u64::from(info.ms_since_user_input) / 1000);
        thread::sleep(IDLE_POLL_INTERVAL);
    }
}

/// Determines the lock state as tracked by logind, which desktops keep up to
/// date.
fn watch_screen_lock(update: &dyn Fn(bool)) -> Result<Infallible, Error> {
    let connect = || -> zbus::Result<Connection> {
        connection::Builder::system()?
            .method_timeout(DBUS_TIMEOUT)
            .build()
    };
    let connection = connect()?;
    // "auto" is the session of the caller. It falls back to the graphical
    // session of the user for processes started by the service manager.
    let session: Proxy = proxy::Builder::new(&connection)
        .destination("org.freedesktop.login1")?
        .path("/org/freedesktop/login1/session/auto")?
        .interface("org.freedesktop.login1.Session")?
        // Changes are signalled for the real path of the session only.
        .cache_properties(CacheProperties::No)
        .build()?;

    // The signals have their own connection, because unread ones can block the
    // replies. Has to be set up before reading the state, to not miss any change.
    let signal_connection = connect()?;
    let bus = DBusProxy::new(&signal_connection)?;
    for rule in LOCK_SIGNALS {
        bus.add_match_rule(rule.try_into()?)?;
    }
    let mut signals = MessageIterator::from(&signal_connection);

    loop {
        update(session.get_property("LockedHint")?);
        signals.next().ok_or("the connection was closed")??;
    }
}
