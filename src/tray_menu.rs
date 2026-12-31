//! The content of the tray menu, independent of how it's displayed.

use chrono::{DateTime, Local, TimeDelta};

use crate::command::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    /// Text that can't be selected.
    Label(String),
    Separator,
    Item(&'static str, Command),
    SubMenu(&'static str, Vec<MenuEntry>),
}

#[derive(Clone, Copy, Debug)]
pub struct TrayState {
    pub now: DateTime<Local>,
    pub break_time: Option<DateTime<Local>>,
    pub breaks_enabled: bool,
    pub disable_end_time: Option<DateTime<Local>>,
    pub in_working_hours: bool,
    pub idle: bool,
    pub having_break: bool,
}

pub fn build(state: &TrayState) -> Vec<MenuEntry> {
    use MenuEntry::*;

    let mut entries = Vec::new();

    let can_have_break = state.in_working_hours && !state.having_break;
    if let Some(break_time) = state.break_time
        && can_have_break
        && state.breaks_enabled
    {
        entries.push(Label(next_break_text(break_time - state.now)));
    }
    if let Some(end_time) = state.disable_end_time
        && !state.breaks_enabled
    {
        let remaining = format_remaining(end_time - state.now);
        entries.push(Label(format!("Disabled for {remaining}")));
    }
    if !state.in_working_hours {
        entries.push(Label("Outside of working hours".into()));
    }
    if state.idle {
        entries.push(Label("Idle".into()));
    }
    if !entries.is_empty() {
        entries.push(Separator);
    }

    if state.breaks_enabled {
        let disable_for = |label, minutes| {
            Item(
                label,
                Command::DisableBreaksFor(TimeDelta::minutes(minutes)),
            )
        };
        entries.push(SubMenu(
            "Disable...",
            vec![
                Item("Indefinitely", Command::DisableBreaks),
                disable_for("30 minutes", 30),
                disable_for("1 hour", 60),
                disable_for("2 hours", 2 * 60),
                disable_for("4 hours", 4 * 60),
                Item("Rest of day", Command::DisableBreaksForRestOfDay),
            ],
        ));
    } else {
        entries.push(Item("Enable", Command::EnableBreaks));
    }
    if state.break_time.is_some() && can_have_break {
        entries.push(Item("Start break now", Command::StartBreakNow));
        entries.push(Item("Restart break period", Command::RestartBreakPeriod));
    }

    entries.extend([
        Separator,
        Item("Settings...", Command::ShowSettings),
        Item("About...", Command::ShowAbout),
        Item("Quit", Command::Quit),
    ]);
    entries
}

fn next_break_text(remaining: TimeDelta) -> String {
    match remaining.num_minutes() {
        ..1 => "Next break in less than a minute".into(),
        1 => "Next break in 1 minute".into(),
        minutes => format!("Next break in {minutes} minutes"),
    }
}

fn format_remaining(remaining: TimeDelta) -> String {
    let minutes = remaining.num_minutes();
    match (minutes / 60, minutes % 60) {
        _ if minutes < 1 => "<1m".into(),
        (0, minutes) => format!("{minutes}m"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> TrayState {
        let now = Local::now();
        TrayState {
            now,
            break_time: Some(now + TimeDelta::seconds(150)),
            breaks_enabled: true,
            disable_end_time: None,
            in_working_hours: true,
            idle: false,
            having_break: false,
        }
    }

    /// The menu as text, without the last entries, which are always the same.
    fn labels(state: &TrayState) -> Vec<String> {
        let entries = build(state);
        let (variable, fixed) = entries.split_at(entries.len() - 4);
        assert_eq!(fixed[0], MenuEntry::Separator);
        variable
            .iter()
            .map(|entry| match entry {
                MenuEntry::Label(label) => format!("[{label}]"),
                MenuEntry::Separator => "-".into(),
                MenuEntry::Item(label, _) | MenuEntry::SubMenu(label, _) => (*label).into(),
            })
            .collect()
    }

    #[test]
    fn waiting_for_a_break() {
        assert_eq!(
            labels(&state()),
            [
                "[Next break in 2 minutes]",
                "-",
                "Disable...",
                "Start break now",
                "Restart break period"
            ]
        );
    }

    #[test]
    fn having_a_break() {
        let state = TrayState {
            having_break: true,
            ..state()
        };
        assert_eq!(labels(&state), ["Disable..."]);
    }

    #[test]
    fn disabled() {
        let state = TrayState {
            break_time: None,
            breaks_enabled: false,
            ..state()
        };
        assert_eq!(labels(&state), ["Enable"]);

        let state = TrayState {
            disable_end_time: Some(state.now + TimeDelta::minutes(119)),
            ..state
        };
        assert_eq!(labels(&state), ["[Disabled for 1h 59m]", "-", "Enable"]);
    }

    #[test]
    fn no_breaks_due_to_circumstances() {
        let state = TrayState {
            break_time: None,
            in_working_hours: false,
            idle: true,
            ..state()
        };
        assert_eq!(
            labels(&state),
            ["[Outside of working hours]", "[Idle]", "-", "Disable..."]
        );
    }

    #[test]
    fn remaining_time() {
        let format = |seconds| format_remaining(TimeDelta::seconds(seconds));
        assert_eq!(format(-5), "<1m");
        assert_eq!(format(59), "<1m");
        assert_eq!(format(60), "1m");
        assert_eq!(format(3600), "1h 0m");

        let next = |seconds| next_break_text(TimeDelta::seconds(seconds));
        assert_eq!(next(-1), "Next break in less than a minute");
        assert_eq!(next(60), "Next break in 1 minute");
        assert_eq!(next(120), "Next break in 2 minutes");
    }
}
