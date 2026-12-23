use async_channel::Sender;
use ksni::MenuItem;
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{StandardItem, SubMenu};

use crate::command::Command;
use crate::tray_menu::MenuEntry;

/// Sizes used by common desktops, so that they don't have to scale the icon.
const ICON_SIZES: [u32; 6] = [16, 22, 24, 32, 48, 64];

pub struct Tray {
    handle: Option<Handle<TrayIcon>>,
}

impl Tray {
    /// Shows the tray icon. Selected menu items are sent to `commands`.
    pub fn new(commands: Sender<Command>) -> Self {
        let icon = TrayIcon {
            icons: ICON_SIZES.map(load_icon).to_vec(),
            menu: Vec::new(),
            commands,
        };
        // Don't fail if the desktop doesn't provide a tray (yet). At login the
        // app can be started earlier, and GNOME removes it on the lock screen.
        let handle = icon
            .assume_sni_available(true)
            .spawn()
            .inspect_err(|error| log::error!("Failed to create the tray icon: {error}"))
            .ok();
        Self { handle }
    }

    pub fn set_menu(&self, menu: Vec<MenuEntry>) {
        if let Some(handle) = &self.handle {
            handle.update(|tray| tray.menu = menu);
        }
    }
}

struct TrayIcon {
    icons: Vec<ksni::Icon>,
    menu: Vec<MenuEntry>,
    commands: Sender<Command>,
}

impl ksni::Tray for TrayIcon {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "breaktimer-rs".into()
    }

    fn title(&self) -> String {
        "BreakTimer RS".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icons.clone()
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.menu.iter().map(menu_item).collect()
    }

    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        log::info!("The tray is unavailable: {reason:?}");
        true
    }

    fn watcher_online(&self) {
        log::info!("The tray is available again");
    }
}

fn menu_item(entry: &MenuEntry) -> MenuItem<TrayIcon> {
    match entry {
        MenuEntry::Label(label) => StandardItem {
            label: escape_label(label),
            enabled: false,
            ..Default::default()
        }
        .into(),
        MenuEntry::Separator => MenuItem::Separator,
        MenuEntry::Item(label, command) => {
            let command = *command;
            StandardItem {
                label: escape_label(label),
                activate: Box::new(move |tray: &mut TrayIcon| {
                    // Only fails if the app is about to quit.
                    let _ = tray.commands.try_send(command);
                }),
                ..Default::default()
            }
            .into()
        }
        MenuEntry::SubMenu(label, entries) => SubMenu {
            label: escape_label(label),
            submenu: entries.iter().map(menu_item).collect(),
            ..Default::default()
        }
        .into(),
    }
}

/// Single underscores mark access keys.
fn escape_label(label: &str) -> String {
    label.replace('_', "__")
}

fn load_icon(size: u32) -> ksni::Icon {
    let mut data = crate::icon::load(size).into_raw();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.rotate_right(1); // RGBA to ARGB
    }
    ksni::Icon {
        width: size as i32,
        height: size as i32,
        data,
    }
}
