//! Persistence of the settings and of the other state that survives restarts.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::settings::{DAY_LABELS, Settings};

const FILE_NAME: &str = "config.json";

/// Version of the settings format, shared with the original Electron app.
const SETTINGS_VERSION: u64 = 2;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Data {
    settings: Settings,
    /// Whether the user has confirmed the welcome message.
    app_initialized: bool,
    settings_version: u64,
    /// When breaks get enabled again, as milliseconds since the Unix epoch.
    disable_end_time: Option<i64>,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            app_initialized: false,
            settings_version: SETTINGS_VERSION,
            disable_end_time: None,
        }
    }
}

pub struct Store {
    path: PathBuf,
    data: Data,
    first_run: bool,
}

impl Store {
    /// Loads the config from `dir`. If there is none yet, the settings are
    /// taken over from the config of the original app in `legacy_dir`, which
    /// is never modified.
    pub fn load(dir: &Path, legacy_dir: &Path) -> Self {
        let path = dir.join(FILE_NAME);
        let (data, first_run) = match read_json(&path) {
            Ok(Some(value)) => (Data::from_json(value), false),
            Ok(None) => (import_legacy(&legacy_dir.join(FILE_NAME)), true),
            Err(error) => {
                log::error!("Failed to read {}: {error}", path.display());
                let backup = path.with_extension("json.invalid");
                match fs::rename(&path, &backup) {
                    Ok(()) => log::info!("Kept the invalid config as {}", backup.display()),
                    Err(error) => log::error!("Failed to back up the invalid config: {error}"),
                }
                (Data::default(), false)
            }
        };
        Self {
            path,
            data,
            first_run,
        }
    }

    /// Whether there was no config at startup.
    pub fn is_first_run(&self) -> bool {
        self.first_run
    }

    pub fn settings(&self) -> &Settings {
        &self.data.settings
    }

    /// `disable_end_time` is when breaks get enabled again. Both are written
    /// at once, so that the config is always consistent. Returns whether that
    /// worked.
    pub fn set_settings(
        &mut self,
        settings: Settings,
        disable_end_time: Option<DateTime<Local>>,
    ) -> bool {
        self.data.settings = settings;
        self.data.disable_end_time = disable_end_time.map(|time| time.timestamp_millis());
        self.save()
    }

    pub fn is_app_initialized(&self) -> bool {
        self.data.app_initialized
    }

    pub fn set_app_initialized(&mut self) {
        self.data.app_initialized = true;
        self.save();
    }

    pub fn disable_end_time(&self) -> Option<DateTime<Local>> {
        self.data
            .disable_end_time
            .and_then(DateTime::from_timestamp_millis)
            .map(|time| time.with_timezone(&Local))
    }

    /// Returns whether the config could be written. Errors are logged.
    pub fn save(&self) -> bool {
        write_json(&self.path, &self.data)
            .inspect_err(|error| log::error!("Failed to write {}: {error}", self.path.display()))
            .is_ok()
    }
}

impl Data {
    fn from_json(mut value: Value) -> Self {
        let settings = value.get_mut("settings").map(Value::take);
        let version = value["settingsVersion"].as_u64().unwrap_or(0);
        Self {
            settings: settings_from_json(settings.unwrap_or_default(), version),
            app_initialized: value["appInitialized"].as_bool().unwrap_or(false),
            settings_version: version.max(SETTINGS_VERSION),
            disable_end_time: value["disableEndTime"].as_i64(),
        }
    }
}

fn import_legacy(path: &Path) -> Data {
    match read_json(path) {
        Ok(Some(value)) => {
            log::info!("Importing settings from {}", path.display());
            let legacy = Data::from_json(value);
            Data {
                // Without it, breaks that were only disabled temporarily would
                // stay disabled.
                disable_end_time: legacy
                    .disable_end_time
                    .filter(|_| !legacy.settings.breaks_enabled),
                settings: legacy.settings,
                ..Data::default()
            }
        }
        Ok(None) => Data::default(),
        Err(error) => {
            log::warn!("Failed to import {}: {error}", path.display());
            Data::default()
        }
    }
}

/// Returns `None` if the file doesn't exist.
fn read_json(path: &Path) -> io::Result<Option<Value>> {
    let content = match fs::read(path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let value: Value = serde_json::from_slice(&content)?;
    if value.is_object() {
        Ok(Some(value))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a JSON object",
        ))
    }
}

/// Replaces the file atomically, so that a crash can't leave a partial config.
fn write_json(path: &Path, data: &Data) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_vec_pretty(data)?)?;
    fs::rename(&temporary, path)
}

fn settings_from_json(value: Value, version: u64) -> Settings {
    let Value::Object(mut stored) = value else {
        return Settings::default();
    };
    if version < 1 {
        migrate_working_hours(&mut stored);
    }
    if version < 2 {
        migrate_dates_to_seconds(&mut stored);
    }

    match Settings::deserialize(&Value::Object(stored.clone())) {
        Ok(settings) => settings,
        Err(error) => {
            log::warn!("Some settings are invalid and will be reset: {error}");
            keep_valid_settings(stored)
        }
    }
}

/// Takes over the settings one by one, using the defaults for the invalid ones.
fn keep_valid_settings(stored: Map<String, Value>) -> Settings {
    let mut settings = Settings::default();
    let mut valid = Map::new();
    for (key, value) in stored {
        valid.insert(key.clone(), value);
        match Settings::deserialize(&Value::Object(valid.clone())) {
            Ok(parsed) => settings = parsed,
            Err(_) => {
                valid.remove(&key);
            }
        }
    }
    settings
}

/// Version 1: a single time range shared by all days became a list of ranges
/// for each day.
fn migrate_working_hours(settings: &mut Map<String, Value>) {
    if !matches!(settings.get("workingHoursMonday"), Some(Value::Bool(_))) {
        return;
    }
    let from = settings.remove("workingHoursFrom");
    let to = settings.remove("workingHoursTo");
    let ranges = match (seconds_of_day(from.as_ref()), seconds_of_day(to.as_ref())) {
        (Some(from), Some(to)) => json!([{ "fromMinutes": from / 60, "toMinutes": to / 60 }]),
        _ => json!([crate::settings::WorkingHoursRange::default()]),
    };
    for day in DAY_LABELS {
        let key = format!("workingHours{day}");
        let enabled = settings.get(&key).and_then(Value::as_bool).unwrap_or(false);
        settings.insert(key, json!({ "enabled": enabled, "ranges": ranges }));
    }
}

/// Version 2: durations used to be stored as the time of day of a date.
fn migrate_dates_to_seconds(settings: &mut Map<String, Value>) {
    for key in [
        "breakFrequency",
        "breakLength",
        "postponeLength",
        "idleResetLength",
    ] {
        let Some(seconds) = seconds_of_day(settings.remove(key).as_ref()) else {
            continue;
        };
        settings
            .entry(format!("{key}Seconds"))
            .or_insert(json!(seconds));
    }
}

fn seconds_of_day(date: Option<&Value>) -> Option<u32> {
    let date = DateTime::parse_from_rfc3339(date?.as_str()?).ok()?;
    Some(date.with_timezone(&Local).num_seconds_from_midnight())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{SoundType, WorkingHoursRange};
    use chrono::TimeZone;

    fn date(hour: u32, minute: u32, second: u32) -> String {
        Local
            .with_ymd_and_hms(2020, 1, 15, hour, minute, second)
            .unwrap()
            .to_utc()
            .to_rfc3339()
    }

    #[test]
    fn missing_config_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::load(&dir.path().join("new"), &dir.path().join("old"));
        assert!(store.is_first_run());
        assert!(!store.is_app_initialized());
        assert_eq!(*store.settings(), Settings::default());
    }

    #[test]
    fn saved_state_is_loaded_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path(), &dir.path().join("old"));
        let settings = Settings {
            break_title: "Pause".into(),
            backdrop_opacity: 0.35,
            ..Settings::default()
        };
        let end = Local::now();
        store.set_settings(settings.clone(), Some(end));
        store.set_app_initialized();

        let store = Store::load(dir.path(), &dir.path().join("old"));
        assert!(!store.is_first_run());
        assert!(store.is_app_initialized());
        assert_eq!(*store.settings(), settings);
        assert_eq!(
            store.disable_end_time().unwrap().timestamp_millis(),
            end.timestamp_millis()
        );
    }

    #[test]
    fn end_time_is_cleared_together_with_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path(), &dir.path().join("old"));
        store.set_settings(Settings::default(), Some(Local::now()));
        store.set_settings(Settings::default(), None);
        assert_eq!(store.disable_end_time(), None);

        let store = Store::load(dir.path(), &dir.path().join("old"));
        assert_eq!(store.disable_end_time(), None);
    }

    #[test]
    fn settings_of_the_original_app_are_imported() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("BreakTimer");
        fs::create_dir(&legacy).unwrap();
        let content = json!({
            "settings": { "breakFrequencySeconds": 3600, "soundType": "PING", "breakSoundVolume": 1 },
            "appInitialized": true,
            "settingsVersion": 2,
            "disableEndTime": 5,
        })
        .to_string();
        fs::write(legacy.join(FILE_NAME), &content).unwrap();

        let store = Store::load(&dir.path().join("new"), &legacy);
        store.save();
        assert!(store.is_first_run());
        assert_eq!(store.settings().break_frequency_seconds, 3600);
        assert_eq!(store.settings().sound_type, SoundType::Ping);
        assert_eq!(store.settings().break_length_seconds, 120);
        assert!(!store.is_app_initialized());
        assert_eq!(store.disable_end_time(), None);
        assert_eq!(fs::read_to_string(legacy.join(FILE_NAME)).unwrap(), content);
    }

    #[test]
    fn temporarily_disabled_breaks_are_imported_with_their_end_time() {
        let dir = tempfile::tempdir().unwrap();
        let content = json!({
            "settings": { "breaksEnabled": false },
            "settingsVersion": 2,
            "disableEndTime": 1_750_000_000_000_i64,
        });
        fs::write(dir.path().join(FILE_NAME), content.to_string()).unwrap();

        let store = Store::load(&dir.path().join("new"), dir.path());
        assert!(!store.settings().breaks_enabled);
        assert_eq!(
            store.disable_end_time().unwrap().timestamp_millis(),
            1_750_000_000_000
        );
    }

    #[test]
    fn old_formats_are_migrated() {
        let settings = settings_from_json(
            json!({
                "workingHoursMonday": true,
                "workingHoursTuesday": false,
                "workingHoursFrom": date(8, 30, 0),
                "workingHoursTo": date(17, 0, 0),
                "breakFrequency": date(0, 45, 10),
                "breakLength": date(1, 0, 0),
            }),
            0,
        );
        assert!(settings.working_hours_monday.enabled);
        assert!(!settings.working_hours_tuesday.enabled);
        assert_eq!(
            settings.working_hours_monday.ranges,
            [WorkingHoursRange {
                from_minutes: 510,
                to_minutes: 1020
            }]
        );
        assert_eq!(settings.break_frequency_seconds, 45 * 60 + 10);
        assert_eq!(settings.break_length_seconds, 3600);
        assert_eq!(settings.postpone_length_seconds, 180);
    }

    #[test]
    fn invalid_settings_do_not_affect_the_others() {
        let settings = settings_from_json(
            json!({ "soundType": "NOPE", "breakTitle": "Pause", "breakLengthSeconds": -1 }),
            2,
        );
        assert_eq!(settings.break_title, "Pause");
        assert_eq!(settings.sound_type, SoundType::Gong);
        assert_eq!(settings.break_length_seconds, 120);
    }

    #[test]
    fn failure_to_save_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let config_dir = dir.path().join("new");
        let mut store = Store::load(&config_dir, &dir.path().join("old"));
        fs::write(&config_dir, "not a directory").unwrap();
        assert!(!store.set_settings(Settings::default(), None));

        fs::remove_file(&config_dir).unwrap();
        assert!(store.set_settings(Settings::default(), None));
    }

    #[test]
    fn invalid_file_is_kept_as_backup() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE_NAME), "{ nope").unwrap();
        let store = Store::load(dir.path(), &dir.path().join("old"));
        assert_eq!(*store.settings(), Settings::default());
        let backup = dir.path().join("config.json.invalid");
        assert_eq!(fs::read_to_string(backup).unwrap(), "{ nope");
    }
}
