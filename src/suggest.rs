//! Suggestions (Milestone 5): "for Earth Day, consider the leaf bow".
//!
//! For an event, every accessory gets a score for how well it fits, and
//! every suggestion carries its *reasons*, so it's easy to see why it was
//! picked (and to trust it, or not). Like the planner, this module is plain
//! logic with no database or web code.
//!
//! How scoring works:
//! - The event is turned into a set of words: its name and keywords, in
//!   lowercase, without filler like "day", "the" or "national".
//! - Plurals match their singular ("Fall Leaves" finds the leaf bow): every
//!   word on both sides goes through [`singular`] before comparing.
//! - An accessory's keywords are the words in its name, its tags and its
//!   fabrics' keywords ([`Accessory::all_tags`]). Its colors are
//!   [`Accessory::effective_colors`]: its fabrics' colors only if it's set to
//!   use them, plus any colors of its own.
//! - Each event word scores once: [`KEYWORD_POINTS`] if it matches a keyword,
//!   otherwise [`COLOR_POINTS`] if it matches a color.
//! - Small bonuses, only for accessories that already matched something:
//!   [`SET_POINTS`] for half of a Mochi & Momo set (one decision dresses both
//!   pets) and [`READY_POINTS`] if it's ready (no prep needed).
//!
//! When no accessory fits, [`suggest_fabrics`] scores fabrics the same way
//! and works out when you'd have to start to make a new bow in time, by
//! running the real planner on a hypothetical bow.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use chrono::NaiveDate;

use crate::models::{
    Accessory, AccessoryId, AccessoryKind, AccessoryStatus, Event, Fabric, FabricId, FabricRole,
    FabricUse, Look, Pet, PostPlan, PostPlanId, Source,
};
use crate::planner::{Inventory, LeadTimes, build_timeline};

/// An event word matched a keyword (or a word in the name).
pub const KEYWORD_POINTS: u32 = 3;
/// An event word matched a color.
pub const COLOR_POINTS: u32 = 2;
/// Bonus: part of a matching Mochi & Momo set.
pub const SET_POINTS: u32 = 1;
/// Bonus: ready to wear, no prep needed.
pub const READY_POINTS: u32 = 1;

/// Words too common to mean anything when matching.
const FILLER: &[&str] = &[
    "a",
    "an",
    "and",
    "the",
    "of",
    "for",
    "with",
    "to",
    "in",
    "on",
    "day",
    "days",
    "week",
    "national",
    "international",
    "world",
    "first",
    "bow",
    "bows",
    "scarf",
    "costume",
];

/// Why something was suggested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    Keyword(String),
    Color(String),
    MatchingSet { partner: String },
    Ready,
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reason::Keyword(word) => write!(f, "{word}"),
            Reason::Color(color) => write!(f, "{color} (color)"),
            Reason::MatchingSet { partner } => write!(f, "matching set with {partner}"),
            Reason::Ready => write!(f, "ready to wear"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessorySuggestion {
    pub accessory_id: AccessoryId,
    pub name: String,
    pub score: u32,
    pub reasons: Vec<Reason>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FabricSuggestion {
    pub fabric_id: FabricId,
    pub name: String,
    pub score: u32,
    pub reasons: Vec<Reason>,
    /// The last day to start (buying the fabric if needed, then making a bow)
    /// for a post on the given date, using the planner's lead times.
    pub start_by: NaiveDate,
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

/// Plurals that don't follow a rule.
const IRREGULAR: &[(&str, &str)] = &[
    ("leaves", "leaf"),
    ("scarves", "scarf"),
    ("wolves", "wolf"),
    ("elves", "elf"),
    ("halves", "half"),
    ("loaves", "loaf"),
    ("shelves", "shelf"),
    ("calves", "calf"),
    ("knives", "knife"),
    ("wives", "wife"),
    ("lives", "life"),
    ("mice", "mouse"),
    ("geese", "goose"),
    ("teeth", "tooth"),
    ("feet", "foot"),
    ("children", "child"),
    ("men", "man"),
    ("women", "woman"),
    ("people", "person"),
    ("cacti", "cactus"),
    ("fungi", "fungus"),
    ("tomatoes", "tomato"),
    ("potatoes", "potato"),
    ("mangoes", "mango"),
    ("heroes", "hero"),
];

/// Words that end in "s" but aren't plurals.
const NOT_PLURAL: &[&str] = &[
    "christmas",
    "news",
    "series",
    "species",
    "always",
    "canvas",
    "lens",
    "plus",
    "atlas",
];

/// The singular of an English word, by simple rules. It doesn't need to be
/// perfect, only consistent: both sides of a comparison go through it, so as
/// long as "pumpkins" and "pumpkin" end up the same, they match.
///
/// (A full "stemmer" such as Porter's would also strip "-ing" and "-ed", but it
/// produces non-words like "christma" and "berri", which are harder to explain
/// and show up in reasons. Plurals are what keywords actually differ by.)
pub fn singular(word: &str) -> String {
    if let Some((_, one)) = IRREGULAR.iter().find(|(many, _)| *many == word) {
        return one.to_string();
    }
    // Short words ("gas", "bus", "yes") and known exceptions stay as they are.
    if word.len() <= 3 || NOT_PLURAL.contains(&word) {
        return word.to_string();
    }
    // berries → berry, bunnies → bunny (but "pies" → "pie", below).
    if let Some(stem) = word.strip_suffix("ies").filter(|stem| stem.len() >= 2) {
        return format!("{stem}y");
    }
    // peaches → peach, wishes → wish, glasses → glass, boxes → box.
    for ending in ["ches", "shes", "sses", "xes"] {
        if word.ends_with(ending) {
            return word[..word.len() - 2].to_string();
        }
    }
    // dress, cactus, iris: these end in "s" without being plural.
    if word.ends_with("ss") || word.ends_with("us") || word.ends_with("is") {
        return word.to_string();
    }
    // pumpkins → pumpkin, ghosts → ghost, tacos → taco.
    match word.strip_suffix('s') {
        Some(stem) => stem.to_string(),
        None => word.to_string(),
    }
}

/// Split text into lowercase words, dropping filler and single letters.
/// "Mochi's Birthdays" → "mochi", "birthdays".
fn split_words<'a>(texts: impl IntoIterator<Item = &'a String>) -> impl Iterator<Item = String> {
    texts
        .into_iter()
        .flat_map(|text| {
            text.split(|c: char| !c.is_alphanumeric())
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
        })
        .filter(|w| w.len() > 1 && !FILLER.contains(&w.as_str()))
}

/// The words of an accessory or fabric, in singular form, for matching.
fn words<'a>(texts: impl IntoIterator<Item = &'a String>) -> BTreeSet<String> {
    split_words(texts).map(|w| singular(&w)).collect()
}

/// The words that describe an event: singular form (for matching) → the
/// word as the event wrote it (for showing in reasons).
fn event_words(event: &Event) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    for word in split_words(std::iter::once(&event.name).chain(&event.keywords)) {
        found.entry(singular(&word)).or_insert(word);
    }
    found
}

/// Score one thing (an accessory or a fabric) against the event's words.
/// Each event word counts once, as a keyword if possible, else as a color.
fn match_words(
    event_words: &BTreeMap<String, String>,
    keywords: &BTreeSet<String>,
    colors: &BTreeSet<String>,
) -> (u32, Vec<Reason>) {
    let mut score = 0;
    let mut reasons = Vec::new();
    for (word, as_written) in event_words {
        if keywords.contains(word) {
            score += KEYWORD_POINTS;
            reasons.push(Reason::Keyword(as_written.clone()));
        } else if colors.contains(word) {
            score += COLOR_POINTS;
            reasons.push(Reason::Color(as_written.clone()));
        }
    }
    (score, reasons)
}

/// Best first; ties go alphabetically so the order never jumps around.
fn rank<T>(items: &mut [T], key: impl Fn(&T) -> (u32, &str)) {
    items.sort_by(|a, b| {
        let (sa, na) = key(a);
        let (sb, nb) = key(b);
        sb.cmp(&sa).then_with(|| na.cmp(nb))
    });
}

/// Accessories that fit `event`, best first. Only accessories that match at
/// least one word are included; the bonuses alone don't make a suggestion.
pub fn suggest_accessories(
    event: &Event,
    accessories: &[Accessory],
    fabrics: &[Fabric],
) -> Vec<AccessorySuggestion> {
    let wanted = event_words(event);
    let mut suggestions: Vec<AccessorySuggestion> = accessories
        .iter()
        .filter_map(|acc| {
            // Its name's words, its tags and its fabrics' keywords.
            let tags = acc.all_tags(fabrics);
            let keywords = words(std::iter::once(&acc.name).chain(&tags));
            // Only color names count; swatches are for people, not matching.
            let effective = acc.effective_colors(fabrics);
            let colors = words(effective.iter().map(|c| &c.name));

            let (mut score, mut reasons) = match_words(&wanted, &keywords, &colors);
            if score == 0 {
                return None;
            }
            if let Some(partner) = acc
                .pair_id
                .and_then(|p| accessories.iter().find(|a| a.id == p))
            {
                score += SET_POINTS;
                reasons.push(Reason::MatchingSet {
                    partner: partner.name.clone(),
                });
            }
            if acc.status == AccessoryStatus::Ready {
                score += READY_POINTS;
                reasons.push(Reason::Ready);
            }
            Some(AccessorySuggestion {
                accessory_id: acc.id,
                name: acc.name.clone(),
                score,
                reasons,
            })
        })
        .collect();
    rank(&mut suggestions, |s| (s.score, &s.name));
    suggestions
}

/// Fabrics that fit `event`, best first, each with the date you'd have to
/// start to make a new bow from it for a post on `post_date`.
pub fn suggest_fabrics(
    event: &Event,
    fabrics: &[Fabric],
    post_date: NaiveDate,
    lead: &LeadTimes,
) -> Vec<FabricSuggestion> {
    let wanted = event_words(event);
    let mut suggestions: Vec<FabricSuggestion> = fabrics
        .iter()
        .filter_map(|fabric| {
            let keywords = words(std::iter::once(&fabric.name).chain(&fabric.keywords));
            let colors = words(fabric.colors.iter().map(|c| &c.name));
            let (score, reasons) = match_words(&wanted, &keywords, &colors);
            (score > 0).then(|| FabricSuggestion {
                fabric_id: fabric.id,
                name: fabric.name.clone(),
                score,
                reasons,
                start_by: start_by_for_new_bow(fabric, post_date, lead),
            })
        })
        .collect();
    rank(&mut suggestions, |s| (s.score, &s.name));
    suggestions
}

/// How many days before a post a brand-new handmade bow has to be started
/// (fabric shopping if it isn't in stock, sewing, the shoot, editing),
/// worked out by the planner on a made-up bow like [`start_by_for_new_bow`].
/// Used by the calendar's "nothing planned yet" nudge.
pub fn days_for_new_bow(lead: &LeadTimes, fabric_in_stock: bool) -> i64 {
    let fabric = Fabric {
        id: FabricId(0),
        name: "new".into(),
        description: String::new(),
        colors: vec![],
        keywords: vec![],
        pairings: vec![],
        in_stock: fabric_in_stock,
    };
    // Any date works: only the distance matters.
    let post_date = NaiveDate::from_ymd_opt(2000, 1, 1).expect("a valid date");
    (post_date - start_by_for_new_bow(&fabric, post_date, lead)).num_days()
}

/// Ask the planner: if we made a brand-new bow from `fabric` for a post on
/// `post_date`, when would prep have to start? Reusing the planner (instead
/// of re-doing its arithmetic here) keeps the two from ever disagreeing.
fn start_by_for_new_bow(fabric: &Fabric, post_date: NaiveDate, lead: &LeadTimes) -> NaiveDate {
    let bow = Accessory {
        id: AccessoryId(0),
        kind: AccessoryKind::Bow,
        name: format!("new {} bow", fabric.name),
        description: String::new(),
        colors: vec![],
        colors_from_fabrics: true,
        tags: vec![],
        fabrics: vec![FabricUse {
            fabric_id: fabric.id,
            role: FabricRole::Main,
        }],
        source: Source::Handmade,
        status: AccessoryStatus::Idea,
        pair_id: None,
        make_days: None,
        quantity: 1,
        details: Default::default(),
    };
    let plan = PostPlan {
        id: PostPlanId(0),
        title: String::new(),
        event_id: None,
        post_date: Some(post_date),
        series_id: None,
        looks: vec![Look {
            pet: Pet::Mochi,
            accessory_id: bow.id,
        }],
        outfits: vec![],
        backdrop: String::new(),
        notes: String::new(),
        setup: Default::default(),
    };
    let bows = [bow];
    let inventory = Inventory {
        accessories: &bows,
        fabrics: std::slice::from_ref(fabric),
    };
    build_timeline(&plan, &inventory, lead)
        .expect("the hypothetical bow and its fabric are both in the inventory")
        .earliest_start()
}

// ---------------------------------------------------------------------------
// Matching partners (M14c)
// ---------------------------------------------------------------------------

/// Shares a fabric with the accessory: sets are usually cut from the same
/// fabric (9 of Katiana's 12 sets).
pub const SAME_FABRIC_POINTS: u32 = 3;
/// Uses a fabric that pairs with one of the accessory's fabrics.
pub const PAIRED_FABRIC_POINTS: u32 = 2;
/// Each name word they share ("Embroidered Candy Canes - Small / - Large").
pub const NAME_WORD_POINTS: u32 = 1;
/// Bonus once something matched: the same kind (two bows, two scarves).
pub const SAME_KIND_POINTS: u32 = 1;
/// How many partner ideas to offer.
const MAX_PARTNER_IDEAS: usize = 3;

/// Words that don't tell two accessories' names apart: sizes, kinds and the
/// pets' names (on top of [`FILLER`]).
const NAME_FILLER: &[&str] = &[
    "small", "large", "medium", "big", "little", "mini", "bow", "scarf", "bandana", "costume",
    "hat", "prop", "tie", "print", "pattern", "mochi", "momo",
];

/// What the partner box's suggestions are worked out from: the accessory as
/// it's being edited (its saved values, or what's typed in the form).
pub struct PartnerQuery<'a> {
    pub name: &'a str,
    pub kind: AccessoryKind,
    pub fabrics: &'a [FabricId],
    /// The accessory itself, when editing: never its own partner.
    pub editing: Option<AccessoryId>,
}

/// An accessory that might be the other half of a Mochi & Momo set.
#[derive(Debug, Clone, PartialEq)]
pub struct PartnerIdea {
    pub accessory: AccessoryId,
    pub score: u32,
    /// "same fabric: Baby Yoda Good Side", "name: candy, cane", "also a bow".
    pub reasons: Vec<String>,
    /// Already in a set with another accessory.
    pub paired_with: Option<AccessoryId>,
}

/// The name's words in singular form, without sizes, kinds and filler.
fn name_words(name: &str) -> BTreeSet<String> {
    words(std::iter::once(&name.to_string()))
        .into_iter()
        .filter(|w| w.len() > 2 && !NAME_FILLER.contains(&w.as_str()))
        .collect()
}

/// Accessories that could be `query`'s partner, best first (at most 3):
/// shared fabric, a paired fabric, shared name words, then same kind as a
/// bonus. Accessories already in another set are listed after free ones.
/// Nothing in common: not offered.
pub fn partner_ideas(
    query: &PartnerQuery<'_>,
    accessories: &[Accessory],
    fabrics: &[Fabric],
) -> Vec<PartnerIdea> {
    let fabric_name = |id: &FabricId| {
        fabrics
            .iter()
            .find(|f| f.id == *id)
            .map_or_else(|| format!("fabric #{}", id.0), |f| f.name.clone())
    };
    let pairs_of = |id: &FabricId| -> Vec<FabricId> {
        fabrics
            .iter()
            .find(|f| f.id == *id)
            .map(|f| f.pairings.clone())
            .unwrap_or_default()
    };
    let mine = name_words(query.name);

    let mut ideas: Vec<PartnerIdea> = accessories
        .iter()
        .filter(|a| Some(a.id) != query.editing)
        .filter_map(|other| {
            let theirs: Vec<FabricId> = other.fabrics.iter().map(|u| u.fabric_id).collect();
            let mut score = 0;
            let mut reasons = Vec::new();

            let shared: Vec<&FabricId> = query
                .fabrics
                .iter()
                .filter(|f| theirs.contains(f))
                .collect();
            if !shared.is_empty() {
                score += SAME_FABRIC_POINTS;
                let names: Vec<String> = shared.iter().map(|f| fabric_name(f)).collect();
                reasons.push(format!("same fabric: {}", names.join(", ")));
            } else if let Some((mine, paired)) = query.fabrics.iter().find_map(|f| {
                pairs_of(f)
                    .into_iter()
                    .find(|p| theirs.contains(p))
                    .map(|p| (*f, p))
            }) {
                score += PAIRED_FABRIC_POINTS;
                reasons.push(format!(
                    "{} pairs with {}",
                    fabric_name(&paired),
                    fabric_name(&mine)
                ));
            }

            let common: Vec<String> = mine
                .intersection(&name_words(&other.name))
                .cloned()
                .collect();
            if !common.is_empty() {
                score += NAME_WORD_POINTS * common.len() as u32;
                reasons.push(format!("name: {}", common.join(", ")));
            }

            if score == 0 {
                return None;
            }
            if other.kind == query.kind {
                score += SAME_KIND_POINTS;
                reasons.push(format!("also a {}", other.kind.label()));
            }
            Some(PartnerIdea {
                accessory: other.id,
                score,
                reasons,
                paired_with: other.pair_id.filter(|p| Some(*p) != query.editing),
            })
        })
        .collect();

    let name_of = |id: AccessoryId| {
        accessories
            .iter()
            .find(|a| a.id == id)
            .map_or("", |a| a.name.as_str())
    };
    ideas.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(a.paired_with.is_some().cmp(&b.paired_with.is_some()))
            .then(name_of(a.accessory).cmp(name_of(b.accessory)))
    });
    ideas.truncate(MAX_PARTNER_IDEAS);
    ideas
}

// ---------------------------------------------------------------------------
// Fabric pairings (what a fabric "looks good with")
// ---------------------------------------------------------------------------

/// Points for each thing two fabrics share. Measured on the real stash's 37
/// pairings (2026-12): 89% share a color or a tag (33% of any two fabrics
/// do), and many share name words ("Pokemon Grid" / "Pokemon Field"). With
/// these weights the real partner ranked first 33 times out of 74, and in
/// the top 8 for 63 (85%).
pub const PAIRING_COLOR_POINTS: u32 = 1;
pub const PAIRING_TAG_POINTS: u32 = 2;
pub const PAIRING_NAME_POINTS: u32 = 2;
/// The least a likely match needs: a tag, a name word, or two colors. One
/// shared color alone is weak (a quarter of any two fabrics share one); on
/// the real stash this minimum hid 1 real partner of 74 and most of the noise.
pub const PAIRING_MIN_SCORE: u32 = 2;

/// A fabric that's likely to look good with another one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingIdea {
    pub fabric: FabricId,
    pub score: u32,
    /// "tags: batik, leaf", "colors: red, cream", "name: pokemon".
    pub reasons: Vec<String>,
}

/// Fabrics that share colors, tags or name words with `of`, best first (ties
/// by name), at most `limit`. Fabrics in `leave_out` (already paired, or the
/// fabric itself) aren't suggested.
pub fn pairing_ideas(
    of: &Fabric,
    fabrics: &[Fabric],
    leave_out: &[FabricId],
    limit: usize,
) -> Vec<PairingIdea> {
    let colors = |f: &Fabric| -> BTreeSet<String> {
        f.colors
            .iter()
            .map(|c| c.name.trim().to_lowercase())
            .collect()
    };
    let tags = |f: &Fabric| -> BTreeSet<String> {
        f.keywords
            .iter()
            .map(|t| singular(&t.trim().to_lowercase()))
            .filter(|t| !t.is_empty())
            .collect()
    };
    let (my_colors, my_tags, my_words) = (colors(of), tags(of), name_words(&of.name));

    let mut ideas: Vec<(PairingIdea, &str)> = fabrics
        .iter()
        .filter(|f| f.id != of.id && !leave_out.contains(&f.id))
        .filter_map(|f| {
            let shared = |mine: &BTreeSet<String>, theirs: BTreeSet<String>| -> Vec<String> {
                mine.intersection(&theirs).cloned().collect()
            };
            let (c, t, n) = (
                shared(&my_colors, colors(f)),
                shared(&my_tags, tags(f)),
                shared(&my_words, name_words(&f.name)),
            );
            let score = c.len() as u32 * PAIRING_COLOR_POINTS
                + t.len() as u32 * PAIRING_TAG_POINTS
                + n.len() as u32 * PAIRING_NAME_POINTS;
            if score < PAIRING_MIN_SCORE {
                return None;
            }
            let mut reasons = Vec::new();
            for (label, list) in [("tags", &t), ("name", &n), ("colors", &c)] {
                if !list.is_empty() {
                    reasons.push(format!("{label}: {}", list.join(", ")));
                }
            }
            Some((
                PairingIdea {
                    fabric: f.id,
                    score,
                    reasons,
                },
                f.name.as_str(),
            ))
        })
        .collect();
    ideas.sort_by(|(a, an), (b, bn)| b.score.cmp(&a.score).then_with(|| an.cmp(bn)));
    ideas
        .into_iter()
        .take(limit)
        .map(|(idea, _)| idea)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Color, EventId, EventKind};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn colors_of(items: &[&str]) -> Vec<Color> {
        items.iter().map(|&s| s.into()).collect()
    }

    fn event(name: &str, keywords: &[&str], start: NaiveDate) -> Event {
        Event {
            id: EventId(1),
            name: name.into(),
            description: String::new(),
            kind: EventKind::Holiday,
            start,
            end: None,
            keywords: list(keywords),
            from_holidays_file: true,
        }
    }

    fn fabric(id: i64, name: &str, colors: &[&str], keywords: &[&str], in_stock: bool) -> Fabric {
        Fabric {
            id: FabricId(id),
            name: name.into(),
            description: String::new(),
            colors: colors_of(colors),
            keywords: list(keywords),
            pairings: vec![],
            in_stock,
        }
    }

    fn accessory(id: i64, name: &str, colors: &[&str], fabric_ids: &[i64]) -> Accessory {
        Accessory {
            id: AccessoryId(id),
            kind: AccessoryKind::Bow,
            name: name.into(),
            description: String::new(),
            colors: colors_of(colors),
            colors_from_fabrics: false,
            tags: vec![],
            fabrics: fabric_ids
                .iter()
                .map(|&f| FabricUse {
                    fabric_id: FabricId(f),
                    role: FabricRole::Main,
                })
                .collect(),
            source: Source::Handmade,
            status: AccessoryStatus::Idea,
            pair_id: None,
            make_days: None,
            quantity: 1,
            details: Default::default(),
        }
    }

    fn halloween() -> Event {
        event(
            "Halloween",
            &[
                "halloween",
                "spooky",
                "pumpkin",
                "orange",
                "black",
                "ghost",
                "bat",
            ],
            d(2026, 10, 31),
        )
    }

    fn halloween_stash() -> (Vec<Accessory>, Vec<Fabric>) {
        let fabrics = vec![
            fabric(
                1,
                "Orange velvet",
                &["orange"],
                &["halloween", "autumn", "pumpkin"],
                false,
            ),
            fabric(2, "Black satin", &["black"], &["formal"], true),
        ];
        let mut pumpkin = accessory(1, "Pumpkin bow", &["orange", "black"], &[1, 2]);
        let mut bat = accessory(2, "Bat bow", &["black"], &[2]);
        pumpkin.pair_id = Some(bat.id);
        bat.pair_id = Some(pumpkin.id);
        let mut ghost = accessory(3, "Ghost scarf", &["white"], &[]);
        ghost.kind = AccessoryKind::Scarf;
        ghost.status = AccessoryStatus::Ready;
        let snowflake = accessory(4, "Snowflake bow", &["white", "blue"], &[]);
        (vec![pumpkin, bat, ghost, snowflake], fabrics)
    }

    #[test]
    fn halloween_ranks_the_pumpkin_bow_first_with_reasons() {
        let (accessories, fabrics) = halloween_stash();
        let found = suggest_accessories(&halloween(), &accessories, &fabrics);

        let ranking: Vec<(&str, u32)> = found.iter().map(|s| (s.name.as_str(), s.score)).collect();
        assert_eq!(
            ranking,
            vec![
                // halloween + pumpkin (keywords, 3 each) + orange + black
                // (colors, 2 each) + matching set (1).
                ("Pumpkin bow", 3 + 3 + 2 + 2 + 1),
                // bat (from its name, 3) + black (2) + matching set (1).
                ("Bat bow", 3 + 2 + 1),
                // ghost (3) + ready (1).
                ("Ghost scarf", 3 + 1),
            ]
        );
        assert_eq!(
            found[0].reasons,
            vec![
                Reason::Color("black".into()),
                Reason::Keyword("halloween".into()),
                Reason::Color("orange".into()),
                Reason::Keyword("pumpkin".into()),
                Reason::MatchingSet {
                    partner: "Bat bow".into()
                },
            ]
        );
    }

    #[test]
    fn nothing_matching_means_no_suggestion_even_if_ready() {
        let (mut accessories, fabrics) = halloween_stash();
        accessories[3].status = AccessoryStatus::Ready; // the snowflake bow
        let found = suggest_accessories(&halloween(), &accessories, &fabrics);
        assert!(found.iter().all(|s| s.name != "Snowflake bow"));
    }

    #[test]
    fn a_word_counts_once_and_keyword_beats_color() {
        // "orange" is both a keyword and a color of this fabric.
        let fabrics = vec![fabric(1, "Citrus", &["orange"], &["orange"], true)];
        let accessories = vec![accessory(1, "Citrus bow", &["orange"], &[1])];
        let found = suggest_accessories(
            &event("Orange Day", &["orange"], d(2026, 5, 1)),
            &accessories,
            &fabrics,
        );
        assert_eq!(found[0].score, KEYWORD_POINTS);
        assert_eq!(found[0].reasons, vec![Reason::Keyword("orange".into())]);
    }

    #[test]
    fn filler_words_and_capitals_dont_matter() {
        let accessories = vec![
            accessory(1, "Day-at-the-park bow", &[], &[]),
            accessory(2, "DOG bone bow", &[], &[]),
        ];
        let dog_day = event("National Dog Day", &["Dog", "Mochi"], d(2026, 8, 26));
        let found = suggest_accessories(&dog_day, &accessories, &[]);
        // "day", "the" and "national" don't count; "dog" matches whatever the case.
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "DOG bone bow");
        assert_eq!(found[0].reasons, vec![Reason::Keyword("dog".into())]);
    }

    #[test]
    fn possessives_in_event_names_still_match() {
        let accessories = vec![accessory(1, "Mochi party bow", &[], &[])];
        let birthday = event("Mochi's Birthday", &["birthday", "party"], d(2026, 10, 15));
        let found = suggest_accessories(&birthday, &accessories, &[]);
        assert_eq!(
            found[0].reasons,
            vec![
                Reason::Keyword("mochi".into()),
                Reason::Keyword("party".into())
            ]
        );
    }

    #[test]
    fn fabric_colors_count_only_when_the_accessory_uses_them() {
        let fabrics = vec![fabric(1, "Kelly green felt", &["green"], &[], true)];
        let mut typed = accessory(1, "Plain bow", &["white"], &[1]);
        let st_patricks = event("St. Patrick's Day", &["green"], d(2027, 3, 17));
        assert!(
            suggest_accessories(&st_patricks, std::slice::from_ref(&typed), &fabrics).is_empty()
        );

        typed.colors_from_fabrics = true;
        let found = suggest_accessories(&st_patricks, &[typed], &fabrics);
        assert_eq!(found[0].reasons, vec![Reason::Color("green".into())]);
    }

    #[test]
    fn ties_are_broken_alphabetically() {
        let accessories = vec![
            accessory(1, "Zebra green bow", &["green"], &[]),
            accessory(2, "Apple green bow", &["green"], &[]),
        ];
        let found = suggest_accessories(&event("Green", &[], d(2026, 3, 17)), &accessories, &[]);
        let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["Apple green bow", "Zebra green bow"]);
    }

    #[test]
    fn fabrics_come_with_a_start_by_date_from_the_planner() {
        let earth_day = event(
            "Earth Day",
            &["earth", "green", "blue", "leaf", "nature", "flowers"],
            d(2027, 4, 22),
        );
        let fabrics = vec![
            fabric(
                1,
                "Leaf print cotton",
                &["green"],
                &["leaf", "nature"],
                false,
            ),
            fabric(2, "Sky blue linen", &["blue"], &[], true),
            fabric(3, "Black satin", &["black"], &[], true),
        ];
        let found = suggest_fabrics(&earth_day, &fabrics, earth_day.start, &LeadTimes::default());

        let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["Leaf print cotton", "Sky blue linen"]);
        // Default lead times: shoot Apr 19, ready by Apr 18, a 4-day bow
        // starts Apr 15. The leaf print isn't in stock, so add 3 days of
        // shopping before that: Apr 12.
        assert_eq!(found[0].start_by, d(2027, 4, 12));
        assert_eq!(found[1].start_by, d(2027, 4, 15));
        assert_eq!(found[0].score, 3 + 3 + 2, "leaf + nature + green");
    }

    #[test]
    fn reasons_read_naturally() {
        let text: Vec<String> = [
            Reason::Keyword("pumpkin".into()),
            Reason::Color("orange".into()),
            Reason::MatchingSet {
                partner: "Bat bow".into(),
            },
            Reason::Ready,
        ]
        .iter()
        .map(ToString::to_string)
        .collect();
        assert_eq!(
            text,
            vec![
                "pumpkin",
                "orange (color)",
                "matching set with Bat bow",
                "ready to wear"
            ]
        );
    }

    #[test]
    fn plurals_become_singular_by_simple_rules() {
        let cases = [
            ("pumpkins", "pumpkin"),
            ("ghosts", "ghost"),
            ("tacos", "taco"),
            ("berries", "berry"),
            ("bunnies", "bunny"),
            ("pies", "pie"),
            ("peaches", "peach"),
            ("wishes", "wish"),
            ("glasses", "glass"),
            ("boxes", "box"),
            ("leaves", "leaf"),
            ("scarves", "scarf"),
            ("mice", "mouse"),
            ("tomatoes", "tomato"),
            ("reds", "red"),
            // Already singular, or only looks plural: unchanged.
            ("pumpkin", "pumpkin"),
            ("dress", "dress"),
            ("cactus", "cactus"),
            ("iris", "iris"),
            ("christmas", "christmas"),
            ("news", "news"),
            ("gas", "gas"),
        ];
        for (word, expected) in cases {
            assert_eq!(singular(word), expected, "{word}");
        }
    }

    #[test]
    fn plural_and_singular_words_match_each_other() {
        // "Fall Leaves" should find a bow made from a "leaf" fabric, and the
        // reason uses the event's own word.
        let fabrics = vec![fabric(1, "Maple print", &[], &["leaf", "autumn"], true)];
        let maple = accessory(1, "Maple bow", &[], &[1]);
        let fall = event("Fall Leaves", &[], d(2026, 10, 1));
        let found = suggest_accessories(&fall, &[maple], &fabrics);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].reasons, vec![Reason::Keyword("leaves".into())]);

        // The other way round: a "pumpkins" keyword on the fabric, "pumpkin"
        // on the event; and a plural color name ("reds") matching "Red".
        let fabrics = vec![fabric(1, "Patch", &["reds"], &["pumpkins"], true)];
        let mut patch = accessory(1, "Patch bow", &[], &[1]);
        patch.colors_from_fabrics = true;
        let harvest = event("Pumpkin Red Harvest", &[], d(2026, 10, 1));
        let found = suggest_accessories(&harvest, &[patch], &fabrics);
        assert_eq!(found[0].score, KEYWORD_POINTS + COLOR_POINTS);
    }

    #[test]
    fn an_accessorys_own_tags_count_as_keywords() {
        // A bought bow with no fabrics recorded: only its tag can match.
        let mut sakura = accessory(1, "Pink bow", &[], &[]);
        sakura.tags = vec!["Cherry blossoms".into()];
        let festival = event("Cherry Blossom Festival", &[], d(2027, 3, 20));
        let found = suggest_accessories(&festival, &[sakura], &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].score, 2 * KEYWORD_POINTS, "cherry + blossom");
    }

    #[test]
    fn words_that_only_look_plural_dont_cause_false_matches() {
        // A newspaper-print fabric has nothing to do with New Year's Eve.
        let fabrics = vec![fabric(1, "Newsprint", &[], &["news"], true)];
        let new_year = event("New Year's Eve", &["new", "year"], d(2026, 12, 31));
        assert!(
            suggest_fabrics(&new_year, &fabrics, d(2026, 12, 31), &LeadTimes::default()).is_empty()
        );
    }

    fn partners(
        query: &PartnerQuery<'_>,
        accessories: &[Accessory],
        fabrics: &[Fabric],
    ) -> Vec<(String, Vec<String>)> {
        partner_ideas(query, accessories, fabrics)
            .into_iter()
            .map(|idea| {
                let name = accessories
                    .iter()
                    .find(|a| a.id == idea.accessory)
                    .unwrap()
                    .name
                    .clone();
                (name, idea.reasons)
            })
            .collect()
    }

    #[test]
    fn partners_share_a_fabric_a_pairing_or_name_words() {
        let mut good_side = fabric(1, "Baby Yoda Good Side", &[], &[], true);
        let mut navy = fabric(2, "Baby Yoda Navy", &[], &[], true);
        good_side.pairings = vec![FabricId(2)];
        navy.pairings = vec![FabricId(1)];
        let fabrics = [good_side, navy, fabric(3, "Gingham", &[], &[], true)];
        let mut scarf = accessory(4, "Navy Yoda Scarf", &[], &[2]);
        scarf.kind = AccessoryKind::Scarf;
        let accessories = [
            accessory(1, "Yoda Green Bow", &[], &[1]),
            accessory(2, "Yoda Navy Bow", &[], &[1, 2]),
            accessory(3, "Gingham Bow", &[], &[3]),
            scarf,
            accessory(5, "Embroidered Candy Canes - Large", &[], &[]),
        ];
        // Editing the green bow: the navy bow shares its fabric (and a word
        // and the kind); the scarf only has the paired fabric (and a word).
        let query = PartnerQuery {
            name: "Yoda Green Bow",
            kind: AccessoryKind::Bow,
            fabrics: &[FabricId(1)],
            editing: Some(AccessoryId(1)),
        };
        let found = partners(&query, &accessories, &fabrics);
        assert_eq!(
            found,
            [
                (
                    "Yoda Navy Bow".to_string(),
                    list(&[
                        "same fabric: Baby Yoda Good Side",
                        "name: yoda",
                        "also a bow"
                    ])
                ),
                (
                    "Navy Yoda Scarf".to_string(),
                    list(&[
                        "Baby Yoda Navy pairs with Baby Yoda Good Side",
                        "name: yoda"
                    ])
                ),
            ],
            "never itself; gingham has nothing in common"
        );

        // A new accessory with no fabrics yet: the name alone finds its set,
        // with sizes and plurals not mattering.
        let query = PartnerQuery {
            name: "Embroidered candy cane (small)",
            kind: AccessoryKind::Bow,
            fabrics: &[],
            editing: None,
        };
        let found = partners(&query, &accessories, &fabrics);
        assert_eq!(found[0].0, "Embroidered Candy Canes - Large");
        assert_eq!(found[0].1[0], "name: candy, cane, embroidered");
    }

    #[test]
    fn partners_already_in_a_set_come_after_free_ones() {
        let fabrics = [fabric(1, "Velvet", &[], &[], true)];
        let mut taken = accessory(2, "A velvet bow", &[], &[1]);
        taken.pair_id = Some(AccessoryId(9));
        let accessories = [taken, accessory(3, "B velvet bow", &[], &[1])];
        let query = PartnerQuery {
            name: "New bow",
            kind: AccessoryKind::Bow,
            fabrics: &[FabricId(1)],
            editing: None,
        };
        let ideas = partner_ideas(&query, &accessories, &fabrics);
        assert_eq!(
            ideas[0].accessory,
            AccessoryId(3),
            "free first, though A sorts first by name"
        );
        assert_eq!(ideas[1].paired_with, Some(AccessoryId(9)));
    }

    #[test]
    fn a_new_bow_needs_longer_when_the_fabric_must_be_bought() {
        let lead = LeadTimes::default();
        // Shoot 3 days before posting, bow ready the day before (post - 4),
        // 4 days of sewing ending that day: start 7 days ahead. Shopping
        // for the fabric adds 3.
        assert_eq!(days_for_new_bow(&lead, true), 7);
        assert_eq!(days_for_new_bow(&lead, false), 10);
    }

    fn stash_fabric(id: i64, name: &str, colors: &[&str], tags: &[&str]) -> Fabric {
        Fabric {
            id: FabricId(id),
            name: name.into(),
            description: String::new(),
            colors: colors.iter().map(|&c| c.into()).collect(),
            keywords: tags.iter().map(|t| t.to_string()).collect(),
            pairings: vec![],
            in_stock: true,
        }
    }

    #[test]
    fn pairing_ideas_share_tags_names_and_colors() {
        let grid = stash_fabric(1, "Pokemon Grid", &["red", "cream"], &["pokemon"]);
        let stash = vec![
            grid.clone(),
            stash_fabric(2, "Pokemon Field", &["green"], &["pokemon", "games"]),
            stash_fabric(3, "Red Stars", &["red"], &["stars"]),
            stash_fabric(4, "Batik Leaves", &["olive"], &["batik", "leaves"]),
            stash_fabric(5, "Cream Lace", &["Cream", "red"], &[]),
        ];
        let ideas = pairing_ideas(&grid, &stash, &[], 8);
        let ranked: Vec<(i64, u32)> = ideas.iter().map(|i| (i.fabric.0, i.score)).collect();
        // Field: tag (2) + name word (2); Cream Lace: two colors (2, names
        // compared ignoring capitals). Red Stars shares one color (1, below
        // the minimum) and Batik Leaves nothing, so neither is suggested.
        assert_eq!(ranked, [(2, 4), (5, 2)]);
        assert_eq!(ideas[0].reasons, ["tags: pokemon", "name: pokemon"]);
        assert_eq!(ideas[1].reasons, ["colors: cream, red"]);

        // Already paired fabrics are left out, and the list is capped.
        let ideas = pairing_ideas(&grid, &stash, &[FabricId(2)], 1);
        assert_eq!(ideas.len(), 1);
        assert_eq!(ideas[0].fabric, FabricId(5));
    }

    #[test]
    fn pairing_ideas_match_plural_tags() {
        let a = stash_fabric(1, "Fall Leaves", &[], &["leaves"]);
        let b = stash_fabric(2, "Maple", &[], &["leaf"]);
        assert_eq!(
            pairing_ideas(&a, &[a.clone(), b], &[], 8)[0].reasons,
            ["tags: leaf"]
        );
    }
}
