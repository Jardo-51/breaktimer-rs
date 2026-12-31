//! Scheduling of breaks.
//!
//! The scheduler has no side effects. It gets the current time and the state of
//! the system passed in, and returns the actions that the caller has to take.

use chrono::{DateTime, Datelike, Local, TimeDelta, Timelike};

use crate::settings::{NotificationType, Settings, SoundType};

type Time = DateTime<Local>;

/// What is known about the presence of the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemState {
    pub locked: bool,
    /// Seconds since the last keyboard or mouse input.
    pub idle_seconds: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Notify {
        title: String,
        body: String,
    },
    PlayStartSound,
    /// Show the popup, which calls [`Scheduler::end_popup_break`] once closed.
    ShowPopup {
        /// Start the break right away instead of announcing it first.
        immediately: bool,
    },
    /// Close the popup, which is still announcing the break.
    ClosePopup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Postpone {
    Snooze,
    Skip,
}

pub struct Scheduler {
    break_time: Option<Time>,
    having_break: bool,
    postponed_count: u32,
    /// Set if the user gets notified about the absence.
    idle_start: Option<Time>,
    /// Whether there was an absence that the user doesn't get notified about.
    away_silently: bool,
    lock_start: Option<Time>,
    last_tick: Option<Time>,
    started_manually: bool,
    last_completed_break: Time,
    current_break_start: Option<Time>,
}

impl Scheduler {
    pub fn new(now: Time) -> Self {
        Self {
            break_time: None,
            having_break: false,
            postponed_count: 0,
            idle_start: None,
            away_silently: false,
            lock_start: None,
            last_tick: None,
            started_manually: false,
            last_completed_break: now,
            current_break_start: None,
        }
    }

    pub fn break_time(&self) -> Option<Time> {
        self.break_time
    }

    pub fn is_having_break(&self) -> bool {
        self.having_break
    }

    pub fn time_since_last_break(&self, now: Time) -> TimeDelta {
        (now - self.last_completed_break).max(TimeDelta::zero())
    }

    pub fn reset_time_since_last_break(&mut self, now: Time, reason: &str) {
        log::info!("Reset time since last break [{reason}]");
        self.last_completed_break = now;
    }

    pub fn can_snooze(&self, settings: &Settings) -> bool {
        settings.postpone_limit == 0 || self.postponed_count < settings.postpone_limit
    }

    /// Starts over with a new break period, unless breaks are disabled. During
    /// a break nothing changes, [`Self::end_popup_break`] schedules the next one.
    #[must_use]
    pub fn restart(&mut self, now: Time, settings: &Settings) -> Vec<Action> {
        let mut actions = Vec::new();
        if settings.breaks_enabled && !self.having_break {
            self.schedule_next_break(now, settings, &mut actions);
        }
        actions
    }

    /// Makes the break due immediately, it starts with the next tick.
    pub fn start_break_now(&mut self, now: Time) {
        self.started_manually = true;
        self.break_time = Some(now);
    }

    /// Has to be called when the break itself starts, after the announcement.
    pub fn start_break_tracking(&mut self, now: Time) {
        self.current_break_start = Some(now);
    }

    #[must_use]
    pub fn postpone_break(
        &mut self,
        now: Time,
        settings: &Settings,
        kind: Postpone,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        self.having_break = false;
        match kind {
            Postpone::Snooze => {
                self.postponed_count += 1;
                log::info!("Break snoozed [count={}]", self.postponed_count);
                self.schedule_in(
                    now,
                    settings.postpone_length_seconds,
                    &mut actions,
                    settings,
                );
            }
            Postpone::Skip => {
                log::info!("Break skipped");
                self.schedule_next_break(now, settings, &mut actions);
            }
        }
        actions
    }

    /// Has to be called after the popup was closed, no matter for what reason.
    #[must_use]
    pub fn end_popup_break(&mut self, now: Time, settings: &Settings) -> Vec<Action> {
        if let Some(start) = self.current_break_start.take() {
            let duration = now - start;
            let required = seconds(settings.break_length_seconds);
            if duration >= required / 2 {
                self.reset_time_since_last_break(now, "break completed");
            } else {
                log::info!("Break too short [duration={}s]", duration.num_seconds());
            }
        }

        log::info!("Break ended");
        self.started_manually = false;

        let mut actions = Vec::new();
        if !std::mem::take(&mut self.having_break) {
            // The break was postponed or withdrawn, so its time is already set.
            return actions;
        }
        if self.break_time.is_none_or(|time| time <= now) {
            self.schedule_next_break(now, settings, &mut actions);
        }
        actions
    }

    /// Whether the user is considered to be away.
    pub fn is_idle(&self, now: Time, system: SystemState, settings: &Settings) -> bool {
        if system.locked {
            let limit = idle_reset(settings).min(break_period(settings));
            return self.lock_start.is_some_and(|start| now - start >= limit);
        }
        settings.idle_reset_enabled
            && system.idle_seconds >= idle_reset(settings).num_seconds() as u64
    }

    /// Has to be called about once a second.
    #[must_use]
    pub fn tick(&mut self, now: Time, system: SystemState, settings: &Settings) -> Vec<Action> {
        let mut actions = Vec::new();
        self.run_tick(now, system, settings, &mut actions);
        self.last_tick = Some(now);
        actions
    }

    fn run_tick(
        &mut self,
        now: Time,
        system: SystemState,
        settings: &Settings,
        actions: &mut Vec<Action>,
    ) {
        let in_working_hours = is_in_working_hours(now, settings);
        let was_in_working_hours = self
            .last_tick
            .map_or(in_working_hours, |tick| is_in_working_hours(tick, settings));
        if !was_in_working_hours && in_working_hours {
            self.reset_time_since_last_break(now, "working hours started");
        }

        self.update_lock_state(now, system, settings, actions);
        if system.locked && self.having_break && self.current_break_start.is_none() {
            // Nobody is there to start it. The break is still due, so it's
            // treated like one that becomes due while the screen is locked.
            log::info!("Announcement withdrawn [screen locked]");
            self.having_break = false;
            actions.push(Action::ClosePopup);
        }
        let should_have_break = !self.having_break
            && settings.breaks_enabled
            && in_working_hours
            && !self.is_idle(now, system, settings);

        self.detect_sleep(now, settings, actions);

        if !should_have_break {
            if !self.having_break && self.break_time.is_some() {
                if self.is_idle(now, system, settings) {
                    // The user has already been away for the whole idle period.
                    self.idle_start = Some(now - idle_reset(settings));
                }
                self.break_time = None;
            }
            return;
        }

        match self.break_time {
            None => self.schedule_next_break(now, settings, actions),
            // While the screen is locked, a break that is due stays pending.
            Some(time) if now > time && !system.locked => self.start_break(now, settings, actions),
            Some(_) => {}
        }
    }

    fn update_lock_state(
        &mut self,
        now: Time,
        system: SystemState,
        settings: &Settings,
        actions: &mut Vec<Action>,
    ) {
        if system.locked {
            self.lock_start.get_or_insert(now);
            return;
        }
        let was_locked = self.lock_start.take().is_some();
        if was_locked
            && settings.reset_on_screen_lock
            && settings.breaks_enabled
            && !self.having_break
        {
            log::info!("Break timer reset [screen unlocked]");
            self.away_silently |= self.idle_start.take().is_some();
            self.schedule_next_break(now, settings, actions);
        }
    }

    /// Handles the time during which the computer was suspended. The pending
    /// break is dropped if that was long enough to count as a break.
    fn detect_sleep(&mut self, now: Time, settings: &Settings, actions: &mut Vec<Action>) {
        let break_period = break_period(settings);
        let since_last_tick = self
            .last_tick
            .map_or(TimeDelta::zero(), |tick| (now - tick).abs());

        if self
            .lock_start
            .is_some_and(|start| (now - start).abs() > break_period)
        {
            // After such a long time it's not helpful to tell the user about
            // the detected break, so forget when it started.
            self.idle_start = None;
            self.away_silently = true;
        } else if since_last_tick > break_period {
            self.lock_start = None;
            self.break_time = None;
            self.away_silently = true;
        } else if since_last_tick > idle_reset(settings) && settings.breaks_enabled {
            if self.having_break {
                // The next break gets scheduled when this one ends.
                self.away_silently = true;
                return;
            }
            if self.idle_start.is_none() {
                self.lock_start = None;
                self.idle_start = self.last_tick;
            }
            self.schedule_next_break(now, settings, actions);
        }
    }

    fn start_break(&mut self, now: Time, settings: &Settings, actions: &mut Vec<Action>) {
        log::info!("Break started [type={:?}]", settings.notification_type);
        match settings.notification_type {
            NotificationType::Notification => {
                actions.push(Action::Notify {
                    title: "Time for a break!".into(),
                    body: strip_html(&settings.break_message),
                });
                if settings.sound_type != SoundType::None {
                    actions.push(Action::PlayStartSound);
                }
                self.reset_time_since_last_break(now, "notification shown");
                self.schedule_next_break(now, settings, actions);
            }
            NotificationType::Popup => {
                self.having_break = true;
                actions.push(Action::ShowPopup {
                    immediately: settings.immediately_start_breaks || self.started_manually,
                });
            }
        }
    }

    /// Schedules a regular break, which is announced and can be snoozed as often
    /// as allowed.
    fn schedule_next_break(&mut self, now: Time, settings: &Settings, actions: &mut Vec<Action>) {
        self.postponed_count = 0;
        self.started_manually = false;
        self.schedule_in(now, settings.break_frequency_seconds, actions, settings);
    }

    fn schedule_in(
        &mut self,
        now: Time,
        delay_seconds: u32,
        actions: &mut Vec<Action>,
        settings: &Settings,
    ) {
        let idle_start = self.idle_start.take();
        if std::mem::take(&mut self.away_silently) || idle_start.is_some() {
            if let Some(start) = idle_start
                && settings.idle_reset_enabled
                && settings.idle_reset_notification
            {
                actions.push(Action::Notify {
                    title: "Break automatically detected".into(),
                    body: format!("Away for {}", format_duration(now - start)),
                });
            }
            self.postponed_count = 0;
            self.reset_time_since_last_break(now, "break detected by inactivity");
        }

        let time = now + seconds(delay_seconds);
        log::info!("Next break scheduled for {}", time.format("%H:%M:%S"));
        self.break_time = Some(time);
    }
}

pub fn is_in_working_hours(now: Time, settings: &Settings) -> bool {
    if !settings.working_hours_enabled {
        return true;
    }
    let minutes = now.hour() * 60 + now.minute();
    let day = settings.day(now.weekday().num_days_from_monday() as usize);
    day.enabled
        && day
            .ranges
            .iter()
            .any(|range| (range.from_minutes..=range.to_minutes).contains(&minutes))
}

fn seconds(seconds: u32) -> TimeDelta {
    TimeDelta::seconds(seconds.into())
}

fn break_period(settings: &Settings) -> TimeDelta {
    seconds(settings.break_frequency_seconds.max(1))
}

fn idle_reset(settings: &Settings) -> TimeDelta {
    seconds(settings.idle_reset_length_seconds.max(1))
}

fn format_duration(duration: TimeDelta) -> String {
    let seconds = duration.num_seconds().max(0);
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// Removes HTML tags, which break messages could contain in old versions of
/// the original app.
fn strip_html(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let Some(length) = rest[start..].find('>') else {
            break;
        };
        result.push_str(&rest[..start]);
        let tag = rest[start + 1..start + length].trim_end_matches('/').trim();
        if tag.eq_ignore_ascii_case("br") {
            result.push(' ');
        }
        rest = &rest[start + length + 1..];
    }
    result.push_str(rest);
    result.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::WorkingHoursRange;
    use chrono::TimeZone;

    const ACTIVE: SystemState = SystemState {
        locked: false,
        idle_seconds: 0,
    };
    const LOCKED: SystemState = SystemState {
        locked: true,
        idle_seconds: 0,
    };

    fn idle(seconds: u64) -> SystemState {
        SystemState {
            locked: false,
            idle_seconds: seconds,
        }
    }

    fn settings() -> Settings {
        Settings {
            working_hours_enabled: false,
            break_frequency_seconds: 1000,
            break_length_seconds: 100,
            postpone_length_seconds: 60,
            idle_reset_length_seconds: 300,
            idle_reset_notification: true,
            ..Settings::default()
        }
    }

    /// Drives a scheduler with a simulated clock.
    struct Simulation {
        scheduler: Scheduler,
        settings: Settings,
        now: Time,
    }

    impl Simulation {
        fn new(settings: Settings) -> Self {
            // A Wednesday.
            Self::starting_at(settings, 10, 0)
        }

        fn starting_at(settings: Settings, hour: u32, minute: u32) -> Self {
            let now = Local
                .with_ymd_and_hms(2025, 1, 15, hour, minute, 0)
                .unwrap();
            let mut scheduler = Scheduler::new(now);
            assert_eq!(scheduler.restart(now, &settings), []);
            Self {
                scheduler,
                settings,
                now,
            }
        }

        /// Ticks every second and returns all actions.
        fn run(&mut self, seconds: u64, system: SystemState) -> Vec<Action> {
            let mut actions = Vec::new();
            for _ in 0..seconds {
                self.now += TimeDelta::seconds(1);
                actions.extend(self.scheduler.tick(self.now, system, &self.settings));
            }
            actions
        }

        fn sleep(&mut self, seconds: i64) {
            self.now += TimeDelta::seconds(seconds);
        }

        fn seconds_since_last_break(&self) -> i64 {
            self.scheduler.time_since_last_break(self.now).num_seconds()
        }

        fn seconds_left(&self) -> Option<i64> {
            self.scheduler
                .break_time()
                .map(|time| (time - self.now).num_seconds())
        }

        fn end_popup(&mut self) {
            let actions = self.scheduler.end_popup_break(self.now, &self.settings);
            assert_eq!(actions, []);
        }
    }

    const POPUP: Action = Action::ShowPopup { immediately: false };

    #[test]
    fn popup_is_shown_after_the_break_period() {
        let mut sim = Simulation::new(settings());
        assert_eq!(sim.run(1000, ACTIVE), []);
        assert_eq!(sim.run(1, ACTIVE), [POPUP]);
        assert!(sim.scheduler.is_having_break());
        assert_eq!(sim.run(500, ACTIVE), []);

        sim.end_popup();
        assert!(!sim.scheduler.is_having_break());
        assert_eq!(sim.seconds_left(), Some(1000));
    }

    #[test]
    fn notification_schedules_the_next_break() {
        let mut sim = Simulation::new(Settings {
            notification_type: NotificationType::Notification,
            break_message: "Rest.<br/>Relax. <b>Now</b>".into(),
            ..settings()
        });
        assert_eq!(
            sim.run(1001, ACTIVE),
            [
                Action::Notify {
                    title: "Time for a break!".into(),
                    body: "Rest. Relax. Now".into(),
                },
                Action::PlayStartSound,
            ]
        );
        assert_eq!(sim.seconds_left(), Some(1000));
        assert!(!sim.scheduler.is_having_break());
    }

    #[test]
    fn break_started_manually_skips_the_announcement() {
        let mut sim = Simulation::new(settings());
        sim.run(10, ACTIVE);
        sim.scheduler.start_break_now(sim.now);
        assert_eq!(
            sim.run(1, ACTIVE),
            [Action::ShowPopup { immediately: true }]
        );
        sim.end_popup();
        assert_eq!(sim.run(1001, ACTIVE), [POPUP]);
    }

    #[test]
    fn restarting_withdraws_a_break_started_manually() {
        let mut sim = Simulation::new(settings());
        sim.run(10, ACTIVE);
        sim.scheduler.start_break_now(sim.now);
        assert_eq!(sim.scheduler.restart(sim.now, &sim.settings), []);
        assert_eq!(sim.seconds_left(), Some(1000));
        assert_eq!(sim.run(1001, ACTIVE), [POPUP]);
    }

    #[test]
    fn snoozing_is_limited_until_the_next_regular_break() {
        let mut sim = Simulation::new(Settings {
            postpone_limit: 1,
            ..settings()
        });
        sim.run(1001, ACTIVE);
        assert!(sim.scheduler.can_snooze(&sim.settings));
        let actions = sim
            .scheduler
            .postpone_break(sim.now, &sim.settings, Postpone::Snooze);
        assert_eq!(actions, []);
        sim.end_popup();
        assert_eq!(sim.seconds_left(), Some(60));

        assert_eq!(sim.run(61, ACTIVE), [POPUP]);
        assert!(!sim.scheduler.can_snooze(&sim.settings));
        sim.end_popup();
        assert!(sim.scheduler.can_snooze(&sim.settings));
    }

    #[test]
    fn restarting_during_a_break_keeps_the_next_one_regular() {
        let mut sim = Simulation::new(Settings {
            postpone_limit: 1,
            ..settings()
        });
        sim.run(1001, ACTIVE);
        let actions = sim
            .scheduler
            .postpone_break(sim.now, &sim.settings, Postpone::Snooze);
        assert_eq!(actions, []);
        sim.end_popup();
        assert_eq!(sim.run(61, ACTIVE), [POPUP]);

        assert_eq!(sim.scheduler.restart(sim.now, &sim.settings), []);
        assert_eq!(sim.run(50, ACTIVE), []);
        sim.end_popup();
        assert_eq!(sim.seconds_left(), Some(1000));
        assert!(sim.scheduler.can_snooze(&sim.settings));
    }

    #[test]
    fn restarting_while_snoozed_schedules_a_regular_break() {
        let mut sim = Simulation::new(Settings {
            postpone_limit: 1,
            ..settings()
        });
        sim.run(1001, ACTIVE);
        let actions = sim
            .scheduler
            .postpone_break(sim.now, &sim.settings, Postpone::Snooze);
        assert_eq!(actions, []);
        sim.end_popup();
        assert!(!sim.scheduler.can_snooze(&sim.settings));

        assert_eq!(sim.scheduler.restart(sim.now, &sim.settings), []);
        assert_eq!(sim.seconds_left(), Some(1000));
        assert!(sim.scheduler.can_snooze(&sim.settings));
    }

    #[test]
    fn skipping_schedules_a_regular_break() {
        let mut sim = Simulation::new(settings());
        sim.run(1001, ACTIVE);
        let actions = sim
            .scheduler
            .postpone_break(sim.now, &sim.settings, Postpone::Skip);
        assert_eq!(actions, []);
        sim.end_popup();
        assert_eq!(sim.seconds_left(), Some(1000));
    }

    #[test]
    fn only_long_enough_breaks_count_as_completed() {
        let mut sim = Simulation::new(settings());
        sim.run(1001, ACTIVE);
        sim.scheduler.start_break_tracking(sim.now);
        sim.run(49, ACTIVE);
        sim.end_popup();
        let since = sim.scheduler.time_since_last_break(sim.now);
        assert_eq!(since.num_seconds(), 1050);

        sim.run(1001, ACTIVE);
        sim.scheduler.start_break_tracking(sim.now);
        sim.run(50, ACTIVE);
        sim.end_popup();
        let since = sim.scheduler.time_since_last_break(sim.now);
        assert_eq!(since.num_seconds(), 0);
    }

    #[test]
    fn inactivity_resets_the_timer() {
        let mut sim = Simulation::new(settings());
        sim.run(500, ACTIVE);
        assert_eq!(sim.run(1, idle(300)), []);
        assert_eq!(sim.seconds_left(), None);
        assert_eq!(sim.run(2000, idle(2000)), []);

        assert_eq!(
            sim.run(1, ACTIVE),
            [Action::Notify {
                title: "Break automatically detected".into(),
                body: "Away for 00:38:21".into(),
            }]
        );
        assert_eq!(sim.seconds_left(), Some(1000));
    }

    #[test]
    fn inactivity_is_ignored_if_disabled() {
        let mut sim = Simulation::new(Settings {
            idle_reset_enabled: false,
            ..settings()
        });
        assert_eq!(sim.run(1001, idle(5000)), [POPUP]);
    }

    #[test]
    fn unlocking_the_screen_resets_the_timer() {
        let mut sim = Simulation::new(settings());
        sim.run(500, ACTIVE);
        assert_eq!(sim.run(10, LOCKED), []);
        assert_eq!(sim.seconds_left(), Some(490));
        assert_eq!(sim.run(1, ACTIVE), []);
        assert_eq!(sim.seconds_left(), Some(1000));
    }

    #[test]
    fn unlocking_the_screen_keeps_the_timer_if_disabled() {
        let mut sim = Simulation::new(Settings {
            reset_on_screen_lock: false,
            ..settings()
        });
        sim.run(500, ACTIVE);
        sim.run(10, LOCKED);
        sim.run(1, ACTIVE);
        assert_eq!(sim.seconds_left(), Some(489));
    }

    #[test]
    fn no_break_starts_while_the_screen_is_locked_for_long() {
        let mut sim = Simulation::new(settings());
        sim.run(100, ACTIVE);
        assert_eq!(sim.run(20_000, LOCKED), []);
        assert_eq!(sim.run(1, ACTIVE), []);
        assert_eq!(sim.seconds_left(), Some(1000));
    }

    #[test]
    fn no_break_starts_while_locked_if_the_break_period_is_short() {
        let mut sim = Simulation::new(Settings {
            break_frequency_seconds: 60,
            ..settings()
        });
        assert_eq!(sim.run(5000, LOCKED), []);
        assert_eq!(sim.run(1, ACTIVE), []);
        assert_eq!(sim.seconds_left(), Some(60));
    }

    #[test]
    fn break_due_shortly_after_locking_does_not_start() {
        let mut sim = Simulation::new(settings());
        sim.run(900, ACTIVE);
        assert_eq!(sim.run(290, LOCKED), []);
        assert!(!sim.scheduler.is_having_break());
        assert_eq!(sim.run(1, ACTIVE), []);
        assert_eq!(sim.seconds_left(), Some(1000));
    }

    #[test]
    fn break_due_while_locked_starts_after_unlocking_if_the_timer_is_kept() {
        let mut sim = Simulation::new(Settings {
            reset_on_screen_lock: false,
            ..settings()
        });
        sim.run(900, ACTIVE);
        assert_eq!(sim.run(290, LOCKED), []);
        assert_eq!(sim.run(1, ACTIVE), [POPUP]);
    }

    #[test]
    fn announcement_is_withdrawn_when_locking_the_screen() {
        for (reset_on_screen_lock, expected) in [(true, vec![]), (false, vec![POPUP])] {
            let mut sim = Simulation::new(Settings {
                reset_on_screen_lock,
                ..settings()
            });
            assert_eq!(sim.run(1001, ACTIVE), [POPUP]);
            sim.run(30, ACTIVE);
            assert_eq!(sim.run(1, LOCKED), [Action::ClosePopup]);
            sim.end_popup();
            assert_eq!(sim.run(200, LOCKED), []);
            assert_eq!(sim.run(1, ACTIVE), expected);
        }
    }

    #[test]
    fn locking_the_screen_does_not_interrupt_a_started_break() {
        let mut sim = Simulation::new(settings());
        sim.run(1001, ACTIVE);
        sim.scheduler.start_break_tracking(sim.now);
        assert_eq!(sim.run(100, LOCKED), []);
        assert!(sim.scheduler.is_having_break());
    }

    #[test]
    fn short_sleep_counts_as_inactivity() {
        let mut sim = Simulation::new(settings());
        sim.run(500, ACTIVE);
        sim.sleep(400);
        assert_eq!(
            sim.run(1, ACTIVE),
            [Action::Notify {
                title: "Break automatically detected".into(),
                body: "Away for 00:06:41".into(),
            }]
        );
        assert_eq!(sim.seconds_left(), Some(1000));
    }

    #[test]
    fn next_break_counts_from_the_end_of_a_break_interrupted_by_sleep() {
        for sleep in [400, 20_000] {
            let mut sim = Simulation::new(settings());
            sim.run(1001, ACTIVE);
            sim.sleep(sleep);
            assert_eq!(sim.run(50, ACTIVE), []);
            assert!(sim.scheduler.is_having_break());
            sim.end_popup();
            assert_eq!(sim.seconds_left(), Some(1000));
            assert_eq!(sim.seconds_since_last_break(), 0);
        }
    }

    #[test]
    fn long_sleep_resets_silently() {
        let mut sim = Simulation::new(settings());
        sim.run(500, ACTIVE);
        sim.sleep(20_000);
        assert_eq!(sim.run(1, ACTIVE), []);
        assert_eq!(sim.seconds_left(), Some(1000));
        assert_eq!(sim.seconds_since_last_break(), 0);
    }

    #[test]
    fn only_long_locks_reset_the_time_since_the_last_break() {
        for reset_on_screen_lock in [true, false] {
            for (lock_seconds, expected) in [(10, 511), (400, 0), (5000, 0)] {
                let mut sim = Simulation::new(Settings {
                    reset_on_screen_lock,
                    idle_reset_notification: false,
                    ..settings()
                });
                sim.run(500, ACTIVE);
                assert_eq!(sim.run(lock_seconds, LOCKED), []);
                assert_eq!(sim.run(1, ACTIVE), []);
                assert_eq!(
                    sim.seconds_since_last_break(),
                    expected,
                    "{lock_seconds} {reset_on_screen_lock}"
                );
            }
        }
    }

    #[test]
    fn breaks_are_limited_to_working_hours() {
        let mut with_hours = Settings {
            working_hours_enabled: true,
            ..settings()
        };
        with_hours.working_hours_wednesday.ranges = vec![
            WorkingHoursRange {
                from_minutes: 9 * 60,
                to_minutes: 10 * 60,
            },
            WorkingHoursRange {
                from_minutes: 11 * 60,
                to_minutes: 12 * 60,
            },
        ];
        let mut sim = Simulation::starting_at(with_hours, 9, 59);
        // The end of the range is inclusive.
        sim.run(119, ACTIVE);
        assert!(sim.seconds_left().is_some());
        sim.run(1, ACTIVE);
        assert_eq!(sim.seconds_left(), None);
        assert_eq!(sim.run(59 * 60 - 1, ACTIVE), []);
        assert_eq!(sim.seconds_left(), None);
        sim.run(1, ACTIVE);
        assert_eq!(sim.seconds_left(), Some(1000));
        let since = sim.scheduler.time_since_last_break(sim.now);
        assert_eq!(since.num_seconds(), 0);
    }

    #[test]
    fn disabled_day_has_no_working_hours() {
        let mut settings = Settings::default();
        let now = Local.with_ymd_and_hms(2025, 1, 15, 10, 0, 0).unwrap();
        assert!(is_in_working_hours(now, &settings));
        settings.working_hours_wednesday.enabled = false;
        assert!(!is_in_working_hours(now, &settings));
    }

    #[test]
    fn nothing_is_scheduled_while_disabled() {
        let mut sim = Simulation::new(Settings {
            breaks_enabled: false,
            ..settings()
        });
        assert_eq!(sim.run(5000, ACTIVE), []);
        assert_eq!(sim.seconds_left(), None);
    }

    #[test]
    fn html_is_stripped() {
        assert_eq!(strip_html("a<br>b<BR />c <i>d</i>"), "a b c d");
        assert_eq!(strip_html("1 < 2"), "1 < 2");
    }
}
