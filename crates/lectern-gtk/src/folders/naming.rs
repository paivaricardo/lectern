// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a typed name means for the buttons of New Folder… and Rename Folder…:
//! Create and Rename are insensitive while the field has no name in it, or, to
//! rename, while it says what the folder is called already.
//!
//! A name that another folder has, as far as the screen knows, is said at once,
//! while it is typed: the button stays insensitive and the sentence is there.
//! The core has the last word (it ignores the case of ASCII letters, as this
//! does, but it also knows what the screen has not heard of yet): what it
//! refuses comes back as an error, in the dialog.

use lectern_core::facade::input::Name;

/// A typed text, read.
#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    /// Nothing, only blanks, or what a name cannot hold (a line break).
    Blank,
    /// The folder's own name, which renaming would not change.
    Unchanged,
    /// The name of another folder, ignoring the case of ASCII letters as the
    /// core does.
    Taken,
    /// A name that can be asked for.
    Ready(Name),
}

/// Reads `typed`. `current` is the name of the folder that is being renamed,
/// and `others` the names of the other folders.
pub fn read(typed: &str, current: Option<&str>, others: &[&str]) -> Typed {
    let Some(name) = Name::new(typed) else {
        return Typed::Blank;
    };
    if current.is_some_and(|current| current == name.as_str()) {
        Typed::Unchanged
    } else if others
        .iter()
        .any(|other| other.eq_ignore_ascii_case(name.as_str()))
    {
        Typed::Taken
    } else {
        Typed::Ready(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(typed: &str, current: Option<&str>) -> Option<String> {
        match read(typed, current, &[]) {
            Typed::Ready(name) => Some(name.as_str().to_owned()),
            _ => None,
        }
    }

    #[test]
    fn nothing_and_blanks_are_not_a_name() {
        for typed in ["", " ", "   ", "\t", "\u{a0}\u{2003}"] {
            assert_eq!(read(typed, None, &[]), Typed::Blank, "{typed:?}");
        }
    }

    #[test]
    fn a_line_break_is_not_part_of_a_name() {
        assert_eq!(read("two\nlines", None, &[]), Typed::Blank);
    }

    #[test]
    fn a_name_is_asked_for_without_the_blanks_around_it() {
        assert_eq!(
            ready("  Long Reads \n", None).as_deref(),
            Some("Long Reads")
        );
    }

    #[test]
    fn renaming_to_the_same_name_is_not_a_change_even_with_blanks_around_it() {
        assert_eq!(read("Someday", Some("Someday"), &[]), Typed::Unchanged);
        assert_eq!(read("  Someday  ", Some("Someday"), &[]), Typed::Unchanged);
    }

    #[test]
    fn another_case_is_a_change_and_the_core_says_if_it_is_taken() {
        assert_eq!(
            ready("someday", Some("Someday")).as_deref(),
            Some("someday")
        );
    }

    #[test]
    fn the_name_of_another_folder_is_taken_in_any_case_and_with_blanks_around() {
        let others = ["Work", "Café"];
        for typed in ["Work", "work", "  WORK ", "Café"] {
            assert_eq!(read(typed, None, &others), Typed::Taken, "{typed:?}");
        }
    }

    #[test]
    fn only_ascii_letters_are_alike_in_two_cases_as_the_core_has_it() {
        assert!(matches!(read("CAFÉ", None, &["Café"]), Typed::Ready(_)));
    }

    #[test]
    fn a_name_that_no_other_folder_has_is_ready() {
        assert!(matches!(read("Works", None, &["Work"]), Typed::Ready(_)));
    }

    #[test]
    fn the_own_name_of_a_folder_is_unchanged_before_it_is_taken() {
        assert_eq!(
            read("Work", Some("Work"), &["Work"]),
            Typed::Unchanged,
            "the list of the others does not hold the folder itself, but it would not matter"
        );
    }

    #[test]
    fn what_is_typed_for_a_new_folder_is_never_unchanged() {
        assert_eq!(ready("Someday", None).as_deref(), Some("Someday"));
    }

    #[test]
    fn names_from_every_alphabet_and_with_marks_are_names() {
        for typed in ["Café 🌍", "مقالات للقراءة", "“Quoted” <b>bold</b> & more"]
        {
            assert_eq!(ready(typed, None).as_deref(), Some(typed));
        }
    }
}
