//! The windows that announce and show a break, on all monitors at once.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Local, TimeDelta};
use slint::platform::WindowEvent;
use slint::winit_030::WinitWindowAccessor;
use slint::{
    Color, ComponentHandle, PhysicalPosition, PhysicalSize, PlatformError, Timer, TimerMode,
};

use crate::platform::{self, Display};
use crate::settings::{DEFAULT_BACKGROUND_COLOR, DEFAULT_TEXT_COLOR, Settings};
use crate::ui::{self, AnnouncementWindow, BreakWindow};

/// How long the announcement waits before the countdown starts.
const GRACE_PERIOD: TimeDelta = TimeDelta::seconds(60);
/// Afterwards the break starts on its own.
const COUNTDOWN: TimeDelta = TimeDelta::seconds(60);
const UPDATE_INTERVAL: Duration = Duration::from_millis(100);
/// Longer times between updates mean that the computer was suspended.
const MAX_UPDATE_GAP: TimeDelta = TimeDelta::seconds(5);
/// Has to match the animations of the windows.
const CLOSE_ANIMATION: Duration = Duration::from_millis(500);

/// In logical pixels.
const ANNOUNCEMENT_HEIGHT: f32 = 80.0;
const ANNOUNCEMENT_TOP: f32 = 50.0;
const CARD_WIDTH: f32 = 500.0;
/// Space above and below the card, needed by its animation.
const CARD_MARGIN: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupEvent {
    /// The break itself starts, after the announcement.
    Started,
    Snoozed,
    Skipped,
    /// The break ended, either after its full length or by the user.
    Ended,
    /// All windows are gone. This is always the last event.
    Closed,
}

pub struct PopupOptions {
    pub settings: Settings,
    pub can_snooze: bool,
    pub time_since_last_break: TimeDelta,
    /// Start the break without announcing it.
    pub immediately: bool,
}

pub struct BreakPopup {
    options: PopupOptions,
    displays: Vec<Display>,
    phase: RefCell<Phase>,
    timer: Timer,
    last_update: Cell<DateTime<Local>>,
    on_event: Box<dyn Fn(PopupEvent)>,
}

enum Phase {
    Announcement {
        start: DateTime<Local>,
        windows: Vec<AnnouncementWindow>,
    },
    Break {
        start: DateTime<Local>,
        windows: Vec<BreakWindow>,
    },
    Closing {
        /// Kept open for the animation.
        _windows: Box<Phase>,
    },
    Closed,
}

impl BreakPopup {
    pub fn show(options: PopupOptions, on_event: impl Fn(PopupEvent) + 'static) -> Rc<Self> {
        let displays = platform::display::displays().unwrap_or_else(|error| {
            log::error!("Failed to determine the monitors: {error}");
            Vec::new()
        });
        let this = Rc::new(Self {
            options,
            displays,
            phase: RefCell::new(Phase::Closed),
            timer: Timer::default(),
            last_update: Cell::new(Local::now()),
            on_event: Box::new(on_event),
        });

        if this.options.immediately {
            this.start_break();
        } else {
            this.announce();
        }

        let weak = Rc::downgrade(&this);
        this.timer
            .start(TimerMode::Repeated, UPDATE_INTERVAL, move || {
                if let Some(this) = weak.upgrade() {
                    this.update();
                }
            });
        this
    }

    /// Closes the windows immediately.
    pub fn close(&self) {
        self.timer.stop();
        let phase = self.phase.replace(Phase::Closed);
        if !matches!(phase, Phase::Closed) {
            phase.hide_windows();
            (self.on_event)(PopupEvent::Closed);
        }
    }

    fn announce(self: &Rc<Self>) {
        let windows = self.open_windows(|display| self.open_announcement(display));
        *self.phase.borrow_mut() = Phase::Announcement {
            start: Local::now(),
            windows,
        };
        self.update();
    }

    fn is_announcing(&self) -> bool {
        matches!(*self.phase.borrow(), Phase::Announcement { .. })
    }

    fn start_break(self: &Rc<Self>) {
        let windows = self.open_windows(|display| self.open_break(display));
        let previous = self.phase.replace(Phase::Break {
            start: Local::now(),
            windows,
        });
        previous.hide_windows();
        (self.on_event)(PopupEvent::Started);
        self.update();
    }

    fn open_windows<T>(&self, open: impl Fn(Display) -> Result<T, PlatformError>) -> Vec<T> {
        self.displays
            .iter()
            .filter_map(|display| {
                ui::create_overlay(*display, || open(*display))
                    .inspect_err(|error| log::error!("Failed to open a break window: {error}"))
                    .ok()
            })
            .collect()
    }

    fn update(self: &Rc<Self>) {
        let now = Local::now();
        let gap = now - self.last_update.replace(now);
        let mut next = None;
        match &mut *self.phase.borrow_mut() {
            Phase::Announcement { start, windows } => {
                // Otherwise the break could start right after waking up, before
                // it's known whether the screen is locked.
                if gap.abs() > MAX_UPDATE_GAP {
                    *start += gap;
                }
                let elapsed = now - *start;
                let (message, progress) = announcement(elapsed);
                for window in windows {
                    window.set_message(message.as_str().into());
                    window.set_countdown_progress(progress);
                }
                if elapsed >= GRACE_PERIOD + COUNTDOWN {
                    next = Some(Next::StartBreak);
                }
            }
            Phase::Break { start, windows } => {
                let length = TimeDelta::seconds(self.options.settings.break_length_seconds.into());
                let elapsed = now - *start;
                for window in windows {
                    window.set_progress(fraction(elapsed, length));
                    window.set_time_left(format_time_left(length - elapsed).into());
                }
                if elapsed >= length {
                    next = Some(Next::End);
                }
            }
            Phase::Closing { .. } | Phase::Closed => {}
        }
        match next {
            Some(Next::StartBreak) => self.start_break(),
            Some(Next::End) => self.finish(PopupEvent::Ended),
            None => {}
        }
    }

    /// Reports an event and closes the windows after their animation.
    fn finish(self: &Rc<Self>, event: PopupEvent) {
        let phase = self.phase.replace(Phase::Closed);
        if matches!(phase, Phase::Closing { .. } | Phase::Closed) {
            // Can happen if the user clicks during the animation.
            *self.phase.borrow_mut() = phase;
            return;
        }
        phase.start_close_animation();
        *self.phase.borrow_mut() = Phase::Closing {
            _windows: Box::new(phase),
        };
        (self.on_event)(event);

        let weak = Rc::downgrade(self);
        self.timer
            .start(TimerMode::SingleShot, CLOSE_ANIMATION, move || {
                if let Some(this) = weak.upgrade() {
                    this.close();
                }
            });
    }

    fn open_announcement(
        self: &Rc<Self>,
        display: Display,
    ) -> Result<AnnouncementWindow, PlatformError> {
        let settings = &self.options.settings;
        let can_postpone = !settings.immediately_start_breaks;
        let can_snooze = can_postpone && settings.postpone_break_enabled && self.options.can_snooze;
        let can_skip = can_postpone && settings.skip_break_enabled;

        let window = AnnouncementWindow::new()?;
        window.set_details(format_time_since(self.options.time_since_last_break).into());
        window.set_primary_color(self.primary_color());
        window.set_text_color(self.text_color());
        window.set_can_snooze(can_snooze);
        window.set_can_skip(can_skip);

        let weak = Rc::downgrade(self);
        window.on_start(move || {
            let weak = weak.clone();
            // Deferred, because it drops the window that is handling the click.
            Timer::single_shot(Duration::ZERO, move || {
                if let Some(this) = weak.upgrade()
                    && this.is_announcing()
                {
                    this.start_break();
                }
            });
        });
        let weak = Rc::downgrade(self);
        window.on_snooze(move || {
            if let Some(this) = weak.upgrade() {
                this.finish(PopupEvent::Snoozed);
            }
        });
        let weak = Rc::downgrade(self);
        window.on_skip(move || {
            if let Some(this) = weak.upgrade() {
                this.finish(PopupEvent::Skipped);
            }
        });

        let width = match (can_snooze, can_skip) {
            (false, false) => 450.0,
            (true, true) => 570.0,
            _ => 500.0,
        };
        show_window(
            &window,
            display,
            move |_, scale| Area {
                width: (width * scale) as u32,
                height: (ANNOUNCEMENT_HEIGHT * scale) as u32,
                top: Some((ANNOUNCEMENT_TOP * scale) as i32),
            },
            |window| window.set_shown(true),
        )?;
        Ok(window)
    }

    fn open_break(self: &Rc<Self>, display: Display) -> Result<BreakWindow, PlatformError> {
        let settings = &self.options.settings;
        let show_backdrop = settings.show_backdrop;

        let window = BreakWindow::new()?;
        window.set_break_title(settings.break_title.as_str().into());
        window.set_message(settings.break_message.as_str().into());
        window.set_primary_color(self.primary_color());
        window.set_text_color(self.text_color());
        window.set_backdrop_color(darken(self.primary_color()));
        window.set_backdrop_opacity(if show_backdrop {
            settings.backdrop_opacity
        } else {
            0.0
        });
        window.set_can_end(settings.end_break_enabled);

        let weak = Rc::downgrade(self);
        window.on_end(move || {
            if let Some(this) = weak.upgrade() {
                this.finish(PopupEvent::Ended);
            }
        });

        show_window(
            &window,
            display,
            move |window: &BreakWindow, scale| {
                if show_backdrop {
                    Area {
                        width: display.width,
                        height: display.height,
                        top: Some(0),
                    }
                } else {
                    let height = window.get_card_height() + 2.0 * CARD_MARGIN;
                    Area {
                        width: (CARD_WIDTH * scale) as u32,
                        height: (height * scale).ceil() as u32,
                        top: None,
                    }
                }
            },
            |window| window.set_shown(true),
        )?;
        Ok(window)
    }

    fn primary_color(&self) -> Color {
        let color = &self.options.settings.background_color;
        ui::color_from_hex(color, DEFAULT_BACKGROUND_COLOR)
    }

    fn text_color(&self) -> Color {
        ui::color_from_hex(&self.options.settings.text_color, DEFAULT_TEXT_COLOR)
    }
}

enum Next {
    StartBreak,
    End,
}

impl Phase {
    fn start_close_animation(&self) {
        match self {
            Phase::Announcement { windows, .. } => {
                windows.iter().for_each(|window| window.set_shown(false));
            }
            Phase::Break { windows, .. } => {
                windows.iter().for_each(|window| window.set_shown(false));
            }
            Phase::Closing { .. } | Phase::Closed => {}
        }
    }

    fn hide_windows(&self) {
        fn hide(window: &impl ComponentHandle) {
            if let Err(error) = window.hide() {
                log::error!("Failed to close a break window: {error}");
            }
        }
        match self {
            Phase::Announcement { windows, .. } => windows.iter().for_each(hide),
            Phase::Break { windows, .. } => windows.iter().for_each(hide),
            Phase::Closing { _windows } => _windows.hide_windows(),
            Phase::Closed => {}
        }
    }
}

/// Size of a window in physical pixels. It's centered horizontally.
struct Area {
    width: u32,
    height: u32,
    /// Distance from the top of the display, or `None` to center the window.
    top: Option<i32>,
}

/// Shows a window at a certain place of a display. The scale factor is only
/// known once the window exists, so it's created hidden, and shown after it was
/// placed. Resizing a visible window would make it flicker. Its content is
/// transparent at first, `reveal` has to change that.
fn show_window<T: ComponentHandle + 'static>(
    component: &T,
    display: Display,
    area: impl Fn(&T, f32) -> Area + 'static,
    reveal: impl Fn(&T) + 'static,
) -> Result<(), PlatformError> {
    // The event loop creates the window, because creating the component has
    // registered it there.
    let weak = component.as_weak();
    slint::spawn_local(async move {
        let Some(component) = weak.upgrade() else {
            return;
        };
        // The result must not be kept, it would prevent closing the window.
        if let Err(error) = component.window().winit_window().await.map(drop) {
            log::error!("Failed to create a break window: {error}");
            return;
        }
        // The popup might have been closed in the meantime.
        drop(component);
        let Some(component) = weak.upgrade() else {
            return;
        };

        let window = component.window();
        if let Some(Err(error)) =
            window.with_winit_window(platform::display::set_transparent_background)
        {
            log::warn!("Failed to set the background of a break window: {error}");
        }
        // Slint only creates the conditional elements when the window is shown or
        // gets an event. Without them, the size of the content would be wrong.
        if let Err(error) = window.dispatch_event_with_result(WindowEvent::PointerExited) {
            log::warn!("Failed to update the content of a break window: {error}");
        }
        let area = area(&component, window.scale_factor());
        let left = (display.width as i32 - area.width as i32) / 2;
        let centered = (display.height as i32 - area.height as i32) / 2;
        window.set_size(PhysicalSize::new(area.width, area.height));
        window.set_position(PhysicalPosition::new(
            display.x + left,
            display.y + area.top.unwrap_or(centered),
        ));
        // Without this, GNOME on Wayland only accepts clicks within the size
        // that the window had when it was created.
        if let Some(Err(error)) = window.with_winit_window(|window| window.set_cursor_hittest(true))
        {
            log::warn!("Failed to update the clickable area of a break window: {error}");
        }
        if let Err(error) = component.show() {
            log::error!("Failed to show a break window: {error}");
            return;
        }
        if let Some(Err(error)) = window.with_winit_window(platform::display::overlay_shown) {
            log::warn!("Failed to set the style of a break window: {error}");
        }
        reveal(&component);
    })
    .map_err(|error| PlatformError::Other(error.to_string()))?;
    Ok(())
}

/// Returns the message and the progress of the countdown.
fn announcement(elapsed: TimeDelta) -> (String, f32) {
    if elapsed < GRACE_PERIOD {
        return ("Start your break when ready...".into(), 0.0);
    }
    let counted = elapsed - GRACE_PERIOD;
    let seconds = seconds_rounded_up(COUNTDOWN - counted);
    (
        format!("Break starting in {seconds}s..."),
        fraction(counted, COUNTDOWN),
    )
}

fn fraction(part: TimeDelta, whole: TimeDelta) -> f32 {
    if whole <= TimeDelta::zero() {
        return 1.0;
    }
    (part.num_milliseconds() as f32 / whole.num_milliseconds() as f32).clamp(0.0, 1.0)
}

fn seconds_rounded_up(time: TimeDelta) -> i64 {
    (time.num_milliseconds().max(0) + 999) / 1000
}

fn format_time_left(time: TimeDelta) -> String {
    let seconds = time.num_seconds().max(0);
    format!("{:02} : {:02}", seconds / 60, seconds % 60)
}

fn format_time_since(time: TimeDelta) -> String {
    let minutes = time.num_minutes();
    match (minutes / 60, minutes % 60) {
        (0, 0) => "Less than 1m since last break".into(),
        (0, minutes) => format!("{minutes}m since last break"),
        (hours, 0) => format!("{hours}h since last break"),
        (hours, minutes) => format!("{hours}h {minutes}m since last break"),
    }
}

fn darken(color: Color) -> Color {
    let darken = |channel| (f32::from(channel) * 0.3) as u8;
    Color::from_rgb_u8(
        darken(color.red()),
        darken(color.green()),
        darken(color.blue()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcement_counts_down_after_the_grace_period() {
        let at = |millis| announcement(TimeDelta::milliseconds(millis));
        assert_eq!(at(59_999), ("Start your break when ready...".into(), 0.0));
        assert_eq!(at(60_000), ("Break starting in 60s...".into(), 0.0));
        assert_eq!(at(90_000), ("Break starting in 30s...".into(), 0.5));
        assert_eq!(at(119_900).0, "Break starting in 1s...");
    }

    #[test]
    fn times() {
        let left = |seconds| format_time_left(TimeDelta::seconds(seconds));
        assert_eq!(left(125), "02 : 05");
        assert_eq!(left(5400), "90 : 00");
        assert_eq!(left(-3), "00 : 00");

        let since = |minutes| format_time_since(TimeDelta::minutes(minutes));
        assert_eq!(since(0), "Less than 1m since last break");
        assert_eq!(since(28), "28m since last break");
        assert_eq!(since(120), "2h since last break");
        assert_eq!(since(61), "1h 1m since last break");
    }

    #[test]
    fn fraction_is_always_valid() {
        let seconds = TimeDelta::seconds;
        assert_eq!(fraction(seconds(1), seconds(4)), 0.25);
        assert_eq!(fraction(seconds(5), seconds(4)), 1.0);
        assert_eq!(fraction(seconds(0), seconds(0)), 1.0);
    }
}
