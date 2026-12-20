// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sheet of the settings: the reading settings made into the custom
//! properties that the style sheets of the page read. Written by TAR-093.
//!
//! The names, what each controls and the values are in
//! `reader/css/VARIABLES.md`, the contract of TAR-093 (this) and TAR-097 (the
//! style sheets); [`settings::css`](super::settings::css) has them as
//! constants. The sheet is put in the page's `adoptedStyleSheets` by the shell
//! (`plans/TAR-084.md`, "What changes in the plan of the reader", 1): the
//! article's CSP has no `style-src 'unsafe-inline'`.
//!
//! # What goes into the sheet
//!
//! One `:root` rule with a property for each setting that is a style, the two
//! that depend on a combination (`--reader-wrap`, `--reader-weight`), and an
//! `@font-face` for each face of the fonts that the settings use: the ones of
//! the seven that ship (from the catalog of [`fonts`](super::fonts), with their
//! weights and styles) and the files that the person imported. The layout and
//! the background are no properties: the page carries them as the attributes
//! `data-layout`, `data-bg` and `data-theme` and the class `indent`, which are
//! [`PageAttrs`], given beside the sheet in [`Styles`]. The column width stays
//! in characters: the page measures a character and writes `--reader-measure`,
//! and this never does.
//!
//! # What reaches the text of the sheet
//!
//! Every number is made here from a typed value in its range. The only text
//! that comes from outside is the name of a font family (a custom one is read
//! from the settings, and an imported one is named by what the owner's file
//! was called) and the name of an imported file ([`FontFile`], which holds one
//! path component of a small alphabet): both go through [`quoted`], which
//! writes a CSS string whatever the text holds, so that a name cannot close
//! the string, the rule or the sheet.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::fonts::{catalog, CatalogFont, FontEntry, FontFile, FontFormat, FontSource, FontStatus};
use super::scheme::Route;
use super::settings::css;
use super::settings::{Background, FontFamily, Layout, ParagraphSpacing, ReaderSettings, TextFont};
use super::ReaderError;

/// The weight of the text on a light page.
const WEIGHT: &str = "400";
/// The weight on a dark page: light text on dark looks heavier (halation), and
/// only a variable font can follow.
const WEIGHT_DARK: &str = "370";

/// The font of the text by default, and where a font that is gone falls back.
const LITERATA: &str = r#""Literata", "Noto Serif", Georgia, serif"#;
const SOURCE_SERIF: &str = r#""Source Serif 4", "Source Serif Pro", "Noto Serif", Georgia, serif"#;
const NEWSREADER: &str = r#""Newsreader", "Noto Serif", Georgia, serif"#;
const CHARIS: &str = r#""Charis", "Charis SIL", "Noto Serif", Georgia, serif"#;
const ATKINSON: &str =
    r#""Atkinson Hyperlegible Next", "Atkinson Hyperlegible", "Adwaita Sans", sans-serif"#;
const LEXEND: &str = r#""Lexend", "Adwaita Sans", sans-serif"#;
const INTER: &str = r#""Inter", "Inter Variable", "Adwaita Sans", sans-serif"#;
/// "System Font": the **document** font of the system, which the shell sets as
/// the page's generic `sans-serif` (TAR-100), and not the font of the interface.
const SYSTEM: &str = "sans-serif";
/// "Same as Text": the heading takes the property of the text.
const HEADING_FOLLOWS_TEXT: &str = "var(--reader-font-family)";
/// "System Monospace": the page's generic `monospace`, which the shell sets to
/// the monospace font of the system (TAR-100).
const MONOSPACE: &str = "monospace";

/// The colour scheme that a background gets: `Light` for the light and the
/// sepia ones, `Dark` for the dark and the black ones, and for the system
/// background whatever the system has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
}

/// What the page puts on its root element and what its paginator needs, in one
/// value, so that the generator, the protocol and the shell say the same thing:
/// **TAR-089 sends this type to the page and defines no other.** Everything in
/// it comes from the reading settings, except [`theme`](Self::theme), which
/// also depends on the system.
///
/// The names of the attributes are the ones of `reader/css/VARIABLES.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageAttrs {
    /// The attribute `data-layout`: `scrolled`, `paged` or `two`.
    pub layout: Layout,
    /// The attribute `data-bg`: the background as the person chose it.
    pub background: Background,
    /// The attribute `data-theme`: `light` or `dark`, the one `background`
    /// gives, or the system's.
    pub theme: Theme,
    /// The class `indent` on the article: Paragraph Spacing is 0.
    pub indent: bool,
    /// The margin around the text, in pixels: what the paginator takes as its
    /// margin (and the sheet as `--reader-margin`).
    pub margin: u16,
    /// The width of the column, in characters of the text face: what the page
    /// turns into pixels (`--reader-measure`) and gives the paginator as the
    /// width of a column.
    pub column_width: u16,
}

/// The sheet of the settings and what goes beside it on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Styles {
    /// The text of the sheet.
    pub css: String,
    /// The attributes of the root, and the numbers of the paginator.
    pub attrs: PageAttrs,
}

/// The sheet for `settings`: a rule of custom properties, and the `@font-face`
/// of each font in `fonts` that the settings use (a font file is served as
/// `lectern://fonts/<file>`); with it, the [`PageAttrs`] for the root of the
/// page. `dark` is whether the system is dark, which the `System` background
/// follows. Written by TAR-093.
///
/// A font file that is gone ([`FontStatus::Missing`]) has no `@font-face` and
/// the page shows Literata in its place, as the design says; the setting stays.
/// A custom family that is not a file of `fonts` is an installed one, by name,
/// followed by Literata for the day it is gone. It never fails: the `Result` is
/// the contract's.
pub fn stylesheet(
    settings: &ReaderSettings,
    fonts: &[FontEntry],
    dark: bool,
) -> Result<Styles, ReaderError> {
    let attrs = attributes(settings, dark);
    let mut css = font_faces(settings, fonts);
    css.push_str(":root {\n");
    for (name, value) in declarations(settings, fonts, attrs.theme) {
        let _ = writeln!(css, "  {name}: {value};");
    }
    css.push_str("}\n");
    Ok(Styles { css, attrs })
}

/// What the page puts on its root, and the numbers of its paginator.
fn attributes(settings: &ReaderSettings, dark: bool) -> PageAttrs {
    let theme = match settings.background {
        Background::Dark | Background::Black => Theme::Dark,
        // The system's background is dark when the app's style is.
        Background::System if dark => Theme::Dark,
        Background::Light | Background::Sepia | Background::System => Theme::Light,
    };
    PageAttrs {
        layout: settings.layout,
        background: settings.background,
        theme,
        // Paragraph Spacing 0 is Indent.
        indent: settings.paragraph_spacing.get() <= ParagraphSpacing::lowest(),
        margin: whole(settings.margins.get()),
        column_width: whole(settings.column_width.get()),
    }
}

/// A number of a setting that is whole and positive, as the page takes it.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the settings that call it are whole numbers from 12 to 90, by their types"
)]
fn whole(value: f64) -> u16 {
    value.round().clamp(0.0, f64::from(u16::MAX)) as u16
}

/// One `@font-face` for each face of each font that is used: first those of
/// the seven that ship, then the imported files, each font once.
fn font_faces(settings: &ReaderSettings, fonts: &[FontEntry]) -> String {
    let mut sheet = String::new();
    for font in shipped_in_use(settings) {
        for face in font.faces() {
            let Some(file) = FontFile::new(&face.file) else {
                tracing::warn!("a face of the catalog has a name that is not served: skipped");
                continue;
            };
            let weight = descriptor(face.weight.as_deref(), "400", |c| {
                c.is_ascii_digit() || c == ' '
            });
            let style = descriptor(face.style.as_deref(), "normal", |c| c.is_ascii_lowercase());
            sheet.push_str(&face_css(&font.name, &file, &weight, &style));
        }
    }
    let mut used: Vec<(&FontFamily, &FontFile, bool)> = Vec::new();
    let families = [
        custom_family(&settings.text_font),
        settings.heading_font.as_ref().and_then(custom_family),
        settings.code_font.as_ref(),
    ];
    for family in families.into_iter().flatten() {
        if let Some((file, variable)) = present(family, fonts) {
            if !used.iter().any(|(seen, ..)| *seen == family) {
                used.push((family, file, variable));
            }
        }
    }
    for (family, file, variable) in used {
        // A variable file gives every weight; a static one only its own, which
        // is declared as 400 so that WebKit thickens it for bold by itself.
        let weight = if variable { "100 900" } else { "400" };
        sheet.push_str(&face_css(family.as_str(), file, weight, "normal"));
    }
    sheet
}

/// The fonts of the seven that the page needs, each once: the one of the text and
/// the one of the headings, and Literata when either is a custom font, since it
/// is the one in reserve (a font that is gone shows it, and so does a character
/// that the custom font lacks).
fn shipped_in_use(settings: &ReaderSettings) -> Vec<&'static CatalogFont> {
    let chosen = [Some(&settings.text_font), settings.heading_font.as_ref()];
    let mut used: Vec<&CatalogFont> = Vec::new();
    for choice in chosen.into_iter().flatten() {
        let font = match choice {
            TextFont::Custom(_) => catalog().font_for(&TextFont::Literata),
            _ => catalog().font_for(choice),
        };
        if let Some(font) = font {
            if !used.iter().any(|seen| seen.id == font.id) {
                used.push(font);
            }
        }
    }
    used
}

/// A descriptor of a face (`font-weight`, `font-style`) from the catalog: `value`
/// when it is made of the characters that `allowed` says, else `fallback`.
fn descriptor(value: Option<&str>, fallback: &str, allowed: impl Fn(char) -> bool) -> String {
    match value {
        Some(text) if !text.is_empty() && text.chars().all(allowed) => text.to_owned(),
        _ => fallback.to_owned(),
    }
}

/// The properties of the `:root` rule, in the order of `VARIABLES.md`, without
/// the one that the page measures.
fn declarations(
    settings: &ReaderSettings,
    fonts: &[FontEntry],
    theme: Theme,
) -> Vec<(&'static str, String)> {
    let text = font_stack(&settings.text_font, fonts);
    let heading = settings.heading_font.as_ref().map_or_else(
        || HEADING_FOLLOWS_TEXT.to_owned(),
        |font| font_stack(font, fonts),
    );
    let code = settings
        .code_font
        .as_ref()
        .map_or_else(|| MONOSPACE.to_owned(), |family| code_stack(family, fonts));
    // In WebKit `pretty` cancels the hyphenation and, justified, opens gaps.
    let wrap = if settings.justify || settings.hyphenate {
        "wrap"
    } else {
        "pretty"
    };
    vec![
        (css::FONT_FAMILY, text),
        (css::HEADING_FONT_FAMILY, heading),
        (css::CODE_FONT_FAMILY, code),
        (css::FONT_SIZE, format!("{}px", number(settings.size.px()))),
        (css::LINE_HEIGHT, number(settings.line_height.get())),
        (
            css::PARAGRAPH_SPACING,
            number(settings.paragraph_spacing.get()),
        ),
        // A share of a space, which is about a quarter of an em.
        (
            css::WORD_SPACING,
            format!("{}em", number(settings.word_spacing.get() / 100.0 * 0.25)),
        ),
        // A share of an em.
        (
            css::LETTER_SPACING,
            format!("{}em", number(settings.letter_spacing.get() / 100.0)),
        ),
        (css::COLUMN_WIDTH, number(settings.column_width.get())),
        (css::MARGIN, format!("{}px", number(settings.margins.get()))),
        (
            css::TEXT_ALIGN,
            (if settings.justify { "justify" } else { "start" }).to_owned(),
        ),
        (
            css::HYPHENS,
            (if settings.hyphenate { "auto" } else { "manual" }).to_owned(),
        ),
        (css::WRAP, wrap.to_owned()),
        (
            css::WEIGHT,
            (if theme == Theme::Dark {
                WEIGHT_DARK
            } else {
                WEIGHT
            })
            .to_owned(),
        ),
    ]
}

/// A number as short as it can be written: `1.6`, `24`, `0.0125`, never
/// `1.6000000000000001` and never `-0`.
fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" || text.is_empty() {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

/// The custom family that a font names, if it is one.
fn custom_family(font: &TextFont) -> Option<&FontFamily> {
    match font {
        TextFont::Custom(family) => Some(family),
        _ => None,
    }
}

/// The file of an imported font of that family, when it is there, and whether
/// it is a variable font.
fn present<'a>(family: &FontFamily, fonts: &'a [FontEntry]) -> Option<(&'a FontFile, bool)> {
    fonts.iter().find_map(|entry| match &entry.source {
        FontSource::File {
            file,
            variable,
            status: FontStatus::Present,
            ..
        } if entry.family == *family => Some((file, *variable)),
        _ => None,
    })
}

/// Whether an imported font has this family and its file is gone, and no other
/// of that family is there.
fn gone(family: &FontFamily, fonts: &[FontEntry]) -> bool {
    present(family, fonts).is_none()
        && fonts
            .iter()
            .any(|entry| entry.family == *family && matches!(entry.source, FontSource::File { .. }))
}

/// The `font-family` list of a font of the text or of the headings.
fn font_stack(font: &TextFont, fonts: &[FontEntry]) -> String {
    match font {
        TextFont::Literata => LITERATA.to_owned(),
        TextFont::SourceSerif => SOURCE_SERIF.to_owned(),
        TextFont::Newsreader => NEWSREADER.to_owned(),
        TextFont::Charis => CHARIS.to_owned(),
        TextFont::Atkinson => ATKINSON.to_owned(),
        TextFont::Lexend => LEXEND.to_owned(),
        TextFont::Inter => INTER.to_owned(),
        TextFont::System => SYSTEM.to_owned(),
        // An imported font that is gone shows Literata; an installed one that
        // is gone does too, as the list falls to its next family.
        TextFont::Custom(family) if gone(family, fonts) => LITERATA.to_owned(),
        TextFont::Custom(family) => format!("{}, {LITERATA}", quoted(family.as_str())),
    }
}

/// The `font-family` list of the code font.
fn code_stack(family: &FontFamily, fonts: &[FontEntry]) -> String {
    if gone(family, fonts) {
        MONOSPACE.to_owned()
    } else {
        format!("{}, {MONOSPACE}", quoted(family.as_str()))
    }
}

/// The `@font-face` of a file, with the address that [`Route::address`] gives
/// it and no other. `weight` and `style` are the descriptors: an imported
/// variable font is declared as the range `100 900` (a face declared at 400
/// alone would keep the weight of the text from following the axis, 370 on a
/// dark page), a static one as `400` (WebKit makes the bold of it), and one of
/// the seven as its catalog says.
fn face_css(family: &str, file: &FontFile, weight: &str, style: &str) -> String {
    let format = match file.format() {
        FontFormat::Ttf => "truetype",
        FontFormat::Otf => "opentype",
        FontFormat::Woff2 => "woff2",
    };
    let Ok(route) = Route::Font(file.clone()).address() else {
        return String::new();
    };
    format!(
        "@font-face {{\n  font-family: {};\n  src: url({}) format(\"{format}\");\n  font-weight: {weight};\n  font-style: {style};\n  font-display: swap;\n}}\n",
        quoted(family),
        quoted(&route),
    )
}

/// `text` as a CSS string, quotes included: the one way that anything that did
/// not come from this file reaches the sheet. A quote and a backslash are
/// escaped; so is what could end a string or a `<style>` in another reader of
/// the same text (`<` and `>`), every control character, and the two separators
/// of Unicode, as `\HEX ` (the space ends the escape). Whatever the text is, the
/// string it makes ends where this function says.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() || matches!(c, '<' | '>' | '\u{2028}' | '\u{2029}') => {
                let _ = write!(out, "\\{:x} ", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
#[expect(
    clippy::field_reassign_with_default,
    reason = "a test names the one setting it changes, on the defaults"
)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use super::*;
    use crate::reader::protocol::MAX_CSS_CHARS;
    use crate::reader::settings::{
        ColumnWidth, LetterSpacing, LineHeight, Margins, ParagraphSpacing, TextSize, WordSpacing,
    };

    /// What the `:root` rule of a sheet declares, by property.
    fn root(sheet: &str) -> BTreeMap<String, String> {
        let start = sheet.find(":root {\n").expect("a :root rule") + ":root {\n".len();
        let end = start + sheet[start..].find("\n}\n").expect("the end of the rule");
        sheet[start..end]
            .lines()
            .map(|line| {
                let (name, value) = line
                    .trim()
                    .strip_suffix(';')
                    .and_then(|line| line.split_once(": "))
                    .expect("a declaration");
                (name.to_owned(), value.to_owned())
            })
            .collect()
    }

    fn sheet(settings: &ReaderSettings) -> String {
        stylesheet(settings, &[], false).expect("a sheet").css
    }

    fn defaults() -> BTreeMap<String, String> {
        root(&sheet(&ReaderSettings::default()))
    }

    /// What differs from the defaults when `change` is made to them: the
    /// properties that are not what they were, with their new value.
    fn changed(change: impl FnOnce(&mut ReaderSettings)) -> BTreeMap<String, String> {
        let mut settings = ReaderSettings::default();
        change(&mut settings);
        let before = defaults();
        root(&sheet(&settings))
            .into_iter()
            .filter(|(name, value)| before.get(name) != Some(value))
            .collect()
    }

    fn only(name: &str, value: &str) -> BTreeMap<String, String> {
        BTreeMap::from([(name.to_owned(), value.to_owned())])
    }

    fn pairs(rows: &[(&str, &str)]) -> BTreeMap<String, String> {
        rows.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// The sheet without the faces of the seven fonts that ship, so that what is
    /// left is what the person imported.
    fn imported(css: &str) -> String {
        let mut left = String::new();
        for block in css.split_inclusive("}\n") {
            let shipped = catalog()
                .fonts
                .iter()
                .any(|font| block.contains(&format!("font-family: \"{}\";", font.name)));
            if !shipped {
                left.push_str(block);
            }
        }
        left
    }

    fn family(name: &str) -> FontFamily {
        FontFamily::new(name).expect("a family")
    }

    fn entry(name: &str, file: &str, status: FontStatus) -> FontEntry {
        FontEntry {
            family: family(name),
            source: FontSource::File {
                file: FontFile::new(file).expect("a file name"),
                path: PathBuf::from(file),
                variable: true,
                status,
            },
        }
    }

    fn static_entry(name: &str, file: &str) -> FontEntry {
        let mut font = entry(name, file, FontStatus::Present);
        if let FontSource::File { variable, .. } = &mut font.source {
            *variable = false;
        }
        font
    }

    /// The sheet with every quoted string taken out, so that two sheets that
    /// differ only in the text of a name are the same. A string that does not
    /// end where it should makes this panic, and the two sheets differ.
    fn without_strings(sheet: &str) -> String {
        let mut out = String::new();
        let mut chars = sheet.chars();
        while let Some(c) = chars.next() {
            if c != '"' {
                out.push(c);
                continue;
            }
            out.push_str("\"\"");
            loop {
                match chars.next().expect("a string that ends") {
                    '\\' => {
                        chars.next().expect("a character after the backslash");
                    }
                    '"' => break,
                    '\n' => panic!("a newline inside a string"),
                    _ => {}
                }
            }
        }
        out
    }

    // --- The default sheet -------------------------------------------------------

    #[test]
    fn the_default_sheet_is_the_one_of_the_design() {
        let expected = pairs(&[
            (
                "--reader-font-family",
                r#""Literata", "Noto Serif", Georgia, serif"#,
            ),
            ("--reader-heading-font-family", "var(--reader-font-family)"),
            ("--reader-code-font-family", "monospace"),
            ("--reader-font-size", "18px"),
            ("--reader-line-height", "1.6"),
            ("--reader-paragraph-spacing", "1"),
            ("--reader-word-spacing", "0em"),
            ("--reader-letter-spacing", "0em"),
            ("--reader-column-width", "65"),
            ("--reader-margin", "24px"),
            ("--reader-text-align", "start"),
            ("--reader-hyphens", "auto"),
            ("--reader-wrap", "wrap"),
            ("--reader-weight", "400"),
        ]);
        assert_eq!(defaults(), expected);
    }

    #[test]
    fn the_sheet_writes_every_property_of_the_contract_but_the_one_the_page_measures() {
        let written: Vec<String> = defaults().into_keys().collect();
        for name in css::ALL {
            assert_eq!(
                written.iter().any(|written| written == name),
                name != css::MEASURE,
                "{name}"
            );
        }
        assert_eq!(written.len(), css::ALL.len() - 1);
    }

    #[test]
    fn the_default_sheet_has_the_faces_of_literata_and_no_media_rule() {
        let sheet = sheet(&ReaderSettings::default());
        assert_eq!(sheet.matches("@font-face").count(), 2);
        assert!(!sheet.contains("@media"));
        assert!(imported(&sheet).starts_with(":root {\n"));
        assert!(sheet.ends_with("}\n"));
    }

    #[test]
    fn a_sheet_is_the_same_every_time_for_the_same_settings() {
        let mut settings = ReaderSettings::default();
        settings.text_font = TextFont::Custom(family("Vollkorn"));
        let fonts = [entry("Vollkorn", "a.ttf", FontStatus::Present)];
        assert_eq!(
            stylesheet(&settings, &fonts, false),
            stylesheet(&settings, &fonts, false)
        );
    }

    // --- One row of the table, one test --------------------------------------------

    #[test]
    fn size_changes_the_font_size_alone() {
        for (percent, px) in [
            (70, "12.6px"),
            (80, "14.4px"),
            (90, "16.2px"),
            (110, "19.8px"),
            (120, "21.6px"),
            (135, "24.3px"),
            (150, "27px"),
            (175, "31.5px"),
            (200, "36px"),
        ] {
            let size = TextSize::new(percent).expect("a size");
            assert_eq!(
                changed(|settings| settings.size = size),
                only("--reader-font-size", px),
                "{percent}"
            );
        }
        assert!(changed(|settings| settings.size = TextSize::new(100).unwrap()).is_empty());
    }

    #[test]
    fn line_height_changes_the_line_height_alone() {
        for (value, text) in [(1.2, "1.2"), (1.5, "1.5"), (1.7, "1.7"), (2.2, "2.2")] {
            let height = LineHeight::new(value).expect("a height");
            assert_eq!(
                changed(|settings| settings.line_height = height),
                only("--reader-line-height", text),
                "{value}"
            );
        }
    }

    #[test]
    fn paragraph_spacing_changes_the_paragraph_spacing_alone() {
        for (value, text) in [(0.0, "0"), (0.25, "0.25"), (0.75, "0.75"), (2.0, "2")] {
            let spacing = ParagraphSpacing::new(value).expect("a spacing");
            assert_eq!(
                changed(|settings| settings.paragraph_spacing = spacing),
                only("--reader-paragraph-spacing", text),
                "{value}"
            );
        }
    }

    #[test]
    fn word_spacing_is_a_share_of_a_quarter_of_an_em() {
        for (value, text) in [
            (-10, "-0.025em"),
            (5, "0.0125em"),
            (25, "0.0625em"),
            (50, "0.125em"),
        ] {
            let spacing = WordSpacing::new(f64::from(value)).expect("a spacing");
            assert_eq!(
                changed(|settings| settings.word_spacing = spacing),
                only("--reader-word-spacing", text),
                "{value}"
            );
        }
    }

    #[test]
    fn letter_spacing_is_a_share_of_an_em() {
        for (value, text) in [(-2, "-0.02em"), (1, "0.01em"), (10, "0.1em")] {
            let spacing = LetterSpacing::new(f64::from(value)).expect("a spacing");
            assert_eq!(
                changed(|settings| settings.letter_spacing = spacing),
                only("--reader-letter-spacing", text),
                "{value}"
            );
        }
    }

    #[test]
    fn column_width_stays_in_characters() {
        for value in [45, 50, 90] {
            let width = ColumnWidth::new(f64::from(value)).expect("a width");
            assert_eq!(
                changed(|settings| settings.column_width = width),
                only("--reader-column-width", &value.to_string()),
                "{value}"
            );
        }
        assert!(!sheet(&ReaderSettings::default()).contains("--reader-measure"));
    }

    #[test]
    fn margins_change_the_margin_alone() {
        for value in [12, 36, 72] {
            let margins = Margins::new(f64::from(value)).expect("margins");
            assert_eq!(
                changed(|settings| settings.margins = margins),
                only("--reader-margin", &format!("{value}px")),
                "{value}"
            );
        }
    }

    #[test]
    fn justify_changes_the_alignment_and_nothing_else_when_the_text_wraps_anyway() {
        // Hyphenate is on, so the wrap is `wrap` with or without Justify.
        assert_eq!(
            changed(|settings| settings.justify = true),
            only("--reader-text-align", "justify")
        );
    }

    #[test]
    fn hyphenate_changes_the_hyphens_and_nothing_else_when_the_text_wraps_anyway() {
        // Justify is on, so the wrap is `wrap` with or without hyphenation.
        let mut settings = ReaderSettings::default();
        settings.justify = true;
        let before = root(&sheet(&settings));
        settings.hyphenate = false;
        let after = root(&sheet(&settings));
        let differ: Vec<_> = after
            .iter()
            .filter(|(name, value)| before.get(*name) != Some(*value))
            .collect();
        assert_eq!(
            differ,
            [(&"--reader-hyphens".to_owned(), &"manual".to_owned())]
        );
    }

    #[test]
    fn the_wrap_is_pretty_only_with_justify_and_hyphenate_both_off() {
        for (justify, hyphenate, wrap) in [
            (false, true, "wrap"),
            (true, true, "wrap"),
            (true, false, "wrap"),
            (false, false, "pretty"),
        ] {
            let mut settings = ReaderSettings::default();
            settings.justify = justify;
            settings.hyphenate = hyphenate;
            assert_eq!(
                root(&sheet(&settings))["--reader-wrap"],
                wrap,
                "justify {justify}, hyphenate {hyphenate}"
            );
        }
    }

    #[test]
    fn the_layout_changes_nothing_in_the_sheet() {
        let base = sheet(&ReaderSettings::default());
        for layout in Layout::ALL {
            let mut settings = ReaderSettings::default();
            settings.layout = layout;
            assert_eq!(sheet(&settings), base, "{layout:?}");
        }
    }

    #[test]
    fn the_weight_is_370_on_a_dark_page_and_400_on_a_light_one() {
        for (background, dark, weight) in [
            (Background::System, false, "400"),
            (Background::System, true, "370"),
            (Background::Light, false, "400"),
            (Background::Light, true, "400"),
            (Background::Sepia, false, "400"),
            (Background::Sepia, true, "400"),
            (Background::Dark, false, "370"),
            (Background::Dark, true, "370"),
            (Background::Black, false, "370"),
            (Background::Black, true, "370"),
        ] {
            let mut settings = ReaderSettings::default();
            settings.background = background;
            let rule = root(&stylesheet(&settings, &[], dark).unwrap().css);
            assert_eq!(rule["--reader-weight"], weight, "{background:?} {dark}");
            // The background and the style change the weight and nothing else.
            let mut others = rule.clone();
            others.insert("--reader-weight".to_owned(), "400".to_owned());
            assert_eq!(others, defaults(), "{background:?} {dark}");
        }
    }

    #[test]
    fn the_other_settings_are_no_style() {
        // The engine of the search has no property.
        let mut settings = ReaderSettings::default();
        settings.search_engine = crate::reader::engine::SearchEngine::Google;
        assert_eq!(sheet(&settings), sheet(&ReaderSettings::default()));
    }

    // --- The fonts -------------------------------------------------------------------

    #[test]
    fn each_font_that_ships_has_its_stack() {
        for (font, stack) in [
            (
                TextFont::SourceSerif,
                r#""Source Serif 4", "Source Serif Pro", "Noto Serif", Georgia, serif"#,
            ),
            (
                TextFont::Newsreader,
                r#""Newsreader", "Noto Serif", Georgia, serif"#,
            ),
            (
                TextFont::Charis,
                r#""Charis", "Charis SIL", "Noto Serif", Georgia, serif"#,
            ),
            (
                TextFont::Atkinson,
                r#""Atkinson Hyperlegible Next", "Atkinson Hyperlegible", "Adwaita Sans", sans-serif"#,
            ),
            (TextFont::Lexend, r#""Lexend", "Adwaita Sans", sans-serif"#),
            (
                TextFont::Inter,
                r#""Inter", "Inter Variable", "Adwaita Sans", sans-serif"#,
            ),
            (TextFont::System, "sans-serif"),
        ] {
            assert_eq!(
                changed(|settings| settings.text_font = font.clone()),
                only("--reader-font-family", stack),
                "{font:?}"
            );
        }
        // Literata is the default: no change.
        assert!(changed(|settings| settings.text_font = TextFont::Literata).is_empty());
    }

    #[test]
    fn the_heading_follows_the_text_or_has_its_own_font() {
        let mut settings = ReaderSettings::default();
        settings.text_font = TextFont::Inter;
        let rule = root(&sheet(&settings));
        assert_eq!(
            rule["--reader-heading-font-family"],
            "var(--reader-font-family)"
        );

        settings.heading_font = Some(TextFont::Charis);
        let rule = root(&sheet(&settings));
        assert!(rule["--reader-heading-font-family"].starts_with("\"Charis\""));
        assert!(rule["--reader-font-family"].starts_with("\"Inter\""));
    }

    #[test]
    fn the_code_font_is_the_monospace_or_a_family_before_it() {
        assert!(defaults()["--reader-code-font-family"].ends_with("monospace"));
        let differ = changed(|settings| settings.code_font = Some(family("Fira Code")));
        assert_eq!(
            differ,
            only("--reader-code-font-family", r#""Fira Code", monospace"#)
        );
    }

    #[test]
    fn an_installed_family_is_a_name_followed_by_literata() {
        let differ = changed(|settings| {
            settings.text_font = TextFont::Custom(family("Vollkorn"));
        });
        assert_eq!(
            differ,
            only(
                "--reader-font-family",
                r#""Vollkorn", "Literata", "Noto Serif", Georgia, serif"#
            )
        );
    }

    #[test]
    fn an_imported_font_has_a_font_face_that_points_to_its_file() {
        let mut settings = ReaderSettings::default();
        settings.text_font = TextFont::Custom(family("Vollkorn"));
        let fonts = [entry("Vollkorn", "0a1b2c.woff2", FontStatus::Present)];
        let sheet = stylesheet(&settings, &fonts, false).unwrap().css;
        assert_eq!(
            imported(&sheet).split(":root").next().unwrap(),
            "@font-face {\n  font-family: \"Vollkorn\";\n  src: url(\"lectern://fonts/0a1b2c.woff2\") format(\"woff2\");\n  font-weight: 100 900;\n  font-style: normal;\n  font-display: swap;\n}\n"
        );
    }

    /// The faces of the sheet, as (family, file, weight, style).
    fn faces_of(css: &str) -> Vec<(String, String, String, String)> {
        let field = |block: &str, name: &str| {
            let at = block.find(&format!("  {name}: ")).expect("a descriptor") + name.len() + 4;
            block[at..block[at..].find(";\n").unwrap() + at].to_owned()
        };
        css.split("@font-face {\n")
            .skip(1)
            .map(|block| {
                let src = field(block, "src");
                let file = src
                    .strip_prefix("url(\"lectern://fonts/")
                    .and_then(|rest| rest.split_once('"'))
                    .expect("the address of a font")
                    .0
                    .to_owned();
                (
                    field(block, "font-family").trim_matches('"').to_owned(),
                    file,
                    field(block, "font-weight"),
                    field(block, "font-style"),
                )
            })
            .collect()
    }

    #[test]
    fn each_of_the_seven_has_a_face_for_each_file_of_the_catalog() {
        assert_eq!(catalog().fonts.len(), 7);
        for font in &catalog().fonts {
            let choice = match font.id.as_str() {
                "literata" => TextFont::Literata,
                "source-serif" => TextFont::SourceSerif,
                "newsreader" => TextFont::Newsreader,
                "charis" => TextFont::Charis,
                "atkinson" => TextFont::Atkinson,
                "lexend" => TextFont::Lexend,
                _ => TextFont::Inter,
            };
            let css = sheet(&ReaderSettings {
                text_font: choice,
                ..ReaderSettings::default()
            });
            let expected: Vec<_> = font
                .faces()
                .map(|face| {
                    (
                        font.name.clone(),
                        face.file.clone(),
                        face.weight.clone().expect("a weight"),
                        face.style.clone().expect("a style"),
                    )
                })
                .collect();
            assert!(!expected.is_empty(), "{}", font.id);
            assert_eq!(faces_of(&css), expected, "{}", font.id);
            // The family of the faces is the first of the stack.
            assert!(
                root(&css)["--reader-font-family"].starts_with(&format!("\"{}\"", font.name)),
                "{}",
                font.id
            );
        }
    }

    #[test]
    fn lexend_has_no_italic_and_nothing_forbids_the_page_to_slant_it() {
        let css = sheet(&ReaderSettings {
            text_font: TextFont::Lexend,
            ..ReaderSettings::default()
        });
        // One upright face, with its range of weights: the italic of the text is
        // drawn by the page (`font-synthesis` is on by default).
        assert_eq!(
            faces_of(&css),
            [(
                "Lexend".to_owned(),
                "Lexend-VF.ttf".to_owned(),
                "100 900".to_owned(),
                "normal".to_owned()
            )]
        );
        assert!(root(&css)["--reader-font-family"].starts_with("\"Lexend\""));
        // No sheet of the reader turns the synthesis off, for this font or any.
        assert!(!css.contains("font-synthesis"));
        for sheet in [
            include_str!("../../../../reader/css/typography.css"),
            include_str!("../../../../reader/css/content.css"),
            include_str!("../../../../reader/css/shell.css"),
            include_str!("../../../../reader/css/themes.css"),
        ] {
            assert!(!sheet.contains("font-synthesis"));
        }
        // A font that has a true italic has the face for it.
        for font in &catalog().fonts {
            let italics = font
                .faces()
                .filter(|face| face.style.as_deref() == Some("italic"));
            assert_eq!(italics.count() > 0, font.id != "lexend", "{}", font.id);
        }
    }

    #[test]
    fn the_faces_are_the_text_font_and_the_heading_font_each_once() {
        let css = sheet(&ReaderSettings {
            text_font: TextFont::Charis,
            heading_font: Some(TextFont::Inter),
            ..ReaderSettings::default()
        });
        let found = faces_of(&css);
        let names: Vec<_> = found.iter().map(|face| face.0.as_str()).collect();
        assert_eq!(
            names,
            ["Charis", "Charis", "Charis", "Charis", "Charis", "Inter", "Inter"]
        );
        // Literata is not needed: nothing falls to it.
        assert!(!css.contains("Literata-VF"));
        // The same font for both is written once.
        let css = sheet(&ReaderSettings {
            text_font: TextFont::Inter,
            heading_font: Some(TextFont::Inter),
            ..ReaderSettings::default()
        });
        assert_eq!(faces_of(&css).len(), 2);
        // The heading that follows the text adds none.
        let css = sheet(&ReaderSettings {
            text_font: TextFont::Inter,
            ..ReaderSettings::default()
        });
        assert_eq!(faces_of(&css).len(), 2);
    }

    #[test]
    fn literata_is_written_too_when_a_font_of_the_person_is_in_use() {
        let literata = faces_of(&sheet(&ReaderSettings::default()));
        assert_eq!(literata.len(), 2);
        for settings in [
            ReaderSettings {
                text_font: TextFont::Custom(family("Vollkorn")),
                ..ReaderSettings::default()
            },
            ReaderSettings {
                text_font: TextFont::Inter,
                heading_font: Some(TextFont::Custom(family("Vollkorn"))),
                ..ReaderSettings::default()
            },
        ] {
            let found = faces_of(&sheet(&settings));
            assert!(
                literata.iter().all(|face| found.contains(face)),
                "{settings:?}"
            );
        }
        // The system's font and the code font need none of the seven.
        let css = sheet(&ReaderSettings {
            text_font: TextFont::System,
            code_font: Some(family("Fira Code")),
            ..ReaderSettings::default()
        });
        assert!(faces_of(&css).is_empty());
    }

    #[test]
    fn a_font_that_is_gone_falls_to_literata_and_its_faces_are_there() {
        let settings = ReaderSettings {
            text_font: TextFont::Custom(family("Vollkorn")),
            ..ReaderSettings::default()
        };
        let fonts = [entry("Vollkorn", "a.ttf", FontStatus::Missing)];
        let css = stylesheet(&settings, &fonts, false).unwrap().css;
        assert_eq!(faces_of(&css).len(), 2);
        assert!(faces_of(&css).iter().all(|face| face.0 == "Literata"));
    }

    #[test]
    fn a_static_font_is_declared_at_400_and_a_variable_one_over_the_range() {
        let settings = ReaderSettings {
            text_font: TextFont::Custom(family("Vollkorn")),
            code_font: Some(family("Fira Code")),
            ..ReaderSettings::default()
        };
        let fonts = [
            static_entry("Vollkorn", "a.ttf"),
            entry("Fira Code", "b.ttf", FontStatus::Present),
        ];
        let css = stylesheet(&settings, &fonts, false).unwrap().css;
        let found = faces_of(&imported(&css));
        assert_eq!(
            found,
            [
                (
                    "Vollkorn".into(),
                    "a.ttf".into(),
                    "400".into(),
                    "normal".into()
                ),
                (
                    "Fira Code".into(),
                    "b.ttf".into(),
                    "100 900".into(),
                    "normal".into()
                ),
            ]
        );
    }

    #[test]
    fn a_font_face_is_written_once_for_a_family_that_three_settings_use() {
        let mut settings = ReaderSettings::default();
        settings.text_font = TextFont::Custom(family("Vollkorn"));
        settings.heading_font = Some(TextFont::Custom(family("Vollkorn")));
        settings.code_font = Some(family("Vollkorn"));
        let fonts = [entry("Vollkorn", "a.ttf", FontStatus::Present)];
        let sheet = stylesheet(&settings, &fonts, false).unwrap().css;
        assert_eq!(imported(&sheet).matches("@font-face").count(), 1);
    }

    #[test]
    fn a_font_that_no_setting_uses_has_no_font_face() {
        let fonts = [entry("Vollkorn", "a.ttf", FontStatus::Present)];
        let sheet = stylesheet(&ReaderSettings::default(), &fonts, false)
            .unwrap()
            .css;
        assert!(!imported(&sheet).contains("@font-face"));
        assert!(!sheet.contains("Vollkorn"));
    }

    #[test]
    fn each_font_that_is_used_has_its_own_font_face() {
        let mut settings = ReaderSettings::default();
        settings.text_font = TextFont::Custom(family("Vollkorn"));
        settings.heading_font = Some(TextFont::Custom(family("Lora")));
        settings.code_font = Some(family("Fira Code"));
        let fonts = [
            entry("Fira Code", "c.ttf", FontStatus::Present),
            entry("Lora", "b.otf", FontStatus::Present),
            entry("Vollkorn", "a.woff2", FontStatus::Present),
        ];
        let sheet = stylesheet(&settings, &fonts, false).unwrap().css;
        assert_eq!(imported(&sheet).matches("@font-face").count(), 3);
        for file in ["a.woff2", "b.otf", "c.ttf"] {
            assert!(sheet.contains(&format!("lectern://fonts/{file}")), "{file}");
        }
    }

    #[test]
    fn an_imported_font_whose_file_is_gone_shows_literata_and_keeps_no_font_face() {
        let mut settings = ReaderSettings::default();
        settings.text_font = TextFont::Custom(family("Vollkorn"));
        settings.heading_font = Some(TextFont::Custom(family("Vollkorn")));
        settings.code_font = Some(family("Vollkorn"));
        let fonts = [entry("Vollkorn", "a.ttf", FontStatus::Missing)];
        let sheet = stylesheet(&settings, &fonts, false).unwrap().css;
        assert!(!imported(&sheet).contains("@font-face"));
        assert!(!sheet.contains("Vollkorn"));
        let rule = root(&sheet);
        assert_eq!(
            rule["--reader-font-family"],
            r#""Literata", "Noto Serif", Georgia, serif"#
        );
        assert_eq!(
            rule["--reader-heading-font-family"],
            rule["--reader-font-family"]
        );
        assert_eq!(rule["--reader-code-font-family"], "monospace");
        // The setting itself is not touched, so the font comes back with its file.
        fonts_back(&settings);
    }

    fn fonts_back(settings: &ReaderSettings) {
        let fonts = [entry("Vollkorn", "a.ttf", FontStatus::Present)];
        let sheet = stylesheet(settings, &fonts, false).unwrap().css;
        assert_eq!(imported(&sheet).matches("@font-face").count(), 1);
        assert!(root(&sheet)["--reader-font-family"].starts_with("\"Vollkorn\""));
    }

    #[test]
    fn a_family_with_a_file_that_is_there_and_one_that_is_gone_uses_the_one_that_is_there() {
        let mut settings = ReaderSettings::default();
        settings.text_font = TextFont::Custom(family("Vollkorn"));
        let fonts = [
            entry("Vollkorn", "old.ttf", FontStatus::Missing),
            entry("Vollkorn", "new.ttf", FontStatus::Present),
        ];
        let sheet = stylesheet(&settings, &fonts, false).unwrap().css;
        assert!(sheet.contains("lectern://fonts/new.ttf"));
        assert!(!sheet.contains("old.ttf"));
    }

    // --- What a name can do to the sheet -----------------------------------------------

    const HOSTILE: [&str; 12] = [
        r#"Evil"; } body { display: none } /*"#,
        r#"Evil" } @import url(https://example.org/x.css); .a { "#,
        r"Evil\",
        r#"Evil\"; } :root { --reader-font-size: 1px } /*"#,
        "</style><script>alert(1)</script>",
        r#"Evil"), url("https://example.org/x"#,
        "Evil\u{2028}; } body { color: red }",
        "Evil\u{7f}\u{85}",
        r"\22 ; } * { display: none } /* \",
        "Evil/*",
        "Evil\\\\\"\\\"",
        "{ } ; @font-face { src: url(x) } \"",
    ];

    #[test]
    fn a_hostile_family_name_stays_inside_its_string() {
        let benign = {
            let mut settings = ReaderSettings::default();
            settings.text_font = TextFont::Custom(family("Benign"));
            settings.heading_font = Some(TextFont::Custom(family("Benign")));
            settings.code_font = Some(family("Benign"));
            let fonts = [entry("Benign", "a.ttf", FontStatus::Present)];
            without_strings(&stylesheet(&settings, &fonts, false).unwrap().css)
        };
        for name in HOSTILE {
            let Some(hostile) = FontFamily::new(name) else {
                continue;
            };
            let mut settings = ReaderSettings::default();
            settings.text_font = TextFont::Custom(hostile.clone());
            settings.heading_font = Some(TextFont::Custom(hostile.clone()));
            settings.code_font = Some(hostile.clone());
            for fonts in [vec![], vec![entry(name, "a.ttf", FontStatus::Present)]] {
                let sheet = stylesheet(&settings, &fonts, false).unwrap().css;
                // What is outside the strings is what a harmless name makes.
                let outside = without_strings(&sheet);
                if fonts.is_empty() {
                    let own = without_strings(&imported(&sheet));
                    assert!(!own.contains("@font-face"), "{name:?}");
                    assert_eq!(own.matches('{').count(), 1, "{name:?}");
                } else {
                    assert_eq!(outside, benign, "{name:?}");
                }
                assert!(!outside.contains("none"), "{name:?}");
                assert!(!outside.contains("body"), "{name:?}");
                assert!(!outside.contains("import"), "{name:?}");
                assert!(!outside.contains("script"), "{name:?}");
                // And nothing of it is raw inside either: no `<`, no raw control.
                assert!(!sheet.contains('<'), "{name:?}");
                assert!(!sheet.contains('>'), "{name:?}");
                assert!(
                    !sheet.chars().any(|c| c.is_control() && c != '\n'),
                    "{name:?}"
                );
                assert!(!sheet.contains('\u{2028}'), "{name:?}");
                // The rule still says what the settings say.
                assert_eq!(root(&sheet)["--reader-font-size"], "18px", "{name:?}");
            }
        }
    }

    #[test]
    fn a_string_is_escaped_whatever_it_holds() {
        assert_eq!(quoted("Plain Name"), "\"Plain Name\"");
        assert_eq!(quoted("a\"b"), r#""a\"b""#);
        assert_eq!(quoted("a\\b"), r#""a\\b""#);
        assert_eq!(quoted("a\\\"b"), r#""a\\\"b""#);
        assert_eq!(quoted("</style>"), r#""\3c /style\3e ""#);
        assert_eq!(quoted("a\nb"), r#""a\a b""#);
        assert_eq!(quoted("a\rb"), r#""a\d b""#);
        assert_eq!(quoted("a\u{c}b"), r#""a\c b""#);
        assert_eq!(quoted("a\0b"), r#""a\0 b""#);
        assert_eq!(quoted("a\u{2028}b\u{2029}"), r#""a\2028 b\2029 ""#);
        assert_eq!(quoted("a\u{7f}b"), r#""a\7f b""#);
        assert_eq!(quoted("Libertinus Sérif ✓"), "\"Libertinus Sérif ✓\"");
        assert_eq!(quoted(""), "\"\"");
    }

    #[test]
    fn whatever_the_text_is_its_string_ends_where_it_should() {
        // Every character a name could hold, alone and next to a quote.
        for code in 0..0x3000u32 {
            let Some(c) = char::from_u32(code) else {
                continue;
            };
            for text in [format!("{c}"), format!("a{c}\"{c}"), format!("{c}\\")] {
                let string = quoted(&text);
                let outside = without_strings(&format!("{string}x"));
                assert_eq!(outside, "\"\"x", "U+{code:04X}");
            }
        }
    }

    #[test]
    fn numbers_are_short_and_never_negative_zero() {
        for (value, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (1.6, "1.6"),
            (0.1 + 0.2, "0.3"),
            (24.300_000_000_000_004, "24.3"),
            (-0.025, "-0.025"),
            (0.0125, "0.0125"),
            (100.0, "100"),
            (10.0, "10"),
            (-0.000_01, "0"),
        ] {
            assert_eq!(number(value), text, "{value}");
        }
    }

    // --- The sheet of every background and layout, as the page gets it ------------------

    /// A rich set of settings, so that a snapshot shows what each one does.
    fn tuned(background: Background, layout: Layout) -> ReaderSettings {
        let mut settings = ReaderSettings::default();
        settings.background = background;
        settings.layout = layout;
        settings.size = TextSize::new(120).unwrap();
        settings.line_height = LineHeight::new(1.8).unwrap();
        settings.paragraph_spacing = ParagraphSpacing::new(0.5).unwrap();
        settings.word_spacing = WordSpacing::new(10.0).unwrap();
        settings.letter_spacing = LetterSpacing::new(2.0).unwrap();
        settings.column_width = ColumnWidth::new(75.0).unwrap();
        settings.margins = Margins::new(48.0).unwrap();
        settings.justify = true;
        settings.hyphenate = false;
        settings.text_font = TextFont::Custom(family("Vollkorn"));
        settings.heading_font = Some(TextFont::Charis);
        settings.code_font = Some(family("Fira Code"));
        settings
    }

    #[test]
    fn style_the_sheet_of_each_background() {
        let fonts = [
            entry("Vollkorn", "9f2c.woff2", FontStatus::Present),
            entry("Fira Code", "77ab.ttf", FontStatus::Present),
        ];
        for (background, dark) in [
            (Background::System, false),
            (Background::System, true),
            (Background::Light, false),
            (Background::Sepia, false),
            (Background::Dark, false),
            (Background::Black, false),
        ] {
            let styles = stylesheet(&tuned(background, Layout::Scrolled), &fonts, dark).unwrap();
            let name = format!(
                "style_background_{}{}",
                format!("{background:?}").to_lowercase(),
                if dark { "_dark_system" } else { "" }
            );
            insta::assert_snapshot!(name, format!("{:?}\n\n{}", styles.attrs, styles.css));
        }
    }

    #[test]
    fn style_the_sheet_of_each_layout() {
        // The layout is no property of the sheet: the three have one sheet, and
        // differ in the attributes of the page.
        let sheets: Vec<_> = Layout::ALL
            .into_iter()
            .map(|layout| stylesheet(&tuned(Background::Sepia, layout), &[], false).unwrap())
            .collect();
        assert!(sheets.iter().all(|styles| styles.css == sheets[0].css));
        let attrs: Vec<_> = sheets
            .iter()
            .map(|styles| format!("{:?}", styles.attrs))
            .collect();
        insta::assert_snapshot!(
            "style_layouts",
            format!("{}\n\n{}", attrs.join("\n"), sheets[0].css)
        );
    }

    #[test]
    fn style_the_default_sheet() {
        let styles = stylesheet(&ReaderSettings::default(), &[], false).unwrap();
        insta::assert_snapshot!(
            "style_defaults",
            format!("{:?}\n\n{}", styles.attrs, styles.css)
        );
    }

    // --- What goes on the root of the page ----------------------------------------------

    fn attrs(change: impl FnOnce(&mut ReaderSettings), dark: bool) -> PageAttrs {
        let mut settings = ReaderSettings::default();
        change(&mut settings);
        stylesheet(&settings, &[], dark).unwrap().attrs
    }

    #[test]
    fn the_default_attributes_are_the_defaults_of_the_design() {
        assert_eq!(
            attrs(|_| (), false),
            PageAttrs {
                layout: Layout::Scrolled,
                background: Background::System,
                theme: Theme::Light,
                indent: false,
                margin: 24,
                column_width: 65,
            }
        );
    }

    #[test]
    fn the_layout_and_the_background_go_as_they_were_chosen() {
        for layout in Layout::ALL {
            assert_eq!(attrs(|s| s.layout = layout, false).layout, layout);
        }
        for background in Background::ALL {
            assert_eq!(
                attrs(|s| s.background = background, false).background,
                background
            );
        }
    }

    #[test]
    fn the_theme_is_the_one_of_the_background_or_the_systems() {
        for (background, dark, theme) in [
            (Background::System, false, Theme::Light),
            (Background::System, true, Theme::Dark),
            (Background::Light, false, Theme::Light),
            (Background::Light, true, Theme::Light),
            (Background::Sepia, false, Theme::Light),
            (Background::Sepia, true, Theme::Light),
            (Background::Dark, false, Theme::Dark),
            (Background::Dark, true, Theme::Dark),
            (Background::Black, false, Theme::Dark),
            (Background::Black, true, Theme::Dark),
        ] {
            assert_eq!(
                attrs(|s| s.background = background, dark).theme,
                theme,
                "{background:?} {dark}"
            );
        }
    }

    #[test]
    fn the_article_is_indented_only_when_paragraph_spacing_is_0() {
        for (value, indent) in [(0.0, true), (0.25, false), (1.0, false), (2.0, false)] {
            let spacing = ParagraphSpacing::new(value).unwrap();
            assert_eq!(
                attrs(|s| s.paragraph_spacing = spacing, false).indent,
                indent,
                "{value}"
            );
        }
    }

    #[test]
    fn the_paginator_gets_the_margin_and_the_column_as_whole_numbers() {
        for (margin, columns) in [(12, 45), (36, 70), (72, 90)] {
            let found = attrs(
                |s| {
                    s.margins = Margins::new(f64::from(margin)).unwrap();
                    s.column_width = ColumnWidth::new(f64::from(columns)).unwrap();
                },
                false,
            );
            assert_eq!((found.margin, found.column_width), (margin, columns));
        }
    }

    #[test]
    fn the_attributes_say_the_same_thing_as_the_sheet() {
        for margin in [12.0, 24.0, 72.0] {
            let mut settings = ReaderSettings::default();
            settings.margins = Margins::new(margin).unwrap();
            let styles = stylesheet(&settings, &[], false).unwrap();
            assert_eq!(
                root(&styles.css)["--reader-margin"],
                format!("{}px", styles.attrs.margin)
            );
        }
        let mut settings = ReaderSettings::default();
        settings.column_width = ColumnWidth::new(80.0).unwrap();
        let styles = stylesheet(&settings, &[], false).unwrap();
        assert_eq!(
            root(&styles.css)["--reader-column-width"],
            styles.attrs.column_width.to_string()
        );
    }

    #[test]
    fn the_format_hint_follows_the_extension_of_the_file() {
        for (file, hint) in [
            ("a.ttf", "truetype"),
            ("a.otf", "opentype"),
            ("a.woff2", "woff2"),
        ] {
            let face = face_css("A", &FontFile::new(file).unwrap(), "100 900", "normal");
            assert!(
                face.contains(&format!(
                    "url(\"lectern://fonts/{file}\") format(\"{hint}\");"
                )),
                "{file}: {face}"
            );
        }
    }

    #[test]
    fn a_font_that_is_installed_has_no_font_face_and_is_a_name() {
        let mut settings = ReaderSettings::default();
        settings.text_font = TextFont::Custom(family("Vollkorn"));
        let installed = FontEntry {
            family: family("Vollkorn"),
            source: FontSource::Installed,
        };
        let styles = stylesheet(&settings, &[installed], false).unwrap();
        assert!(!imported(&styles.css).contains("@font-face"));
        assert_eq!(
            root(&styles.css)["--reader-font-family"],
            r#""Vollkorn", "Literata", "Noto Serif", Georgia, serif"#
        );
    }

    #[test]
    fn the_worst_case_fits_what_the_protocol_takes() {
        // Two hundred imported fonts with the longest names, every setting at
        // an extreme and the three fonts of the settings among them, with the
        // names that the escape makes longest (each `<` is four characters).
        let longest = "<".repeat(FontFamily::MAX_CHARS);
        let name = |n: usize| format!("{n:0>94}.woff2");
        let mut fonts: Vec<FontEntry> = (0..200)
            .map(|n| FontEntry {
                family: family(&format!("{n:0>3}{}", &longest[3..])),
                source: FontSource::File {
                    file: FontFile::new(&name(n)).expect("a file name"),
                    path: PathBuf::from(name(n)),
                    variable: true,
                    status: FontStatus::Present,
                },
            })
            .collect();
        fonts.push(entry("a", "a.ttf", FontStatus::Present));
        for extreme in [
            (
                ParagraphSpacing::new(2.0).unwrap(),
                WordSpacing::new(50.0).unwrap(),
                LetterSpacing::new(10.0).unwrap(),
                Margins::new(72.0).unwrap(),
                ColumnWidth::new(90.0).unwrap(),
                TextSize::new(200).unwrap(),
                LineHeight::new(2.2).unwrap(),
            ),
            (
                ParagraphSpacing::new(0.0).unwrap(),
                WordSpacing::new(-10.0).unwrap(),
                LetterSpacing::new(-2.0).unwrap(),
                Margins::new(12.0).unwrap(),
                ColumnWidth::new(45.0).unwrap(),
                TextSize::new(70).unwrap(),
                LineHeight::new(1.2).unwrap(),
            ),
        ] {
            let used = |n: usize| family(&format!("{n:0>3}{}", &longest[3..]));
            let settings = ReaderSettings {
                paragraph_spacing: extreme.0,
                word_spacing: extreme.1,
                letter_spacing: extreme.2,
                margins: extreme.3,
                column_width: extreme.4,
                size: extreme.5,
                line_height: extreme.6,
                text_font: TextFont::Custom(used(197)),
                heading_font: Some(TextFont::Custom(used(198))),
                code_font: Some(used(199)),
                background: Background::Black,
                justify: true,
                ..ReaderSettings::default()
            };
            let styles = stylesheet(&settings, &fonts, true).unwrap();
            assert!(
                styles.css.chars().count() <= MAX_CSS_CHARS,
                "{}",
                styles.css.len()
            );
            assert!(styles.attrs.margin <= 200);
            assert!((1..=200).contains(&styles.attrs.column_width));
            // Only the fonts that the settings use have a face: the three
            // imported, and the two of Literata, the font in reserve.
            assert_eq!(imported(&styles.css).matches("@font-face").count(), 3);
            assert_eq!(styles.css.matches("@font-face").count(), 5);
        }
    }
}
