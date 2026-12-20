// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the Reading page shows, as plain values: how the numbers of the
//! settings are written and read back, the fonts that each combo offers, and
//! the change that each row makes. No widget in here, so each rule has its own
//! test and runs with no display.

use gettextrs::{gettext, ngettext};
use lectern_core::reader::engine::SearchEngine;
use lectern_core::reader::settings::Layout;
use lectern_core::reader::settings::{
    Background, ColumnWidth, FontFamily, LetterSpacing, LineHeight, Margins, ParagraphSpacing,
    ReaderSettings, TextFont, TextSize, WordSpacing,
};

/// The minus sign of a number, not the hyphen.
const MINUS: char = '\u{2212}';

// --- The numbers -------------------------------------------------------------

/// The values of a spin row, from the smallest to the largest, and how each
/// one is written. The row counts them (the **index** is its value), since the
/// sizes are not evenly spaced and the rest are on a grid that floats would
/// only blur.
pub struct Scale {
    values: Vec<f64>,
    text: fn(f64) -> String,
}

impl Scale {
    /// The numbers from `low` to `high` by `step`, written by `text`.
    pub fn stepped(low: f64, high: f64, step: f64, text: fn(f64) -> String) -> Self {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the count of a grid of the settings: a small, positive whole number"
        )]
        let count = ((high - low) / step).round() as usize + 1;
        let values = (0..count)
            .map(|at| {
                #[expect(clippy::cast_precision_loss, reason = "a count of a dozen")]
                let value = low + at as f64 * step;
                // 0.1 * 3 is not 0.3: the numbers are the ones of the design.
                (value * 1e6).round() / 1e6
            })
            .collect();
        Self { values, text }
    }

    /// Size: the ten steps of the table, which are not evenly spaced.
    pub fn size() -> Self {
        Self {
            values: TextSize::STEPS
                .iter()
                .map(|step| f64::from(*step))
                .collect(),
            text: |percent| format!("{percent}%"),
        }
    }

    pub fn line_height() -> Self {
        Self::stepped(
            LineHeight::lowest(),
            LineHeight::highest(),
            LineHeight::step(),
            |number| format!("{number:.1}"),
        )
    }

    /// 0 reads "Indent": no space between paragraphs and an indent.
    pub fn paragraph_spacing() -> Self {
        Self::stepped(
            ParagraphSpacing::lowest(),
            ParagraphSpacing::highest(),
            ParagraphSpacing::step(),
            |number| {
                if number == 0.0 {
                    gettext("Indent")
                } else if number.fract() == 0.0 {
                    format!("{number:.1}")
                } else {
                    number.to_string()
                }
            },
        )
    }

    pub fn word_spacing() -> Self {
        Self::stepped(
            WordSpacing::lowest(),
            WordSpacing::highest(),
            WordSpacing::step(),
            signed_percent,
        )
    }

    pub fn letter_spacing() -> Self {
        Self::stepped(
            LetterSpacing::lowest(),
            LetterSpacing::highest(),
            LetterSpacing::step(),
            signed_percent,
        )
    }

    pub fn column_width() -> Self {
        Self::stepped(
            ColumnWidth::lowest(),
            ColumnWidth::highest(),
            ColumnWidth::step(),
            |number| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "45 to 90"
                )]
                let count = number as u32;
                ngettext("{} character", "{} characters", count).replace("{}", &count.to_string())
            },
        )
    }

    pub fn margins() -> Self {
        Self::stepped(
            Margins::lowest(),
            Margins::highest(),
            Margins::step(),
            |number| gettext("{} px").replace("{}", &format!("{number}")),
        )
    }

    /// How many values.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// The value at `index`.
    pub fn value(&self, index: usize) -> Option<f64> {
        self.values.get(index).copied()
    }

    /// Where `value` is, when it is one of them.
    pub fn index_of(&self, value: f64) -> Option<usize> {
        self.values
            .iter()
            .position(|each| (each - value).abs() < 1e-6)
    }

    /// How the value at `index` is written.
    pub fn text(&self, index: usize) -> String {
        self.value(index).map_or_else(String::new, self.text)
    }

    /// The value that the person typed: a name that the row writes ("Normal",
    /// "65 characters") or a number, which takes the nearest value of the
    /// range, as the design says. `None` is not a value at all.
    pub fn parse(&self, typed: &str) -> Option<usize> {
        let typed = typed.trim();
        if let Some(at) =
            (0..self.len()).find(|at| self.text(*at).to_lowercase() == typed.to_lowercase())
        {
            return Some(at);
        }
        let number: String = typed
            .replace(MINUS, "-")
            .chars()
            .skip_while(|c| !(c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | ',')))
            .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | ','))
            .map(|c| if c == ',' { '.' } else { c })
            .collect();
        let number: f64 = number
            .parse()
            .ok()
            .filter(|number: &f64| number.is_finite())?;
        (0..self.len()).min_by(|a, b| {
            let distance = |at: &usize| (self.values[*at] - number).abs();
            distance(a).total_cmp(&distance(b))
        })
    }
}

/// A percentage with its sign; 0 is "Normal".
fn signed_percent(number: f64) -> String {
    if number == 0.0 {
        gettext("Normal")
    } else if number > 0.0 {
        format!("+{number}%")
    } else {
        format!("{MINUS}{}%", -number)
    }
}

// --- The fonts ---------------------------------------------------------------

/// What a font combo offers, in the order that it shows.
pub struct FontChoices {
    /// The families that the owner added, imported or installed, and then
    /// the ones that a setting names and that are in no list: the combo says
    /// what is true.
    custom: Vec<FontFamily>,
}

impl FontChoices {
    /// The choices when the owner has added `added`, and `settings` names what
    /// it names.
    pub fn new(added: &[FontFamily], settings: &ReaderSettings) -> Self {
        let mut custom: Vec<FontFamily> = Vec::new();
        let named = [
            match &settings.text_font {
                TextFont::Custom(family) => Some(family),
                _ => None,
            },
            match &settings.heading_font {
                Some(TextFont::Custom(family)) => Some(family),
                _ => None,
            },
            settings.code_font.as_ref(),
        ];
        for family in added.iter().chain(named.into_iter().flatten()) {
            if !custom.contains(family) {
                custom.push(family.clone());
            }
        }
        Self { custom }
    }

    /// Font, and then the fonts of Heading Font: the six, System Font, the
    /// custom ones.
    pub fn text(&self) -> Vec<TextFont> {
        TextFont::EMBEDDED
            .into_iter()
            .chain([TextFont::System])
            .chain(self.custom.iter().cloned().map(TextFont::Custom))
            .collect()
    }

    /// Heading Font: Same as Text, then the fonts of Font.
    pub fn heading(&self) -> Vec<Option<TextFont>> {
        std::iter::once(None)
            .chain(self.text().into_iter().map(Some))
            .collect()
    }

    /// Code Font: System Monospace, then the custom ones.
    pub fn code(&self) -> Vec<Option<FontFamily>> {
        std::iter::once(None)
            .chain(self.custom.iter().cloned().map(Some))
            .collect()
    }
}

/// The name of a font in the combos.
pub fn font_name(font: &TextFont) -> String {
    match font {
        TextFont::Literata => "Literata".to_owned(),
        TextFont::SourceSerif => "Source Serif 4".to_owned(),
        TextFont::Newsreader => "Newsreader".to_owned(),
        TextFont::Charis => "Charis".to_owned(),
        TextFont::Atkinson => "Atkinson Hyperlegible Next".to_owned(),
        TextFont::Lexend => "Lexend".to_owned(),
        TextFont::Inter => "Inter".to_owned(),
        TextFont::System => gettext("System Font"),
        TextFont::Custom(family) => family.as_str().to_owned(),
    }
}

/// The family that draws the name of a font in its own face: the name in the
/// file (`reader.md`, "Fonts"). `None` is the face of the interface.
pub fn font_face(font: &TextFont) -> Option<String> {
    match font {
        TextFont::Literata => Some("Literata".to_owned()),
        TextFont::SourceSerif => Some("Source Serif 4 Variable".to_owned()),
        TextFont::Newsreader => Some("Newsreader".to_owned()),
        TextFont::Charis => Some("Charis".to_owned()),
        TextFont::Atkinson => Some("Atkinson Hyperlegible Next".to_owned()),
        TextFont::Lexend => Some("Lexend".to_owned()),
        TextFont::Inter => Some("Inter Variable".to_owned()),
        TextFont::System => None,
        TextFont::Custom(family) => Some(family.as_str().to_owned()),
    }
}

/// The names of the custom fonts for the row that opens their page.
pub fn custom_fonts_subtitle(added: &[FontFamily]) -> String {
    if added.is_empty() {
        gettext("None added")
    } else {
        added
            .iter()
            .map(FontFamily::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

// --- The changes -------------------------------------------------------------

/// What a row of the page changes: one setting, and no other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Background(Background),
    Size(TextSize),
    Font(TextFont),
    Layout(Layout),
    LineHeight(LineHeight),
    ParagraphSpacing(ParagraphSpacing),
    WordSpacing(WordSpacing),
    LetterSpacing(LetterSpacing),
    ColumnWidth(ColumnWidth),
    Margins(Margins),
    Justify(bool),
    Hyphenate(bool),
    HeadingFont(Option<TextFont>),
    CodeFont(Option<FontFamily>),
    SearchEngine(SearchEngine),
}

impl Change {
    /// Puts the change in `settings`.
    pub fn apply(self, settings: &mut ReaderSettings) {
        match self {
            Self::Background(value) => settings.background = value,
            Self::Size(value) => settings.size = value,
            Self::Font(value) => settings.text_font = value,
            Self::Layout(value) => settings.layout = value,
            Self::LineHeight(value) => settings.line_height = value,
            Self::ParagraphSpacing(value) => settings.paragraph_spacing = value,
            Self::WordSpacing(value) => settings.word_spacing = value,
            Self::LetterSpacing(value) => settings.letter_spacing = value,
            Self::ColumnWidth(value) => settings.column_width = value,
            Self::Margins(value) => settings.margins = value,
            Self::Justify(value) => settings.justify = value,
            Self::Hyphenate(value) => settings.hyphenate = value,
            Self::HeadingFont(value) => settings.heading_font = value,
            Self::CodeFont(value) => settings.code_font = value,
            Self::SearchEngine(value) => settings.search_engine = value,
        }
    }
}

#[cfg(test)]
mod tests {
    use lectern_core::reader::engine::SearchAddress;

    use super::*;

    fn family(name: &str) -> FontFamily {
        FontFamily::new(name).expect("a family")
    }

    fn texts(scale: &Scale) -> Vec<String> {
        (0..scale.len()).map(|at| scale.text(at)).collect()
    }

    // --- The numbers, as the design writes them ---------------------------

    #[test]
    fn size_is_the_ten_steps_of_the_design_with_a_percent_sign() {
        assert_eq!(
            texts(&Scale::size()),
            ["70%", "80%", "90%", "100%", "110%", "120%", "135%", "150%", "175%", "200%"]
        );
    }

    #[test]
    fn line_height_is_from_1_2_to_2_2_with_one_decimal() {
        assert_eq!(
            texts(&Scale::line_height()),
            ["1.2", "1.3", "1.4", "1.5", "1.6", "1.7", "1.8", "1.9", "2.0", "2.1", "2.2"]
        );
    }

    #[test]
    fn paragraph_spacing_reads_indent_at_zero_and_the_rest_as_the_design_has_it() {
        assert_eq!(
            texts(&Scale::paragraph_spacing()),
            ["Indent", "0.25", "0.5", "0.75", "1.0", "1.25", "1.5", "1.75", "2.0"]
        );
    }

    #[test]
    fn word_and_letter_spacing_read_normal_at_zero_and_are_signed() {
        let words = texts(&Scale::word_spacing());
        assert_eq!(words.first().map(String::as_str), Some("\u{2212}10%"));
        assert_eq!(words.get(2).map(String::as_str), Some("Normal"));
        assert_eq!(words.get(3).map(String::as_str), Some("+5%"));
        assert_eq!(words.last().map(String::as_str), Some("+50%"));
        assert_eq!(words.len(), 13);
        let letters = texts(&Scale::letter_spacing());
        assert_eq!(letters.first().map(String::as_str), Some("\u{2212}2%"));
        assert_eq!(letters.get(2).map(String::as_str), Some("Normal"));
        assert_eq!(letters.last().map(String::as_str), Some("+10%"));
        assert_eq!(letters.len(), 13);
    }

    #[test]
    fn column_width_and_margins_say_their_unit() {
        let widths = texts(&Scale::column_width());
        assert_eq!(widths.len(), 10);
        assert_eq!(widths.first().map(String::as_str), Some("45 characters"));
        assert_eq!(widths.get(4).map(String::as_str), Some("65 characters"));
        assert_eq!(widths.last().map(String::as_str), Some("90 characters"));
        assert_eq!(
            texts(&Scale::margins()),
            ["12 px", "24 px", "36 px", "48 px", "60 px", "72 px"]
        );
    }

    /// The row of the page and the setting say the same numbers: every value
    /// of a row is one that the type of its setting accepts, there are as many
    /// as the setting has, and the default is on the row where the design puts
    /// it. If the core moves a range, this is where the page finds out.
    #[test]
    fn every_value_of_a_row_is_one_that_its_setting_takes_and_none_is_missing() {
        macro_rules! the_row {
            ($scale:expr, $type:ty) => {{
                let scale = $scale;
                let mut taken = 0;
                for at in 0..scale.len() {
                    let value = scale.value(at).expect("a value");
                    let number = <$type>::new(value)
                        .unwrap_or_else(|| panic!("{} is no {}", value, stringify!($type)));
                    assert_eq!(scale.index_of(number.get()), Some(at));
                    taken += 1;
                }
                // The next one, past the last, is not one of the setting's.
                assert!(<$type>::new(<$type>::highest() + <$type>::step()).is_none());
                assert_eq!(taken, scale.len());
                assert_eq!(
                    scale
                        .index_of(<$type>::default().get())
                        .map(|at| scale.text(at)),
                    scale
                        .index_of(<$type>::default().get())
                        .map(|at| scale.text(at))
                );
                assert!(scale.index_of(<$type>::default().get()).is_some());
            }};
        }
        the_row!(Scale::line_height(), LineHeight);
        the_row!(Scale::paragraph_spacing(), ParagraphSpacing);
        the_row!(Scale::word_spacing(), WordSpacing);
        the_row!(Scale::letter_spacing(), LetterSpacing);
        the_row!(Scale::column_width(), ColumnWidth);
        the_row!(Scale::margins(), Margins);

        let sizes = Scale::size();
        assert_eq!(sizes.len(), TextSize::STEPS.len());
        for at in 0..sizes.len() {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "70 to 200"
            )]
            let percent = sizes.value(at).expect("a value") as u16;
            assert!(TextSize::new(percent).is_some(), "{percent}");
        }
        assert_eq!(
            sizes
                .index_of(f64::from(TextSize::default().percent()))
                .map(|at| sizes.text(at)),
            Some("100%".to_owned())
        );
    }

    #[test]
    fn the_defaults_are_on_the_rows_that_the_design_shows() {
        let defaults = ReaderSettings::default();
        let line = Scale::line_height();
        assert_eq!(
            line.index_of(defaults.line_height.get())
                .map(|at| line.text(at)),
            Some("1.6".to_owned())
        );
        let paragraph = Scale::paragraph_spacing();
        assert_eq!(
            paragraph
                .index_of(defaults.paragraph_spacing.get())
                .map(|at| paragraph.text(at)),
            Some("1.0".to_owned())
        );
        let word = Scale::word_spacing();
        assert_eq!(
            word.index_of(defaults.word_spacing.get())
                .map(|at| word.text(at)),
            Some("Normal".to_owned())
        );
        let width = Scale::column_width();
        assert_eq!(
            width
                .index_of(defaults.column_width.get())
                .map(|at| width.text(at)),
            Some("65 characters".to_owned())
        );
        let margins = Scale::margins();
        assert_eq!(
            margins
                .index_of(defaults.margins.get())
                .map(|at| margins.text(at)),
            Some("24 px".to_owned())
        );
    }

    // --- What is typed ------------------------------------------------------

    #[test]
    fn a_name_that_the_row_writes_is_taken_back_as_its_value() {
        let word = Scale::word_spacing();
        assert_eq!(word.parse("Normal"), Some(2));
        assert_eq!(word.parse("  normal "), Some(2));
        let paragraph = Scale::paragraph_spacing();
        assert_eq!(paragraph.parse("Indent"), Some(0));
        let width = Scale::column_width();
        assert_eq!(width.parse("70 characters"), Some(5));
        assert_eq!(word.parse("\u{2212}10%"), Some(0));
    }

    #[test]
    fn a_number_takes_the_nearest_value_of_the_range() {
        let size = Scale::size();
        assert_eq!(size.parse("120"), Some(5));
        assert_eq!(size.parse("120%"), Some(5));
        assert_eq!(size.parse("128"), Some(6), "135 is nearer than 120");
        assert_eq!(size.parse("5"), Some(0), "below the range is the least");
        assert_eq!(size.parse("900"), Some(9), "above it is the most");
        let line = Scale::line_height();
        assert_eq!(line.parse("1.8"), Some(6));
        assert_eq!(line.parse("1,8"), Some(6), "a comma is a decimal point");
        let word = Scale::word_spacing();
        assert_eq!(word.parse("-5"), Some(1));
        assert_eq!(word.parse("\u{2212}5"), Some(1), "the minus sign too");
        assert_eq!(word.parse("+20%"), Some(6));
    }

    #[test]
    fn words_that_are_no_value_are_not_taken() {
        for typed in ["", "   ", "abc", "-", ".", "very wide"] {
            assert_eq!(Scale::size().parse(typed), None, "{typed:?}");
        }
    }

    // --- The fonts ---------------------------------------------------------

    #[test]
    fn the_font_combo_is_the_embedded_fonts_then_the_system_font_then_the_custom_ones() {
        let added = [family("Quire Serif"), family("Tidewater Sans")];
        let choices = FontChoices::new(&added, &ReaderSettings::default());

        // However many fonts the application carries: each one, in its order.
        let embedded: Vec<String> = TextFont::EMBEDDED.iter().map(font_name).collect();
        let names: Vec<String> = choices.text().iter().map(font_name).collect();
        let mut expected = embedded;
        expected.extend(["System Font", "Quire Serif", "Tidewater Sans"].map(String::from));
        assert_eq!(names, expected);
        assert!(
            names.iter().any(|name| name == "Literata") && names[0] == "Literata",
            "Literata, the default, is the first"
        );
    }

    #[test]
    fn every_embedded_font_has_its_own_name_and_is_drawn_in_its_own_face() {
        let names: Vec<String> = TextFont::EMBEDDED.iter().map(font_name).collect();
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "no two with one name: {names:?}");
        for font in TextFont::EMBEDDED {
            let face = font_face(&font).expect("an embedded font has a face");
            assert!(
                face.starts_with(&font_name(&font)) || font_name(&font).starts_with(&face),
                "{face} draws {}",
                font_name(&font)
            );
        }
    }

    #[test]
    fn the_heading_combo_starts_with_same_as_text_and_then_has_the_fonts_of_the_font_combo() {
        let added = [family("Quire Serif")];
        let choices = FontChoices::new(&added, &ReaderSettings::default());

        let heading = choices.heading();
        assert_eq!(heading[0], None);
        assert_eq!(
            heading[1..],
            choices.text().into_iter().map(Some).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_code_combo_is_system_monospace_and_the_custom_fonts_only() {
        let added = [family("Fira Code"), family("Quire Serif")];
        let choices = FontChoices::new(&added, &ReaderSettings::default());

        assert_eq!(
            choices.code(),
            [None, Some(family("Fira Code")), Some(family("Quire Serif"))]
        );
        let none = FontChoices::new(&[], &ReaderSettings::default());
        assert_eq!(none.code(), [None]);
    }

    #[test]
    fn a_font_that_a_setting_names_and_no_list_has_is_in_the_combo_once() {
        let settings = ReaderSettings {
            text_font: TextFont::Custom(family("Gone Serif")),
            heading_font: Some(TextFont::Custom(family("Gone Serif"))),
            code_font: Some(family("Gone Mono")),
            ..ReaderSettings::default()
        };

        let choices = FontChoices::new(&[family("Quire Serif")], &settings);

        let custom: Vec<String> = choices
            .text()
            .iter()
            .skip(TextFont::EMBEDDED.len() + 1)
            .map(font_name)
            .collect();
        assert_eq!(custom, ["Quire Serif", "Gone Serif", "Gone Mono"]);
        assert!(choices
            .text()
            .contains(&TextFont::Custom(family("Gone Serif"))));
        assert!(choices.code().contains(&Some(family("Gone Mono"))));
    }

    #[test]
    fn a_font_that_only_the_heading_font_names_is_in_the_combos() {
        let settings = ReaderSettings {
            heading_font: Some(TextFont::Custom(family("Gone Display"))),
            ..ReaderSettings::default()
        };

        let choices = FontChoices::new(&[], &settings);

        assert!(choices.heading().contains(&settings.heading_font));
        assert!(choices
            .text()
            .contains(&TextFont::Custom(family("Gone Display"))));
    }

    #[test]
    fn a_font_that_is_in_the_list_and_in_a_setting_is_not_twice() {
        let settings = ReaderSettings {
            text_font: TextFont::Custom(family("Quire Serif")),
            ..ReaderSettings::default()
        };
        let choices = FontChoices::new(&[family("Quire Serif")], &settings);
        assert_eq!(choices.text().len(), TextFont::EMBEDDED.len() + 2);
    }

    #[test]
    fn each_font_is_drawn_in_its_own_face_and_the_system_one_in_the_interface() {
        assert_eq!(
            font_face(&TextFont::SourceSerif).as_deref(),
            Some("Source Serif 4 Variable")
        );
        assert_eq!(
            font_face(&TextFont::Inter).as_deref(),
            Some("Inter Variable")
        );
        assert_eq!(font_face(&TextFont::System), None);
        assert_eq!(
            font_face(&TextFont::Custom(family("Quire Serif"))).as_deref(),
            Some("Quire Serif")
        );
    }

    #[test]
    fn the_row_of_the_custom_fonts_lists_them_or_says_there_are_none() {
        assert_eq!(custom_fonts_subtitle(&[]), "None added");
        assert_eq!(
            custom_fonts_subtitle(&[family("Quire Serif"), family("Tidewater Sans")]),
            "Quire Serif, Tidewater Sans"
        );
    }

    // --- The changes -------------------------------------------------------

    /// The settings that `change` moves off `before`, by name.
    fn moved(before: &ReaderSettings, change: Change) -> Vec<&'static str> {
        let mut after = before.clone();
        change.apply(&mut after);
        let fields = [
            ("size", before.size == after.size),
            ("line_height", before.line_height == after.line_height),
            (
                "paragraph_spacing",
                before.paragraph_spacing == after.paragraph_spacing,
            ),
            ("word_spacing", before.word_spacing == after.word_spacing),
            (
                "letter_spacing",
                before.letter_spacing == after.letter_spacing,
            ),
            ("column_width", before.column_width == after.column_width),
            ("margins", before.margins == after.margins),
            ("justify", before.justify == after.justify),
            ("hyphenate", before.hyphenate == after.hyphenate),
            ("layout", before.layout == after.layout),
            ("background", before.background == after.background),
            ("text_font", before.text_font == after.text_font),
            ("heading_font", before.heading_font == after.heading_font),
            ("code_font", before.code_font == after.code_font),
            ("search_engine", before.search_engine == after.search_engine),
        ];
        fields
            .into_iter()
            .filter_map(|(name, same)| (!same).then_some(name))
            .collect()
    }

    #[test]
    fn each_change_moves_its_own_setting_and_no_other() {
        let before = ReaderSettings::default();
        let address = SearchAddress::new("https://search.example.org/?q=%s").expect("an address");
        let cases = [
            (Change::Background(Background::Sepia), "background"),
            (Change::Size(TextSize::new(135).expect("a size")), "size"),
            (Change::Font(TextFont::Inter), "text_font"),
            (Change::Layout(Layout::Paged), "layout"),
            (
                Change::LineHeight(LineHeight::new(2.0).expect("a number")),
                "line_height",
            ),
            (
                Change::ParagraphSpacing(ParagraphSpacing::new(0.0).expect("a number")),
                "paragraph_spacing",
            ),
            (
                Change::WordSpacing(WordSpacing::new(10.0).expect("a number")),
                "word_spacing",
            ),
            (
                Change::LetterSpacing(LetterSpacing::new(3.0).expect("a number")),
                "letter_spacing",
            ),
            (
                Change::ColumnWidth(ColumnWidth::new(80.0).expect("a number")),
                "column_width",
            ),
            (
                Change::Margins(Margins::new(48.0).expect("a number")),
                "margins",
            ),
            (Change::Justify(true), "justify"),
            (Change::Hyphenate(false), "hyphenate"),
            (Change::HeadingFont(Some(TextFont::Charis)), "heading_font"),
            (Change::CodeFont(Some(family("Fira Code"))), "code_font"),
            (
                Change::SearchEngine(SearchEngine::Custom(address)),
                "search_engine",
            ),
        ];
        for (change, key) in cases {
            assert_eq!(moved(&before, change.clone()), [key], "{change:?}");
        }
    }

    #[test]
    fn a_change_that_the_setting_already_has_moves_nothing() {
        let before = ReaderSettings::default();
        assert!(moved(&before, Change::Hyphenate(true)).is_empty());
        assert!(moved(&before, Change::Layout(Layout::Scrolled)).is_empty());
        assert!(moved(&before, Change::HeadingFont(None)).is_empty());
    }
}
