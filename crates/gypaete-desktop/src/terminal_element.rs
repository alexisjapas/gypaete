//! Drawing a terminal [`Snapshot`] with GPUI.
//!
//! GPUI draws in two passes. `prepaint` decides what to draw: here it sizes
//! the grid to the element, takes a snapshot and shapes its text. `paint`
//! then issues the drawing commands. Text is the expensive part, so cells are
//! grouped into as few shaped lines as correctness allows, and GPUI reuses
//! from one frame to the next the lines whose content did not change.

use std::time::Instant;

use gpui::{
    App, Bounds, DispatchPhase, Element, ElementId, ElementInputHandler, Entity, Font, FontStyle,
    FontWeight, GlobalElementId, Hsla, InspectorElementId, LayoutId, MouseMoveEvent, PaintQuad,
    Pixels, Point, Rgba, ShapedLine, SharedString, Size, StrikethroughStyle, Style, TextAlign,
    TextRun, UnderlineStyle, Window, fill, outline, point, relative, size,
};
use gypaete_term::{Cell, CellFlags, CursorShape, GridSize, Pointed, Rgb, Snapshot};

use crate::terminal_view::{AWAY_LINE, PADDING, TerminalView};
use crate::theme;
use crate::zoom::{self, Px, px};

/// Height of a row relative to the font size, for a font that does not
/// report its own metrics.
const FALLBACK_LINE_HEIGHT_FACTOR: f32 = 1.2;
/// Thickness of beam and underline cursors, and of text decorations.
const STROKE: Px = Px(1.);
const CURSOR_STROKE: Px = Px(2.);
/// What is left around a terminal that has another size than its room.
const MARGIN: Px = Px(6.);
/// How gray it is there, over the background of the terminal.
const AROUND: f32 = 0.16;

/// The attributes that change how a cell's text is shaped or decorated.
const STYLE_FLAGS: CellFlags = CellFlags::BOLD
    .union(CellFlags::ITALIC)
    .union(CellFlags::UNDERLINE)
    .union(CellFlags::STRIKEOUT);

pub(crate) struct TerminalElement {
    view: Entity<TerminalView>,
}

impl TerminalElement {
    pub(crate) fn new(view: Entity<TerminalView>) -> Self {
        Self { view }
    }
}

/// Everything `paint` needs, computed by `prepaint`.
pub(crate) struct Frame {
    started: Instant,
    background: Hsla,
    /// Where the terminal is and what is around it, when it is that of
    /// another window and has not the size of its room.
    apart: Option<(Bounds<Pixels>, Hsla)>,
    cell_height: Pixels,
    /// Cell backgrounds that differ from the terminal background.
    rects: Vec<PaintQuad>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    cursor: Option<PaintQuad>,
    /// The character under a block cursor, redrawn on top of it.
    cursor_text: Option<(Point<Pixels>, ShapedLine)>,
}

/// Size of one cell of the grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CellSize {
    pub(crate) width: Pixels,
    pub(crate) height: Pixels,
}

/// Where the grid was drawn in the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GridLayout {
    /// Top-left corner of the first cell, in the window.
    pub(crate) origin: Point<Pixels>,
    pub(crate) cell: CellSize,
    pub(crate) size: GridSize,
}

impl GridLayout {
    /// The cell, as `(column, row)`, under a position in the window. A
    /// position outside the grid, in the padding or past the last whole
    /// cell, counts for the nearest cell: a drag that leaves the grid keeps
    /// reporting its edge.
    pub(crate) fn cell_at(&self, position: Point<Pixels>) -> (u16, u16) {
        let index = |offset: Pixels, cell: Pixels, count: u16| {
            if cell <= px(0.) {
                return 0;
            }
            let last = f32::from(count.saturating_sub(1));
            (offset / cell).floor().clamp(0., last) as u16
        };
        (
            index(position.x - self.origin.x, self.cell.width, self.size.cols),
            index(position.y - self.origin.y, self.cell.height, self.size.rows),
        )
    }

    /// How far a position in the window is above the grid, when negative,
    /// or below it, in rows. Zero next to it.
    pub(crate) fn rows_past_an_edge(&self, position: Point<Pixels>) -> f32 {
        if self.cell.height <= px(0.) {
            return 0.;
        }
        let row = (position.y - self.origin.y) / self.cell.height;
        row.min(0.) + (row - f32::from(self.size.rows)).max(0.)
    }

    /// The cell under a position in the window, and which half of it: what
    /// a selection starts and ends on. Outside the grid, it is the far half
    /// of the nearest cell, so that a drag past the end of a row takes the
    /// row to its end.
    pub(crate) fn pointed(&self, position: Point<Pixels>) -> Pointed {
        let (col, row) = self.cell_at(position);
        let middle = self.origin.x + self.cell.width * (f32::from(col) + 0.5);
        Pointed {
            col,
            row,
            right_half: position.x >= middle,
        }
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let started = Instant::now();

        let (font, font_size, focused) = {
            let view = self.view.read(cx);
            (
                view.font.clone(),
                view.font_size * zoom::factor(),
                view.focused,
            )
        };
        let cell = measure_cell(&font, font_size, window);
        let grid = GridSize::new(
            cells_that_fit(bounds.size.width, cell.width),
            cells_that_fit(bounds.size.height, cell.height),
        );
        let cell_pixels = (
            cell.width.as_f32().ceil() as u16,
            cell.height.as_f32().ceil() as u16,
        );

        // The snapshot is borrowed from the view for the duration of this
        // function and given back at its end.
        let (snapshot, selected, whole) = self.view.update(cx, |view, cx| {
            view.layout(grid, cell_pixels, window, cx);
            let snapshot = view.take_snapshot();
            let selected = view.selected_rows(&snapshot);
            let whole = view.draws_whole(snapshot.size, grid);
            (snapshot, selected, whole)
        });
        // A session that has the size of another window is shown whole, in
        // smaller characters if there is less room for it here.
        let (font_size, cell, drawn) = if whole {
            let room = size(
                bounds.size.width,
                bounds.size.height - (AWAY_LINE - PADDING + MARGIN),
            );
            let shrink = shrink_to_fit(cell, snapshot.size, room);
            let font_size = font_size * shrink;
            let cell = if shrink < 1. {
                measure_cell(&font, font_size, window)
            } else {
                cell
            };
            (font_size, cell, snapshot.size)
        } else {
            (font_size, cell, grid)
        };

        let fonts = FontVariants::new(&font);
        let mut frame = Frame {
            started,
            background: to_hsla(snapshot.background),
            apart: whole.then(|| {
                let terminal = size(
                    cell.width * f32::from(drawn.cols),
                    cell.height * f32::from(drawn.rows),
                );
                let around = theme::current(cx).colors().dim.opacity(AROUND);
                (Bounds::new(bounds.origin, terminal), around)
            }),
            cell_height: cell.height,
            rects: Vec::new(),
            lines: Vec::new(),
            cursor: None,
            cursor_text: None,
        };
        let cell_origin = |col: usize, row: usize| {
            point(
                bounds.origin.x + cell.width * col as f32,
                bounds.origin.y + cell.height * row as f32,
            )
        };

        let cols = usize::from(snapshot.size.cols);
        let mut shaper = LineShaper::new(&snapshot, &fonts, font_size, cell.width);
        let mut selected = selected.into_iter().peekable();
        let mut highlighted = Vec::new();
        for row in 0..snapshot.size.rows {
            let mut cells = snapshot.row(row);
            if let Some((_, columns)) = selected.next_if(|(selected, _)| *selected == row) {
                highlight(
                    cells,
                    usize::from(columns.start)..usize::from(columns.end),
                    &snapshot,
                    &mut highlighted,
                );
                cells = &highlighted;
            }
            let row = usize::from(row);

            for (start, end, color) in background_spans(cells, snapshot.background) {
                frame.rects.push(fill(
                    Bounds::new(
                        cell_origin(start, row),
                        size(cell.width * (end - start) as f32, cell.height),
                    ),
                    to_hsla(color),
                ));
            }

            shaper.shape_row(cells, row * cols, window, |start, line| {
                frame.lines.push((cell_origin(start, row), line));
            });
        }

        let mut cursor_bounds = None;
        if let Some(cursor) = snapshot.cursor {
            let (col, row) = (usize::from(cursor.col), usize::from(cursor.row));
            let under = snapshot.row(cursor.row).get(col).copied();
            let wide = under.is_some_and(|cell| cell.flags.contains(CellFlags::WIDE));
            let origin = cell_origin(col, row);
            let width = if wide { cell.width * 2. } else { cell.width };
            let cell_bounds = Bounds::new(origin, size(width, cell.height));
            let color = to_hsla(cursor.color);
            cursor_bounds = Some(cell_bounds);

            // Without focus, a block is hollow: the usual way to show which
            // terminal is not receiving the keys.
            let shape = match cursor.shape {
                CursorShape::Block if !focused => CursorShape::HollowBlock,
                shape => shape,
            };
            frame.cursor = Some(match shape {
                CursorShape::Block => fill(cell_bounds, color),
                CursorShape::HollowBlock => outline(cell_bounds, color, Default::default()),
                CursorShape::Beam => fill(
                    Bounds::new(origin, size(CURSOR_STROKE.on_screen(), cell.height)),
                    color,
                ),
                CursorShape::Underline => fill(
                    Bounds::new(
                        point(origin.x, origin.y + cell.height - CURSOR_STROKE),
                        size(width, CURSOR_STROKE.on_screen()),
                    ),
                    color,
                ),
            });

            if shape == CursorShape::Block
                && let Some(under) = under.filter(|cell| !is_blank(cell))
            {
                // A block hides its cell: redraw the character in the cell's
                // background color, as inverse video would.
                let inverted = Cell {
                    fg: under.bg,
                    ..under
                };
                let force_width = (!wide).then_some(cell.width);
                let line = shaper.shape_cells(&[inverted], row * cols + col, force_width, window);
                frame.cursor_text = Some((origin, line));
            }
        }

        self.view.update(cx, |view, _| {
            view.snapshot = snapshot;
            view.cursor_bounds = cursor_bounds;
            view.layout = Some(GridLayout {
                origin: bounds.origin,
                cell,
                size: drawn,
            });
        });
        frame
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        frame: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.view.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );

        // Everywhere in the window, and before whatever is there: a drag
        // that selects goes on past the edges of the terminal.
        let view = self.view.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && view.read(cx).is_selecting() {
                view.update(cx, |view, cx| view.drag_selection(event, cx));
            }
        });

        // The room around the grid too: the view that lays it out only knows
        // the background of the frame before, which can be of another theme.
        let room = bounds.dilate(PADDING.on_screen());
        window.paint_quad(fill(room, frame.background));
        if let Some((terminal, around)) = frame.apart {
            window.paint_quad(fill(room, around));
            let terminal = terminal.dilate(MARGIN.on_screen());
            window.paint_quad(fill(terminal, frame.background));
        }
        for rect in frame.rects.drain(..) {
            window.paint_quad(rect);
        }
        let cell_height = frame.cell_height;
        let mut paint_line = |origin: Point<Pixels>, line: &ShapedLine, window: &mut Window| {
            // Fails only for a glyph the font system cannot rasterize; the
            // rest of the frame is still worth drawing.
            if let Err(error) = line.paint(origin, cell_height, TextAlign::Left, None, window, cx) {
                log::warn!("failed to paint terminal text: {error:#}");
            }
        };
        for (origin, line) in &frame.lines {
            paint_line(*origin, line, window);
        }
        if let Some(cursor) = frame.cursor.take() {
            window.paint_quad(cursor);
        }
        if let Some((origin, line)) = &frame.cursor_text {
            paint_line(*origin, line, window);
        }

        let started = frame.started;
        self.view.update(cx, |view, _| {
            let now = Instant::now();
            view.metrics
                .borrow_mut()
                .frame_built(now.saturating_duration_since(started), now);
        });
    }
}

/// Shapes the text of rows into lines, reusing its buffers across rows.
struct LineShaper<'a> {
    snapshot: &'a Snapshot,
    fonts: &'a FontVariants,
    font_size: Pixels,
    cell_width: Pixels,
    text: String,
    runs: Vec<TextRun>,
    /// Position in `snapshot.combining`; rows are visited in order, so it
    /// only moves forward.
    combining: usize,
}

impl<'a> LineShaper<'a> {
    fn new(
        snapshot: &'a Snapshot,
        fonts: &'a FontVariants,
        font_size: Pixels,
        cell_width: Pixels,
    ) -> Self {
        Self {
            snapshot,
            fonts,
            font_size,
            cell_width,
            text: String::new(),
            runs: Vec::new(),
            combining: 0,
        }
    }

    /// Shapes one row and calls `emit` with each line and the column where
    /// it starts. `first_index` is the snapshot index of the row's first cell.
    ///
    /// A line is a stretch of adjacent non-blank cells. Every glyph is forced
    /// onto the grid by its position in the line, which is only right while
    /// each glyph is one cell wide: so a line stops at a blank (nothing to
    /// draw, and the next line restarts at an exact column) and a wide
    /// character is always a line of its own.
    fn shape_row(
        &mut self,
        cells: &[Cell],
        first_index: usize,
        window: &mut Window,
        mut emit: impl FnMut(usize, ShapedLine),
    ) {
        let mut col = 0;
        while col < cells.len() {
            let cell = &cells[col];
            if is_blank(cell) || cell.flags.contains(CellFlags::WIDE_SPACER) {
                col += 1;
                continue;
            }

            let start = col;
            let wide = cell.flags.contains(CellFlags::WIDE);
            col += 1;
            if !wide {
                while col < cells.len()
                    && !is_blank(&cells[col])
                    && !cells[col]
                        .flags
                        .intersects(CellFlags::WIDE | CellFlags::WIDE_SPACER)
                {
                    col += 1;
                }
            }

            let force_width = (!wide).then_some(self.cell_width);
            let line =
                self.shape_cells(&cells[start..col], first_index + start, force_width, window);
            emit(start, line);
        }
    }

    /// Shapes adjacent cells into one line. `first_index` is the snapshot
    /// index of the first cell, used to find its combining characters.
    fn shape_cells(
        &mut self,
        cells: &[Cell],
        first_index: usize,
        force_width: Option<Pixels>,
        window: &mut Window,
    ) -> ShapedLine {
        self.text.clear();
        self.runs.clear();
        let mut run_style: Option<(Rgb, CellFlags)> = None;

        for (offset, cell) in cells.iter().enumerate() {
            let before = self.text.len();
            self.text.push(cell.ch);
            self.push_combining(first_index + offset);
            let len = self.text.len() - before;

            let style = (cell.fg, cell.flags & STYLE_FLAGS);
            match self.runs.last_mut() {
                Some(run) if run_style == Some(style) => run.len += len,
                _ => {
                    run_style = Some(style);
                    self.runs.push(text_run(len, style, self.fonts));
                }
            }
        }

        window.text_system().shape_line(
            SharedString::from(self.text.clone()),
            self.font_size,
            &self.runs,
            force_width,
        )
    }

    /// Appends the combining characters of the cell at `index` to the text.
    fn push_combining(&mut self, index: usize) {
        let combining = &self.snapshot.combining;
        // The cursor cell is shaped again after the rows: look it up afresh
        // instead of from where the forward scan ended.
        if combining
            .get(self.combining)
            .is_none_or(|(at, _)| *at as usize > index)
        {
            self.combining = combining.partition_point(|(at, _)| (*at as usize) < index);
        }
        while let Some((at, character)) = combining.get(self.combining) {
            match (*at as usize).cmp(&index) {
                std::cmp::Ordering::Less => self.combining += 1,
                std::cmp::Ordering::Equal => {
                    self.text.push(*character);
                    self.combining += 1;
                }
                std::cmp::Ordering::Greater => break,
            }
        }
    }
}

struct FontVariants {
    regular: Font,
    bold: Font,
    italic: Font,
    bold_italic: Font,
}

impl FontVariants {
    fn new(font: &Font) -> Self {
        let with = |weight, style| Font {
            weight,
            style,
            ..font.clone()
        };
        Self {
            regular: with(FontWeight::NORMAL, FontStyle::Normal),
            bold: with(FontWeight::BOLD, FontStyle::Normal),
            italic: with(FontWeight::NORMAL, FontStyle::Italic),
            bold_italic: with(FontWeight::BOLD, FontStyle::Italic),
        }
    }

    fn get(&self, flags: CellFlags) -> &Font {
        match (
            flags.contains(CellFlags::BOLD),
            flags.contains(CellFlags::ITALIC),
        ) {
            (false, false) => &self.regular,
            (true, false) => &self.bold,
            (false, true) => &self.italic,
            (true, true) => &self.bold_italic,
        }
    }
}

fn text_run(len: usize, (color, flags): (Rgb, CellFlags), fonts: &FontVariants) -> TextRun {
    TextRun {
        len,
        font: fonts.get(flags).clone(),
        color: to_hsla(color),
        background_color: None,
        underline: flags
            .contains(CellFlags::UNDERLINE)
            .then_some(UnderlineStyle {
                thickness: STROKE.on_screen(),
                color: None,
                wavy: false,
            }),
        strikethrough: flags
            .contains(CellFlags::STRIKEOUT)
            .then_some(StrikethroughStyle {
                thickness: STROKE.on_screen(),
                color: None,
            }),
    }
}

/// A cell with nothing to draw besides its background.
fn is_blank(cell: &Cell) -> bool {
    cell.ch == ' '
        && !cell
            .flags
            .intersects(CellFlags::UNDERLINE | CellFlags::STRIKEOUT)
}

/// Copies a row into `highlighted` with the cells of `columns` drawn as
/// selected: in the colors of the terminal the other way round, whatever
/// their own colors, so that what is selected is one band and its text
/// stands out on it.
fn highlight(
    cells: &[Cell],
    columns: std::ops::Range<usize>,
    snapshot: &Snapshot,
    highlighted: &mut Vec<Cell>,
) {
    highlighted.clear();
    highlighted.extend_from_slice(cells);
    for cell in highlighted.get_mut(columns).into_iter().flatten() {
        cell.fg = snapshot.background;
        cell.bg = snapshot.foreground;
    }
}

/// Returns the stretches of a row whose background differs from `default`,
/// as `(first column, end column, color)`, merging neighbors of one color.
fn background_spans(cells: &[Cell], default: Rgb) -> impl Iterator<Item = (usize, usize, Rgb)> {
    let mut col = 0;
    std::iter::from_fn(move || {
        while col < cells.len() && cells[col].bg == default {
            col += 1;
        }
        let start = col;
        let color = cells.get(start)?.bg;
        while col < cells.len() && cells[col].bg == color {
            col += 1;
        }
        Some((start, col, color))
    })
}

pub(crate) fn measure_cell(font: &Font, font_size: Pixels, window: &Window) -> CellSize {
    let text_system = window.text_system();
    let font_id = text_system.resolve_font(font);
    let width = text_system
        .advance(font_id, font_size, 'm')
        .map(|advance| advance.width)
        // A font without an `m` is not a usable terminal font; any sane
        // width keeps the window usable until another one is chosen.
        .unwrap_or(font_size * 0.6);
    let ascent = text_system.ascent(font_id, font_size);
    let descent = text_system.descent(font_id, font_size).abs();
    CellSize {
        width,
        height: cell_height(ascent + descent, font_size),
    }
}

/// Height of a row for a font whose glyphs span `font_height`.
///
/// Rows are exactly as tall as the font, rounded up to whole pixels: the
/// box-drawing characters of full-screen programs are designed to touch
/// their neighbors at that height, and any extra spacing shows as gaps in
/// every vertical line.
fn cell_height(font_height: Pixels, font_size: Pixels) -> Pixels {
    if font_height > px(0.) {
        font_height.ceil()
    } else {
        (font_size * FALLBACK_LINE_HEIGHT_FACTOR).ceil()
    }
}

/// How much smaller the characters are to be for a grid to fit in `room`,
/// when those of now are `cell` large: 1 when it fits as it is.
///
/// Rows are whole pixels high ([`cell_height`]), so it is the whole pixels
/// each of them can have that count.
fn shrink_to_fit(cell: CellSize, grid: GridSize, room: Size<Pixels>) -> f32 {
    let (cols, rows) = (f32::from(grid.cols), f32::from(grid.rows));
    if cols == 0. || rows == 0. || cell.width <= px(0.) || cell.height <= px(0.) {
        return 1.;
    }
    let width = room.width / (cell.width * cols);
    let height = (room.height / rows).floor() / cell.height;
    // Never nothing: a window can be too small for anything to be read.
    width.min(height).clamp(0.05, 1.)
}

/// How many whole cells of `cell` pixels fit in `available`.
fn cells_that_fit(available: Pixels, cell: Pixels) -> u16 {
    if cell <= px(0.) {
        return 1;
    }
    (available / cell).floor().clamp(1., f32::from(u16::MAX)) as u16
}

pub(crate) fn to_hsla(color: Rgb) -> Hsla {
    Hsla::from(Rgba {
        r: f32::from(color.r) / 255.,
        g: f32::from(color.g) / 255.,
        b: f32::from(color.b) / 255.,
        a: 1.,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(ch: char, bg: Rgb) -> Cell {
        Cell {
            ch,
            fg: Rgb::new(255, 255, 255),
            bg,
            flags: CellFlags::empty(),
        }
    }

    #[test]
    fn background_spans_merge_neighbors_and_skip_the_default() {
        let default = Rgb::new(0, 0, 0);
        let red = Rgb::new(255, 0, 0);
        let blue = Rgb::new(0, 0, 255);
        let row = [
            cell('a', default),
            cell('b', red),
            cell('c', red),
            cell('d', blue),
            cell('e', default),
            cell('f', red),
        ];

        let spans: Vec<_> = background_spans(&row, default).collect();
        assert_eq!(spans, [(1, 3, red), (3, 4, blue), (5, 6, red)]);
        assert_eq!(background_spans(&row[..1], default).count(), 0);
        assert_eq!(background_spans(&[], default).count(), 0);
    }

    #[test]
    fn decorated_spaces_are_not_blank() {
        let black = Rgb::new(0, 0, 0);
        assert!(is_blank(&cell(' ', black)));
        assert!(!is_blank(&cell('x', black)));
        let underlined = Cell {
            flags: CellFlags::UNDERLINE,
            ..cell(' ', black)
        };
        assert!(!is_blank(&underlined));
    }

    #[test]
    fn positions_map_to_cells_and_stay_on_the_grid() {
        let layout = GridLayout {
            origin: point(px(6.), px(6.)),
            cell: CellSize {
                width: px(8.),
                height: px(17.),
            },
            size: GridSize::new(80, 24),
        };
        assert_eq!(layout.cell_at(point(px(6.), px(6.))), (0, 0));
        assert_eq!(layout.cell_at(point(px(13.9), px(22.9))), (0, 0));
        assert_eq!(layout.cell_at(point(px(14.), px(23.))), (1, 1));
        // In the padding, and far outside.
        assert_eq!(layout.cell_at(point(px(0.), px(0.))), (0, 0));
        assert_eq!(layout.cell_at(point(px(-50.), px(9000.))), (0, 23));
        assert_eq!(layout.cell_at(point(px(9000.), px(6.))), (79, 0));
    }

    #[test]
    fn positions_map_to_halves_of_cells() {
        let layout = GridLayout {
            origin: point(px(6.), px(6.)),
            cell: CellSize {
                width: px(8.),
                height: px(17.),
            },
            size: GridSize::new(80, 24),
        };
        let pointed = |x: f32, y: f32| {
            let pointed = layout.pointed(point(px(x), px(y)));
            (pointed.col, pointed.row, pointed.right_half)
        };
        assert_eq!(pointed(6., 6.), (0, 0, false));
        assert_eq!(pointed(9.9, 6.), (0, 0, false));
        assert_eq!(pointed(10., 6.), (0, 0, true));
        assert_eq!(pointed(14., 23.), (1, 1, false));
        // Outside the grid: the far half of the nearest cell.
        assert_eq!(pointed(0., 0.), (0, 0, false));
        assert_eq!(pointed(9000., 30.), (79, 1, true));
        assert_eq!(pointed(-50., 9000.), (0, 23, false));
    }

    #[test]
    fn what_is_selected_is_drawn_in_the_colors_of_the_terminal_reversed() {
        let (dark, light, red) = (
            Rgb::new(0, 0, 0),
            Rgb::new(200, 200, 200),
            Rgb::new(200, 0, 0),
        );
        let snapshot = Snapshot {
            foreground: light,
            background: dark,
            ..Snapshot::default()
        };
        let row = [
            cell('a', dark),
            cell('b', red),
            cell(' ', dark),
            cell('d', dark),
        ];
        let mut highlighted = Vec::new();
        highlight(&row, 1..3, &snapshot, &mut highlighted);

        assert_eq!(highlighted.len(), 4);
        assert_eq!((highlighted[0], highlighted[3]), (row[0], row[3]));
        for cell in &highlighted[1..3] {
            assert_eq!((cell.fg, cell.bg), (dark, light));
        }
        assert_eq!(highlighted[1].ch, 'b');
        // One band, blanks included.
        let spans: Vec<_> = background_spans(&highlighted, dark).collect();
        assert_eq!(spans, [(1, 3, light)]);
    }

    #[test]
    fn a_grid_that_is_too_large_is_shrunk_until_it_fits() {
        let cell = CellSize {
            width: px(8.),
            height: px(17.),
        };
        let shrink = |cols, rows, width: f32, height: f32| {
            shrink_to_fit(cell, GridSize::new(cols, rows), size(px(width), px(height)))
        };
        // It fits, with or without room left.
        assert_eq!(shrink(80, 24, 640., 408.), 1.);
        assert_eq!(shrink(80, 24, 2000., 2000.), 1.);
        // Too wide, then too high: 10 whole pixels for each row, and not
        // the 10.6 there are.
        assert_eq!(shrink(160, 24, 640., 408.), 0.5);
        assert_eq!(shrink(80, 38, 640., 403.), 10. / 17.);
        // Nothing to draw yet, and nowhere to draw it.
        assert_eq!(shrink(0, 0, 640., 408.), 1.);
        assert!(shrink(80, 24, 640., 0.) > 0.);
    }

    #[test]
    fn grid_never_collapses_to_zero() {
        assert_eq!(cells_that_fit(px(100.), px(8.)), 12);
        assert_eq!(cells_that_fit(px(3.), px(8.)), 1);
        assert_eq!(cells_that_fit(px(100.), px(0.)), 1);
    }

    #[test]
    fn rows_are_as_tall_as_the_font_in_whole_pixels() {
        assert_eq!(cell_height(px(16.8), px(14.)), px(17.));
        assert_eq!(cell_height(px(17.), px(14.)), px(17.));
        // A font that reports no metrics still gets usable rows.
        assert_eq!(cell_height(px(0.), px(14.)), px(17.));
    }
}
