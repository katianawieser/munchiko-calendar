//! Reading accessory details out of names and descriptions (M16d).
//!
//! Before M16a, size, pet, shape, attachments and the first occasion were
//! written into each description ("Small velcro bow tie, no tails", "made for
//! Mochi, originally made for Lunar New Year"). The tidy page offers them as
//! suggestions for the new fields, each with the words it was read from, for
//! Katiana to accept or decline.
//!
//! The rules are deliberately narrow, plain word matching rather than
//! "understanding": a size word only counts next to "bow" / "bandana" / …
//! ("large orange pumpkins" is about the print, not the bow), and an event
//! after "reused for" isn't the first occasion. On her 56 accessories the
//! rules found 71 details for 40 of them, and reading every one turned up a
//! single mistake (now a rule). They only ever suggest; she reviews.
//!
//! Pure, like `naming` and `suggest`: no database, easy to test.

use std::collections::HashSet;
use std::ops::Range;

use chrono::NaiveDate;

use crate::models::{
    Accessory, AccessoryId, AccessoryKind, Attachment, DetailValue, Event, EventId, Pet, Shape,
    Size,
};

/// Where a suggestion was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evidence {
    /// Words of the description (a byte range of it), shown highlighted.
    Description(Range<usize>),
    /// Words of the name, as written there: "Large", "Mochi's".
    Name(String),
    /// The matching accessory's size or pet (the other one of the set).
    Partner(AccessoryId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub value: DetailValue,
    pub evidence: Evidence,
}

/// Suggestions for every accessory that has any, in the order given.
/// Only empty fields get one (and only attachments it doesn't have yet);
/// anything in `declined` is left out. Sets help each other: a partner's
/// size or pet (saved, or read from its own description) suggests the
/// opposite for the other one.
pub fn suggestions(
    accessories: &[Accessory],
    events: &[Event],
    today: NaiveDate,
    declined: &HashSet<(AccessoryId, DetailValue)>,
) -> Vec<(AccessoryId, Vec<Suggestion>)> {
    let live = |id: AccessoryId, list: Vec<Suggestion>| -> Vec<Suggestion> {
        list.into_iter()
            .filter(|s| !declined.contains(&(id, s.value)))
            .collect()
    };
    let direct: Vec<Vec<Suggestion>> = accessories
        .iter()
        .map(|a| live(a.id, read(a, events, today)))
        .collect();

    let mut all = Vec::new();
    for (i, accessory) in accessories.iter().enumerate() {
        let mut list = direct[i].clone();
        let partner = accessory
            .pair_id
            .and_then(|p| accessories.iter().position(|a| a.id == p));
        if let Some(j) = partner {
            list.extend(live(
                accessory.id,
                from_partner(accessory, &list, &accessories[j], &direct[j]),
            ));
        }
        if !list.is_empty() {
            all.push((accessory.id, list));
        }
    }
    all
}

/// What one accessory's own name and description say.
fn read(accessory: &Accessory, events: &[Event], today: NaiveDate) -> Vec<Suggestion> {
    let details = &accessory.details;
    let text = accessory.description.as_str();
    let desc = words(text);
    let mut out = Vec::new();
    let mut add = |value, evidence| {
        if !DetailValue::is_filled_in(&value, details) {
            out.push(Suggestion { value, evidence });
        }
    };

    if let Some((size, word)) = size_in_name(&accessory.name) {
        add(DetailValue::Size(size), Evidence::Name(word));
    } else if let Some((size, span)) = size_in(text, &desc) {
        add(DetailValue::Size(size), Evidence::Description(span));
    }

    if let Some((pet, evidence)) = pet_in(&accessory.name, &desc) {
        add(DetailValue::MadeFor(pet), evidence);
    }

    if accessory.kind == AccessoryKind::Bow {
        if let Some((shape, evidence)) = shape_in(&accessory.name, &desc) {
            add(DetailValue::Shape(shape), evidence);
        }
    }

    if let Some((event, span)) = first_event_in(text, &desc, events, today) {
        add(DetailValue::FirstEvent(event), Evidence::Description(span));
    }

    for (attachment, span) in attachments_in(&desc) {
        add(
            DetailValue::Attachment(attachment),
            Evidence::Description(span),
        );
    }
    out
}

/// Size and pet from the other one of the set, when this one has neither
/// saved nor read: Large ↔ Small (a Medium partner says nothing), Mochi ↔
/// Momo.
fn from_partner(
    accessory: &Accessory,
    own: &[Suggestion],
    partner: &Accessory,
    partner_read: &[Suggestion],
) -> Vec<Suggestion> {
    let has = |f: fn(&DetailValue) -> bool| own.iter().any(|s| f(&s.value));
    let partner_size = partner.details.size.or_else(|| {
        partner_read.iter().find_map(|s| match s.value {
            DetailValue::Size(size) => Some(size),
            _ => None,
        })
    });
    let partner_pet = partner.details.made_for.or_else(|| {
        partner_read.iter().find_map(|s| match s.value {
            DetailValue::MadeFor(pet) => Some(pet),
            _ => None,
        })
    });
    let mut out = Vec::new();
    let evidence = Evidence::Partner(partner.id);
    if accessory.details.size.is_none() && !has(|v| matches!(v, DetailValue::Size(_))) {
        let opposite = match partner_size {
            Some(Size::Large) => Some(Size::Small),
            Some(Size::Small) => Some(Size::Large),
            _ => None,
        };
        if let Some(size) = opposite {
            out.push(Suggestion {
                value: DetailValue::Size(size),
                evidence: evidence.clone(),
            });
        }
    }
    if accessory.details.made_for.is_none() && !has(|v| matches!(v, DetailValue::MadeFor(_))) {
        if let Some(pet) = partner_pet {
            let other = match pet {
                Pet::Mochi => Pet::Momo,
                Pet::Momo => Pet::Mochi,
            };
            out.push(Suggestion {
                value: DetailValue::MadeFor(other),
                evidence,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

/// A word of a text: lowercase, curly apostrophes made straight, with where
/// it is in the original (bytes), so matches can be highlighted.
#[derive(Debug, Clone, PartialEq)]
struct Word {
    text: String,
    span: Range<usize>,
}

/// Letters, digits and apostrophes make words ("Momo's" is one word).
fn words(text: &str) -> Vec<Word> {
    let mut list = Vec::new();
    let mut start = None;
    let is_word = |c: char| c.is_alphanumeric() || c == '\'' || c == '’';
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (is_word(c), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                list.push(Word {
                    text: text[s..i].to_lowercase().replace('’', "'"),
                    span: s..i,
                });
                start = None;
            }
            _ => {}
        }
    }
    list
}

/// Whether the text between two words breaks a phrase (a comma, full stop…),
/// so "bow, small with gems" doesn't read "small" as the bow's size.
fn breaks_between(text: &str, before: &Word, after: &Word) -> bool {
    text[before.span.end..after.span.start]
        .chars()
        .any(|c| matches!(c, ',' | '.' | ';' | ':' | '(' | ')'))
}

// ---------------------------------------------------------------------------
// The rules, one per detail
// ---------------------------------------------------------------------------

fn size_word(word: &str) -> Option<Size> {
    match word {
        "small" | "smaller" | "mini" => Some(Size::Small),
        "medium" => Some(Size::Medium),
        "large" | "larger" => Some(Size::Large),
        _ => None,
    }
}

/// Katiana's names often end (or start) with the size: "Fig Small".
fn size_in_name(name: &str) -> Option<(Size, String)> {
    words(name)
        .iter()
        .find_map(|w| size_word(&w.text).map(|size| (size, name[w.span.clone()].to_string())))
}

/// Words that say a size word is about the accessory itself.
const ITEM_WORDS: &[&str] = &[
    "bow", "bows", "bandana", "bandanas", "scarf", "one", "size", "sized",
];

/// "Small velcro bow tie", "large Foggy Dog Size", "Medium sized": a size word
/// with an item word at most five words later, in the same phrase.
fn size_in(text: &str, words: &[Word]) -> Option<(Size, Range<usize>)> {
    for (i, word) in words.iter().enumerate() {
        let Some(size) = size_word(&word.text) else {
            continue;
        };
        // "Very small" starts the highlight at "very".
        let start = match i.checked_sub(1).map(|p| &words[p]) {
            Some(prev) if prev.text == "very" => prev.span.start,
            _ => word.span.start,
        };
        for j in i + 1..words.len().min(i + 6) {
            if breaks_between(text, &words[j - 1], &words[j]) {
                break;
            }
            if ITEM_WORDS.contains(&words[j].text.as_str()) {
                return Some((size, start..words[j].span.end));
            }
        }
    }
    None
}

fn pet_word(word: &str) -> Option<Pet> {
    match word.trim_end_matches("'s") {
        "mochi" => Some(Pet::Mochi),
        "momo" => Some(Pet::Momo),
        _ => None,
    }
}

/// "made for Momo" / "originally for Mochi" / "made for cats", else a name or
/// description that starts with a pet ("Momo's pun costume"). Just a pet's
/// name isn't enough: "since Mochi redesigned it" isn't who it's for.
fn pet_in(name: &str, desc: &[Word]) -> Option<(Pet, Evidence)> {
    for pair in desc.windows(2) {
        if pair[0].text != "for" {
            continue;
        }
        let pet = pet_word(&pair[1].text).or(match pair[1].text.as_str() {
            "cat" | "cats" => Some(Pet::Momo),
            "dog" | "dogs" => Some(Pet::Mochi),
            _ => None,
        });
        if let Some(pet) = pet {
            return Some((
                pet,
                Evidence::Description(pair[0].span.start..pair[1].span.end),
            ));
        }
    }
    if let Some(first) = words(name).first() {
        if let Some(pet) = pet_word(&first.text) {
            return Some((pet, Evidence::Name(name[first.span.clone()].to_string())));
        }
    }
    let first = desc.first()?;
    // Only the possessive: "Momo's pun costume", not "Mochi redesigned it".
    if first.text.ends_with("'s") {
        if let Some(pet) = pet_word(&first.text) {
            return Some((pet, Evidence::Description(first.span.clone())));
        }
    }
    None
}

/// Every bow is pinched in the middle, so a bow's shape is its tails: "bow
/// tie" or "no tails" → bow tie; any other mention of tails → sailor bow.
fn shape_in(name: &str, desc: &[Word]) -> Option<(Shape, Evidence)> {
    for pair in desc.windows(2) {
        let (a, b) = (pair[0].text.as_str(), pair[1].text.as_str());
        if (a == "bow" && matches!(b, "tie" | "ties"))
            || (a == "no" && matches!(b, "tail" | "tails"))
        {
            let span = pair[0].span.start..pair[1].span.end;
            return Some((Shape::BowTie, Evidence::Description(span)));
        }
    }
    let name_words = words(name);
    for pair in name_words.windows(2) {
        if pair[0].text == "bow" && pair[1].text == "tie" {
            let written = &name[pair[0].span.start..pair[1].span.end];
            return Some((Shape::BowTie, Evidence::Name(written.to_string())));
        }
    }
    desc.iter()
        .find(|w| matches!(w.text.as_str(), "tail" | "tails"))
        .map(|w| (Shape::SailorBow, Evidence::Description(w.span.clone())))
}

/// Each way to attach it the description mentions, once, in list order.
fn attachments_in(desc: &[Word]) -> Vec<(Attachment, Range<usize>)> {
    let mut found: Vec<(Attachment, Range<usize>)> = Vec::new();
    let mut add = |a, span: Range<usize>| {
        if !found.iter().any(|(f, _)| *f == a) {
            found.push((a, span));
        }
    };
    for (i, w) in desc.iter().enumerate() {
        let next = desc.get(i + 1).map(|n| n.text.as_str());
        let span_to = |end: &Word| w.span.start..end.span.end;
        match w.text.as_str() {
            "velcro" => add(Attachment::Velcro, w.span.clone()),
            "clip" | "clips" => add(Attachment::Clip, w.span.clone()),
            "elastic" => add(Attachment::Elastic, w.span.clone()),
            "neck" if next == Some("loop") => add(Attachment::NeckLoop, span_to(&desc[i + 1])),
            // "loop around collar", "looped on a collar"
            "loop" | "looped" | "loops" => {
                if let Some(collar) = desc[i + 1..].iter().take(3).find(|n| n.text == "collar") {
                    add(Attachment::NeckLoop, span_to(collar));
                }
            }
            // "tie bandana", "ties on"
            "tie" | "ties" if matches!(next, Some("bandana" | "on")) => {
                add(Attachment::TiesOn, span_to(&desc[i + 1]))
            }
            _ => {}
        }
    }
    found.sort_by_key(|(a, _)| *a);
    found
}

/// Words just before an event that mean it was NOT the first occasion.
const LATER_USE: &[&str] = &["reused", "also", "again"];

/// The first event the description names ("originally made for Lunar New
/// Year", "Halloween 2026 Costume", "on Earthday"): matched ignoring capitals,
/// spaces and apostrophes, whole words only, skipping "reused for Memorial
/// Day". Of the events with that name, the most recent one that has started
/// by `today` (the occasion it was made for), else the next one.
fn first_event_in(
    text: &str,
    desc: &[Word],
    events: &[Event],
    today: NaiveDate,
) -> Option<(EventId, Range<usize>)> {
    // The description as letters and digits only, each with its byte range
    // in the original, so a match can be mapped back for highlighting.
    let letters: Vec<(char, Range<usize>)> = text
        .char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .flat_map(|(i, c)| {
            let end = i + c.len_utf8();
            c.to_lowercase().map(move |l| (l, i..end))
        })
        .collect();
    let squeezed: Vec<char> = letters.iter().map(|(c, _)| *c).collect();
    let is_word_edge = |byte: usize| {
        text[..byte]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric() && c != '\'')
    };
    let ends_word = |byte: usize| {
        text[byte..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric())
    };

    let mut best: Option<(Range<usize>, &str)> = None;
    for event in events {
        let key: Vec<char> = event
            .name
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        if key.is_empty() || key.len() > squeezed.len() {
            continue;
        }
        for at in 0..=squeezed.len() - key.len() {
            if squeezed[at..at + key.len()] != key[..] {
                continue;
            }
            let span = letters[at].1.start..letters[at + key.len() - 1].1.end;
            if !is_word_edge(span.start) || !ends_word(span.end) {
                continue;
            }
            let before: Vec<&str> = desc
                .iter()
                .filter(|w| w.span.end <= span.start)
                .rev()
                .take(2)
                .map(|w| w.text.as_str())
                .collect();
            if before.iter().any(|w| LATER_USE.contains(w)) {
                continue;
            }
            // Earliest in the text; at the same place, the longer name.
            let better = best.as_ref().is_none_or(|(b, _)| {
                span.start < b.start || (span.start == b.start && span.end > b.end)
            });
            if better {
                best = Some((span, &event.name));
            }
            break;
        }
    }
    let (span, name) = best?;
    let same_name = || events.iter().filter(|e| e.name == name);
    let occasion = same_name()
        .filter(|e| e.start <= today)
        .max_by_key(|e| e.start)
        .or_else(|| same_name().min_by_key(|e| e.start))?;
    Some((occasion.id, span))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AccessoryDetails, AccessoryStatus, EventKind, Source};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn bow(id: i64, name: &str, description: &str) -> Accessory {
        Accessory {
            id: AccessoryId(id),
            kind: AccessoryKind::Bow,
            name: name.into(),
            description: description.into(),
            colors: vec![],
            colors_from_fabrics: false,
            tags: vec![],
            fabrics: vec![],
            source: Source::Handmade,
            status: AccessoryStatus::Ready,
            pair_id: None,
            make_days: None,
            quantity: 1,
            details: AccessoryDetails::default(),
        }
    }

    fn event(id: i64, name: &str, start: NaiveDate) -> Event {
        Event {
            id: EventId(id),
            name: name.into(),
            description: String::new(),
            kind: EventKind::Holiday,
            start,
            end: None,
            keywords: vec![],
            from_holidays_file: true,
        }
    }

    fn events() -> Vec<Event> {
        vec![
            event(20, "Thanksgiving", d(2026, 11, 26)),
            event(21, "Thanksgiving", d(2027, 11, 25)),
            event(30, "Earth Day", d(2026, 4, 22)),
            event(3, "Momo's Birthday", d(2026, 3, 3)),
            event(14, "Memorial Day", d(2026, 5, 25)),
            event(19, "Halloween", d(2026, 10, 31)),
            event(50, "Valentine's Day", d(2027, 2, 14)),
        ]
    }

    const TODAY: NaiveDate = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();

    /// The suggestions for one accessory, as (value, highlighted words).
    fn read_one(a: &Accessory) -> Vec<(DetailValue, String)> {
        read(a, &events(), TODAY)
            .into_iter()
            .map(|s| {
                let why = match s.evidence {
                    Evidence::Description(span) => a.description[span].to_string(),
                    Evidence::Name(words) => format!("name: {words}"),
                    Evidence::Partner(id) => format!("partner {}", id.0),
                };
                (s.value, why)
            })
            .collect()
    }

    use DetailValue as V;

    #[test]
    fn a_full_description_gives_every_detail_with_its_words() {
        let tie = bow(
            1,
            "Halloween Glitter Spider Web Bow Tie",
            "Small bow tie, made for cats, black with glittery colorful webs, has neck loop with velcro",
        );
        assert_eq!(
            read_one(&tie),
            [
                (V::Size(Size::Small), "Small bow".into()),
                (V::MadeFor(Pet::Momo), "for cats".into()),
                (V::Shape(Shape::BowTie), "bow tie".into()),
                (V::Attachment(Attachment::Velcro), "velcro".into()),
                (V::Attachment(Attachment::NeckLoop), "neck loop".into()),
            ]
        );
    }

    #[test]
    fn size_words_count_only_next_to_the_item() {
        let size = |name, desc| {
            read_one(&bow(1, name, desc))
                .into_iter()
                .find(|(v, _)| matches!(v, V::Size(_)))
        };
        assert_eq!(
            size("Fig Small", "Foggy Dog Fig and Leaf print"),
            Some((V::Size(Size::Small), "name: Small".into()))
        );
        assert_eq!(
            size("Dark Blue Velvet", "Blue velvet small Foggy Dog bow"),
            Some((V::Size(Size::Small), "small Foggy Dog bow".into()))
        );
        assert_eq!(
            size("Tropical", "Very small little bow tie"),
            Some((V::Size(Size::Small), "Very small little bow".into()))
        );
        assert_eq!(
            size("Pumpkin", "Medium sized tie Bandana"),
            Some((V::Size(Size::Medium), "Medium sized".into()))
        );
        // About the print, not the bow.
        assert_eq!(
            size("Pumpkin", "yellow base with large orange pumpkins"),
            None
        );
        assert_eq!(size("Gingham", "putting a large patch in the middle"), None);
        // A comma ends the phrase.
        assert_eq!(
            size("Gems", "Premade bow, small with studded gems, stiff bow"),
            None
        );
    }

    #[test]
    fn the_pet_needs_for_or_a_possessive() {
        let pet = |name, desc| {
            read_one(&bow(1, name, desc))
                .into_iter()
                .find(|(v, _)| matches!(v, V::MadeFor(_)))
        };
        assert_eq!(
            pet("Science", "not well ironed, originally for Mochi"),
            Some((V::MadeFor(Pet::Mochi), "for Mochi".into()))
        );
        assert_eq!(
            pet("Momo's Pokemon Bow", "Small pokemon bow"),
            Some((V::MadeFor(Pet::Momo), "name: Momo's".into()))
        );
        assert_eq!(
            pet("Cocktail Shrimp", "Momo's pun costume"),
            Some((V::MadeFor(Pet::Momo), "Momo's".into()))
        );
        assert_eq!(
            pet("Gingham", "slightly asymmetric since Mochi redesigned it"),
            None
        );
    }

    #[test]
    fn the_shape_is_read_from_the_tails_for_bows_only() {
        let shape = |a: &Accessory| {
            read_one(a)
                .into_iter()
                .find(|(v, _)| matches!(v, V::Shape(_)))
                .map(|(v, _)| v)
        };
        assert_eq!(
            shape(&bow(1, "Dogs", "originally from Disney hat, no tails")),
            Some(V::Shape(Shape::BowTie))
        );
        assert_eq!(
            shape(&bow(1, "Moose Bow Tie", "woven moose head pattern")),
            Some(V::Shape(Shape::BowTie))
        );
        assert_eq!(
            shape(&bow(
                1,
                "Ornament",
                "has super long tails and barrette clip"
            )),
            Some(V::Shape(Shape::SailorBow))
        );
        let mut scarf = bow(1, "Fox", "tails of foxes");
        scarf.kind = AccessoryKind::Scarf;
        assert_eq!(shape(&scarf), None);
    }

    #[test]
    fn the_first_event_skips_later_uses() {
        let first = |desc| {
            read_one(&bow(1, "Bow", desc))
                .into_iter()
                .find(|(v, _)| matches!(v, V::FirstEvent(_)))
        };
        // The 2026 Thanksgiving has started; the 2027 one hasn't.
        assert_eq!(
            first("Large bow originally made for thanksgiving"),
            Some((V::FirstEvent(EventId(20)), "thanksgiving".into()))
        );
        // Spaces and apostrophes don't matter.
        assert_eq!(
            first("Turtles in Batik bow originally made for Mochi on Earthday"),
            Some((V::FirstEvent(EventId(30)), "Earthday".into()))
        );
        assert_eq!(
            first("originally made for Momo's birthday"),
            Some((V::FirstEvent(EventId(3)), "Momo's birthday".into()))
        );
        assert_eq!(
            first("originally made for the Superbowl Throwback, reused for memorial day"),
            None,
            "no Superbowl event, and Memorial Day was a later use"
        );
        // Not inside another word; an event still to come if it's the only one.
        assert_eq!(first("a halloweenish print"), None);
        assert_eq!(
            first("for Valentine's Day"),
            Some((V::FirstEvent(EventId(50)), "Valentine's Day".into()))
        );
    }

    #[test]
    fn attachments_are_each_read_once_in_list_order() {
        let found = |desc| {
            read_one(&bow(1, "Bow", desc))
                .into_iter()
                .filter_map(|(v, why)| match v {
                    V::Attachment(a) => Some((a, why)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            found("tie bandana but also might loop around collar"),
            [
                (Attachment::NeckLoop, "loop around collar".into()),
                (Attachment::TiesOn, "tie bandana".into()),
            ]
        );
        assert_eq!(
            found("Velcro on the back, more velcro"),
            [(Attachment::Velcro, "Velcro".into())]
        );
        assert!(found("has no attachments").is_empty());
    }

    #[test]
    fn filled_in_fields_get_no_suggestion() {
        let mut tie = bow(1, "Moose Bow Tie", "Small bow tie with Velcro, clip");
        tie.details.size = Some(Size::Large);
        tie.details.shape = Some(Shape::SailorBow);
        tie.details.attachments = vec![Attachment::Velcro];
        assert_eq!(
            read_one(&tie),
            [(V::Attachment(Attachment::Clip), "clip".into())],
            "never replaces what's there; only adds attachments it lacks"
        );
    }

    #[test]
    fn a_set_suggests_the_opposite_size_and_pet() {
        let mut large = bow(1, "Chicago Bears Large", "Chicago bears bow made for Mochi");
        let mut small = bow(2, "Bears", "Chicago bears bow");
        large.pair_id = Some(small.id);
        small.pair_id = Some(large.id);
        let found = suggestions(&[large.clone(), small.clone()], &[], TODAY, &HashSet::new());
        let partner = Evidence::Partner(AccessoryId(1));
        assert_eq!(
            found[1],
            (
                AccessoryId(2),
                vec![
                    Suggestion {
                        value: V::Size(Size::Small),
                        evidence: partner.clone()
                    },
                    Suggestion {
                        value: V::MadeFor(Pet::Momo),
                        evidence: partner
                    },
                ]
            )
        );

        // A Medium partner says nothing about size; a saved pet still counts.
        large.description.clear();
        large.details.size = Some(Size::Medium);
        large.details.made_for = Some(Pet::Momo);
        let found = suggestions(&[large, small], &[], TODAY, &HashSet::new());
        let values: Vec<_> = found[0].1.iter().map(|s| s.value).collect();
        assert_eq!(found[0].0, AccessoryId(2));
        assert_eq!(values, [V::MadeFor(Pet::Mochi)]);
    }

    #[test]
    fn declined_suggestions_stay_away() {
        let tie = bow(1, "Moose Bow Tie Small", "with Velcro");
        let declined: HashSet<_> = [
            (AccessoryId(1), V::Size(Size::Small)),
            (AccessoryId(1), V::Attachment(Attachment::Velcro)),
        ]
        .into();
        let found = suggestions(std::slice::from_ref(&tie), &[], TODAY, &declined);
        let values: Vec<_> = found[0].1.iter().map(|s| s.value).collect();
        assert_eq!(values, [V::Shape(Shape::BowTie)]);

        // Nothing left: the accessory isn't listed at all.
        let mut all = declined;
        all.insert((AccessoryId(1), V::Shape(Shape::BowTie)));
        assert!(suggestions(&[tie], &[], TODAY, &all).is_empty());
    }
}
