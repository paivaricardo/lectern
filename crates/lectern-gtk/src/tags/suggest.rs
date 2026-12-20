// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the popover of Edit Tags offers under its entry, and when Rename is
//! ready. Plain values, so that the rules are tested with no display.

use lectern_core::facade::input::Name;
use lectern_core::library::tags::TagCount;
use lectern_core::library::types::Tag;

/// How many suggestions the popover shows.
pub const SHOWN: usize = 6;

/// How many tags the core is asked for. More than the popover shows, because
/// the answer also says whether the typed name exists, and the tag with that
/// exact name is not always among the most used that start with it.
pub const ASKED: usize = 200;

/// One thing under the entry that a click, or Enter, adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// A tag that exists and the article does not have.
    Tag(String),
    /// A name that no tag has yet: the popover makes the tag.
    Create(String),
}

impl Entry {
    /// The name that adding it puts on the article.
    pub fn name(&self) -> &str {
        match self {
            Self::Tag(name) | Self::Create(name) => name,
        }
    }
}

/// What to show under the entry: Create first, when it applies, then the tags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Offer {
    pub entries: Vec<Entry>,
}

/// The offer for what is `typed`, from the answer of the core (`found`: the
/// tags that start with it, the most used first) and the tags the article
/// `has`.
///
/// - A tag the article has is not offered, and neither is one past `SHOWN`.
/// - Create comes when the name is a name at all (not blank, no control
///   character) and no tag of the library has it. The library keeps names
///   unique with the case of ASCII letters ignored, so "Rust" is the tag
///   "rust" and is not created.
pub fn offer(typed: &str, found: &[TagCount], has: &[Tag]) -> Offer {
    let mut entries = Vec::new();
    if let Some(name) = Name::new(typed) {
        let exists = found
            .iter()
            .any(|count| count.tag.name.eq_ignore_ascii_case(name.as_str()));
        if !exists {
            entries.push(Entry::Create(name.as_str().to_owned()));
        }
    }
    entries.extend(
        found
            .iter()
            .filter(|count| !has.iter().any(|own| own.id == count.tag.id))
            .take(SHOWN)
            .map(|count| Entry::Tag(count.tag.name.clone())),
    );
    Offer { entries }
}

/// What a new name for a tag comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Renaming {
    /// A real change: Rename is on.
    Ready(Name),
    /// Blank, or with a control character: there is no name yet.
    Empty,
    /// The name the tag has already: nothing to do.
    Same,
}

/// Whether `typed` is a new name for the tag now called `current`.
pub fn renaming(current: &str, typed: &str) -> Renaming {
    match Name::new(typed) {
        None => Renaming::Empty,
        Some(name) if name.as_str() == current => Renaming::Same,
        Some(name) => Renaming::Ready(name),
    }
}

#[cfg(test)]
mod tests {
    use lectern_core::library::types::TagId;

    use super::*;

    fn count(id: i64, name: &str, items: u32) -> TagCount {
        TagCount {
            tag: Tag {
                id: TagId(id),
                remote_id: None,
                name: name.to_owned(),
            },
            items,
        }
    }

    fn tag(id: i64, name: &str) -> Tag {
        count(id, name, 0).tag
    }

    fn names(offer: &Offer) -> Vec<String> {
        offer
            .entries
            .iter()
            .map(|entry| match entry {
                Entry::Tag(name) => name.clone(),
                Entry::Create(name) => format!("+{name}"),
            })
            .collect()
    }

    #[test]
    fn the_tags_of_the_article_are_not_offered_again() {
        let found = [count(1, "design", 4), count(2, "rust", 3)];

        let offered = offer("", &found, &[tag(1, "design")]);

        assert_eq!(names(&offered), ["rust"]);
    }

    #[test]
    fn at_most_six_are_offered_the_most_used_first() {
        let found: Vec<TagCount> = (1..=9).map(|n| count(n, &format!("tag {n}"), 9)).collect();

        let offered = offer("", &found, &[]);

        assert_eq!(
            names(&offered),
            ["tag 1", "tag 2", "tag 3", "tag 4", "tag 5", "tag 6"]
        );
    }

    #[test]
    fn a_name_that_no_tag_has_can_be_created_and_comes_first() {
        let found = [count(1, "rust", 3), count(2, "rustic", 1)];

        let offered = offer("rus", &found, &[]);

        assert_eq!(names(&offered), ["+rus", "rust", "rustic"]);
    }

    #[test]
    fn a_name_that_exists_is_not_created_whatever_its_case() {
        let found = [count(1, "rust", 3), count(2, "rustic", 1)];

        for typed in ["rust", "Rust", "RUST", "  rust  "] {
            assert_eq!(names(&offer(typed, &found, &[])), ["rust", "rustic"]);
        }
    }

    #[test]
    fn a_name_the_article_has_is_not_created_either() {
        let found = [count(1, "rust", 3)];

        let offered = offer("rust", &found, &[tag(1, "rust")]);

        assert_eq!(names(&offered), Vec::<String>::new());
    }

    #[test]
    fn a_name_that_only_differs_in_a_letter_that_is_not_ascii_is_another_tag() {
        // The library compares the case of ASCII letters only.
        let found = [count(1, "Éclair", 1)];

        let offered = offer("éclair", &found, &[]);

        assert_eq!(names(&offered), ["+éclair", "Éclair"]);
    }

    #[test]
    fn nothing_is_created_from_a_blank_name_or_one_with_a_control_character() {
        for typed in ["", "   ", "\t", "a\nb", "a\u{0}b"] {
            assert!(
                !names(&offer(typed, &[], &[]))
                    .iter()
                    .any(|n| n.starts_with('+')),
                "{typed:?}"
            );
        }
    }

    #[test]
    fn the_created_name_loses_the_blanks_around_it() {
        assert_eq!(names(&offer("  deep work ", &[], &[])), ["+deep work"]);
    }

    #[test]
    fn rename_is_ready_only_for_a_name_that_is_new() {
        assert!(
            matches!(renaming("essays", "writing"), Renaming::Ready(name) if name.as_str() == "writing")
        );
        assert!(
            matches!(renaming("essays", "  writing  "), Renaming::Ready(name) if name.as_str() == "writing")
        );
        assert!(
            matches!(renaming("essays", "Essays"), Renaming::Ready(_)),
            "a case change is a change"
        );
        assert_eq!(renaming("essays", "essays"), Renaming::Same);
        assert_eq!(renaming("essays", " essays "), Renaming::Same);
        assert_eq!(renaming("essays", ""), Renaming::Empty);
        assert_eq!(renaming("essays", "   "), Renaming::Empty);
    }
}
