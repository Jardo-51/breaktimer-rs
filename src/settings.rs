//! User settings. The JSON representation is compatible with the one used by
//! the original Electron app.

use serde::{Deserialize, Serialize};

pub const DEFAULT_BACKGROUND_COLOR: &str = "#16a085";
pub const DEFAULT_TEXT_COLOR: &str = "#ffffff";
pub const DEFAULT_BACKDROP_OPACITY: f32 = 0.7;

pub const MINUTES_PER_DAY: u32 = 24 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NotificationType {
    Notification,
    Popup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SoundType {
    None,
    Gong,
    Blip,
    Bloop,
    Ping,
    Scifi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrayTextMode {
    TimeToNextBreak,
    TimeSinceLastBreak,
}

/// A time range within a day, in minutes since midnight. Both ends are inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkingHoursRange {
    pub from_minutes: u32,
    pub to_minutes: u32,
}

impl Default for WorkingHoursRange {
    fn default() -> Self {
        Self {
            from_minutes: 9 * 60,
            to_minutes: 18 * 60,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkingHours {
    pub enabled: bool,
    pub ranges: Vec<WorkingHoursRange>,
}

impl WorkingHours {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ranges: vec![WorkingHoursRange::default()],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub auto_launch: bool,
    pub breaks_enabled: bool,
    /// Text next to the tray icon is only supported on macOS. The setting is
    /// kept so that it survives a round trip through the config file.
    pub tray_text_enabled: bool,
    pub tray_text_mode: TrayTextMode,
    pub notification_type: NotificationType,
    pub break_frequency_seconds: u32,
    pub break_length_seconds: u32,
    pub postpone_length_seconds: u32,
    /// How many times in a row a break can be snoozed, 0 means no limit.
    pub postpone_limit: u32,
    pub working_hours_enabled: bool,
    pub working_hours_monday: WorkingHours,
    pub working_hours_tuesday: WorkingHours,
    pub working_hours_wednesday: WorkingHours,
    pub working_hours_thursday: WorkingHours,
    pub working_hours_friday: WorkingHours,
    pub working_hours_saturday: WorkingHours,
    pub working_hours_sunday: WorkingHours,
    pub idle_reset_enabled: bool,
    pub idle_reset_length_seconds: u32,
    pub idle_reset_notification: bool,
    pub reset_on_screen_lock: bool,
    pub sound_type: SoundType,
    pub break_sound_volume: f32,
    pub break_title: String,
    pub break_message: String,
    pub background_color: String,
    pub text_color: String,
    pub show_backdrop: bool,
    pub backdrop_opacity: f32,
    pub end_break_enabled: bool,
    pub skip_break_enabled: bool,
    pub postpone_break_enabled: bool,
    pub immediately_start_breaks: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_launch: true,
            breaks_enabled: true,
            tray_text_enabled: true,
            tray_text_mode: TrayTextMode::TimeToNextBreak,
            notification_type: NotificationType::Popup,
            break_frequency_seconds: 28 * 60,
            break_length_seconds: 2 * 60,
            postpone_length_seconds: 3 * 60,
            postpone_limit: 0,
            working_hours_enabled: true,
            working_hours_monday: WorkingHours::new(true),
            working_hours_tuesday: WorkingHours::new(true),
            working_hours_wednesday: WorkingHours::new(true),
            working_hours_thursday: WorkingHours::new(true),
            working_hours_friday: WorkingHours::new(true),
            working_hours_saturday: WorkingHours::new(false),
            working_hours_sunday: WorkingHours::new(false),
            idle_reset_enabled: true,
            idle_reset_length_seconds: 5 * 60,
            idle_reset_notification: false,
            reset_on_screen_lock: true,
            sound_type: SoundType::Gong,
            break_sound_volume: 1.0,
            break_title: "Time for a break.".into(),
            break_message: "Rest your eyes.\nStretch your legs.\nBreathe. Relax.".into(),
            background_color: DEFAULT_BACKGROUND_COLOR.into(),
            text_color: DEFAULT_TEXT_COLOR.into(),
            show_backdrop: true,
            backdrop_opacity: DEFAULT_BACKDROP_OPACITY,
            end_break_enabled: true,
            skip_break_enabled: false,
            postpone_break_enabled: true,
            immediately_start_breaks: false,
        }
    }
}

/// Labels of the days, in the order used by [`Settings::day`].
pub const DAY_LABELS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

impl Settings {
    /// Working hours of a day, where 0 is Monday.
    pub fn day(&self, index: usize) -> &WorkingHours {
        match index {
            0 => &self.working_hours_monday,
            1 => &self.working_hours_tuesday,
            2 => &self.working_hours_wednesday,
            3 => &self.working_hours_thursday,
            4 => &self.working_hours_friday,
            5 => &self.working_hours_saturday,
            6 => &self.working_hours_sunday,
            _ => panic!("invalid day index {index}"),
        }
    }

    pub fn day_mut(&mut self, index: usize) -> &mut WorkingHours {
        match index {
            0 => &mut self.working_hours_monday,
            1 => &mut self.working_hours_tuesday,
            2 => &mut self.working_hours_wednesday,
            3 => &mut self.working_hours_thursday,
            4 => &mut self.working_hours_friday,
            5 => &mut self.working_hours_saturday,
            6 => &mut self.working_hours_sunday,
            _ => panic!("invalid day index {index}"),
        }
    }
}

/// Parses a `#rrggbb` color.
pub fn parse_hex_color(value: &str) -> Option<[u8; 3]> {
    let digits = value.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

pub fn format_hex_color([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_uses_the_names_of_the_original_app() {
        let json = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(json["breakFrequencySeconds"], 1680);
        assert_eq!(json["notificationType"], "POPUP");
        assert_eq!(json["trayTextMode"], "TIME_TO_NEXT_BREAK");
        assert_eq!(json["soundType"], "GONG");
        assert_eq!(json["workingHoursMonday"]["ranges"][0]["fromMinutes"], 540);
    }

    #[test]
    fn floats_are_stored_without_rounding_noise() {
        let json = serde_json::to_string(&Settings::default()).unwrap();
        assert!(json.contains("\"backdropOpacity\":0.7,"), "{json}");
    }

    #[test]
    fn hex_colors() {
        assert_eq!(parse_hex_color("#16a085"), Some([0x16, 0xa0, 0x85]));
        assert_eq!(parse_hex_color("16A085"), Some([0x16, 0xa0, 0x85]));
        assert_eq!(parse_hex_color("#fff"), None);
        assert_eq!(parse_hex_color("#ééé"), None);
        assert_eq!(format_hex_color([0x16, 0xa0, 0x85]), "#16a085");
    }
}
