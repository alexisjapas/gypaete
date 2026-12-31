use std::collections::HashMap;

use super::*;
use crate::roadmap::Known;
use crate::text::Topic;

/// A topic: its name, its theme if it has one, and what it needs.
type Example<'a> = (&'a str, &'a str, &'a [&'a str]);

fn roadmap(topics: &[Example<'_>]) -> Roadmap {
    let known: Vec<Known> = topics
        .iter()
        .map(|(name, theme, needs)| {
            let mut text = "# T\n\n- Stage: idea\n".to_owned();
            if !theme.is_empty() {
                text.push_str(&format!("- Theme: {theme}\n"));
            }
            if !needs.is_empty() {
                text.push_str(&format!("- Needs: {}\n", needs.join(", ")));
            }
            Known::in_main(*name, Topic::read(text))
        })
        .collect();
    Roadmap::new(&known, &HashMap::new())
}

fn picture(roadmap: &Roadmap, columns: usize) -> Layout {
    let all: Vec<usize> = (0..roadmap.topics.len()).collect();
    Layout::new(roadmap, &all, columns)
}

/// The column and the row of a topic, the rows counted by height.
fn cell(layout: &Layout, roadmap: &Roadmap, name: &str) -> (usize, usize) {
    let at = roadmap.find(name).expect("a topic");
    let card = layout.cards.iter().find(|card| card.topic == at);
    let card = card.expect("a card");
    let mut tops: Vec<u32> = layout.cards.iter().map(|card| card.top as u32).collect();
    tops.sort_unstable();
    tops.dedup();
    let row = tops.iter().position(|top| *top == card.top as u32);
    ((card.left / COLUMN) as usize, row.expect("a row"))
}

/// Checks what has to be true of every picture.
fn check(layout: &Layout) {
    let mut lanes_end = 0.;
    for lane in &layout.lanes {
        assert_eq!(lane.top, lanes_end);
        lanes_end += lane.height;
    }
    assert_eq!(layout.height, lanes_end);
    for (at, card) in layout.cards.iter().enumerate() {
        assert!(card.left >= 0. && card.left + CARD.0 <= layout.width);
        let lane = layout
            .lanes
            .iter()
            .find(|lane| card.top >= lane.top && card.top + CARD.1 <= lane.top + lane.height);
        assert!(lane.is_some(), "a card is in no lane");
        for other in &layout.cards[at + 1..] {
            let apart =
                (card.left - other.left).abs() >= CARD.0 || (card.top - other.top).abs() >= CARD.1;
            assert!(apart, "{card:?} is over {other:?}");
        }
    }
    for link in &layout.links {
        let mut from = link.start;
        for stroke in &link.strokes {
            let end = stroke.end();
            assert!(end.0 >= from.0, "{link:?} goes back");
            for step in 1..40_u8 {
                let point = on(*stroke, from, f32::from(step) / 40.);
                let hit = layout.cards.iter().find(|card| {
                    (card.left + 0.01..card.left + CARD.0 - 0.01).contains(&point.0)
                        && (card.top - 1.5..card.top + CARD.1 + 1.5).contains(&point.1)
                });
                assert!(hit.is_none(), "{link:?} goes through {hit:?}");
                assert!((0. ..=layout.height).contains(&point.1));
            }
            from = end;
        }
        let end = |topic: usize| layout.cards.iter().find(|card| card.topic == topic);
        let to = end(link.to).expect("a card");
        assert_eq!(from, (to.left, to.top + CARD.1 / 2.));
    }
}

/// A point of a stroke, `part` of the way along it.
fn on(stroke: Stroke, from: (f32, f32), part: f32) -> (f32, f32) {
    let end = stroke.end();
    match stroke {
        Stroke::Line(_) => (
            from.0 + (end.0 - from.0) * part,
            from.1 + (end.1 - from.1) * part,
        ),
        Stroke::Bend(_) => {
            let (a, b) = stroke.pulls(from);
            let left = 1. - part;
            let mix = |p: [f32; 4]| {
                p[0] * left.powi(3)
                    + 3. * p[1] * left.powi(2) * part
                    + 3. * p[2] * left * part.powi(2)
                    + p[3] * part.powi(3)
            };
            (
                mix([from.0, a.0, b.0, end.0]),
                mix([from.1, a.1, b.1, end.1]),
            )
        }
    }
}

#[test]
fn a_chain_is_on_one_row_from_left_to_right() {
    let roadmap = roadmap(&[
        ("topics", "Projects", &[]),
        ("page", "Projects", &["topics"]),
        ("graph", "Projects", &["page"]),
        ("afar", "Away", &["link"]),
        ("phone", "Away", &["afar", "graph"]),
        ("link", "Computers", &[]),
    ]);
    let layout = picture(&roadmap, 5);
    check(&layout);
    let themes: Vec<_> = layout
        .lanes
        .iter()
        .map(|lane| lane.theme.as_deref())
        .collect();
    assert_eq!(themes, [Some("Away"), Some("Computers"), Some("Projects")]);
    let at = |name: &str| cell(&layout, &roadmap, name);
    assert_eq!(
        [at("topics"), at("page"), at("graph")],
        [(0, 2), (1, 2), (2, 2)]
    );
    assert_eq!([at("afar"), at("phone")], [(1, 0), (3, 0)]);
    assert_eq!(layout.links.len(), 5);
    // What is far goes straight where nothing is in between.
    let find = |name: &str| roadmap.find(name).expect("a topic");
    let far = layout.links.iter().find(|link| link.from == find("afar"));
    let far = far.expect("a link");
    assert!(
        far.strokes
            .iter()
            .all(|stroke| stroke.end().1 == far.start.1)
    );
}

#[test]
fn topics_without_a_link_fill_what_is_seen() {
    let names: Vec<String> = (0..60).map(|at| format!("t{at:02}")).collect();
    let topics: Vec<Example<'_>> = names
        .iter()
        .map(|name| (name.as_str(), "", &[][..]))
        .collect();
    let roadmap = roadmap(&topics);
    let layout = picture(&roadmap, 5);
    check(&layout);
    assert_eq!(layout.lanes.len(), 1);
    assert_eq!(layout.lanes[0].theme, None);
    assert_eq!(layout.width, 5. * COLUMN - GUTTER);
    assert_eq!(layout.height, 12. * ROW);
    assert_eq!(cell(&layout, &roadmap, "t06"), (1, 1));
    // One under the other where there is room for one only.
    assert_eq!(picture(&roadmap, 0).height, 60. * ROW);
}

#[test]
fn one_topic_and_none_are_pictures_too() {
    let one = roadmap(&[("a", "", &["a", "gone"])]);
    let layout = picture(&one, 5);
    check(&layout);
    assert_eq!((layout.width, layout.height), (CARD.0, ROW));
    assert_eq!(picture(&Roadmap::default(), 5), Layout::default());
}

#[test]
fn needs_that_come_back_still_make_a_picture() {
    let roadmap = roadmap(&[
        ("a", "X", &["c"]),
        ("b", "X", &["a"]),
        ("c", "Y", &["b", "c"]),
        ("d", "Y", &["c"]),
    ]);
    let layout = picture(&roadmap, 3);
    check(&layout);
    assert_eq!(layout.cards.len(), 4);
    // The one that closes the round is left out.
    assert_eq!(layout.links.len(), 3);
}

#[test]
fn a_theme_is_the_same_whatever_its_capitals() {
    let roadmap = roadmap(&[("a", "Review", &[]), ("b", "review", &[]), ("c", "", &[])]);
    let layout = picture(&roadmap, 5);
    let themes: Vec<_> = layout
        .lanes
        .iter()
        .map(|lane| lane.theme.as_deref())
        .collect();
    assert_eq!(themes, [Some("Review"), None]);
}

#[test]
fn no_link_runs_through_a_card_whatever_the_topics() {
    // Numbers that are always the same: a picture that fails can be found.
    let mut seed: u64 = 7;
    let mut below = |most: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % most
    };
    for round in 0..400 {
        let count = 1 + below(60);
        let names: Vec<String> = (0..count).map(|at| format!("t{at:02}")).collect();
        let themes = ["", "A", "B", "C", "D", "E", "F"];
        let used = 1 + below(themes.len());
        let needs: Vec<Vec<&str>> = (0..count)
            .map(|_| {
                (0..below(4))
                    .map(|_| names[below(count)].as_str())
                    .collect()
            })
            .collect();
        let sparse = round % 2 == 0;
        let topics: Vec<Example<'_>> = (0..count)
            .map(|at| {
                let needs = if sparse && at % 3 > 0 {
                    &[][..]
                } else {
                    &needs[at]
                };
                (names[at].as_str(), themes[below(used)], needs)
            })
            .collect();
        let roadmap = roadmap(&topics);
        let columns = 1 + below(6);
        let layout = picture(&roadmap, columns);
        check(&layout);
        assert_eq!(layout.cards.len(), count);
        assert_eq!(layout, picture(&roadmap, columns));
    }
}

#[test]
fn the_arrows_go_from_card_to_card() {
    let roadmap = roadmap(&[
        ("a", "X", &[]),
        ("b", "X", &["a"]),
        ("c", "Y", &["a"]),
        ("d", "Y", &["c"]),
    ]);
    let layout = picture(&roadmap, 5);
    let next = |from: Option<&str>, way: Way| {
        let from = from.and_then(|name| roadmap.find(name));
        let next = layout.next(from, way)?;
        Some(roadmap.topics[next].name.as_str())
    };
    assert_eq!(next(None, Way::Right), Some("a"));
    assert_eq!(next(Some("a"), Way::Right), Some("b"));
    assert_eq!(next(Some("b"), Way::Down), Some("c"));
    assert_eq!(next(Some("c"), Way::Right), Some("d"));
    assert_eq!(next(Some("d"), Way::Up), Some("b"));
    assert_eq!(next(Some("a"), Way::Left), None);
}
