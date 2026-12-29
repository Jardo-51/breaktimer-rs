// Without this, Windows would open a terminal for the app. Development builds
// keep it for the log.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod break_popup;
mod breaks;
mod command;
mod logging;
mod platform;
mod settings;
mod settings_window;
mod sound;
mod store;
mod tray_menu;
mod ui;

use std::error::Error;
use std::process::ExitCode;

use crate::app::App;
use crate::command::{CLI_COMMANDS, Command};
use crate::platform::instance::{self, Instance};
use crate::platform::tray::Tray;
use crate::store::Store;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let is_app = arguments.is_empty();
    // The app itself doesn't need the terminal, and would quit together with it.
    if !is_app {
        platform::console::attach();
    }
    let result = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => run(),
        ["-h" | "--help"] => {
            print!("{}", help());
            Ok(())
        }
        ["-V" | "--version"] => {
            println!("breaktimer {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [name] if Command::from_cli(name).is_some() => instance::send(name)
            .map_err(|error| format!("BreakTimer RS doesn't seem to be running ({error})").into()),
        _ => Err(format!("invalid arguments\n\n{}", help()).into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Does nothing if the log isn't initialized yet.
            log::error!("{error}");
            let message = format!("Error: {error}");
            if is_app {
                platform::console::show_error(&message);
            } else {
                // Commands can be run by scripts, so they must never wait for the user.
                eprintln!("{message}");
            }
            ExitCode::FAILURE
        }
    }
}

fn help() -> String {
    let mut help = String::from(
        "Usage: breaktimer [COMMAND]\n\n\
         Starts BreakTimer RS, or opens its settings if it's already running.\n\n\
         Commands for the running app:\n",
    );
    for (name, description, _) in CLI_COMMANDS {
        help.push_str(&format!("  {name:<10} {description}\n"));
    }
    help.push_str("\nOptions:\n  -h, --help\n  -V, --version\n");
    help
}

fn run() -> Result<(), Box<dyn Error>> {
    let primary = match instance::acquire()? {
        Instance::Primary(primary) => primary,
        Instance::Secondary => {
            eprintln!("BreakTimer RS is already running, opening its settings.");
            return Ok(instance::send("settings")?);
        }
    };

    let config_dir = platform::dirs::config_dir();
    logging::init(&config_dir.join("logs"));
    log::info!("Starting version {}", env!("CARGO_PKG_VERSION"));

    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_event_loop_builder(platform::display::event_loop_builder())
        .with_winit_window_attributes_hook(ui::window_attributes)
        .with_winit_custom_application_handler(ui::EventLoopSetup)
        .select()?;

    let (sender, receiver) = async_channel::unbounded();
    let tray = Tray::new(sender.clone());
    let store = Store::load(&config_dir, &platform::dirs::legacy_config_dir());
    let _app = App::start(store, tray, receiver)?;
    primary.listen(move |request| {
        Command::from_cli(request).is_some_and(|command| sender.try_send(command).is_ok())
    });

    // The app lives in the tray, so it keeps running without any windows.
    slint::run_event_loop_until_quit()?;
    log::info!("Quitting");
    Ok(())
}
