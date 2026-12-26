//! The pictures of the window on the review in words (ADR 0059): one scene
//! that changed, before and after, with what changed outlined, and the
//! others behind "N more". Gypaete drew them; they are read from the daemon
//! that did, on this computer or another, one at a time.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    AnyElement, ClickEvent, Context, Div, Image, ImageFormat, SharedString, Task, div, img,
    prelude::*,
};
use gypaete_client::{ChangedScene, ReadPicture};

use super::super::super::look::small;
use super::words::{READABLE, mark, section};
use super::{ReviewView, describe};
use crate::drawn::Named as _;
use crate::review::{Drawn, Page, Who};
use crate::theme::Words as _;
use crate::zoom::{self, px};

/// One picture, as far as it was read.
enum Shot {
    Reading,
    Read {
        image: Arc<Image>,
        width: u32,
        height: u32,
    },
    Failed(String),
}

/// What is shown of the pictures, and what was read of them.
#[derive(Default)]
pub(super) struct Shots {
    /// The scene the user chose; the first that changed until then.
    chosen: Option<String>,
    /// The other scenes are listed.
    listed: bool,
    /// By what they are kept by and their scene.
    read: HashMap<(String, String), Shot>,
    reading: Option<Task<()>>,
}

/// The space between the two pictures, and around the page.
const BETWEEN: f32 = 12.;
const AROUND: f32 = 48.;
/// The outline is drawn this far around what changed, so that a pixel shows.
const OUTSIDE: f32 = 3.;

impl ReviewView {
    /// The pictures, or the line that says why there are none.
    pub(super) fn pictures(&mut self, page: &Page, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.look.colors;
        let line = div()
            .named(&self.drawn, || "words-pictures".to_owned())
            .relative()
            .flex()
            .gap(px(8.))
            .text_color(colors.dim)
            .child(mark(Who::Checked, colors.dim).mt(px(3.)))
            .child(div().flex_1().min_w_0().ours().child(page.pictures.clone()));
        let Some(drawn) = page.drawn.as_ref() else {
            return line.into_any_element();
        };
        let shots = &self.words.shots;
        let scene = shots
            .chosen
            .as_ref()
            .and_then(|chosen| drawn.changed.iter().find(|scene| scene.name == *chosen))
            .or_else(|| drawn.changed.first())
            .cloned();
        let Some(scene) = scene else {
            return line.into_any_element();
        };
        self.read_pictures(drawn, &scene.name, cx);
        let width = zoom::without(self.width).as_f32().min(READABLE) - AROUND;
        let side = ((width - BETWEEN) / 2.).max(80.);
        let before = self.shot(&drawn.before, &scene, "Before · main", "before", side);
        let after = self.shot(&drawn.after, &scene, "After · this commit", "after", side);
        let others: Vec<&ChangedScene> = drawn
            .changed
            .iter()
            .filter(|other| other.name != scene.name)
            .collect();
        let more = (!others.is_empty()).then(|| {
            if self.words.shots.listed {
                let names = others.iter().map(|other| {
                    let name = other.name.clone();
                    div()
                        .id(SharedString::from(format!("scene-{name}")))
                        .named(&self.drawn, || format!("scene:{name}"))
                        .cursor_pointer()
                        .text_color(colors.accent)
                        .ours()
                        .child(name.clone())
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.words.shots.chosen = Some(name.clone());
                            cx.notify();
                        }))
                });
                div().flex().flex_wrap().gap_x(px(12.)).children(names)
            } else {
                div().child(
                    div()
                        .id("pictures-more")
                        .named(&self.drawn, || "pictures-more".to_owned())
                        .cursor_pointer()
                        .text_color(colors.accent)
                        .ours()
                        .child(format!("{} more", others.len()))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.words.shots.listed = true;
                            cx.notify();
                        })),
                )
            }
        });
        section("Drawn by Gypaete, before and after", self.look)
            .child(line)
            .child(
                small(scene.name.clone())
                    .named(&self.drawn, || "pictures-scene".to_owned())
                    .ours()
                    .text_color(colors.dim),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(BETWEEN))
                    .child(before)
                    .child(after),
            )
            .children(more)
            .into_any_element()
    }

    /// One of the two pictures of a scene, under what it is.
    fn shot(&self, kept: &str, scene: &ChangedScene, label: &str, name: &str, side: f32) -> Div {
        let colors = self.look.colors;
        let frame = div()
            .named(&self.drawn, || format!("picture:{name}"))
            .relative()
            .border_1()
            .border_color(colors.line)
            .overflow_hidden();
        let frame = match self
            .words
            .shots
            .read
            .get(&(kept.to_owned(), scene.name.clone()))
        {
            Some(Shot::Read {
                image,
                width,
                height,
            }) => {
                let scale = side / *width as f32;
                let outline = div()
                    .absolute()
                    .left(px(scene.x as f32 * scale - OUTSIDE))
                    .top(px(scene.y as f32 * scale - OUTSIDE))
                    .w(px(scene.width as f32 * scale + 2. * OUTSIDE))
                    .h(px(scene.height as f32 * scale + 2. * OUTSIDE))
                    .border_2()
                    .border_color(colors.accent)
                    .rounded(px(2.));
                frame
                    .w(px(side))
                    .h(px(*height as f32 * scale))
                    .child(img(image.clone()).size_full())
                    .child(outline)
            }
            Some(Shot::Failed(why)) => frame
                .w(px(side))
                .p(px(8.))
                .text_color(colors.dim)
                .child(small(format!("Not read: {why}")).ours()),
            Some(Shot::Reading) | None => frame.w(px(side)).h(px(side * 0.6)).bg(colors.raised),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(small(label.to_owned()).ours().text_color(colors.dim))
            .child(frame)
    }

    /// Asks for the two pictures of the scene that is shown, one at a time.
    /// Every frame asks, so the second comes once the first is there.
    fn read_pictures(&mut self, drawn: &Drawn, scene: &str, cx: &mut Context<Self>) {
        if self.words.shots.reading.is_some() {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let missing = [&drawn.before, &drawn.after]
            .into_iter()
            .map(|kept| (kept.clone(), scene.to_owned()))
            .find(|key| !self.words.shots.read.contains_key(key));
        let Some(key) = missing else {
            return;
        };
        let read = ReadPicture {
            repository: self.place.repository.clone(),
            kept: key.0.clone(),
            scene: key.1.clone(),
        };
        self.words.shots.read.insert(key.clone(), Shot::Reading);
        let reading = cx.background_spawn(async move { client.read_picture(read) });
        self.words.shots.reading = Some(cx.spawn(async move |this, cx| {
            let shot = match reading.await {
                Ok(png) => match size_of(&png) {
                    Some((width, height)) => Shot::Read {
                        image: Arc::new(Image::from_bytes(ImageFormat::Png, png)),
                        width,
                        height,
                    },
                    None => Shot::Failed("it is not a PNG".to_owned()),
                },
                Err(error) => Shot::Failed(describe(&error)),
            };
            let _ = this.update(cx, |this, cx| {
                this.words.shots.reading = None;
                this.words.shots.read.insert(key, shot);
                cx.notify();
            });
        }));
    }
}

/// The width and height a PNG says it has.
fn size_of(png: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if png.len() < 24 || png[..8] != SIGNATURE || &png[12..16] != b"IHDR" {
        return None;
    }
    let number = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
    Some((number(16), number(20))).filter(|(width, height)| *width > 0 && *height > 0)
}

#[cfg(test)]
impl ReviewView {
    /// How many pictures were read, and which scene is shown.
    pub(crate) fn pictures_read(&self) -> (usize, Option<String>) {
        let shots = &self.words.shots;
        let read = shots.read.values();
        let count = read
            .filter(|shot| matches!(shot, Shot::Read { .. }))
            .count();
        (count, shots.chosen.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_of_a_picture_is_read_from_its_header() {
        let mut png = vec![137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13];
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&1280_u32.to_be_bytes());
        png.extend_from_slice(&800_u32.to_be_bytes());
        assert_eq!(size_of(&png), Some((1280, 800)));
        assert_eq!(size_of(b"GIF89a, not a PNG at all"), None);
    }
}
