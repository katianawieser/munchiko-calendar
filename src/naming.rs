//! Suggested names for accessories (M16b).
//!
//! Most of Katiana's names are the main fabric's name plus a size:
//! "Red & Orange Celebration Japanese Crepe" fabric → "Red & Orange
//! Celebration Japanese Large" bow. Naming was still the hardest part of
//! filling in the form, partly because the size sometimes went first
//! ("Small Chicago Bears") and sometimes last. The suggestion settles on one
//! pattern she chose: **main fabric + kind + size**, e.g. "Chicago Bears Bow
//! Large".
//!
//! It's only ever offered (a hint to click); a typed name is never replaced.
//! Like `suggest` and `planner`, this module is pure, so it's easy to test.

use crate::models::{AccessoryKind, Shape, Size};

/// Words at the end of a fabric's name that say what the cloth is rather
/// than what it shows. Names drop them ("Pink Floral Japanese Crepe" makes
/// a "Pink Floral Japanese Bow"), as Katiana's own names already do.
const MATERIAL_WORDS: &[&str] = &["crepe", "fabric", "print"];

/// What a suggested name is built from.
#[derive(Debug, Clone, Copy)]
pub struct NameParts<'a> {
    /// The main fabric's name, as it's written in the stash (or as typed, for
    /// a fabric that will be made on save).
    pub main_fabric: Option<&'a str>,
    pub kind: AccessoryKind,
    pub size: Option<Size>,
    pub shape: Option<Shape>,
}

/// The suggested name, or `None` without a main fabric (there's nothing to
/// build it from; a name made of only "Bow Large" wouldn't help).
pub fn suggest_name(parts: &NameParts<'_>) -> Option<String> {
    let mut words: Vec<&str> = parts.main_fabric?.split_whitespace().collect();
    // Drop material words from the end, but never the whole name ("Crepe").
    while words.len() > 1
        && words
            .last()
            .is_some_and(|w| MATERIAL_WORDS.contains(&w.to_lowercase().as_str()))
    {
        words.pop();
    }
    if words.is_empty() {
        return None;
    }

    let kind = kind_words(parts.kind, parts.shape);
    // "Moose Bow Tie" fabric is already named for the kind: don't say it twice.
    if !ends_with_words(&words, kind) {
        words.extend(kind.split(' '));
    }
    if let Some(size) = parts.size {
        words.push(size.label());
    }
    Some(words.join(" "))
}

/// How the kind is written in a name. A bow made as a bow tie is a "Bow Tie".
fn kind_words(kind: AccessoryKind, shape: Option<Shape>) -> &'static str {
    match kind {
        AccessoryKind::Bow if shape == Some(Shape::BowTie) => "Bow Tie",
        AccessoryKind::Bow => "Bow",
        AccessoryKind::Scarf => "Scarf",
        AccessoryKind::Costume => "Costume",
        AccessoryKind::Hat => "Hat",
        AccessoryKind::Prop => "Prop",
    }
}

/// Whether `words` ends with the words of `phrase`, ignoring capitals.
fn ends_with_words(words: &[&str], phrase: &str) -> bool {
    let tail: Vec<&str> = phrase.split(' ').collect();
    words.len() >= tail.len()
        && words[words.len() - tail.len()..]
            .iter()
            .zip(&tail)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(fabric: &str, kind: AccessoryKind, size: Option<Size>, shape: Option<Shape>) -> String {
        suggest_name(&NameParts {
            main_fabric: Some(fabric),
            kind,
            size,
            shape,
        })
        .unwrap()
    }

    #[test]
    fn names_are_fabric_then_kind_then_size() {
        assert_eq!(
            name("Chicago Bears", AccessoryKind::Bow, Some(Size::Large), None),
            "Chicago Bears Bow Large"
        );
        assert_eq!(
            name("Batik Pumpkin - Yellow", AccessoryKind::Scarf, None, None),
            "Batik Pumpkin - Yellow Scarf",
            "no size, no size word"
        );
        assert_eq!(
            name(
                "  Fox   on Green ",
                AccessoryKind::Hat,
                Some(Size::Small),
                None
            ),
            "Fox on Green Hat Small",
            "spaces tidied"
        );
    }

    #[test]
    fn material_words_are_dropped_from_the_end() {
        assert_eq!(
            name(
                "Red & Orange Celebration Japanese Crepe",
                AccessoryKind::Bow,
                Some(Size::Small),
                None
            ),
            "Red & Orange Celebration Japanese Bow Small"
        );
        assert_eq!(
            name(
                "Japanese Crepe Purple Flower",
                AccessoryKind::Bow,
                None,
                None
            ),
            "Japanese Crepe Purple Flower Bow",
            "only from the end"
        );
        assert_eq!(
            name("Crepe", AccessoryKind::Bow, None, None),
            "Crepe Bow",
            "never the whole name"
        );
    }

    #[test]
    fn a_bow_tie_is_named_as_one_and_never_twice() {
        assert_eq!(
            name(
                "Silver Music Instruments",
                AccessoryKind::Bow,
                Some(Size::Small),
                Some(Shape::BowTie)
            ),
            "Silver Music Instruments Bow Tie Small"
        );
        assert_eq!(
            name(
                "Moose bow tie",
                AccessoryKind::Bow,
                None,
                Some(Shape::BowTie)
            ),
            "Moose bow tie",
            "already says it"
        );
        assert_eq!(
            name("Turtle Batik Bow", AccessoryKind::Bow, None, None),
            "Turtle Batik Bow"
        );
    }

    #[test]
    fn no_main_fabric_means_no_suggestion() {
        let parts = |fabric| NameParts {
            main_fabric: fabric,
            kind: AccessoryKind::Bow,
            size: Some(Size::Large),
            shape: None,
        };
        assert_eq!(suggest_name(&parts(None)), None);
        assert_eq!(suggest_name(&parts(Some("   "))), None);
    }
}
