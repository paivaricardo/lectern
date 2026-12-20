// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The reading settings: what the popover of Reading Settings and the Reading
//! page of Preferences change, what the style sheet is made from, and the
//! names of the custom properties that the page's style sheets read.
//! `design/spec/reader.md`, "Reading settings", owns the ranges and the
//! defaults; `design/spec/preferences.md`, "Reading", the rows.
//!
//! A value that is outside its range **never exists**: each setting has a type
//! that holds only what is in its range, so the popover, the page of
//! Preferences and the generator of CSS cannot be given one. What is read
//! (from the library, from JSON of an older Lectern, from the bridge) and does
//! not fit becomes the **default of that setting**, with no error and without
//! the other settings noticing. A field that the JSON lacks takes its default
//! too, and one that it has and this version does not know is ignored.
//!
//! # Where they are kept
//!
//! One key of the library's `settings` table for each setting, as
//! [`Setting<T>`](crate::library::settings::Setting) in JSON, and `zen_hint_seen`
//! outside them: the constants below. The keys and the stored form of the
//! values are in the users' files and never change once they ship. Reading and
//! writing them is [`store`](super::store) (TAR-093).
//!
//! # The names of the properties
//!
//! [`css`] has the custom properties as constants, and
//! `reader/css/VARIABLES.md` says what each one controls and who writes it
//! (the generator, [`style`](super::style), or the page's own script): the
//! contract of the generator and of the style sheets. A test keeps the two
//! lists the same.

use std::fmt;

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::engine::SearchEngine;
use super::fonts::Stored;
use crate::library::settings::Setting;

// --- Numbers that move in steps ----------------------------------------------

/// How far a number may be from a step and still be that step: JSON has no
/// exact tenths, and `1.6 * 10` is not always 16.
const OFF_THE_STEP: f64 = 1e-6;

/// A number of a setting: from `MIN` to `MAX`, in whole `STEP`s from `MIN`,
/// counted in units of `1 / SCALE` (so `SCALE` 10 is tenths and 4 is quarters),
/// and `START` when nothing says otherwise. Every bound is in units.
///
/// It is stored and read as the number it stands for (`1.6`, `65`), and only a
/// number on its grid and inside its range is one: the other is `None` at
/// [`new`](Self::new) and an error at `Deserialize`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Stepped<
    const MIN: i16,
    const MAX: i16,
    const STEP: i16,
    const START: i16,
    const SCALE: i16,
>(i16);

impl<const MIN: i16, const MAX: i16, const STEP: i16, const START: i16, const SCALE: i16>
    Stepped<MIN, MAX, STEP, START, SCALE>
{
    /// An alias with bounds that do not fit does not compile.
    const FITS: () = assert!(
        STEP > 0
            && SCALE > 0
            && MIN <= START
            && START <= MAX
            && (START - MIN) % STEP == 0
            && (MAX - MIN) % STEP == 0
    );

    /// The number `value`, or `None` when it is not a finite number on the
    /// grid and inside the range.
    pub fn new(value: f64) -> Option<Self> {
        let () = Self::FITS;
        let scaled = value * f64::from(SCALE);
        let units = scaled.round();
        // `NaN` is not off the step by this test and infinity is not either
        // (infinity minus infinity is `NaN`): the range is what refuses them.
        if (units - scaled).abs() >= OFF_THE_STEP {
            return None;
        }
        if !(f64::from(MIN)..=f64::from(MAX)).contains(&units) {
            return None;
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "units is a whole number from MIN to MAX, which are i16"
        )]
        let units = units as i16;
        ((units - MIN) % STEP == 0).then_some(Self(units))
    }

    /// The number it stands for: `1.6`, `65`.
    pub fn get(self) -> f64 {
        f64::from(self.0) / f64::from(SCALE)
    }

    /// The smallest number.
    pub fn lowest() -> f64 {
        f64::from(MIN) / f64::from(SCALE)
    }

    /// The largest number.
    pub fn highest() -> f64 {
        f64::from(MAX) / f64::from(SCALE)
    }

    /// The distance between two numbers.
    pub fn step() -> f64 {
        f64::from(STEP) / f64::from(SCALE)
    }

    /// The next number, or `None` at the largest: a screen turns its "more"
    /// button off.
    pub fn up(self) -> Option<Self> {
        let units = self.0.checked_add(STEP)?;
        (units <= MAX).then_some(Self(units))
    }

    /// The previous number, or `None` at the smallest.
    pub fn down(self) -> Option<Self> {
        let units = self.0.checked_sub(STEP)?;
        (units >= MIN).then_some(Self(units))
    }
}

impl<const MIN: i16, const MAX: i16, const STEP: i16, const START: i16, const SCALE: i16> Default
    for Stepped<MIN, MAX, STEP, START, SCALE>
{
    fn default() -> Self {
        let () = Self::FITS;
        Self(START)
    }
}

impl<const MIN: i16, const MAX: i16, const STEP: i16, const START: i16, const SCALE: i16> fmt::Debug
    for Stepped<MIN, MAX, STEP, START, SCALE>
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.get())
    }
}

impl<const MIN: i16, const MAX: i16, const STEP: i16, const START: i16, const SCALE: i16> Serialize
    for Stepped<MIN, MAX, STEP, START, SCALE>
{
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if SCALE == 1 {
            serializer.serialize_i64(i64::from(self.0))
        } else {
            serializer.serialize_f64(self.get())
        }
    }
}

impl<'de, const MIN: i16, const MAX: i16, const STEP: i16, const START: i16, const SCALE: i16>
    Deserialize<'de> for Stepped<MIN, MAX, STEP, START, SCALE>
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // The error says nothing of the value: it could be anybody's.
        Self::new(f64::deserialize(deserializer)?)
            .ok_or_else(|| D::Error::custom("outside the range of the setting"))
    }
}

/// Line Height: 1.2 to 2.2, by 0.1; 1.6.
pub type LineHeight = Stepped<12, 22, 1, 16, 10>;
/// Paragraph Spacing, in em: 0 to 2, by 0.25; 1. **0 is Indent**: no space
/// between paragraphs and a first-line indent of 1.5 em.
pub type ParagraphSpacing = Stepped<0, 8, 1, 4, 4>;
/// Word Spacing, in percent of a space: -10 to +50, by 5; 0 is "Normal".
pub type WordSpacing = Stepped<-10, 50, 5, 0, 1>;
/// Letter Spacing, in percent of an em: -2 to +10, by 1; 0 is "Normal".
pub type LetterSpacing = Stepped<-2, 10, 1, 0, 1>;
/// Column Width, in characters of the text face: 45 to 90, by 5; 65.
pub type ColumnWidth = Stepped<45, 90, 5, 65, 1>;
/// Margins, in pixels, the least space beside the column: 12 to 72, by 12; 24.
pub type Margins = Stepped<12, 72, 12, 24, 1>;

/// Size, as a percentage of 18 px: the ten steps of the table, which are not
/// evenly spaced. 100 %.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextSize(u16);

impl TextSize {
    /// The sizes, smallest first.
    pub const STEPS: [u16; 10] = [70, 80, 90, 100, 110, 120, 135, 150, 175, 200];

    /// The size of the text at 100 %, in pixels.
    pub const BASE_PX: f64 = 18.0;

    /// The size, or `None` when `percent` is not one of the [`STEPS`](Self::STEPS).
    pub fn new(percent: u16) -> Option<Self> {
        Self::STEPS.contains(&percent).then_some(Self(percent))
    }

    pub fn percent(self) -> u16 {
        self.0
    }

    /// The size of the text in pixels: [`BASE_PX`](Self::BASE_PX) at this share.
    pub fn px(self) -> f64 {
        Self::BASE_PX * f64::from(self.0) / 100.0
    }

    /// The next size, or `None` at 200 % (Ctrl+=).
    pub fn up(self) -> Option<Self> {
        let at = Self::STEPS.iter().position(|step| *step == self.0)?;
        Self::STEPS.get(at + 1).map(|step| Self(*step))
    }

    /// The previous size, or `None` at 70 % (Ctrl+−).
    pub fn down(self) -> Option<Self> {
        let at = Self::STEPS.iter().position(|step| *step == self.0)?;
        at.checked_sub(1)
            .and_then(|before| Self::STEPS.get(before))
            .map(|step| Self(*step))
    }
}

impl Default for TextSize {
    fn default() -> Self {
        Self(100)
    }
}

impl fmt::Debug for TextSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}%", self.0)
    }
}

impl Serialize for TextSize {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u16(self.0)
    }
}

impl<'de> Deserialize<'de> for TextSize {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(u16::deserialize(deserializer)?)
            .ok_or_else(|| D::Error::custom("not one of the sizes"))
    }
}

// --- The choices -------------------------------------------------------------

/// How the article is laid out. Scrolled by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// One column, centered, that scrolls.
    #[default]
    Scrolled,
    /// One column a page, with no scrolling.
    Paged,
    /// A spread, when each column still holds 50 characters.
    #[serde(rename = "two")]
    TwoColumns,
}

impl Layout {
    /// The three, in the order of the toggle group.
    pub const ALL: [Self; 3] = [Self::Scrolled, Self::Paged, Self::TwoColumns];
}

/// The background of the reading page and the pane around it. System by
/// default: Light in the light style and Dark in the dark one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Background {
    #[default]
    System,
    Light,
    Sepia,
    Dark,
    Black,
}

impl Background {
    /// The five, in the order of the swatches.
    pub const ALL: [Self; 5] = [
        Self::System,
        Self::Light,
        Self::Sepia,
        Self::Dark,
        Self::Black,
    ];
}

/// The name of a font family, as the page writes it in `font-family`: what an
/// installed family or an imported font is called. Never empty, with no
/// control character and at most [`MAX_CHARS`](Self::MAX_CHARS) characters, so
/// that what is read from the library and written into a style sheet is only
/// a name; the generator quotes it and escapes what is inside.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct FontFamily(String);

impl FontFamily {
    /// The most characters a name has.
    pub const MAX_CHARS: usize = 100;

    /// The family `name`, without the space around it, or `None` when it is
    /// empty, has a control character or is longer than
    /// [`MAX_CHARS`](Self::MAX_CHARS).
    pub fn new(name: &str) -> Option<Self> {
        let name = name.trim();
        let valid = !name.is_empty()
            && name.chars().count() <= Self::MAX_CHARS
            && !name.chars().any(char::is_control);
        valid.then(|| Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for FontFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl Serialize for FontFamily {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for FontFamily {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::new(&name).ok_or_else(|| D::Error::custom("not a font family"))
    }
}

/// The font of the text, and of the headings when they follow it: one of the
/// seven that ship, in the order of the list; the system's; or a custom one.
/// Literata by default.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextFont {
    #[default]
    Literata,
    SourceSerif,
    Newsreader,
    Charis,
    Atkinson,
    Lexend,
    Inter,
    /// "System Font": the document font of the desktop.
    System,
    /// An installed family that the owner chose, or a font file that the owner
    /// imported ([`FontEntry`](super::fonts::FontEntry)): by family. When it is
    /// gone the reader shows Literata and says so, and the setting stays.
    Custom(FontFamily),
}

impl TextFont {
    /// The seven that ship, in the order of the Font page.
    pub const EMBEDDED: [Self; 7] = [
        Self::Literata,
        Self::SourceSerif,
        Self::Newsreader,
        Self::Charis,
        Self::Atkinson,
        Self::Lexend,
        Self::Inter,
    ];
}

// --- The settings ------------------------------------------------------------

/// Every reading setting, with the value that each has now.
///
/// `Default` is the design's: Literata at 18 px (100 %), line height 1.6, a
/// space of 1 em between paragraphs, normal word and letter spacing, 65
/// characters a line, margins of 24 px, **justify off and hyphenate on**,
/// scrolled, on the system's background, the headings in the text's font, the
/// code in the system's monospace, and `DuckDuckGo`.
///
/// As JSON it is an object with a field for each setting (the names of the
/// fields below), and reads safely: see the [module](self).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReaderSettings {
    #[serde(deserialize_with = "or_default")]
    pub size: TextSize,
    #[serde(deserialize_with = "or_default")]
    pub line_height: LineHeight,
    #[serde(deserialize_with = "or_default")]
    pub paragraph_spacing: ParagraphSpacing,
    #[serde(deserialize_with = "or_default")]
    pub word_spacing: WordSpacing,
    #[serde(deserialize_with = "or_default")]
    pub letter_spacing: LetterSpacing,
    #[serde(deserialize_with = "or_default")]
    pub column_width: ColumnWidth,
    #[serde(deserialize_with = "or_default")]
    pub margins: Margins,
    #[serde(deserialize_with = "or_default")]
    pub justify: bool,
    #[serde(deserialize_with = "or_true")]
    pub hyphenate: bool,
    #[serde(deserialize_with = "or_default")]
    pub layout: Layout,
    #[serde(deserialize_with = "or_default")]
    pub background: Background,
    #[serde(deserialize_with = "or_default")]
    pub text_font: TextFont,
    /// The font of the headings; `None` is "Same as Text".
    #[serde(deserialize_with = "or_default")]
    pub heading_font: Option<TextFont>,
    /// The font of the code; `None` is "System Monospace". Only a custom
    /// family, installed or imported.
    #[serde(deserialize_with = "or_default")]
    pub code_font: Option<FontFamily>,
    #[serde(deserialize_with = "or_default")]
    pub search_engine: SearchEngine,
}

impl Default for ReaderSettings {
    fn default() -> Self {
        Self {
            size: TextSize::default(),
            line_height: LineHeight::default(),
            paragraph_spacing: ParagraphSpacing::default(),
            word_spacing: WordSpacing::default(),
            letter_spacing: LetterSpacing::default(),
            column_width: ColumnWidth::default(),
            margins: Margins::default(),
            justify: false,
            hyphenate: true,
            layout: Layout::default(),
            background: Background::default(),
            text_font: TextFont::default(),
            heading_font: None,
            code_font: None,
            search_engine: SearchEngine::default(),
        }
    }
}

impl ReaderSettings {
    /// "Reset to Defaults" of the Text Layout page: the **eight** settings of
    /// that page go back to the default (Line Height, Paragraph Spacing, Word
    /// Spacing, Letter Spacing, Column Width, Margins, Justify and Hyphenate)
    /// and no other: not the size, the layout, the background, the fonts or
    /// the engine.
    pub fn reset_text_layout(&mut self) {
        let defaults = Self::default();
        self.line_height = defaults.line_height;
        self.paragraph_spacing = defaults.paragraph_spacing;
        self.word_spacing = defaults.word_spacing;
        self.letter_spacing = defaults.letter_spacing;
        self.column_width = defaults.column_width;
        self.margins = defaults.margins;
        self.justify = defaults.justify;
        self.hyphenate = defaults.hyphenate;
    }
}

/// Reads a field of any JSON, and its default when it does not fit: this is
/// what keeps one field from taking the others down with it.
fn or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// The same for Hyphenate, whose default is on.
fn or_true<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or(true))
}

// --- Where they are kept -----------------------------------------------------

/// Size.
pub const SIZE: Setting<TextSize> = Setting::new("reader.size", TextSize::default);
/// Line Height.
pub const LINE_HEIGHT: Setting<LineHeight> =
    Setting::new("reader.line_height", LineHeight::default);
/// Paragraph Spacing.
pub const PARAGRAPH_SPACING: Setting<ParagraphSpacing> =
    Setting::new("reader.paragraph_spacing", ParagraphSpacing::default);
/// Word Spacing.
pub const WORD_SPACING: Setting<WordSpacing> =
    Setting::new("reader.word_spacing", WordSpacing::default);
/// Letter Spacing.
pub const LETTER_SPACING: Setting<LetterSpacing> =
    Setting::new("reader.letter_spacing", LetterSpacing::default);
/// Column Width.
pub const COLUMN_WIDTH: Setting<ColumnWidth> =
    Setting::new("reader.column_width", ColumnWidth::default);
/// Margins.
pub const MARGINS: Setting<Margins> = Setting::new("reader.margins", Margins::default);
/// Justify.
pub const JUSTIFY: Setting<bool> = Setting::new("reader.justify", || false);
/// Hyphenate.
pub const HYPHENATE: Setting<bool> = Setting::new("reader.hyphenate", || true);
/// Scrolled, Paged or Two Columns.
pub const LAYOUT: Setting<Layout> = Setting::new("reader.layout", Layout::default);
/// The background.
pub const BACKGROUND: Setting<Background> = Setting::new("reader.background", Background::default);
/// The font of the text.
pub const TEXT_FONT: Setting<TextFont> = Setting::new("reader.text_font", TextFont::default);
/// The font of the headings; `None` is "Same as Text".
pub const HEADING_FONT: Setting<Option<TextFont>> = Setting::new("reader.heading_font", || None);
/// The font of the code; `None` is "System Monospace".
pub const CODE_FONT: Setting<Option<FontFamily>> = Setting::new("reader.code_font", || None);
/// The engine of "Search the Web".
pub const SEARCH_ENGINE: Setting<SearchEngine> =
    Setting::new("reader.search_engine", SearchEngine::default);
/// The fonts that the owner added, in order: the families of the computer and
/// the files that were imported, each as a [`Stored`] item, read one by one so
/// that an item this version cannot read is kept. No reading setting, and not in
/// [`ReaderSettings`]. The list is the truth for `reader::fonts`.
pub const FONTS: Setting<Vec<Stored>> = Setting::new("reader.fonts", Vec::new);
/// Whether the toast of the first time in Zen mode was shown. It is no
/// reading setting and is not in [`ReaderSettings`].
pub const ZEN_HINT_SEEN: Setting<bool> = Setting::new("reader.zen_hint_seen", || false);

// --- The names of the custom properties --------------------------------------

/// The custom properties of the page's style sheets, which
/// `reader/css/VARIABLES.md` describes, one by one.
pub mod css {
    /// The text font.
    pub const FONT_FAMILY: &str = "--reader-font-family";
    /// The heading font.
    pub const HEADING_FONT_FAMILY: &str = "--reader-heading-font-family";
    /// The code font.
    pub const CODE_FONT_FAMILY: &str = "--reader-code-font-family";
    /// The size of the text, in pixels.
    pub const FONT_SIZE: &str = "--reader-font-size";
    /// The line height, a number.
    pub const LINE_HEIGHT: &str = "--reader-line-height";
    /// The space between paragraphs, in em, as a number.
    pub const PARAGRAPH_SPACING: &str = "--reader-paragraph-spacing";
    /// The space added to the spaces between words, in em.
    pub const WORD_SPACING: &str = "--reader-word-spacing";
    /// The space added between letters, in em.
    pub const LETTER_SPACING: &str = "--reader-letter-spacing";
    /// The width of the column, in characters of the text face.
    pub const COLUMN_WIDTH: &str = "--reader-column-width";
    /// The width of the column, in pixels: the page's script writes it, after
    /// it measures the text face on a line of the article.
    pub const MEASURE: &str = "--reader-measure";
    /// The least space beside the column, in pixels.
    pub const MARGIN: &str = "--reader-margin";
    /// `start` or `justify`.
    pub const TEXT_ALIGN: &str = "--reader-text-align";
    /// `auto` or `manual`.
    pub const HYPHENS: &str = "--reader-hyphens";
    /// `wrap`, or `pretty` only with Justify and Hyphenate both off.
    pub const WRAP: &str = "--reader-wrap";
    /// The weight of the text, 400, or 370 on a dark page.
    pub const WEIGHT: &str = "--reader-weight";

    /// Every name above, in the order of `VARIABLES.md`.
    pub const ALL: [&str; 15] = [
        FONT_FAMILY,
        HEADING_FONT_FAMILY,
        CODE_FONT_FAMILY,
        FONT_SIZE,
        LINE_HEIGHT,
        PARAGRAPH_SPACING,
        WORD_SPACING,
        LETTER_SPACING,
        COLUMN_WIDTH,
        MEASURE,
        MARGIN,
        TEXT_ALIGN,
        HYPHENS,
        WRAP,
        WEIGHT,
    ];
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::error::Error;

    use serde_json::{json, Value};

    use super::*;
    use crate::library::connection::Library;
    use crate::library::settings::{
        INSTAPAPER_LINK, INSTAPAPER_SYNC, INSTAPAPER_USERNAME, SYNC_INTERVAL,
    };
    use crate::reader::engine::SearchAddress;

    type TestResult = Result<(), Box<dyn Error>>;

    /// What the file of the names says, as the repository has it.
    const VARIABLES: &str = include_str!("../../../../reader/css/VARIABLES.md");

    /// A family of the owner's.
    fn family(name: &str) -> FontFamily {
        FontFamily::new(name).expect("a family")
    }

    /// Every setting moved off its default, each to a different value from the
    /// one it has by default.
    fn changed() -> ReaderSettings {
        ReaderSettings {
            size: TextSize::new(135).expect("a size"),
            line_height: LineHeight::new(2.2).expect("a line height"),
            paragraph_spacing: ParagraphSpacing::new(0.0).expect("a spacing"),
            word_spacing: WordSpacing::new(-10.0).expect("a spacing"),
            letter_spacing: LetterSpacing::new(10.0).expect("a spacing"),
            column_width: ColumnWidth::new(90.0).expect("a width"),
            margins: Margins::new(72.0).expect("a margin"),
            justify: true,
            hyphenate: false,
            layout: Layout::TwoColumns,
            background: Background::Sepia,
            text_font: TextFont::Custom(family("Noto Serif")),
            heading_font: Some(TextFont::Inter),
            code_font: Some(family("Fira Code")),
            search_engine: SearchEngine::Custom(
                SearchAddress::new("https://search.example/?q=%s").expect("an address"),
            ),
        }
    }

    /// The JSON of `settings`, as an object.
    fn object(settings: &ReaderSettings) -> serde_json::Map<String, Value> {
        match serde_json::to_value(settings).expect("json") {
            Value::Object(object) => object,
            other => panic!("not an object: {other}"),
        }
    }

    // --- The numbers that move in steps -----------------------------------

    /// The whole life of a number with a range, from the numbers of the design:
    /// each step of its grid is accepted and gives itself back, one step
    /// outside each limit and a number between two steps are refused, and it is
    /// stored as the number it stands for.
    macro_rules! a_stepped_number {
        ($name:ident, $type:ty, low: $low:expr, high: $high:expr, step: $step:expr,
         unit: $unit:expr, start: $start:expr, stored: $stored:expr) => {
            #[test]
            fn $name() -> TestResult {
                let (low, high, step, unit, start): (f64, f64, f64, f64, f64) =
                    ($low, $high, $step, $unit, $start);
                assert_eq!(<$type>::lowest(), low);
                assert_eq!(<$type>::highest(), high);
                assert_eq!(<$type>::step(), step);
                assert_eq!(<$type>::default().get(), start);

                // Every step is accepted, and says the number it was given.
                let grid: Vec<f64> = (0_i32..=1000)
                    .map(|at| low + f64::from(at) * step)
                    .take_while(|number| *number <= high + 1e-9)
                    .collect();
                assert!(
                    (grid[grid.len() - 1] - high).abs() < 1e-9,
                    "the grid ends at {high}"
                );
                for number in grid {
                    let accepted = <$type>::new(number)
                        .unwrap_or_else(|| panic!("{number} is on the grid of {low}..{high}"));
                    assert!((accepted.get() - number).abs() < 1e-9, "{number}");
                }
                // The limits, exactly.
                assert_eq!(<$type>::new(low).map(<$type>::get), Some(low));
                assert_eq!(<$type>::new(high).map(<$type>::get), Some(high));
                // One step outside each limit, and farther.
                assert_eq!(<$type>::new(low - step), None);
                assert_eq!(<$type>::new(high + step), None);
                assert_eq!(<$type>::new(low - 10.0 * step), None);
                assert_eq!(<$type>::new(high + 10.0 * step), None);
                // Between two steps, which the popover never gives: halfway, and
                // the next number that the type could write, when it is not a step.
                assert_eq!(<$type>::new(low + step / 2.0), None);
                assert_eq!(<$type>::new(high - step / 2.0), None);
                if step > unit {
                    assert_eq!(<$type>::new(low + unit), None);
                    assert_eq!(<$type>::new(high - unit), None);
                    assert_eq!(<$type>::new(start + unit), None);
                }
                // Not numbers.
                assert_eq!(<$type>::new(f64::NAN), None);
                assert_eq!(<$type>::new(f64::INFINITY), None);
                assert_eq!(<$type>::new(f64::NEG_INFINITY), None);

                // The buttons of "less" and "more": a step, and none past the end.
                let first = <$type>::new(low).expect("the lowest");
                let last = <$type>::new(high).expect("the highest");
                assert_eq!(first.down(), None);
                assert_eq!(last.up(), None);
                assert_eq!(first.up(), <$type>::new(low + step));
                assert_eq!(last.down(), <$type>::new(high - step));
                assert_eq!(first.up().and_then(<$type>::down), Some(first));
                assert_eq!(last.down().and_then(<$type>::up), Some(last));

                // Stored as the number it stands for, and read back the same.
                let middle = <$type>::new(start).expect("the default is on its grid");
                assert_eq!(serde_json::to_string(&middle)?, $stored);
                assert_eq!(serde_json::from_str::<$type>($stored)?, middle);
                for number in [low, high, start] {
                    let value = <$type>::new(number).expect("a number");
                    let back: $type = serde_json::from_str(&serde_json::to_string(&value)?)?;
                    assert_eq!(back, value);
                }
                // What does not fit is not read, not clamped.
                for outside in [low - step, high + step, low + step / 2.0] {
                    assert!(
                        serde_json::from_str::<$type>(&outside.to_string()).is_err(),
                        "{outside}"
                    );
                }
                assert!(serde_json::from_str::<$type>("\"1\"").is_err());
                assert!(serde_json::from_str::<$type>("null").is_err());
                Ok(())
            }
        };
    }

    a_stepped_number!(line_height_is_from_1_2_to_2_2_by_tenths_and_starts_at_1_6,
        LineHeight, low: 1.2, high: 2.2, step: 0.1, unit: 0.1, start: 1.6, stored: "1.6");
    a_stepped_number!(paragraph_spacing_is_from_0_to_2_by_quarters_and_starts_at_1,
        ParagraphSpacing, low: 0.0, high: 2.0, step: 0.25, unit: 0.25, start: 1.0, stored: "1.0");
    a_stepped_number!(word_spacing_is_from_minus_10_to_50_by_5_and_starts_at_normal,
        WordSpacing, low: -10.0, high: 50.0, step: 5.0, unit: 1.0, start: 0.0, stored: "0");
    a_stepped_number!(letter_spacing_is_from_minus_2_to_10_by_1_and_starts_at_normal,
        LetterSpacing, low: -2.0, high: 10.0, step: 1.0, unit: 1.0, start: 0.0, stored: "0");
    a_stepped_number!(column_width_is_from_45_to_90_by_5_and_starts_at_65,
        ColumnWidth, low: 45.0, high: 90.0, step: 5.0, unit: 1.0, start: 65.0, stored: "65");
    a_stepped_number!(margins_are_from_12_to_72_by_12_and_start_at_24,
        Margins, low: 12.0, high: 72.0, step: 12.0, unit: 1.0, start: 24.0, stored: "24");

    #[test]
    fn a_number_that_json_writes_a_little_off_is_still_the_step() {
        // 0.1 * 16 is not 1.6 in a double, and JSON of another tool may carry it.
        assert_eq!(
            LineHeight::new(1.600_000_001).map(LineHeight::get),
            Some(1.6)
        );
        assert_eq!(LineHeight::new(0.1 * 16.0).map(LineHeight::get), Some(1.6));
        assert_eq!(LineHeight::new(1.6001), None);
        assert_eq!(ParagraphSpacing::new(0.3), None);
        assert_eq!(WordSpacing::new(7.0), None);
    }

    #[test]
    fn the_size_has_the_ten_steps_of_the_design_and_starts_at_100() {
        let steps = [70, 80, 90, 100, 110, 120, 135, 150, 175, 200];
        assert_eq!(TextSize::STEPS, steps);
        assert_eq!(TextSize::default().percent(), 100);
        for percent in steps {
            assert_eq!(TextSize::new(percent).map(TextSize::percent), Some(percent));
        }
        // One outside each limit, and the numbers between steps.
        for outside in [0, 69, 71, 99, 101, 125, 199, 201, 300, u16::MAX] {
            assert_eq!(TextSize::new(outside), None, "{outside}");
        }
        assert_eq!(TextSize::BASE_PX, 18.0);
        assert!((TextSize::default().px() - 18.0).abs() < 1e-9);
        assert!((TextSize::new(70).expect("a size").px() - 12.6).abs() < 1e-9);
        assert!((TextSize::new(135).expect("a size").px() - 24.3).abs() < 1e-9);
        assert!((TextSize::new(200).expect("a size").px() - 36.0).abs() < 1e-9);
    }

    #[test]
    fn the_size_goes_up_and_down_the_steps_and_stops_at_the_ends() {
        let mut size = TextSize::new(70).expect("a size");
        assert_eq!(size.down(), None);
        let mut walked = vec![size.percent()];
        while let Some(next) = size.up() {
            size = next;
            walked.push(size.percent());
        }
        assert_eq!(walked, TextSize::STEPS);
        assert_eq!(size.up(), None);
        while let Some(before) = size.down() {
            size = before;
        }
        assert_eq!(size.percent(), 70);
    }

    #[test]
    fn the_size_is_stored_as_its_percentage_and_nothing_else_is_read() -> TestResult {
        assert_eq!(
            serde_json::to_string(&TextSize::new(175).expect("a size"))?,
            "175"
        );
        assert_eq!(serde_json::from_str::<TextSize>("175")?.percent(), 175);
        for outside in ["69", "201", "125", "-100", "100.5", "\"100\"", "null"] {
            assert!(
                serde_json::from_str::<TextSize>(outside).is_err(),
                "{outside}"
            );
        }
        Ok(())
    }

    // --- The choices ----------------------------------------------------------

    #[test]
    fn the_layouts_and_backgrounds_have_the_ids_of_the_design() -> TestResult {
        let layouts = [
            (Layout::Scrolled, "scrolled"),
            (Layout::Paged, "paged"),
            (Layout::TwoColumns, "two"),
        ];
        for (layout, id) in layouts {
            assert_eq!(serde_json::to_value(layout)?, json!(id));
            assert_eq!(serde_json::from_value::<Layout>(json!(id))?, layout);
        }
        assert_eq!(
            Layout::ALL,
            [Layout::Scrolled, Layout::Paged, Layout::TwoColumns]
        );
        let backgrounds = [
            (Background::System, "system"),
            (Background::Light, "light"),
            (Background::Sepia, "sepia"),
            (Background::Dark, "dark"),
            (Background::Black, "black"),
        ];
        for (background, id) in backgrounds {
            assert_eq!(serde_json::to_value(background)?, json!(id));
            assert_eq!(serde_json::from_value::<Background>(json!(id))?, background);
        }
        assert_eq!(
            Background::ALL,
            backgrounds.map(|(background, _)| background)
        );
        assert!(serde_json::from_value::<Layout>(json!("book")).is_err());
        assert!(serde_json::from_value::<Background>(json!("grey")).is_err());
        Ok(())
    }

    #[test]
    fn the_fonts_have_the_ids_of_the_design_and_literata_is_first() -> TestResult {
        let embedded = [
            (TextFont::Literata, "literata"),
            (TextFont::SourceSerif, "source-serif"),
            (TextFont::Newsreader, "newsreader"),
            (TextFont::Charis, "charis"),
            (TextFont::Atkinson, "atkinson"),
            (TextFont::Lexend, "lexend"),
            (TextFont::Inter, "inter"),
        ];
        for (font, id) in &embedded {
            assert_eq!(serde_json::to_value(font)?, json!(id));
            assert_eq!(&serde_json::from_value::<TextFont>(json!(id))?, font);
        }
        assert_eq!(TextFont::EMBEDDED, embedded.map(|(font, _)| font));
        assert_eq!(TextFont::default(), TextFont::Literata);
        assert_eq!(serde_json::to_value(TextFont::System)?, json!("system"));
        let custom = TextFont::Custom(family("Noto Serif"));
        assert_eq!(
            serde_json::to_value(&custom)?,
            json!({"custom": "Noto Serif"})
        );
        assert_eq!(
            serde_json::from_value::<TextFont>(json!({"custom": "Noto Serif"}))?,
            custom
        );
        // A family that cannot be one is not read.
        assert!(serde_json::from_value::<TextFont>(json!({"custom": ""})).is_err());
        assert!(serde_json::from_value::<TextFont>(json!("comic-sans")).is_err());
        Ok(())
    }

    #[test]
    fn a_family_is_a_name_and_nothing_that_could_leave_a_style_rule() {
        assert_eq!(
            FontFamily::new("  Noto Serif ")
                .map(|f| f.as_str().to_owned())
                .as_deref(),
            Some("Noto Serif")
        );
        assert!(FontFamily::new("").is_none());
        assert!(FontFamily::new("   ").is_none());
        assert!(FontFamily::new("Noto\nSerif").is_none());
        assert!(FontFamily::new("Noto\u{7}Serif").is_none());
        assert!(FontFamily::new(&"x".repeat(FontFamily::MAX_CHARS)).is_some());
        assert!(FontFamily::new(&"x".repeat(FontFamily::MAX_CHARS + 1)).is_none());
        // The limit is in characters, not in bytes.
        assert!(FontFamily::new(&"é".repeat(FontFamily::MAX_CHARS)).is_some());
        assert!(FontFamily::new(&"é".repeat(FontFamily::MAX_CHARS + 1)).is_none());
        assert_eq!(format!("{:?}", family("Noto Serif")), "\"Noto Serif\"");
    }

    #[test]
    fn a_custom_search_address_is_a_web_address_with_the_place_of_the_search() -> TestResult {
        for good in [
            "https://search.example/?q=%s",
            "http://search.example/find/%s",
            "  https://search.example/?q=%s\n",
        ] {
            assert!(SearchAddress::new(good).is_some(), "{good}");
        }
        assert_eq!(
            SearchAddress::new("  https://search.example/?q=%s ")
                .map(|a| a.as_str().to_owned())
                .as_deref(),
            Some("https://search.example/?q=%s")
        );
        for bad in [
            "",
            "https://search.example/?q=",
            "https://search.example/",
            "search.example/?q=%s",
            "ftp://search.example/?q=%s",
            "javascript:alert(%s)",
            "file:///etc/passwd?%s",
            "https:///?q=%s",
            "https://search.example/?q=%s and more",
            "https://search.example/?q=%s\u{7}",
            "not an address %s",
        ] {
            assert!(SearchAddress::new(bad).is_none(), "{bad:?}");
        }
        let long = format!(
            "https://search.example/?q=%s&{}",
            "a".repeat(SearchAddress::MAX_CHARS)
        );
        assert!(SearchAddress::new(&long).is_none());
        let start = "https://search.example/?q=%s&";
        let exact = format!(
            "{start}{}",
            "a".repeat(SearchAddress::MAX_CHARS - start.chars().count())
        );
        assert_eq!(exact.chars().count(), SearchAddress::MAX_CHARS);
        assert!(SearchAddress::new(&exact).is_some());
        // Stored as the text, read only when it is one.
        let address = SearchAddress::new("https://search.example/?q=%s").expect("an address");
        assert_eq!(
            serde_json::to_value(&address)?,
            json!("https://search.example/?q=%s")
        );
        assert!(serde_json::from_value::<SearchAddress>(json!("https://search.example/")).is_err());
        // It is the owner's: it is not in the log.
        assert!(!format!("{address:?}").contains("search.example"));
        Ok(())
    }

    #[test]
    fn the_search_engines_have_ids_and_duckduckgo_is_the_default() -> TestResult {
        assert_eq!(SearchEngine::default(), SearchEngine::DuckDuckGo);
        let ids = [
            (SearchEngine::DuckDuckGo, "duckduckgo"),
            (SearchEngine::Startpage, "startpage"),
            (SearchEngine::Ecosia, "ecosia"),
            (SearchEngine::Google, "google"),
            (SearchEngine::Bing, "bing"),
        ];
        for (engine, id) in &ids {
            assert_eq!(serde_json::to_value(engine)?, json!(id));
            assert_eq!(&serde_json::from_value::<SearchEngine>(json!(id))?, engine);
        }
        assert_eq!(SearchEngine::PRESETS, ids.map(|(engine, _)| engine));
        let custom = SearchEngine::Custom(
            SearchAddress::new("https://s.example/?q=%s").expect("an address"),
        );
        assert_eq!(
            serde_json::to_value(&custom)?,
            json!({"custom": "https://s.example/?q=%s"})
        );
        assert_eq!(
            serde_json::from_value::<SearchEngine>(json!({"custom": "https://s.example/?q=%s"}))?,
            custom
        );
        assert!(
            serde_json::from_value::<SearchEngine>(json!({"custom": "https://s.example/"}))
                .is_err()
        );
        assert!(serde_json::from_value::<SearchEngine>(json!("altavista")).is_err());
        Ok(())
    }

    // --- The settings -----------------------------------------------------------

    #[test]
    fn each_setting_has_the_default_of_the_design() {
        let settings = ReaderSettings::default();
        assert_eq!(settings.size.percent(), 100);
        assert!((settings.size.px() - 18.0).abs() < 1e-9);
        assert_eq!(settings.line_height.get(), 1.6);
        assert_eq!(settings.paragraph_spacing.get(), 1.0);
        assert_eq!(settings.word_spacing.get(), 0.0);
        assert_eq!(settings.letter_spacing.get(), 0.0);
        assert_eq!(settings.column_width.get(), 65.0);
        assert_eq!(settings.margins.get(), 24.0);
        assert!(!settings.justify, "Justify is off");
        assert!(settings.hyphenate, "Hyphenate is on");
        assert_eq!(settings.layout, Layout::Scrolled);
        assert_eq!(settings.background, Background::System);
        assert_eq!(settings.text_font, TextFont::Literata);
        assert_eq!(settings.heading_font, None, "the headings follow the text");
        assert_eq!(settings.code_font, None, "the code is in System Monospace");
        assert_eq!(settings.search_engine, SearchEngine::DuckDuckGo);
    }

    #[test]
    fn the_settings_go_to_json_and_back_equal() -> TestResult {
        for settings in [ReaderSettings::default(), changed()] {
            let text = serde_json::to_string(&settings)?;
            assert_eq!(serde_json::from_str::<ReaderSettings>(&text)?, settings);
        }
        // Every setting is a field of the object, by the name of the table.
        let names: BTreeSet<_> = object(&changed()).keys().cloned().collect();
        let expected: BTreeSet<_> = [
            "size",
            "line_height",
            "paragraph_spacing",
            "word_spacing",
            "letter_spacing",
            "column_width",
            "margins",
            "justify",
            "hyphenate",
            "layout",
            "background",
            "text_font",
            "heading_font",
            "code_font",
            "search_engine",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(names, expected);
        Ok(())
    }

    #[test]
    fn a_value_out_of_its_range_reads_as_its_default_and_the_rest_stays() -> TestResult {
        let mut text = object(&changed());
        text.insert("size".into(), json!(125));
        text.insert("line_height".into(), json!(9.9));
        text.insert("paragraph_spacing".into(), json!(-1));
        text.insert("word_spacing".into(), json!(51));
        text.insert("letter_spacing".into(), json!(-3));
        text.insert("column_width".into(), json!(44));
        text.insert("margins".into(), json!(13));
        let read: ReaderSettings = serde_json::from_value(Value::Object(text))?;
        let expected = ReaderSettings {
            justify: true,
            hyphenate: false,
            layout: Layout::TwoColumns,
            background: Background::Sepia,
            text_font: changed().text_font,
            heading_font: changed().heading_font,
            code_font: changed().code_font,
            search_engine: changed().search_engine,
            ..ReaderSettings::default()
        };
        assert_eq!(read, expected);
        Ok(())
    }

    #[test]
    fn a_field_that_cannot_be_read_is_its_default_and_no_other_field_moves() -> TestResult {
        let kept = object(&changed());
        let defaults = object(&ReaderSettings::default());
        // Nothing that a setting could hold: not a number on a grid, not a
        // string of an id, not a flag.
        let garbage = [json!([1, 2]), json!({"kind": "unknown"}), json!(-1.5e300)];
        for name in kept.keys() {
            for bad in &garbage {
                let mut text = kept.clone();
                text.insert(name.clone(), bad.clone());
                let read = object(&serde_json::from_value::<ReaderSettings>(Value::Object(
                    text,
                ))?);
                for (other, value) in &kept {
                    let expected = if other == name {
                        &defaults[other]
                    } else {
                        value
                    };
                    assert_eq!(&read[other], expected, "{other} when {name} is {bad}");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn hyphenate_that_cannot_be_read_is_on_as_it_is_by_default() -> TestResult {
        let read: ReaderSettings = serde_json::from_value(json!({"hyphenate": "maybe"}))?;
        assert!(read.hyphenate);
        let read: ReaderSettings = serde_json::from_value(json!({"hyphenate": null}))?;
        assert!(read.hyphenate);
        let read: ReaderSettings = serde_json::from_value(json!({"hyphenate": false}))?;
        assert!(!read.hyphenate);
        let read: ReaderSettings = serde_json::from_value(json!({"justify": "maybe"}))?;
        assert!(!read.justify);
        Ok(())
    }

    #[test]
    fn a_field_that_is_missing_is_its_default_and_one_that_is_unknown_is_ignored() -> TestResult {
        // An old Lectern that had only the size and the layout.
        let old: ReaderSettings = serde_json::from_value(json!({"size": 150, "layout": "paged"}))?;
        let expected = ReaderSettings {
            size: TextSize::new(150).expect("a size"),
            layout: Layout::Paged,
            ..ReaderSettings::default()
        };
        assert_eq!(old, expected);
        assert_eq!(
            serde_json::from_value::<ReaderSettings>(json!({}))?,
            ReaderSettings::default()
        );
        // A newer Lectern that has a field of its own.
        let mut newer = object(&changed());
        newer.insert("brightness".into(), json!(80));
        newer.insert("line_height_unit".into(), json!({"deep": [1, 2, 3]}));
        assert_eq!(
            serde_json::from_value::<ReaderSettings>(Value::Object(newer))?,
            changed()
        );
        Ok(())
    }

    // --- Reset ------------------------------------------------------------------

    #[test]
    fn reset_text_layout_resets_the_eight_settings_of_that_page_and_no_other() {
        let mut settings = changed();
        settings.reset_text_layout();
        let defaults = ReaderSettings::default();
        // The eight of Text Layout are the default.
        assert_eq!(settings.line_height, defaults.line_height);
        assert_eq!(settings.paragraph_spacing, defaults.paragraph_spacing);
        assert_eq!(settings.word_spacing, defaults.word_spacing);
        assert_eq!(settings.letter_spacing, defaults.letter_spacing);
        assert_eq!(settings.column_width, defaults.column_width);
        assert_eq!(settings.margins, defaults.margins);
        assert_eq!(settings.justify, defaults.justify);
        assert_eq!(settings.hyphenate, defaults.hyphenate);
        // The others stay where the owner left them.
        let kept = changed();
        assert_eq!(settings.size, kept.size);
        assert_eq!(settings.layout, kept.layout);
        assert_eq!(settings.background, kept.background);
        assert_eq!(settings.text_font, kept.text_font);
        assert_eq!(settings.heading_font, kept.heading_font);
        assert_eq!(settings.code_font, kept.code_font);
        assert_eq!(settings.search_engine, kept.search_engine);
    }

    #[test]
    fn reset_text_layout_on_the_defaults_changes_nothing() {
        let mut settings = ReaderSettings::default();
        settings.reset_text_layout();
        assert_eq!(settings, ReaderSettings::default());
    }

    // --- Where they are kept -------------------------------------------------------

    #[test]
    fn the_keys_are_these_and_no_other_setting_of_the_app_has_one() {
        let keys = [
            (SIZE.key(), "reader.size"),
            (LINE_HEIGHT.key(), "reader.line_height"),
            (PARAGRAPH_SPACING.key(), "reader.paragraph_spacing"),
            (WORD_SPACING.key(), "reader.word_spacing"),
            (LETTER_SPACING.key(), "reader.letter_spacing"),
            (COLUMN_WIDTH.key(), "reader.column_width"),
            (MARGINS.key(), "reader.margins"),
            (JUSTIFY.key(), "reader.justify"),
            (HYPHENATE.key(), "reader.hyphenate"),
            (LAYOUT.key(), "reader.layout"),
            (BACKGROUND.key(), "reader.background"),
            (TEXT_FONT.key(), "reader.text_font"),
            (HEADING_FONT.key(), "reader.heading_font"),
            (CODE_FONT.key(), "reader.code_font"),
            (SEARCH_ENGINE.key(), "reader.search_engine"),
            (ZEN_HINT_SEEN.key(), "reader.zen_hint_seen"),
            (FONTS.key(), "reader.fonts"),
        ];
        // They never change once they ship.
        for (key, expected) in keys {
            assert_eq!(key, expected);
        }
        let library = [
            INSTAPAPER_SYNC.key(),
            INSTAPAPER_USERNAME.key(),
            INSTAPAPER_LINK.key(),
            SYNC_INTERVAL.key(),
        ];
        let all: BTreeSet<_> = keys.iter().map(|(key, _)| *key).chain(library).collect();
        assert_eq!(
            all.len(),
            keys.len() + library.len(),
            "two settings share a key"
        );
    }

    #[tokio::test]
    async fn each_setting_is_stored_under_its_key_and_read_back() -> TestResult {
        let library = Library::open_in_memory().await?;
        let settings = changed();
        let read = library
            .call(move |connection| {
                SIZE.write(connection, &settings.size)?;
                LINE_HEIGHT.write(connection, &settings.line_height)?;
                PARAGRAPH_SPACING.write(connection, &settings.paragraph_spacing)?;
                WORD_SPACING.write(connection, &settings.word_spacing)?;
                LETTER_SPACING.write(connection, &settings.letter_spacing)?;
                COLUMN_WIDTH.write(connection, &settings.column_width)?;
                MARGINS.write(connection, &settings.margins)?;
                JUSTIFY.write(connection, &settings.justify)?;
                HYPHENATE.write(connection, &settings.hyphenate)?;
                LAYOUT.write(connection, &settings.layout)?;
                BACKGROUND.write(connection, &settings.background)?;
                TEXT_FONT.write(connection, &settings.text_font)?;
                HEADING_FONT.write(connection, &settings.heading_font)?;
                CODE_FONT.write(connection, &settings.code_font)?;
                SEARCH_ENGINE.write(connection, &settings.search_engine)?;
                ZEN_HINT_SEEN.write(connection, &true)?;
                Ok((
                    ReaderSettings {
                        size: SIZE.read(connection)?,
                        line_height: LINE_HEIGHT.read(connection)?,
                        paragraph_spacing: PARAGRAPH_SPACING.read(connection)?,
                        word_spacing: WORD_SPACING.read(connection)?,
                        letter_spacing: LETTER_SPACING.read(connection)?,
                        column_width: COLUMN_WIDTH.read(connection)?,
                        margins: MARGINS.read(connection)?,
                        justify: JUSTIFY.read(connection)?,
                        hyphenate: HYPHENATE.read(connection)?,
                        layout: LAYOUT.read(connection)?,
                        background: BACKGROUND.read(connection)?,
                        text_font: TEXT_FONT.read(connection)?,
                        heading_font: HEADING_FONT.read(connection)?,
                        code_font: CODE_FONT.read(connection)?,
                        search_engine: SEARCH_ENGINE.read(connection)?,
                    },
                    ZEN_HINT_SEEN.read(connection)?,
                ))
            })
            .await?;
        assert_eq!(read, (changed(), true));
        Ok(())
    }

    #[tokio::test]
    async fn with_nothing_stored_each_setting_reads_its_default() -> TestResult {
        let library = Library::open_in_memory().await?;
        let read = library
            .call(|connection| {
                Ok((
                    ReaderSettings {
                        size: SIZE.read(connection)?,
                        line_height: LINE_HEIGHT.read(connection)?,
                        paragraph_spacing: PARAGRAPH_SPACING.read(connection)?,
                        word_spacing: WORD_SPACING.read(connection)?,
                        letter_spacing: LETTER_SPACING.read(connection)?,
                        column_width: COLUMN_WIDTH.read(connection)?,
                        margins: MARGINS.read(connection)?,
                        justify: JUSTIFY.read(connection)?,
                        hyphenate: HYPHENATE.read(connection)?,
                        layout: LAYOUT.read(connection)?,
                        background: BACKGROUND.read(connection)?,
                        text_font: TEXT_FONT.read(connection)?,
                        heading_font: HEADING_FONT.read(connection)?,
                        code_font: CODE_FONT.read(connection)?,
                        search_engine: SEARCH_ENGINE.read(connection)?,
                    },
                    ZEN_HINT_SEEN.read(connection)?,
                ))
            })
            .await?;
        assert_eq!(read, (ReaderSettings::default(), false));
        Ok(())
    }

    #[tokio::test]
    async fn a_stored_value_out_of_its_range_reads_as_the_default_of_its_key() -> TestResult {
        let library = Library::open_in_memory().await?;
        let read = library
            .call(|connection| {
                for (key, text) in [
                    (SIZE.key(), "125"),
                    (LINE_HEIGHT.key(), "9.9"),
                    (COLUMN_WIDTH.key(), "\"wide\""),
                    (MARGINS.key(), "0"),
                    (LAYOUT.key(), "\"book\""),
                    (HYPHENATE.key(), "maybe"),
                ] {
                    connection.execute(
                        "INSERT INTO settings (key, value) VALUES (?1, ?2)",
                        (key, text),
                    )?;
                }
                Ok((
                    SIZE.read(connection)?,
                    LINE_HEIGHT.read(connection)?,
                    COLUMN_WIDTH.read(connection)?,
                    MARGINS.read(connection)?,
                    LAYOUT.read(connection)?,
                    HYPHENATE.read(connection)?,
                ))
            })
            .await?;
        let defaults = ReaderSettings::default();
        assert_eq!(
            read,
            (
                defaults.size,
                defaults.line_height,
                defaults.column_width,
                defaults.margins,
                defaults.layout,
                true
            )
        );
        Ok(())
    }

    // --- The names of the properties --------------------------------------------

    #[test]
    fn the_names_of_the_properties_are_these_and_have_no_twin() {
        let names = [
            "--reader-font-family",
            "--reader-heading-font-family",
            "--reader-code-font-family",
            "--reader-font-size",
            "--reader-line-height",
            "--reader-paragraph-spacing",
            "--reader-word-spacing",
            "--reader-letter-spacing",
            "--reader-column-width",
            "--reader-measure",
            "--reader-margin",
            "--reader-text-align",
            "--reader-hyphens",
            "--reader-wrap",
            "--reader-weight",
        ];
        assert_eq!(css::ALL, names);
        let unique: BTreeSet<_> = css::ALL.into_iter().collect();
        assert_eq!(unique.len(), css::ALL.len());
        for name in css::ALL {
            assert!(name.starts_with("--reader-"), "{name}");
        }
    }

    /// The rows of the tables of `VARIABLES.md`, cell by cell.
    fn rows_of_the_file() -> Vec<Vec<&'static str>> {
        VARIABLES
            .lines()
            .filter(|line| line.starts_with('|'))
            .map(|line| line.trim_matches('|').split('|').map(str::trim).collect())
            .collect()
    }

    #[test]
    fn the_file_of_the_names_lists_each_property_in_one_row_and_no_other() {
        let rows = rows_of_the_file();
        let cells: Vec<&str> = rows.iter().flatten().copied().collect();
        for name in css::ALL {
            let quoted = format!("`{name}`");
            let holding = cells.iter().filter(|cell| **cell == quoted).count();
            assert_eq!(
                holding, 1,
                "{name} is in {holding} rows of reader/css/VARIABLES.md"
            );
        }
        // No property of the file that the core does not name.
        for cell in cells {
            if let Some(name) = cell
                .strip_prefix("`--reader-")
                .and_then(|rest| rest.strip_suffix('`'))
            {
                let full = format!("--reader-{name}");
                assert!(
                    css::ALL.contains(&full.as_str()),
                    "{full} is only in the file"
                );
            }
        }
    }

    #[test]
    fn the_file_of_the_names_lists_the_key_of_each_setting() {
        let keys = [
            SIZE.key(),
            LINE_HEIGHT.key(),
            PARAGRAPH_SPACING.key(),
            WORD_SPACING.key(),
            LETTER_SPACING.key(),
            COLUMN_WIDTH.key(),
            MARGINS.key(),
            JUSTIFY.key(),
            HYPHENATE.key(),
            LAYOUT.key(),
            BACKGROUND.key(),
            TEXT_FONT.key(),
            HEADING_FONT.key(),
            CODE_FONT.key(),
            SEARCH_ENGINE.key(),
            ZEN_HINT_SEEN.key(),
            FONTS.key(),
        ];
        let rows = rows_of_the_file();
        let cells: Vec<&str> = rows.iter().flatten().copied().collect();
        for key in keys {
            let quoted = format!("`{key}`");
            let holding = cells.iter().filter(|cell| **cell == quoted).count();
            assert_eq!(
                holding, 1,
                "{key} is in {holding} rows of reader/css/VARIABLES.md"
            );
        }
    }
}
