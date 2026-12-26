//! What is around the window when the desktop draws nothing there: what
//! moves it, what gives it another size, and the buttons that close it.
//!
//! The desktop has the last word: one that cannot draw a frame says so, and
//! the window then has its own whatever was chosen, or nothing would close
//! it.

use gpui::{
    AnyElement, App, ClickEvent, Context, CursorStyle, Decorations, Div, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, ResizeEdge, Size, Tiling, Window, WindowControls, div,
    prelude::*,
};
#[cfg(target_os = "linux")]
use gpui::{
    Bounds, Empty, WindowBounds, WindowKind, WindowOptions,
    layer_shell::{KeyboardInteractivity, Layer, LayerShellOptions},
    point, size,
};

use super::Workspace;
use super::look::{Look, Tip, touched};
use crate::drawn::Named as _;
use crate::marks::{self, WindowSign};
use crate::settings::{Frame, Settings};
use crate::zoom::{Px, px};

/// How near its edge the pointer gives the window another size, and how
/// near a corner it does it both ways.
const EDGE: Px = Px(5.);
const CORNER: Px = Px(14.);
/// How far the pointer goes with the button down before the window follows:
/// a hand that clicks is not still.
const FOLLOWS_AFTER: f32 = 4.;

/// What the window draws around itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Around {
    /// The desktop draws nothing: the window is moved from the inside.
    pub(super) ours: bool,
    /// It has buttons of its own.
    pub(super) buttons: bool,
    /// It has edges to be dragged: it does not fill the screen.
    edges: bool,
    /// The sides where the desktop put it against something else.
    tiled: Tiling,
}

/// Who draws what is around the window, as the desktop answered.
#[cfg(not(test))]
fn drawn_by(window: &Window, _: &App) -> Decorations {
    window.window_decorations()
}

/// A headless window has no desktop to answer: the test does.
#[cfg(test)]
fn drawn_by(window: &Window, cx: &App) -> Decorations {
    if cx.has_global::<NoFrame>() {
        let tiling = Tiling::default();
        return Decorations::Client { tiling };
    }
    window.window_decorations()
}

/// Set by a test whose desktop draws nothing around its windows.
#[cfg(test)]
pub(crate) struct NoFrame;

#[cfg(test)]
impl gpui::Global for NoFrame {}

impl Around {
    pub(super) fn of(window: &Window, settings: Settings, cx: &App) -> Self {
        match drawn_by(window, cx) {
            Decorations::Server => Self::default(),
            Decorations::Client { tiling } => Self {
                ours: true,
                buttons: settings.frame != Frame::Bare,
                edges: !window.is_maximized() && !window.is_fullscreen(),
                tiled: tiling,
            },
        }
    }
}

/// Asks the desktop for what was chosen to be around the window, which is
/// open already.
pub(super) fn ask_for(frame: Frame, window: &Window, cx: &mut App) {
    window.request_decorations(frame.decorations());
    #[cfg(target_os = "linux")]
    if keeps_the_size(
        cx.compositor_name(),
        std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
    ) {
        have_the_desktop_measure_again(cx);
    }
}

/// Whether the desktop leaves a window at the size it had when what is
/// around it changes.
///
/// COSMIC does, on Wayland: read in cosmic-comp 1.12.0, in `request_mode` of
/// `wayland/handlers/decoration.rs`. It answers with the size the window had,
/// and only counts its own title in or out the next time it lays the windows
/// out. Until then the room of a title that went stays empty under the
/// window, tiled or maximized, and one that came back pushes its bottom out
/// of sight. GPUI takes the size it is given, which is the wrong one.
#[cfg(target_os = "linux")]
fn keeps_the_size(compositor: &str, desktop: Option<&str>) -> bool {
    let is_cosmic = |name: &str| name.eq_ignore_ascii_case("cosmic");
    compositor == "Wayland" && desktop.is_some_and(|names| names.split(':').any(is_cosmic))
}

/// Has COSMIC lay the windows out again, each with the title it has by now.
///
/// It does so when a surface that is part of the desktop, as a panel or a
/// wallpaper, comes or goes. One of a single pixel is opened, behind
/// everything and out of reach of the keyboard, and closed before anything is
/// drawn in it. What is asked on a connection is done in its order: the title
/// has changed by the time it comes.
#[cfg(target_os = "linux")]
fn have_the_desktop_measure_again(cx: &mut App) {
    let one_pixel = Bounds::new(point(px(0.), px(0.)), size(gpui::px(1.), gpui::px(1.)));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(one_pixel)),
        titlebar: None,
        focus: false,
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "gypaete-measure".to_owned(),
            layer: Layer::Background,
            keyboard_interactivity: KeyboardInteractivity::None,
            ..LayerShellOptions::default()
        }),
        ..WindowOptions::default()
    };
    let surface = cx.open_window(options, |_, cx| cx.new(|_| Empty));
    cx.spawn(async move |cx| {
        let closed = match surface.await {
            Ok(surface) => surface.update(cx, |_, window, _| window.remove_window()),
            Err(error) => Err(error),
        };
        if let Err(error) = closed {
            log::warn!("the desktop may leave the window at the size it had: {error:#}");
        }
    })
    .detach();
}

/// The room to fill for the last pixels of the window to be drawn.
///
/// With a scale that is no whole number, a window can end in the middle of
/// a pixel: 1707 at 150% is 2560.5. GPUI then makes an image of 2561, and
/// draws what is as large as the window up to 2560: the last column, or the
/// last line, stayed black or let what is behind the window through. This is
/// the size of the image.
pub(super) fn to_the_last_pixel(window: Size<Pixels>, scale: f32) -> Size<Pixels> {
    window.map(|length| (length * scale).round() / scale)
}

impl Workspace {
    /// Makes a part of the window what it is moved by, as a title is: two
    /// clicks there maximize it, and a right click opens the menu the
    /// desktop has for it.
    pub(super) fn moves_the_window(&self, part: Div, look: Look, cx: &mut Context<Self>) -> Div {
        if !look.around.ours {
            return part;
        }
        part.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, _| {
                this.moving = (event.click_count == 1).then_some(event.position);
                if event.click_count == 2 {
                    window.zoom_window();
                }
            }),
        )
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
            if event.pressed_button != Some(MouseButton::Left) {
                this.moving = None;
            } else if let Some(from) = this.moving
                && (event.position - from).magnitude() > f64::from(FOLLOWS_AFTER)
            {
                // The desktop has the pointer from here on.
                this.moving = None;
                window.start_window_move();
            }
        }))
        .on_mouse_down(MouseButton::Right, |event, window, _| {
            window.show_window_menu(event.position);
        })
    }

    /// The buttons of the window, at the end of the tabs.
    pub(super) fn window_buttons(
        &self,
        controls: WindowControls,
        look: Look,
    ) -> Option<impl IntoElement + use<>> {
        let colors = look.colors;
        let button = |sign: WindowSign, words: &str| {
            let words = words.to_owned();
            div()
                .id(sign.name())
                .named(&self.drawn, || sign.name().to_owned())
                .relative()
                .size(if look.compact { px(24.) } else { px(28.) })
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |style| style.bg(touched(&colors)))
                .tooltip(Tip::of(words, look))
                .child(marks::window_sign(sign, colors.dim_on_stone))
        };
        look.around.buttons.then(|| {
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.))
                .pl(px(6.))
                .pr(px(10.))
                .when(controls.minimize, |buttons| {
                    buttons.child(
                        button(WindowSign::Minimize, "Minimize")
                            .on_click(|_: &ClickEvent, window, _| window.minimize_window()),
                    )
                })
                .when(controls.maximize, |buttons| {
                    buttons.child(
                        button(WindowSign::Maximize, "Maximize, or give back its size")
                            .on_click(|_: &ClickEvent, window, _| window.zoom_window()),
                    )
                })
                .child(
                    button(WindowSign::Close, "Close: the sessions keep running")
                        .on_click(|_: &ClickEvent, window, _| window.remove_window()),
                )
        })
    }

    /// The edges of a window that has no frame, over everything else: a line
    /// that parts it from what is behind it, and what is dragged to give it
    /// another size. There is no line on a side where the desktop tiled it:
    /// it would look like room that the window does not fill.
    pub(super) fn window_edges(&self, look: Look) -> Vec<AnyElement> {
        if !look.around.edges {
            return Vec::new();
        }
        let tiled = look.around.tiled;
        let line = div()
            .absolute()
            .inset_0()
            .when(!tiled.top, |line| line.border_t_1())
            .when(!tiled.bottom, |line| line.border_b_1())
            .when(!tiled.left, |line| line.border_l_1())
            .when(!tiled.right, |line| line.border_r_1())
            .border_color(look.colors.line_on_stone)
            .into_any_element();
        let edge = |edge: ResizeEdge, cursor: CursorStyle, at: fn(Div) -> Div| {
            at(div().absolute())
                .occlude()
                .cursor(cursor)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    window.start_window_resize(edge);
                })
                .into_any_element()
        };
        let (across, down) = (CursorStyle::ResizeLeftRight, CursorStyle::ResizeUpDown);
        let (falling, rising) = (
            CursorStyle::ResizeUpLeftDownRight,
            CursorStyle::ResizeUpRightDownLeft,
        );
        // The corners last: they are over the ends of the sides.
        vec![
            line,
            edge(ResizeEdge::Top, down, |it| {
                it.top_0().left_0().w_full().h(EDGE)
            }),
            edge(ResizeEdge::Bottom, down, |it| {
                it.bottom_0().left_0().w_full().h(EDGE)
            }),
            edge(ResizeEdge::Left, across, |it| {
                it.top_0().left_0().h_full().w(EDGE)
            }),
            edge(ResizeEdge::Right, across, |it| {
                it.top_0().right_0().h_full().w(EDGE)
            }),
            edge(ResizeEdge::TopLeft, falling, |it| {
                it.top_0().left_0().size(CORNER)
            }),
            edge(ResizeEdge::BottomRight, falling, |it| {
                it.bottom_0().right_0().size(CORNER)
            }),
            edge(ResizeEdge::TopRight, rising, |it| {
                it.top_0().right_0().size(CORNER)
            }),
            edge(ResizeEdge::BottomLeft, rising, |it| {
                it.bottom_0().left_0().size(CORNER)
            }),
        ]
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn only_cosmic_on_wayland_is_asked_to_measure_again() {
        assert!(keeps_the_size("Wayland", Some("COSMIC")));
        assert!(keeps_the_size("Wayland", Some("pop:COSMIC")));
        assert!(!keeps_the_size("X11", Some("COSMIC")));
        assert!(!keeps_the_size("headless", Some("COSMIC")));
        assert!(!keeps_the_size("Wayland", Some("KDE")));
        assert!(!keeps_the_size("Wayland", None));
    }
}

#[cfg(test)]
mod room {
    use gpui::size;

    use super::*;

    #[test]
    fn a_window_that_ends_in_the_middle_of_a_pixel_is_filled() {
        let filled = |width: f32, height: f32, scale: f32| {
            let room = to_the_last_pixel(size(px(width), px(height)), scale);
            room.map(|length| (length.as_f32() * scale * 100.).round() / 100.)
        };
        assert_eq!(filled(1707., 960., 1.5), size(2561., 1440.));
        assert_eq!(filled(853., 959., 1.5), size(1280., 1439.));
        assert_eq!(filled(1707., 961., 1.25), size(2134., 1201.));
        // Nothing changes where a pixel is one, or two.
        assert_eq!(filled(1707., 961., 1.), size(1707., 961.));
        assert_eq!(filled(1707., 961., 2.), size(3414., 1922.));
    }
}
