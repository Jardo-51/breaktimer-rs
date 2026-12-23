use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, PlatformError, VecModel};

use crate::settings::{
    DAY_LABELS, DEFAULT_BACKDROP_OPACITY, DEFAULT_BACKGROUND_COLOR, DEFAULT_TEXT_COLOR,
    MINUTES_PER_DAY, NotificationType, Settings, SoundType, WorkingHours, WorkingHoursRange,
};
use crate::ui::{self, ColorFormat, DayHours, SettingsDraft, TimeRange};

/// The options in the order in which the user interface shows them.
const NOTIFICATION_TYPES: [NotificationType; 2] =
    [NotificationType::Popup, NotificationType::Notification];
const SOUND_TYPES: [SoundType; 6] = [
    SoundType::None,
    SoundType::Gong,
    SoundType::Blip,
    SoundType::Bloop,
    SoundType::Ping,
    SoundType::Scifi,
];

pub enum SettingsEvent {
    /// Has to be answered with [`SettingsWindow::finish_save`].
    Save(Box<Settings>),
    PlaySound(SoundType, f32),
    WelcomeAccepted,
    Closed,
}

pub struct SettingsWindow {
    window: ui::SettingsWindow,
    days: Rc<VecModel<DayHours>>,
    saved: RefCell<Settings>,
    draft: RefCell<Settings>,
    /// The app then uses settings that it would lose when it quits, so saving
    /// has to stay possible even if the user takes the changes back.
    save_failed: Cell<bool>,
}

impl SettingsWindow {
    pub fn new(
        settings: Settings,
        show_welcome: bool,
        on_event: impl Fn(SettingsEvent) + 'static,
    ) -> Result<Rc<Self>, PlatformError> {
        let window = ui::SettingsWindow::new()?;
        let days = Rc::new(VecModel::from_iter(
            (0..DAY_LABELS.len()).map(|day| day_to_ui(day, settings.day(day))),
        ));
        window.set_draft(settings_to_ui(&settings));
        window.set_days(days.clone().into());
        window.set_show_welcome(show_welcome);

        let this = Rc::new(Self {
            window,
            days,
            saved: RefCell::new(settings.clone()),
            draft: RefCell::new(settings),
            save_failed: Cell::new(false),
        });
        this.connect(Rc::new(on_event));
        Ok(this)
    }

    /// Shows the window, or brings it to the front if it's already visible.
    pub fn show(&self) -> Result<(), PlatformError> {
        ui::show_in_front(&self.window)
    }

    /// Takes over a change of the settings that was made elsewhere.
    pub fn set_breaks_enabled(&self, enabled: bool) {
        self.saved.borrow_mut().breaks_enabled = enabled;
        self.draft.borrow_mut().breaks_enabled = enabled;
        let mut draft = self.window.get_draft();
        draft.breaks_enabled = enabled;
        self.window.set_draft(draft);
    }

    /// Tells the user whether the settings could be saved. If not, they can be
    /// saved again.
    pub fn finish_save(&self, success: bool) {
        self.save_failed.set(!success);
        if success {
            *self.saved.borrow_mut() = self.draft.borrow().clone();
            self.update_dirty();
            self.window.invoke_show_message("Settings saved".into());
        } else {
            self.window
                .invoke_show_message("Failed to save the settings".into());
        }
    }

    fn connect(self: &Rc<Self>, on_event: Rc<dyn Fn(SettingsEvent)>) {
        // Handlers must not keep the window alive, because it owns them.
        macro_rules! handler {
            (|$this:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = Rc::downgrade(self);
                move |$($arg),*| {
                    if let Some($this) = weak.upgrade() {
                        $body
                    }
                }
            }};
        }
        let window = &self.window;

        let colors = window.global::<ColorFormat>();
        colors.on_to_hex(|color| ui::color_to_hex(color).into());
        colors.on_from_hex(|text, fallback| ui::color_from_hex(&text, &ui::color_to_hex(fallback)));

        window.on_edited(handler!(|this| {
            update_from_ui(&mut this.draft.borrow_mut(), &this.window.get_draft());
            this.update_dirty();
        }));
        window.on_reset_colors(handler!(|this| {
            {
                let mut draft = this.draft.borrow_mut();
                draft.background_color = DEFAULT_BACKGROUND_COLOR.into();
                draft.text_color = DEFAULT_TEXT_COLOR.into();
                draft.backdrop_opacity = DEFAULT_BACKDROP_OPACITY;
                this.window.set_draft(settings_to_ui(&draft));
            }
            this.update_dirty();
        }));

        window.on_set_day_enabled(handler!(|this, day, enabled| {
            this.edit_day(day, |hours| hours.enabled = enabled);
        }));
        window.on_set_range(handler!(|this, day, index, range| {
            this.edit_day(day, |hours| {
                if let Some(current) = hours.ranges.get_mut(index as usize) {
                    *current = adjust_range(*current, range_from_ui(range));
                }
            });
        }));
        window.on_add_range(handler!(|this, day| {
            this.edit_day(day, |hours| {
                hours.ranges.push(WorkingHoursRange::default());
            });
        }));
        window.on_remove_range(handler!(|this, day, index| {
            this.edit_day(day, |hours| {
                if hours.ranges.len() > 1 && (index as usize) < hours.ranges.len() {
                    hours.ranges.remove(index as usize);
                }
            });
        }));
        window.on_copy_day(handler!(|this, source, targets| {
            let hours = this.draft.borrow().day(source as usize).clone();
            for (day, selected) in targets.iter().enumerate().take(DAY_LABELS.len()) {
                if selected {
                    this.edit_day(day as i32, |target| *target = hours.clone());
                }
            }
        }));

        let events = on_event.clone();
        window.on_save(handler!(|this| {
            let settings = this.draft.borrow().clone();
            events(SettingsEvent::Save(Box::new(settings)));
        }));
        let events = on_event.clone();
        window.on_play_sound(handler!(|this| {
            let (sound, volume) = {
                let draft = this.draft.borrow();
                (draft.sound_type, draft.break_sound_volume)
            };
            events(SettingsEvent::PlaySound(sound, volume));
        }));
        let events = on_event.clone();
        window.on_welcome_accepted(move || events(SettingsEvent::WelcomeAccepted));
        window.window().on_close_requested(move || {
            on_event(SettingsEvent::Closed);
            CloseRequestResponse::HideWindow
        });
    }

    fn edit_day(&self, day: i32, edit: impl FnOnce(&mut WorkingHours)) {
        let day = day as usize;
        {
            let mut draft = self.draft.borrow_mut();
            let hours = draft.day_mut(day);
            edit(hours);
            self.update_day_model(day, hours);
        }
        self.update_dirty();
    }

    /// Changes as little as possible, because replacing a row would recreate
    /// the input that the user is typing in.
    fn update_day_model(&self, day: usize, hours: &WorkingHours) {
        let mut row = self.days.row_data(day).expect("there is a row per day");
        let ranges = row
            .ranges
            .as_any()
            .downcast_ref::<VecModel<TimeRange>>()
            .expect("created by day_to_ui");
        while ranges.row_count() > hours.ranges.len() {
            ranges.remove(ranges.row_count() - 1);
        }
        for (index, range) in hours.ranges.iter().enumerate() {
            let range = range_to_ui(range);
            match ranges.row_data(index) {
                None => ranges.push(range),
                Some(current) if current != range => ranges.set_row_data(index, range),
                Some(_) => {}
            }
        }
        if row.enabled != hours.enabled {
            row.enabled = hours.enabled;
            self.days.set_row_data(day, row);
        }
    }

    fn update_dirty(&self) {
        let dirty = self.save_failed.get() || *self.draft.borrow() != *self.saved.borrow();
        self.window.set_dirty(dirty);
    }
}

/// Prevents ranges that end before they start.
fn adjust_range(current: WorkingHoursRange, new: WorkingHoursRange) -> WorkingHoursRange {
    if new.from_minutes < new.to_minutes {
        new
    } else if new.from_minutes != current.from_minutes {
        // Move the end along with the start.
        let last_minute = MINUTES_PER_DAY - 1;
        WorkingHoursRange {
            from_minutes: new.from_minutes.min(last_minute),
            to_minutes: (new.from_minutes + 30).min(last_minute),
        }
    } else {
        current
    }
}

fn day_to_ui(day: usize, hours: &WorkingHours) -> DayHours {
    DayHours {
        label: DAY_LABELS[day].into(),
        enabled: hours.enabled,
        ranges: ModelRc::new(VecModel::from_iter(hours.ranges.iter().map(range_to_ui))),
    }
}

fn range_to_ui(range: &WorkingHoursRange) -> TimeRange {
    TimeRange {
        from_minutes: range.from_minutes as i32,
        to_minutes: range.to_minutes as i32,
    }
}

fn range_from_ui(range: TimeRange) -> WorkingHoursRange {
    WorkingHoursRange {
        from_minutes: range.from_minutes.max(0) as u32,
        to_minutes: range.to_minutes.max(0) as u32,
    }
}

fn index_of<T: PartialEq>(options: &[T], value: T) -> i32 {
    options
        .iter()
        .position(|option| *option == value)
        .unwrap_or(0) as i32
}

fn settings_to_ui(settings: &Settings) -> SettingsDraft {
    SettingsDraft {
        auto_launch: settings.auto_launch,
        breaks_enabled: settings.breaks_enabled,
        notification_type: index_of(&NOTIFICATION_TYPES, settings.notification_type),
        break_frequency: settings.break_frequency_seconds as i32,
        break_length: settings.break_length_seconds as i32,
        postpone_length: settings.postpone_length_seconds as i32,
        postpone_limit: settings.postpone_limit as i32,
        working_hours_enabled: settings.working_hours_enabled,
        idle_reset_enabled: settings.idle_reset_enabled,
        idle_reset_length: settings.idle_reset_length_seconds as i32,
        idle_reset_notification: settings.idle_reset_notification,
        reset_on_screen_lock: settings.reset_on_screen_lock,
        sound_type: index_of(&SOUND_TYPES, settings.sound_type),
        sound_volume: settings.break_sound_volume,
        break_title: settings.break_title.as_str().into(),
        break_message: settings.break_message.as_str().into(),
        background_color: ui::color_from_hex(&settings.background_color, DEFAULT_BACKGROUND_COLOR),
        text_color: ui::color_from_hex(&settings.text_color, DEFAULT_TEXT_COLOR),
        show_backdrop: settings.show_backdrop,
        backdrop_opacity: settings.backdrop_opacity,
        end_break_enabled: settings.end_break_enabled,
        skip_break_enabled: settings.skip_break_enabled,
        postpone_break_enabled: settings.postpone_break_enabled,
        immediately_start_breaks: settings.immediately_start_breaks,
    }
}

/// Updates everything except for the working hours, which have own callbacks.
fn update_from_ui(settings: &mut Settings, draft: &SettingsDraft) {
    settings.auto_launch = draft.auto_launch;
    settings.breaks_enabled = draft.breaks_enabled;
    settings.notification_type = NOTIFICATION_TYPES[draft.notification_type as usize];
    settings.break_frequency_seconds = draft.break_frequency as u32;
    settings.break_length_seconds = draft.break_length as u32;
    settings.postpone_length_seconds = draft.postpone_length as u32;
    settings.postpone_limit = draft.postpone_limit as u32;
    settings.working_hours_enabled = draft.working_hours_enabled;
    settings.idle_reset_enabled = draft.idle_reset_enabled;
    settings.idle_reset_length_seconds = draft.idle_reset_length as u32;
    settings.idle_reset_notification = draft.idle_reset_notification;
    settings.reset_on_screen_lock = draft.reset_on_screen_lock;
    settings.sound_type = SOUND_TYPES[draft.sound_type as usize];
    settings.break_sound_volume = draft.sound_volume;
    settings.break_title = draft.break_title.as_str().into();
    settings.break_message = draft.break_message.as_str().into();
    settings.show_backdrop = draft.show_backdrop;
    settings.backdrop_opacity = draft.backdrop_opacity;
    settings.end_break_enabled = draft.end_break_enabled;
    settings.skip_break_enabled = draft.skip_break_enabled;
    settings.postpone_break_enabled = draft.postpone_break_enabled;
    settings.immediately_start_breaks = draft.immediately_start_breaks;

    // The spelling of a color can differ, for example by using upper case.
    let update_color = |setting: &mut String, color, default| {
        if ui::color_from_hex(setting, default) != color {
            *setting = ui::color_to_hex(color);
        }
    };
    update_color(
        &mut settings.background_color,
        draft.background_color,
        DEFAULT_BACKGROUND_COLOR,
    );
    update_color(
        &mut settings.text_color,
        draft.text_color,
        DEFAULT_TEXT_COLOR,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(from_minutes: u32, to_minutes: u32) -> WorkingHoursRange {
        WorkingHoursRange {
            from_minutes,
            to_minutes,
        }
    }

    #[test]
    fn ranges_stay_valid() {
        let current = range(540, 1080);
        assert_eq!(adjust_range(current, range(600, 1080)), range(600, 1080));
        assert_eq!(adjust_range(current, range(1100, 1080)), range(1100, 1130));
        assert_eq!(adjust_range(current, range(1430, 1080)), range(1430, 1439));
        assert_eq!(adjust_range(current, range(540, 500)), current);
    }

    #[test]
    fn settings_survive_the_conversion() {
        let mut settings = Settings {
            notification_type: NotificationType::Notification,
            sound_type: SoundType::Ping,
            break_sound_volume: 0.35,
            background_color: "#ABCDEF".into(),
            postpone_limit: 3,
            ..Settings::default()
        };
        let original = settings.clone();
        update_from_ui(&mut settings, &settings_to_ui(&original));
        assert_eq!(settings, original);
    }

    #[test]
    fn changed_colors_are_stored() {
        let mut settings = Settings::default();
        let mut draft = settings_to_ui(&settings);
        draft.background_color = slint::Color::from_rgb_u8(1, 2, 255);
        update_from_ui(&mut settings, &draft);
        assert_eq!(settings.background_color, "#0102ff");
    }
}
