//! Connects the scheduler, the settings and the user interface.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use async_channel::Receiver;
use chrono::{DateTime, Days, Local, NaiveTime, TimeDelta};
use slint::{CloseRequestResponse, ComponentHandle, PlatformError, Timer, TimerMode};

use crate::break_popup::{BreakPopup, PopupEvent, PopupOptions};
use crate::breaks::{Action, Postpone, Scheduler, is_in_working_hours};
use crate::command::Command;
use crate::platform;
use crate::platform::system_state::SystemMonitor;
use crate::platform::tray::Tray;
use crate::settings::Settings;
use crate::settings_window::{SettingsEvent, SettingsWindow};
use crate::sound::{self, Moment};
use crate::store::Store;
use crate::tray_menu::{self, MenuEntry, TrayState};
use crate::ui::{self, AboutWindow};

pub struct App {
    store: RefCell<Store>,
    scheduler: RefCell<Scheduler>,
    system: SystemMonitor,
    tray: Tray,
    tray_menu: RefCell<Vec<MenuEntry>>,
    popup: RefCell<Option<Rc<BreakPopup>>>,
    settings_window: RefCell<Option<Rc<SettingsWindow>>>,
    about_window: RefCell<Option<AboutWindow>>,
    timer: Timer,
    /// Development builds don't get started at login.
    manage_autostart: Cell<bool>,
}

impl App {
    pub fn start(
        store: Store,
        tray: Tray,
        commands: Receiver<Command>,
    ) -> Result<Rc<Self>, slint::EventLoopError> {
        let app = Rc::new(Self {
            store: RefCell::new(store),
            scheduler: RefCell::new(Scheduler::new(Local::now())),
            system: SystemMonitor::start(),
            tray,
            tray_menu: RefCell::default(),
            popup: RefCell::default(),
            settings_window: RefCell::default(),
            about_window: RefCell::default(),
            timer: Timer::default(),
            manage_autostart: Cell::new(!cfg!(debug_assertions)),
        });

        if app.store.borrow().is_first_run() {
            app.apply_autostart();
            app.store.borrow().save();
        } else {
            app.refresh_autostart();
        }
        app.restart_schedule();
        app.update_tray();

        let weak = Rc::downgrade(&app);
        slint::spawn_local(async move {
            while let Ok(command) = commands.recv().await {
                let Some(app) = weak.upgrade() else { break };
                app.handle_command(command);
            }
        })?;
        let weak = Rc::downgrade(&app);
        app.timer
            .start(TimerMode::Repeated, Duration::from_secs(1), move || {
                if let Some(app) = weak.upgrade() {
                    app.tick();
                }
            });

        if !app.store.borrow().is_app_initialized() {
            app.show_settings();
        }
        Ok(app)
    }

    fn settings(&self) -> Settings {
        self.store.borrow().settings().clone()
    }

    fn tick(self: &Rc<Self>) {
        let now = Local::now();
        let disable_end_time = self.store.borrow().disable_end_time();
        if disable_end_time.is_some_and(|end| now >= end) {
            self.set_breaks_enabled(true, None);
        }

        let settings = self.settings();
        let system = self.system.state();
        let actions = self.scheduler.borrow_mut().tick(now, system, &settings);
        self.run_actions(actions);
        self.update_tray();
    }

    fn run_actions(self: &Rc<Self>, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Notify { title, body } => platform::notification::show(title, body),
                Action::PlayStartSound => self.play_sound(Moment::BreakStart),
                Action::ShowPopup { immediately } => self.show_popup(immediately),
                Action::ClosePopup => self.close_popup(),
            }
        }
    }

    fn restart_schedule(self: &Rc<Self>) {
        let settings = self.settings();
        let actions = self.scheduler.borrow_mut().restart(Local::now(), &settings);
        self.run_actions(actions);
    }

    fn play_sound(&self, moment: Moment) {
        let store = self.store.borrow();
        let settings = store.settings();
        sound::play(settings.sound_type, moment, settings.break_sound_volume);
    }

    fn update_tray(&self) {
        let now = Local::now();
        let store = self.store.borrow();
        let scheduler = self.scheduler.borrow();
        let settings = store.settings();
        let menu = tray_menu::build(&TrayState {
            now,
            break_time: scheduler.break_time(),
            breaks_enabled: settings.breaks_enabled,
            disable_end_time: store.disable_end_time(),
            in_working_hours: is_in_working_hours(now, settings),
            idle: scheduler.is_idle(now, self.system.state(), settings),
            having_break: scheduler.is_having_break(),
        });
        // Updating an open menu is visible to the user on some desktops.
        if *self.tray_menu.borrow() != menu {
            self.tray.set_menu(menu.clone());
            *self.tray_menu.borrow_mut() = menu;
        }
    }

    fn handle_command(self: &Rc<Self>, command: Command) {
        log::info!("Command: {command:?}");
        match command {
            Command::EnableBreaks => {
                // Otherwise the countdown would start over for no reason.
                if !self.settings().breaks_enabled {
                    self.set_breaks_enabled(true, None);
                }
            }
            Command::DisableBreaks => self.set_breaks_enabled(false, None),
            Command::DisableBreaksFor(duration) => {
                self.set_breaks_enabled(false, Some(Local::now() + duration));
            }
            Command::DisableBreaksForRestOfDay => {
                self.set_breaks_enabled(false, Some(end_of_day(Local::now())));
            }
            Command::StartBreakNow => self.scheduler.borrow_mut().start_break_now(Local::now()),
            Command::RestartBreakPeriod => self.restart_schedule(),
            Command::ShowSettings => self.show_settings(),
            Command::ShowAbout => {
                if let Err(error) = self.show_about() {
                    log::error!("Failed to open the about window: {error}");
                }
            }
            Command::Quit => {
                if let Err(error) = slint::quit_event_loop() {
                    log::error!("Failed to quit: {error}");
                }
            }
        }
        self.update_tray();
    }

    /// If `disable_end_time` is given, breaks get enabled again at that time.
    fn set_breaks_enabled(
        self: &Rc<Self>,
        enabled: bool,
        disable_end_time: Option<DateTime<Local>>,
    ) {
        if let Some(window) = &*self.settings_window.borrow() {
            window.set_breaks_enabled(enabled);
        }
        let settings = Settings {
            breaks_enabled: enabled,
            ..self.settings()
        };
        self.apply_settings(settings, disable_end_time);
    }

    /// Returns whether the settings could be saved. They apply in any case.
    fn apply_settings(
        self: &Rc<Self>,
        settings: Settings,
        disable_end_time: Option<DateTime<Local>>,
    ) -> bool {
        let previous = self.settings();
        let enabled = settings.breaks_enabled;
        let was_enabled = previous.breaks_enabled;
        let saved = self
            .store
            .borrow_mut()
            .set_settings(settings, disable_end_time);

        if self.settings().auto_launch != previous.auto_launch {
            self.apply_autostart();
        }
        if enabled != was_enabled {
            log::info!("Breaks {}", if enabled { "enabled" } else { "disabled" });
        }
        if enabled && !was_enabled {
            self.scheduler
                .borrow_mut()
                .reset_time_since_last_break(Local::now(), "breaks enabled");
        }
        if !enabled {
            self.close_popup();
        }
        self.restart_schedule();
        saved
    }

    fn apply_autostart(&self) {
        if !self.manage_autostart.get() {
            log::info!("Not changing the autostart in a development build");
            return;
        }
        let enabled = self.store.borrow().settings().auto_launch;
        if let Err(error) = platform::autostart::set_enabled(enabled) {
            log::error!("Failed to change the autostart: {error}");
        }
    }

    /// The binary might have been moved since the entry was created.
    fn refresh_autostart(&self) {
        if !self.manage_autostart.get() || !self.store.borrow().settings().auto_launch {
            return;
        }
        if let Err(error) = platform::autostart::refresh() {
            log::error!("Failed to update the autostart: {error}");
        }
    }

    fn show_popup(self: &Rc<Self>, immediately: bool) {
        let settings = self.settings();
        let options = {
            let scheduler = self.scheduler.borrow();
            PopupOptions {
                can_snooze: scheduler.can_snooze(&settings),
                time_since_last_break: scheduler.time_since_last_break(Local::now()),
                immediately,
                settings,
            }
        };
        let weak = Rc::downgrade(self);
        let popup = BreakPopup::show(options, move |event| {
            if let Some(app) = weak.upgrade() {
                app.handle_popup_event(event);
            }
        });
        *self.popup.borrow_mut() = Some(popup);
    }

    fn close_popup(&self) {
        let popup = self.popup.borrow().clone();
        if let Some(popup) = popup {
            popup.close();
        }
    }

    fn handle_popup_event(self: &Rc<Self>, event: PopupEvent) {
        log::info!("Popup: {event:?}");
        let now = Local::now();
        let settings = self.settings();
        let mut scheduler = self.scheduler.borrow_mut();
        let actions = match event {
            PopupEvent::Started => {
                scheduler.start_break_tracking(now);
                self.play_sound(Moment::BreakStart);
                Vec::new()
            }
            PopupEvent::Snoozed => scheduler.postpone_break(now, &settings, Postpone::Snooze),
            PopupEvent::Skipped => scheduler.postpone_break(now, &settings, Postpone::Skip),
            PopupEvent::Ended => {
                self.play_sound(Moment::BreakEnd);
                Vec::new()
            }
            PopupEvent::Closed => {
                self.popup.borrow_mut().take();
                scheduler.end_popup_break(now, &settings)
            }
        };
        drop(scheduler);
        self.run_actions(actions);
        self.update_tray();
    }

    fn show_settings(self: &Rc<Self>) {
        if let Err(error) = self.try_show_settings() {
            log::error!("Failed to open the settings: {error}");
        }
    }

    fn try_show_settings(self: &Rc<Self>) -> Result<(), PlatformError> {
        if let Some(window) = &*self.settings_window.borrow() {
            return window.show();
        }
        let show_welcome = !self.store.borrow().is_app_initialized();
        let weak = Rc::downgrade(self);
        let window = SettingsWindow::new(self.settings(), show_welcome, move |event| {
            if let Some(app) = weak.upgrade() {
                app.handle_settings_event(event);
            }
        })?;
        window.show()?;
        *self.settings_window.borrow_mut() = Some(window);
        Ok(())
    }

    fn handle_settings_event(self: &Rc<Self>, event: SettingsEvent) {
        match event {
            SettingsEvent::Save(settings) => {
                // Changing other settings doesn't affect when breaks get
                // enabled again.
                let disable_end_time = {
                    let store = self.store.borrow();
                    store
                        .disable_end_time()
                        .filter(|_| settings.breaks_enabled == store.settings().breaks_enabled)
                };
                let saved = self.apply_settings(*settings, disable_end_time);
                if let Some(window) = &*self.settings_window.borrow() {
                    window.finish_save(saved);
                }
                self.update_tray();
            }
            SettingsEvent::PlaySound(sound, volume) => {
                sound::play(sound, Moment::BreakStart, volume);
            }
            SettingsEvent::WelcomeAccepted => self.store.borrow_mut().set_app_initialized(),
            SettingsEvent::Closed => {
                // Deferred, because the window is still handling the event.
                let weak = Rc::downgrade(self);
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(app) = weak.upgrade() {
                        app.settings_window.borrow_mut().take();
                    }
                });
            }
        }
    }

    fn show_about(self: &Rc<Self>) -> Result<(), PlatformError> {
        if let Some(window) = &*self.about_window.borrow() {
            return ui::show_in_front(window);
        }
        let window = AboutWindow::new()?;
        window.set_version(env!("CARGO_PKG_VERSION").into());

        let weak = Rc::downgrade(self);
        let close = move || {
            // Deferred, because the window is still handling the event.
            let weak = weak.clone();
            Timer::single_shot(Duration::ZERO, move || {
                if let Some(app) = weak.upgrade()
                    && let Some(window) = app.about_window.borrow_mut().take()
                    && let Err(error) = window.hide()
                {
                    log::error!("Failed to close the about window: {error}");
                }
            });
        };
        window.on_close_clicked(close.clone());
        window.window().on_close_requested(move || {
            close();
            CloseRequestResponse::HideWindow
        });
        ui::show_in_front(&window)?;
        *self.about_window.borrow_mut() = Some(window);
        Ok(())
    }
}

/// The start of the next day. That's not always midnight, because the clocks can
/// skip it when they change.
fn end_of_day(now: DateTime<Local>) -> DateTime<Local> {
    let midnight = (now.date_naive() + Days::new(1)).and_time(NaiveTime::MIN);
    (0..24)
        .find_map(|hours| {
            (midnight + TimeDelta::hours(hours))
                .and_local_timezone(Local)
                .earliest()
        })
        .unwrap_or(now + TimeDelta::days(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// Covers changes of the clocks if the local time zone has any.
    #[test]
    fn day_ends_at_midnight() {
        let mut now = Local.with_ymd_and_hms(2025, 1, 1, 12, 0, 0).unwrap();
        for _ in 0..365 * 24 {
            let end = end_of_day(now);
            let tomorrow = now.date_naive() + Days::new(1);
            assert_eq!(end.date_naive(), tomorrow, "{now}");
            let midnight = tomorrow.and_time(NaiveTime::MIN);
            if Local.from_local_datetime(&midnight).earliest().is_some() {
                assert_eq!(end.naive_local(), midnight, "{now}");
            }
            now += TimeDelta::hours(1);
        }
    }
}
