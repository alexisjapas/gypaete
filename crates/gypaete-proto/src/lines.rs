//! The lines of a terminal: their numbers in a frame, and the text of those
//! a client asks for (ADR 0034).

use gypaete_term::{LineNumbers, LineText};

use crate::wire;

/// Asks for the text of lines, by their numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadLines {
    /// The numbering a frame gave (see [`LineNumbers::numbering`]).
    pub numbering: u32,
    pub first: u64,
    /// The answer can hold fewer.
    pub count: u32,
}

pub(crate) fn numbers_to_wire(numbers: LineNumbers) -> wire::LineNumbers {
    wire::LineNumbers {
        numbering: numbers.numbering,
        first: numbers.first,
        oldest: numbers.oldest,
    }
}

/// `None` for numbers that make no sense: a client adds to them.
pub(crate) fn numbers_from_wire(numbers: wire::LineNumbers) -> Option<LineNumbers> {
    let make_sense =
        numbers.numbering != 0 && numbers.oldest <= numbers.first && numbers.first < u64::MAX / 2;
    make_sense.then_some(LineNumbers {
        numbering: numbers.numbering,
        first: numbers.first,
        oldest: numbers.oldest,
    })
}

pub(crate) fn read_to_wire(read: ReadLines) -> wire::ReadLines {
    wire::ReadLines {
        numbering: read.numbering,
        first: read.first,
        count: read.count,
    }
}

pub(crate) fn read_from_wire(read: wire::ReadLines) -> ReadLines {
    ReadLines {
        numbering: read.numbering,
        first: read.first,
        count: read.count,
    }
}

pub(crate) fn to_wire(lines: &[LineText]) -> wire::Lines {
    wire::Lines {
        lines: lines
            .iter()
            .map(|line| wire::Line {
                cells: line.cells.iter().collect(),
                combining: line
                    .combining
                    .iter()
                    .map(|(col, mark)| wire::Combining {
                        col: u32::from(*col),
                        character: u32::from(*mark),
                    })
                    .collect(),
                goes_on: line.goes_on,
            })
            .collect(),
    }
}

pub(crate) fn from_wire(lines: wire::Lines) -> Vec<LineText> {
    lines
        .lines
        .into_iter()
        .map(|line| LineText {
            cells: line.cells.chars().collect(),
            combining: line
                .combining
                .into_iter()
                .map(|combining| {
                    (
                        u16::try_from(combining.col).unwrap_or(u16::MAX),
                        char::from_u32(combining.character).unwrap_or(char::REPLACEMENT_CHARACTER),
                    )
                })
                .collect(),
            goes_on: line.goes_on,
        })
        .collect()
}
