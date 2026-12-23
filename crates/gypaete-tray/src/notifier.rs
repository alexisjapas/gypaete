//! The icon as a desktop is told of it: a StatusNotifierItem on the session
//! bus, with its menu. Nothing outside this file knows of that protocol or
//! of the library that speaks it (ADR 0022).

use std::path::Path;
use std::thread;

use ksni::blocking::TrayMethods as _;
use ksni::menu::{StandardItem, SubMenu};

use crate::shown::{Action, Entry, Eye, Shown};

/// What the desktop calls the icon, where it names it.
const TITLE: &str = "Gypaete";

/// Called when the user asks for something. With it comes what the desktop
/// gave for a window that opens in answer to take the focus, when it gave
/// something: on Wayland a window cannot come to the front without it.
pub(crate) type Asked = Box<dyn Fn(Action, Option<String>) + Send>;

/// The icon in the notification area, for as long as this lives.
pub(crate) struct Notifier {
    item: ksni::blocking::Handle<Item>,
}

impl Notifier {
    /// Puts the icon in the notification area, showing `shown`. The
    /// drawings of the eye are those of `drawings`, a directory where
    /// [`crate::eye::install`] wrote them.
    ///
    /// A desktop without a notification area is not a failure: the icon is
    /// there if one appears. Not being able to reach the session bus is.
    pub(crate) fn start(shown: Shown, drawings: &Path, asked: Asked) -> Result<Self, String> {
        let item = Item {
            shown,
            drawings: drawings.display().to_string(),
            pixels: Eye::ALL.map(|eye| (eye, pixels(eye))),
            asked,
        };
        let item = item
            .assume_sni_available(true)
            .spawn()
            .map_err(|error| format!("cannot reach the session bus: {error}"))?;
        Ok(Self { item })
    }

    /// Shows something else. The desktop is told of what changed.
    pub(crate) fn show(&self, shown: Shown) {
        // Nothing to tell once the icon is gone.
        let _ = self.item.update(move |item| item.shown = shown);
    }

    /// Takes the icon out of the notification area.
    pub(crate) fn stop(self) {
        self.item.shutdown().wait();
    }
}

/// Calls `gone` when the session bus is no more, which is when the desktop
/// session ends: an icon nobody can show any more has to leave, or it would
/// keep the next one out.
pub(crate) fn when_the_bus_is_gone(gone: impl FnOnce() + Send + 'static) -> Result<(), String> {
    let failed = |error: &dyn std::fmt::Display| format!("cannot watch the session bus: {error}");
    let bus = zbus::blocking::Connection::session().map_err(|error| failed(&error))?;
    thread::Builder::new()
        .name("gypaete-tray-bus".to_owned())
        .spawn(move || {
            // Nothing is sent to this connection: what ends the wait is
            // the end of the bus.
            for message in zbus::blocking::MessageIterator::from(bus) {
                if message.is_err() {
                    break;
                }
            }
            gone();
        })
        .map_err(|error| failed(&error))?;
    Ok(())
}

/// What the library asks about to answer the desktop.
struct Item {
    shown: Shown,
    /// Where the drawings are, by name.
    drawings: String,
    /// The same drawings as pixels, for a notification area that wants
    /// those.
    pixels: [(Eye, Vec<ksni::Icon>); 5],
    asked: Asked,
}

impl Item {
    fn pixels_of(&self, eye: Eye) -> Vec<ksni::Icon> {
        self.pixels
            .iter()
            .find(|(drawn, _)| *drawn == eye)
            .map(|(_, pixels)| pixels.clone())
            .unwrap_or_default()
    }
}

impl ksni::Tray for Item {
    // A click on the icon opens its menu, whichever button it is. It opens
    // no window: one more would open at each click, and the menu has a line
    // for that.
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "gypaete".to_owned()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn title(&self) -> String {
        TITLE.to_owned()
    }

    fn status(&self) -> ksni::Status {
        match self.shown.eye {
            Eye::Attention => ksni::Status::NeedsAttention,
            Eye::Asleep | Eye::Awake | Eye::Working | Eye::Busy => ksni::Status::Active,
        }
    }

    fn icon_theme_path(&self) -> String {
        self.drawings.clone()
    }

    // The eye that goes with the state, under a name of its own: some
    // notification areas show the icon and nothing else, neither the
    // status nor the icon that is meant for attention.
    fn icon_name(&self) -> String {
        self.shown.eye.name().to_owned()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.pixels_of(self.shown.eye)
    }

    fn attention_icon_name(&self) -> String {
        Eye::Attention.name().to_owned()
    }

    fn attention_icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.pixels_of(Eye::Attention)
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: TITLE.to_owned(),
            description: self.shown.summary.clone(),
            ..ksni::ToolTip::default()
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        self.shown.menu.iter().map(line).collect()
    }

    fn watcher_online(&self) {
        log::info!("a notification area is there");
    }

    // Stays: the icon is shown again when a notification area comes back,
    // as after the panel of the desktop was started again.
    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        let reason = match reason {
            ksni::OfflineReason::Error(error) => error.to_string(),
            _ => "the one there was is gone".to_owned(),
        };
        log::info!("no notification area shows the icon: {reason}");
        true
    }
}

fn pixels(eye: Eye) -> Vec<ksni::Icon> {
    eye.pixels()
        .into_iter()
        .filter_map(|pixels| {
            let side = i32::try_from(pixels.side).ok()?;
            Some(ksni::Icon {
                width: side,
                height: side,
                data: pixels.argb,
            })
        })
        .collect()
}

fn line(entry: &Entry) -> ksni::MenuItem<Item> {
    match entry {
        Entry::Said(text) => StandardItem {
            label: literally(text),
            enabled: false,
            ..StandardItem::default()
        }
        .into(),
        Entry::Line { label, action } => {
            let action = action.clone();
            StandardItem {
                label: literally(label),
                activate: Box::new(move |item: &mut Item| {
                    (item.asked)(action.clone(), ksni::current_xdg_activation_token());
                }),
                ..StandardItem::default()
            }
            .into()
        }
        Entry::Separator => ksni::MenuItem::Separator,
        Entry::Group { label, entries } => SubMenu {
            label: literally(label),
            submenu: entries.iter().map(line).collect(),
            ..SubMenu::default()
        }
        .into(),
    }
}

/// A label that is shown as it is written: in a menu an underscore marks
/// the key that follows as the one that chooses the line, and two stand
/// for one.
fn literally(label: &str) -> String {
    label.replace('_', "__")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_keeps_its_underscores() {
        assert_eq!(literally("Open Gypaete"), "Open Gypaete");
        assert_eq!(
            literally("fix_the_parser waits for you"),
            "fix__the__parser waits for you"
        );
    }
}
