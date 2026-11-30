//! The tidy page (M16d): details read from existing accessories' names and
//! descriptions (see `crate::tidy`), offered for Katiana to accept or decline
//! in one go.
//!
//! Every suggestion starts ticked; Save fills in the ticked ones and
//! remembers the unticked ones as declined, so the page only ever shows what
//! she hasn't decided yet. The server works the suggestions out again on
//! Save and only acts on ones that are still suggested, so a stale page (or
//! a hand-made request) can't fill in anything else.

use std::collections::{HashMap, HashSet};

use askama::Template;
use axum::Form;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};

use super::forms::{ATTACHMENTS, FormData, PETS, SHAPES, SIZES, label_of};
use super::{AppError, AppState, photos, render};
use crate::models::{Accessory, AccessoryId, DetailValue, Event, EventId, PhotoOwner};
use crate::tidy::{self, Evidence, Suggestion};

#[derive(Template)]
#[template(path = "tidy.html")]
struct TidyPage {
    cards: Vec<Card>,
    /// How many suggestions the page shows in all.
    total: usize,
    /// "Filled in 12 details. 2 won't be suggested again." after a Save.
    notice: Option<String>,
}

/// One accessory with its suggestions.
struct Card {
    name: String,
    href: String,
    thumb: Option<String>,
    /// The description, with the words suggestions were read from marked.
    description: Vec<Segment>,
    items: Vec<Item>,
}

/// A piece of a description; `marked` pieces are shown highlighted.
#[derive(Debug, PartialEq)]
struct Segment {
    text: String,
    marked: bool,
}

/// One suggestion as a checkbox.
struct Item {
    /// The checkbox value: "12:size:small" (see [`key`]).
    key: String,
    field: &'static str,
    value: String,
    /// "“Small velcro bow”", "its name says “Large”"…
    why: String,
}

/// Everything the suggestions are worked out from.
struct Loaded {
    accessories: Vec<Accessory>,
    events: Vec<Event>,
    found: Vec<(AccessoryId, Vec<Suggestion>)>,
}

async fn load(state: &AppState) -> Result<Loaded, AppError> {
    let accessories = state.db.list_accessories().await?;
    let events = state.db.list_events().await?;
    let declined: HashSet<_> = state.db.declined_details().await?.into_iter().collect();
    let found = tidy::suggestions(&accessories, &events, state.today(), &declined);
    Ok(Loaded {
        accessories,
        events,
        found,
    })
}

/// How many accessories the tidy page has suggestions for (for the link on
/// the Accessories page).
pub async fn count(state: &AppState) -> Result<usize, AppError> {
    Ok(load(state).await?.found.len())
}

/// `GET /accessories/tidy`
pub async fn page(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, AppError> {
    let Loaded {
        accessories,
        events,
        found,
    } = load(&state).await?;
    let thumbnails = photos::thumbnails(&state).await?;
    let mut cards = Vec::new();
    for (id, suggestions) in &found {
        let Some(accessory) = accessories.iter().find(|a| a.id == *id) else {
            continue;
        };
        let items = suggestions
            .iter()
            .map(|s| Item {
                key: key(*id, &s.value),
                field: field_label(&s.value),
                value: value_label(&s.value, &events),
                why: why(s, accessory, &accessories),
            })
            .collect();
        let marks = suggestions.iter().filter_map(|s| match &s.evidence {
            Evidence::Description(span) => Some(span.clone()),
            _ => None,
        });
        cards.push(Card {
            name: accessory.name.clone(),
            href: format!("/accessories/{}", id.0),
            thumb: thumbnails.get(&PhotoOwner::Accessory(*id)).cloned(),
            description: segments(&accessory.description, marks.collect()),
            items,
        });
    }
    let notice = query.get("filled").map(|filled| {
        let declined = query.get("declined").map_or("0", String::as_str);
        let mut text = format!("Filled in {filled} details.");
        if declined != "0" {
            text.push_str(&format!(" {declined} won't be suggested again."));
        }
        text
    });
    let total = cards.iter().map(|c| c.items.len()).sum();
    Ok(render(TidyPage {
        cards,
        total,
        notice,
    })?
    .into_response())
}

/// `POST /accessories/tidy`: every suggestion that was on the page comes as
/// `shown`; the ticked ones also as `accept`.
pub async fn save(
    State(state): State<AppState>,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Result<Response, AppError> {
    let form = FormData::new(pairs);
    let Loaded { found, .. } = load(&state).await?;
    let (accept, decline) = decide(
        &found,
        &form.all("shown").collect::<Vec<_>>(),
        &form.all("accept").collect::<Vec<_>>(),
    );
    let filled = state.db.fill_in_details(&accept, &decline).await?;
    Ok(Redirect::to(&format!(
        "/accessories/tidy?filled={filled}&declined={}",
        decline.len()
    ))
    .into_response())
}

type Decisions = Vec<(AccessoryId, DetailValue)>;

/// Split the suggestions that were shown into accepted (ticked) and declined
/// (not ticked). Anything not suggested any more is ignored.
fn decide(
    found: &[(AccessoryId, Vec<Suggestion>)],
    shown: &[&str],
    ticked: &[&str],
) -> (Decisions, Decisions) {
    let (mut accept, mut decline) = (Vec::new(), Vec::new());
    for (id, suggestions) in found {
        for s in suggestions {
            let k = key(*id, &s.value);
            if !shown.contains(&k.as_str()) {
                continue;
            }
            if ticked.contains(&k.as_str()) {
                accept.push((*id, s.value));
            } else {
                decline.push((*id, s.value));
            }
        }
    }
    (accept, decline)
}

/// A suggestion's checkbox value: accessory, field and value, e.g.
/// "12:size:small", "12:first_event:20". The same words the forms use.
fn key(id: AccessoryId, value: &DetailValue) -> String {
    let (field, text) = match value {
        DetailValue::Size(s) => ("size", word_of(&SIZES, *s).to_string()),
        DetailValue::MadeFor(p) => ("made_for", word_of(&PETS, *p).to_string()),
        DetailValue::Shape(s) => ("shape", word_of(&SHAPES, *s).to_string()),
        DetailValue::FirstEvent(e) => ("first_event", e.0.to_string()),
        DetailValue::Attachment(a) => ("attachment", word_of(&ATTACHMENTS, *a).to_string()),
    };
    format!("{}:{field}:{text}", id.0)
}

/// The form word for an enum value ("small" for `Size::Small`).
fn word_of<T: PartialEq>(table: &[(T, &'static str, &'static str)], item: T) -> &'static str {
    table
        .iter()
        .find(|(t, _, _)| *t == item)
        .map_or("?", |(_, word, _)| *word)
}

fn field_label(value: &DetailValue) -> &'static str {
    match value {
        DetailValue::Size(_) => "Size",
        DetailValue::MadeFor(_) => "Made for",
        DetailValue::Shape(_) => "Shape",
        DetailValue::FirstEvent(_) => "First made for",
        DetailValue::Attachment(_) => "Attaches with",
    }
}

fn value_label(value: &DetailValue, events: &[Event]) -> String {
    match value {
        DetailValue::Size(s) => label_of(&SIZES, *s).into(),
        DetailValue::MadeFor(p) => label_of(&PETS, *p).into(),
        DetailValue::Shape(s) => label_of(&SHAPES, *s).into(),
        DetailValue::Attachment(a) => label_of(&ATTACHMENTS, *a).into(),
        DetailValue::FirstEvent(id) => event_label(*id, events),
    }
}

fn event_label(id: EventId, events: &[Event]) -> String {
    events
        .iter()
        .find(|e| e.id == id)
        .map(|e| format!("{} · {}", e.name, e.start.format("%b %-d, %Y")))
        .unwrap_or_else(|| "an event".into())
}

/// Where a suggestion came from, in words.
fn why(s: &Suggestion, accessory: &Accessory, accessories: &[Accessory]) -> String {
    match &s.evidence {
        Evidence::Description(span) => {
            format!("from “{}”", &accessory.description[span.clone()])
        }
        Evidence::Name(words) => format!("its name says “{words}”"),
        Evidence::Partner(id) => {
            let partner = accessories
                .iter()
                .find(|a| a.id == *id)
                .map_or("its partner", |a| a.name.as_str());
            format!("the other one of its set is {partner}")
        }
    }
}

/// `text` cut into plain and marked pieces; overlapping marks join up.
fn segments(text: &str, mut marks: Vec<std::ops::Range<usize>>) -> Vec<Segment> {
    marks.sort_by_key(|m| m.start);
    let mut joined: Vec<std::ops::Range<usize>> = Vec::new();
    for m in marks {
        match joined.last_mut() {
            Some(last) if m.start <= last.end => last.end = last.end.max(m.end),
            _ => joined.push(m),
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    for m in joined {
        if m.start > at {
            out.push(Segment {
                text: text[at..m.start].into(),
                marked: false,
            });
        }
        out.push(Segment {
            text: text[m.clone()].into(),
            marked: true,
        });
        at = m.end;
    }
    if at < text.len() {
        out.push(Segment {
            text: text[at..].into(),
            marked: false,
        });
    }
    out
}

/// Reads a checkbox key back (for tests; the server matches keys instead).
#[cfg(test)]
fn parse_key(key: &str) -> Option<(AccessoryId, DetailValue)> {
    use super::forms::parse_choice;
    let mut parts = key.splitn(3, ':');
    let id = AccessoryId(parts.next()?.parse().ok()?);
    let (field, text) = (parts.next()?, parts.next()?);
    let value = match field {
        "size" => DetailValue::Size(parse_choice(&SIZES, text)?),
        "made_for" => DetailValue::MadeFor(parse_choice(&PETS, text)?),
        "shape" => DetailValue::Shape(parse_choice(&SHAPES, text)?),
        "first_event" => DetailValue::FirstEvent(EventId(text.parse().ok()?)),
        "attachment" => DetailValue::Attachment(parse_choice(&ATTACHMENTS, text)?),
        _ => return None,
    };
    Some((id, value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Attachment, Pet, Shape, Size};

    #[test]
    fn keys_name_the_accessory_field_and_value() {
        let values = [
            DetailValue::Size(Size::Small),
            DetailValue::MadeFor(Pet::Momo),
            DetailValue::Shape(Shape::SailorBow),
            DetailValue::FirstEvent(EventId(20)),
            DetailValue::Attachment(Attachment::NeckLoop),
        ];
        for v in values {
            let k = key(AccessoryId(12), &v);
            assert_eq!(parse_key(&k), Some((AccessoryId(12), v)), "{k}");
        }
        assert_eq!(key(AccessoryId(12), &values[0]), "12:size:small");
    }

    #[test]
    fn marks_join_up_and_the_rest_stays_plain() {
        let text = "Small velcro bow tie, no tails";
        // "Small velcro bow" and "bow tie" overlap; "no tails" is separate.
        let pieces = segments(text, vec![22..30, 0..16, 13..20]);
        let shown: Vec<(&str, bool)> = pieces.iter().map(|s| (s.text.as_str(), s.marked)).collect();
        assert_eq!(
            shown,
            [
                ("Small velcro bow tie", true),
                (", ", false),
                ("no tails", true)
            ]
        );
        assert!(segments("", vec![]).is_empty());
    }

    #[test]
    fn unticked_shown_suggestions_are_declined_others_ignored() {
        let s = |value| Suggestion {
            value,
            evidence: Evidence::Name("Large".into()),
        };
        let found = vec![(
            AccessoryId(1),
            vec![
                s(DetailValue::Size(Size::Large)),
                s(DetailValue::MadeFor(Pet::Mochi)),
                s(DetailValue::Shape(Shape::BowTie)),
            ],
        )];
        let (accept, decline) = decide(
            &found,
            // The shape wasn't on the page when it was opened; 9 is made up.
            &["1:size:large", "1:made_for:mochi", "9:size:small"],
            &["1:size:large", "9:size:small"],
        );
        assert_eq!(accept, [(AccessoryId(1), DetailValue::Size(Size::Large))]);
        assert_eq!(
            decline,
            [(AccessoryId(1), DetailValue::MadeFor(Pet::Mochi))]
        );
    }
}
