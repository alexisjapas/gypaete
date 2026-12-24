//! The icon as a desktop is told of it: a StatusNotifierItem on the session
//! bus, with its menu. Nothing outside this file knows of that protocol or
//! of the library that speaks it (ADR 0022).

use std::path::Path;
use std::thread;

use gypaete_eye::Eye;
use ksni::blocking::TrayMethods as _;
use ksni::menu::{StandardItem, SubMenu};

use crate::eye::Drawing;
use crate::shown::{Action, Entry, Shown};

/// What the desktop calls the icon, where it names it.
const TITLE: &str = "Gypaete";

/// What the desktop tells the icon.
#[derive(Debug)]
pub(crate) enum Told {
    /// The user asks for something. With it comes what the desktop gave for
    /// a window that opens in answer to take the focus, when it gave
    /// something: on Wayland a window cannot come to the front without it.
    Asked(Action, Option<String>),
    /// The user clicked on the icon: its menu opens.
    Opened,
    /// Whether there is a notification area to show the icon. There is one,
    /// until this says otherwise.
    Area(bool),
}

pub(crate) type Tell = Box<dyn Fn(Told) + Send>;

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
    pub(crate) fn start(shown: Shown, drawings: &Path, tell: Tell) -> Result<Self, String> {
        let item = Item {
            eye: Drawn::new(Drawing::at_rest(shown.eye)),
            attention: Drawn::new(Drawing::at_rest(Eye::Attention)),
            shown,
            drawings: drawings.display().to_string(),
            tell,
        };
        let item = item
            .assume_sni_available(true)
            .spawn()
            .map_err(|error| format!("cannot reach the session bus: {error}"))?;
        Ok(Self { item })
    }

    /// Shows something else, with the eye drawn this way. The desktop is
    /// told of what changed.
    pub(crate) fn show(&self, shown: Shown, drawing: Drawing) {
        // Nothing to tell once the icon is gone.
        let _ = self.item.update(move |item| {
            item.shown = shown;
            if item.eye.drawing != drawing {
                item.eye = Drawn::new(drawing);
            }
        });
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

/// A drawing of the eye, by its name and as pixels, for a notification area
/// that wants those.
struct Drawn {
    drawing: Drawing,
    name: String,
    pixels: Vec<ksni::Icon>,
}

impl Drawn {
    fn new(drawing: Drawing) -> Self {
        Self {
            drawing,
            name: drawing.name(),
            pixels: pixels(drawing),
        }
    }
}

/// What the library asks about to answer the desktop.
struct Item {
    shown: Shown,
    /// The eye, as it is at this moment.
    eye: Drawn,
    /// The eye of an agent that waits, for the areas that ask for it apart.
    attention: Drawn,
    /// Where the drawings are, by name.
    drawings: String,
    tell: Tell,
}

impl Item {
    /// The icon that is meant for attention: the eye as it is, which can be
    /// blinking, while an agent waits.
    fn attention(&self) -> &Drawn {
        match self.shown.eye {
            Eye::Attention => &self.eye,
            _ => &self.attention,
        }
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
        self.eye.name.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.eye.pixels.clone()
    }

    fn attention_icon_name(&self) -> String {
        self.attention().name.clone()
    }

    fn attention_icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.attention().pixels.clone()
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

    // Asked by the area each time it opens the menu, which is what a click
    // on the icon does.
    fn menu_about_to_show(&mut self) {
        (self.tell)(Told::Opened);
    }

    fn watcher_online(&self) {
        log::info!("a notification area is there");
        (self.tell)(Told::Area(true));
    }

    // Stays: the icon is shown again when a notification area comes back,
    // as after the panel of the desktop was started again.
    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        let reason = match reason {
            ksni::OfflineReason::Error(error) => error.to_string(),
            _ => "the one there was is gone".to_owned(),
        };
        log::info!("no notification area shows the icon: {reason}");
        (self.tell)(Told::Area(false));
        true
    }
}

fn pixels(drawing: Drawing) -> Vec<ksni::Icon> {
    drawing
        .pixels()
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
                    let token = ksni::current_xdg_activation_token();
                    (item.tell)(Told::Asked(action.clone(), token));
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
