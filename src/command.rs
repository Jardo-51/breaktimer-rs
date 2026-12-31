use chrono::TimeDelta;

/// A request of the user that comes from outside of the app's windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    EnableBreaks,
    DisableBreaks,
    DisableBreaksFor(TimeDelta),
    DisableBreaksForRestOfDay,
    StartBreakNow,
    RestartBreakPeriod,
    ShowSettings,
    ShowAbout,
    Quit,
}

/// Commands that can be given as command line argument.
pub const CLI_COMMANDS: [(&str, &str, Command); 3] = [
    ("settings", "Open the settings", Command::ShowSettings),
    ("enable", "Enable breaks", Command::EnableBreaks),
    ("disable", "Disable breaks", Command::DisableBreaks),
];

impl Command {
    pub fn from_cli(name: &str) -> Option<Self> {
        CLI_COMMANDS
            .iter()
            .find(|(cli_name, ..)| *cli_name == name)
            .map(|(.., command)| *command)
    }
}
