// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The fonts of the reader: the seven that ship, the files the owner imported
//! and the families of the computer that the owner added. Written by TAR-093.
//!
//! What the proof settled (`plans/TAR-085.md`, questions 5 and 6): the app
//! ships upstream TTF files and no WOFF2, since Pango takes only SFNT; an
//! imported WOFF2 works in the page, and GTK shows its name in the UI font; a
//! font the owner chose with `GtkFontDialog` is an installed family, by name,
//! and **only GTK** can say that it is gone (Pango's list of families), while
//! for a file **the core says it**, by the file, as [`FontStatus`].
//!
//! **Where the list is kept** (decided with the contract): the key
//! `reader.fonts` of the settings ([`settings::FONTS`](super::settings::FONTS))
//! holds the **whole list, in order**, installed families and imported files
//! alike, as [`Listed`], read item by item as [`Stored`]. The list is the truth: a file in the folder that is
//! not in it is not shown, and one that is in it and is gone is
//! [`Missing`](FontStatus::Missing). The family of an imported font is the name
//! of the person's file without its extension, kept as it is ("iA Writer
//! Duospace"); the `name` table of a font is not read. The copy in the folder
//! ([`Paths::fonts`](crate::facade::Paths::fonts)) is called by the SHA-256 of
//! its bytes, `<64 hexadecimal digits>.<ttf|otf|woff2>`, a [`FontFile`]: two
//! copies of the same file are one. Nothing is ever deleted: removing a font
//! takes it out of the list and leaves the file.
//!
//! The seven that ship are in the folder of
//! [`Paths::shipped_fonts`](crate::facade::Paths::shipped_fonts), installed by
//! the manifests, and are not in the list: they are
//! [`TextFont::EMBEDDED`](super::settings::TextFont::EMBEDDED).
//!
//! **Errors and transactions.** Every function that changes the list takes the
//! transaction of the command (`Core::command_reader`), which is rolled back
//! when one answers an error; the copy of a file is made **before** it
//! (`Core::command_reader_prepared`), never inside it.

use std::collections::HashSet;
use std::fmt::{self, Write as _};
use std::fs::{self, File};
use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rusqlite::{Connection, OptionalExtension as _, Transaction};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::assets::open_inside;
use super::scheme::Found;
use super::settings::{FontFamily, TextFont, CODE_FONT, FONTS, HEADING_FONT, TEXT_FONT};
use super::ReaderError;
use crate::library::LibraryError;

/// The name of a font file, as `lectern://fonts/<file>` has it: **one path
/// component and nothing else**. The alphabet is that of the files that ship
/// (`Literata-VF.ttf`, `Charis-Regular.ttf`): ASCII letters of both cases,
/// digits, `-` and `_`, then a dot and one of the three extensions that the
/// reader reads, in lower case (`ttf`, `otf`, `woff2`); at most
/// [`MAX_CHARS`](Self::MAX_CHARS) characters in all. No separator, no `.`
/// alone, no `..`, no percent sign, no space, no NUL, no letter outside ASCII:
/// whatever else a person's file is called, the core gives its copy a name of
/// this alphabet (the SHA-256 of its bytes: 64 digits, a dot and the extension,
/// the longest name there is), and a name from outside is never used as it is.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontFile(String);

/// What a [`FontFile`] says its bytes are, by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontFormat {
    Ttf,
    Otf,
    Woff2,
}

impl FontFormat {
    /// The format that the extension of `path` names, in any case.
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "ttf" => Some(Self::Ttf),
            "otf" => Some(Self::Otf),
            "woff2" => Some(Self::Woff2),
            _ => None,
        }
    }

    /// The extension of the copy: lower case.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Ttf => "ttf",
            Self::Otf => "otf",
            Self::Woff2 => "woff2",
        }
    }

    /// The type of the answer: `font/ttf`, `font/otf` and `font/woff2`.
    pub const fn media_type(self) -> &'static str {
        match self {
            Self::Ttf => "font/ttf",
            Self::Otf => "font/otf",
            Self::Woff2 => "font/woff2",
        }
    }
}

impl FontFile {
    /// The most characters a name has.
    pub const MAX_CHARS: usize = 100;

    /// The name `name`, or `None` when it is not in the alphabet above.
    pub fn new(name: &str) -> Option<Self> {
        let (stem, extension) = name.rsplit_once('.')?;
        let stem_is_valid = !stem.is_empty()
            && stem
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
        let valid = stem_is_valid
            && name.len() <= Self::MAX_CHARS
            && matches!(extension, "ttf" | "otf" | "woff2");
        valid.then(|| Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What the extension says the bytes are.
    pub fn format(&self) -> FontFormat {
        match self.0.rsplit_once('.') {
            Some((_, "otf")) => FontFormat::Otf,
            Some((_, "woff2")) => FontFormat::Woff2,
            _ => FontFormat::Ttf,
        }
    }
}

impl fmt::Debug for FontFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl Serialize for FontFile {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

// A name that is not of the alphabet does not read: it is never taken as it is.
impl<'de> Deserialize<'de> for FontFile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::new(&name).ok_or_else(|| serde::de::Error::custom("not the name of a font file"))
    }
}

/// A font as the list of the settings keeps it (the key `reader.fonts`): the
/// family and, for an imported one, the file of its copy. As JSON it is
/// `{"family": "Noto Serif"}` or `{"family": "iA Writer Duospace", "file":
/// "<64 digits>.ttf"}`, and `"variable": true` when the file is a variable font
/// (absent reads as `false`). A field that this version does not know makes the
/// item one that it cannot read ([`Stored::Unknown`]), so that it is kept whole.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listed {
    pub family: FontFamily,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FontFile>,
    /// Whether the file has the table `fvar`: the sheet declares a range of
    /// weights for a variable font and only the weight of the file for a static
    /// one.
    #[serde(default, skip_serializing_if = "is_false")]
    pub variable: bool,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "the signature serde asks for"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// An item of the list as it is stored: one that this version reads, or one that
/// it cannot (a newer version wrote it: a field or a file name this one does not
/// know). **The list is read item by item**: the ones that can be read are
/// shown, and the others are kept as they came, in their place, whenever the
/// list is written again, so that adding a font in an old version loses nothing
/// of a newer one. Positions ([`RemovedFont::position`]) count every item of the
/// stored list, the unknown ones included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Stored {
    Known(Listed),
    Unknown(serde_json::Value),
}

impl Stored {
    /// The item, when this version reads it.
    pub fn known(&self) -> Option<&Listed> {
        match self {
            Self::Known(listed) => Some(listed),
            Self::Unknown(_) => None,
        }
    }
}

/// A file that was copied into the folder of fonts and is not in the list
/// yet: what [`copy`] gives and [`import`] takes, so that the copy is made
/// before the transaction and the list is changed inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub file: FontFile,
    /// The name of the person's file without its extension, kept as it is.
    pub family: FontFamily,
    /// Whether a file with these bytes was in the folder before this copy. A
    /// font that is in the list and whose file was gone comes back present when
    /// the same file is imported again (`existed` is `false`: the copy made the
    /// file); one whose file was there is a duplicate.
    pub existed: bool,
    /// Whether the file is a variable font (it has the table `fvar`).
    pub variable: bool,
}

/// Whether the file of a font is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontStatus {
    Present,
    /// The file is gone, removed while the app ran or by hand: the reader
    /// shows Literata and says it, and the setting stays, so the font comes
    /// back by itself when the file does.
    Missing,
}

/// Where a font of the list comes from.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum FontSource {
    /// A family of the computer that the owner added with the font dialog:
    /// kept by name, and only GTK can say whether it is still installed.
    Installed,
    /// A font file that the owner imported, in the folder of fonts.
    File {
        /// The name of the file: the address is `lectern://fonts/<file>`.
        file: FontFile,
        /// Where the file is, for the interface to hand to the system's font
        /// library, so that the font is also shown in GTK's own text.
        path: PathBuf,
        status: FontStatus,
        /// Whether the file is a variable font, with the table `fvar`: a static
        /// file has one weight, and the sheet must not declare a range for it,
        /// or its bold is lost.
        variable: bool,
    },
}

// The path names the user's folders.
impl fmt::Debug for FontSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Installed => f.write_str("Installed"),
            Self::File {
                file,
                status,
                variable,
                ..
            } => f
                .debug_struct("File")
                .field("file", file)
                .field("status", status)
                .field("variable", variable)
                .finish_non_exhaustive(),
        }
    }
}

/// A font that the owner added.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontEntry {
    /// The family, as the settings keep it ([`TextFont::Custom`]) and the page
    /// names it in `font-family`.
    ///
    /// [`TextFont::Custom`]: super::settings::TextFont::Custom
    pub family: FontFamily,
    pub source: FontSource,
}

/// A font that was taken out of the list, with what the removal did besides, so
/// that Undo brings back both (`design/spec/preferences.md`, "Remove Noto
/// Serif"). A setting that used the font went back to its default **in the same
/// transaction**: the flags say which, and restoring the font puts back those
/// that are still at the default the removal gave them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedFont {
    pub entry: FontEntry,
    /// Where it was in the list, so that it comes back to the same place.
    pub position: usize,
    /// The text font was this family.
    pub text_font: bool,
    /// The heading font was this family.
    pub heading_font: bool,
    /// The code font was this family.
    pub code_font: bool,
}

// --- The seven that ship --------------------------------------------------------

/// The catalog of the fonts that ship: `fonts/catalog.json`, in the order of
/// the Font page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub fonts: Vec<CatalogFont>,
}

/// One of the seven fonts.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogFont {
    /// The id of [`TextFont`] in the settings (`literata`, `source-serif`...).
    pub id: String,
    /// The name the app shows and the page's `font-family` uses.
    pub name: String,
    /// The name of the family in the files, which Pango lists.
    pub family: String,
    pub version: String,
    /// An SPDX identifier.
    pub license: String,
    /// The copyright line of the holder, after "Copyright".
    pub copyright: String,
    /// The license keeps a reserved font name: a subset or a converted file
    /// counts as a modified version, so the files are used as upstream made
    /// them.
    pub reserved: bool,
    pub home: String,
    pub files: Vec<CatalogFile>,
}

/// A file of a font: a face, or the text of its license.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogFile {
    /// The name it has once installed: the address of a face is
    /// `lectern://fonts/<file>`.
    pub file: String,
    pub role: Role,
    /// Where it comes from: the file itself, or the archive that has it.
    pub url: String,
    /// The SHA-256 of the file as installed.
    pub sha256: String,
    /// Set when `url` is an archive.
    pub archive: Option<Archive>,
    /// The `font-weight` the page declares: `400`, or a range, `200 900`.
    pub weight: Option<String>,
    /// The `font-style` the page declares.
    pub style: Option<String>,
}

/// What a file of the catalog is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Font,
    License,
}

/// The archive that a file comes in.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    /// The SHA-256 of the archive.
    pub sha256: String,
    /// The path of the file inside it.
    pub member: String,
}

impl Catalog {
    /// The font of the settings' `choice`: one of the seven, and none for the
    /// system's or for a custom family.
    pub fn font_for(&self, choice: &TextFont) -> Option<&CatalogFont> {
        let id = match choice {
            TextFont::Literata => "literata",
            TextFont::SourceSerif => "source-serif",
            TextFont::Newsreader => "newsreader",
            TextFont::Charis => "charis",
            TextFont::Atkinson => "atkinson",
            TextFont::Lexend => "lexend",
            TextFont::Inter => "inter",
            TextFont::System | TextFont::Custom(_) => return None,
        };
        self.fonts.iter().find(|font| font.id == id)
    }

    /// The face that has the name `file`: a license file is not one.
    pub fn face(&self, file: &str) -> Option<&CatalogFile> {
        self.fonts
            .iter()
            .flat_map(CatalogFont::faces)
            .find(|face| face.file == file)
    }
}

impl CatalogFont {
    /// The faces, which the page loads.
    pub fn faces(&self) -> impl Iterator<Item = &CatalogFile> {
        self.files.iter().filter(|file| file.role == Role::Font)
    }

    /// The files of the license text, which travel with the app.
    pub fn licenses(&self) -> impl Iterator<Item = &CatalogFile> {
        self.files.iter().filter(|file| file.role == Role::License)
    }
}

/// The catalog that ships with the core. One that cannot be read (a test
/// proves it can) is empty and goes to the log, so that the reader still
/// opens with the system's fonts.
pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("fonts/catalog.json")).unwrap_or_else(|error| {
            tracing::error!(%error, "the catalog of fonts cannot be read");
            Catalog { fonts: Vec::new() }
        })
    })
}

// --- A font file that somebody chose -------------------------------------------

/// The most bytes of a font the app takes: 20 MB.
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;

/// The most tables a font file may declare. A real one has fewer than fifty.
const MAX_TABLES: usize = 256;

/// Why a file chosen by the owner is not taken as a font. None of them holds
/// the name or the path of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    /// Not a TTF, an OTF or a WOFF2: by its extension, by its first bytes, or
    /// because what it says of itself (its tables, its length) does not fit the
    /// bytes that are there.
    #[error("the file is not a font")]
    NotAFont,
    /// More than [`MAX_BYTES`].
    #[error("the font is too large")]
    TooLarge,
    /// It cannot be opened or read: it is not there, or the system says no.
    #[error("the file cannot be read ({0})")]
    Unreadable(io::ErrorKind),
    /// It cannot be written into the folder of fonts (a full disk too,
    /// LIC-009), and nothing was left there.
    #[error("the font cannot be written ({0})")]
    WriteFailed(io::ErrorKind),
}

impl From<ImportError> for ReaderError {
    fn from(error: ImportError) -> Self {
        match error {
            ImportError::NotAFont => Self::Font,
            ImportError::TooLarge => Self::FontTooLarge,
            ImportError::Unreadable(kind) | ImportError::WriteFailed(kind) => Self::Io(kind),
        }
    }
}

/// `"OTTO"`: an OpenType font with CFF outlines.
const OPEN_TYPE: u32 = 0x4F54_544F;
/// The version of a TrueType font, and the flavor of one inside a WOFF2.
const TRUE_TYPE: u32 = 0x0001_0000;
/// The magic number of the `head` table.
const HEAD_MAGIC: u32 = 0x5F0F_3CF5;
/// `"wOF2"`.
const WOFF2: u32 = 0x774F_4632;
/// The size of the header of a WOFF2.
const WOFF2_HEADER: usize = 48;

fn be16(bytes: &[u8], at: usize) -> Option<usize> {
    let two = bytes.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_be_bytes([two[0], two[1]])))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([four[0], four[1], four[2], four[3]]))
}

/// Reads at most [`MAX_BYTES`] from `reader`: it never believes a length it
/// was told, and stops at the first byte beyond the limit.
pub fn read_limited(reader: impl Read) -> Result<Vec<u8>, ImportError> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ImportError::Unreadable(error.kind()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ImportError::TooLarge);
    }
    Ok(bytes)
}

/// Whether `bytes` are a font of `format` that fits itself: the first bytes
/// for the extension, and every length and offset that the header or the table
/// directory gives, inside the bytes that are there. Nothing of it is believed
/// before it is checked, and nothing is read past the table directory (and, of
/// the `head` table, its magic number).
pub fn check(bytes: &[u8], format: FontFormat) -> Result<(), ImportError> {
    let fits = match format {
        FontFormat::Ttf | FontFormat::Otf => fits_sfnt(bytes),
        FontFormat::Woff2 => fits_woff2(bytes),
    };
    fits.ok_or(ImportError::NotAFont)
}

/// A TrueType or OpenType file: a directory of tables, each inside the file,
/// with the three that a font to read needs: `head` with its magic number,
/// `cmap` and outlines.
fn fits_sfnt(bytes: &[u8]) -> Option<()> {
    let version = be32(bytes, 0)?;
    if version != TRUE_TYPE && version != OPEN_TYPE {
        return None;
    }
    let count = be16(bytes, 4)?;
    if count > MAX_TABLES {
        return None;
    }
    // A directory that goes beyond the file is caught by the reads below.
    let directory_end = 12 + 16 * count;
    let (mut head, mut cmap, mut outlines) = (false, false, false);
    for table in 0..count {
        let at = 12 + 16 * table;
        let tag = bytes.get(at..at + 4)?;
        let offset = u64::from(be32(bytes, at + 8)?);
        let length = u64::from(be32(bytes, at + 12)?);
        if offset < directory_end as u64 || offset + length > bytes.len() as u64 {
            return None;
        }
        match tag {
            b"head" => {
                // The magic number is at 12, in a table of 54 bytes.
                if length < 54 || be32(bytes, usize::try_from(offset).ok()? + 12)? != HEAD_MAGIC {
                    return None;
                }
                head = true;
            }
            b"cmap" => cmap = true,
            b"glyf" | b"CFF " | b"CFF2" => outlines = true,
            _ => {}
        }
    }
    (head && cmap && outlines).then_some(())
}

/// The index of `glyf`, `loca` and `fvar` among the tags that a WOFF2
/// directory knows by number (the other numbers are of no matter here).
const WOFF2_GLYF: u8 = 10;
const WOFF2_LOCA: u8 = 11;
const WOFF2_FVAR: u8 = 47;
/// What a directory entry says in place of a tag that it does not know.
const WOFF2_OWN_TAG: u8 = 63;

/// The place after a `UIntBase128` that starts at `at`: up to five bytes, the
/// last one without the high bit, and no leading zero.
fn skip_base128(bytes: &[u8], at: usize) -> Option<usize> {
    if *bytes.get(at)? == 0x80 {
        return None;
    }
    (0..5)
        .find(|step| bytes.get(at + step).is_some_and(|byte| byte & 0x80 == 0))
        .map(|step| at + step + 1)
}

/// Walks the directory of tables of a WOFF2 file, which is not compressed: the
/// place where it ends and whether it has `fvar`. `None` when an entry does not
/// fit the bytes.
fn woff2_directory(bytes: &[u8]) -> Option<(usize, bool)> {
    let tables = be16(bytes, 12)?;
    let mut at = WOFF2_HEADER;
    let mut variable = false;
    for _ in 0..tables {
        let flags = *bytes.get(at)?;
        at += 1;
        let index = flags & 0x3F;
        let tag: [u8; 4] = match index {
            WOFF2_GLYF => *b"glyf",
            WOFF2_LOCA => *b"loca",
            WOFF2_FVAR => *b"fvar",
            WOFF2_OWN_TAG => {
                let own = bytes.get(at..at + 4)?.try_into().ok()?;
                at += 4;
                own
            }
            _ => [0; 4],
        };
        at = skip_base128(bytes, at)?;
        // A table has a length after the transform when it was transformed:
        // `glyf` and `loca` unless the version is 3, the others when it is not 0.
        let version = flags >> 6;
        let transformed = if tag == *b"glyf" || tag == *b"loca" {
            version == 0
        } else {
            version != 0
        };
        if transformed {
            at = skip_base128(bytes, at)?;
        }
        variable |= tag == *b"fvar";
    }
    (at <= bytes.len()).then_some((at, variable))
}

/// Whether the font has the table `fvar`, which makes it a variable font. Its
/// bytes were checked already; one that cannot be read is not variable.
pub fn is_variable(bytes: &[u8], format: FontFormat) -> bool {
    match format {
        FontFormat::Woff2 => woff2_directory(bytes).is_some_and(|(_, variable)| variable),
        FontFormat::Ttf | FontFormat::Otf => (0..be16(bytes, 4).unwrap_or(0))
            .any(|table| bytes.get(12 + 16 * table..12 + 16 * table + 4) == Some(b"fvar")),
    }
}

/// A WOFF2 file: its header says the length of the file, and the number of
/// tables, and the size of what is compressed, and all must fit the bytes; so
/// must the directory of tables, which comes before what is compressed.
fn fits_woff2(bytes: &[u8]) -> Option<()> {
    if be32(bytes, 0)? != WOFF2 {
        return None;
    }
    let flavor = be32(bytes, 4)?;
    let length = usize::try_from(be32(bytes, 8)?).ok()?;
    let tables = be16(bytes, 12)?;
    let reserved = be16(bytes, 14)?;
    let sfnt_size = usize::try_from(be32(bytes, 16)?).ok()?;
    let compressed = usize::try_from(be32(bytes, 20)?).ok()?;
    let sound = (flavor == TRUE_TYPE || flavor == OPEN_TYPE)
        && length == bytes.len()
        && (1..=MAX_TABLES).contains(&tables)
        && reserved == 0
        && sfnt_size >= 12 + 16 * tables
        && compressed > 0;
    if !sound {
        return None;
    }
    let (directory_end, _) = woff2_directory(bytes)?;
    (compressed <= bytes.len().saturating_sub(directory_end)).then_some(())
}

/// Opens `path` without waiting for a writer (`O_NONBLOCK`, so a pipe put in
/// the place of the file cannot hold the reading) and says whether the handle
/// that is open is a regular file. **The check is on the handle**, never on
/// the name: a name may be another file when it is opened than when it was
/// looked at.
fn open_regular(path: &Path) -> Result<Option<File>, io::Error> {
    use std::os::unix::fs::OpenOptionsExt as _;

    // `O_NONBLOCK` of Linux, as the tests of the keyring write it.
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(0o4000)
        .open(path)?;
    Ok(file.metadata()?.is_file().then_some(file))
}

/// Reads the file at `source`, which is a font if its extension and its bytes
/// say so. The extension is checked before the file is opened. A file that is
/// not a regular one (a folder, a pipe) is not read: that is told of the
/// handle that was opened, and the bytes come from that one.
pub fn read_font(source: &Path) -> Result<(FontFormat, Vec<u8>), ImportError> {
    let format = FontFormat::of(source).ok_or(ImportError::NotAFont)?;
    let file = open_regular(source)
        .map_err(|error| ImportError::Unreadable(error.kind()))?
        .ok_or(ImportError::NotAFont)?;
    let bytes = read_limited(file)?;
    check(&bytes, format)?;
    Ok((format, bytes))
}

/// The SHA-256 of `bytes`, in lower case hexadecimal.
pub fn digest(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// Writes `bytes` as the file `name` of `folder`, whole or not at all: they go
/// to a file of their own, are synced, and take their place by a rename, so a
/// full disk (LIC-009), a crash or a power cut leaves the old file, if there
/// was one, or none, and the file of their own is taken away. The folder is made
/// if it is not there.
pub fn write_whole(folder: &Path, name: &str, bytes: &[u8]) -> Result<(), ImportError> {
    let failed = |error: io::Error| ImportError::WriteFailed(error.kind());
    fs::create_dir_all(folder).map_err(failed)?;
    // Another Lectern may write the same file, and in a sandbox both can have
    // the same process ID, so the name is random: std seeds each `RandomState`
    // from the system.
    let random = RandomState::new().build_hasher().finish();
    let partial = folder.join(format!(".{name}-{random:016x}.partial"));
    let written = File::create_new(&partial)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&partial, folder.join(name)));
    if let Err(error) = written {
        // Best effort: what stays is a leftover that nobody reads.
        let _ = fs::remove_file(&partial);
        return Err(failed(error));
    }
    Ok(())
}

/// The family that an imported font gets: the name of the file that was
/// chosen, without its extension, which the owner may have renamed. `None`
/// when nothing is left of it once what a family cannot hold is taken out.
pub fn family_of(source: &Path) -> Option<FontFamily> {
    let stem = source.file_stem()?.to_string_lossy();
    let clean: String = stem
        .chars()
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .take(FontFamily::MAX_CHARS)
        .collect();
    // A name of nothing that shows is no name: the caller takes the sum.
    if clean.trim().is_empty() {
        return None;
    }
    FontFamily::new(&clean)
}

/// A character that shows nothing, or that changes how the text around it
/// shows: the marks of direction (U+202E turns round what a name seems to say)
/// and the characters of no width.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
    )
}

// --- The list ----------------------------------------------------------------

/// Whether `file` is there as a file of its own in `folder`: a link or a
/// folder in its place is not a font.
fn is_there(folder: &Path, file: &FontFile) -> bool {
    fs::symlink_metadata(folder.join(file.as_str())).is_ok_and(|metadata| metadata.is_file())
}

/// The font of a line of the list, with its file looked at now.
fn entry_of(listed: &Listed, folder: &Path) -> FontEntry {
    let source = match &listed.file {
        None => FontSource::Installed,
        Some(file) => FontSource::File {
            file: file.clone(),
            path: folder.join(file.as_str()),
            status: if is_there(folder, file) {
                FontStatus::Present
            } else {
                FontStatus::Missing
            },
            variable: listed.variable,
        },
    };
    FontEntry {
        family: listed.family.clone(),
        source,
    }
}

/// Whether two families are the same to the page: CSS matches a family name
/// without regard to case.
fn same_family(one: &FontFamily, other: &str) -> bool {
    one.as_str().to_lowercase() == other.to_lowercase()
}

/// Whether `family` is the name of one of the seven that ship, by the name the
/// app shows or by the one in the files.
fn is_shipped(family: &FontFamily) -> bool {
    catalog()
        .fonts
        .iter()
        .any(|font| same_family(family, &font.name) || same_family(family, &font.family))
}

/// The stored list, item by item. `None` when what is stored is not a list
/// (another shape, or a JSON that was cut): the list is then shown empty, and
/// **no change is made over it**, so that what is there is not lost. Nothing
/// stored is an empty list.
fn stored(connection: &Connection) -> Result<Option<Vec<Stored>>, ReaderError> {
    // The column is text: nothing else can be stored in it.
    let text: Option<String> = connection
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [FONTS.key()],
            |row| row.get(0),
        )
        .optional()
        .map_err(LibraryError::from)?;
    let Some(text) = text else {
        return Ok(Some(Vec::new()));
    };
    // An item that is not readable becomes `Stored::Unknown`: only the whole
    // value can fail to be a list.
    Ok(serde_json::from_str::<Vec<Stored>>(&text).ok())
}

/// The families that the items of the list show: the ones that this version
/// reads.
fn shown(items: &[Stored]) -> impl Iterator<Item = &Listed> {
    items.iter().filter_map(Stored::known)
}

/// Whether the list has a font of that family, or the shipped ones do.
fn has_family(items: &[Stored], family: &FontFamily) -> bool {
    is_shipped(family) || shown(items).any(|listed| same_family(family, listed.family.as_str()))
}

/// Every font the owner added, in the order of the list (the items that this
/// version cannot read are not shown, and are kept): each with its source,
/// and, for a file, its place in `folder` and whether it is there. A failure of
/// the database is an error, never an empty list.
pub fn list(connection: &Connection, folder: &Path) -> Result<Vec<FontEntry>, ReaderError> {
    let items = stored(connection)?.unwrap_or_default();
    Ok(shown(&items)
        .map(|listed| entry_of(listed, folder))
        .collect())
}

/// Adds a family of the computer to the end of the list. A family that is in
/// it already (an installed one or an imported one with that name), or one of
/// the seven that ship, is [`ReaderError::FontDuplicate`].
pub fn add_installed(
    transaction: &Transaction<'_>,
    family: &FontFamily,
) -> Result<FontEntry, ReaderError> {
    let mut items = stored(transaction)?.ok_or(LibraryError::InvalidData)?;
    if has_family(&items, family) {
        return Err(ReaderError::FontDuplicate);
    }
    let listed = Listed {
        family: family.clone(),
        file: None,
        variable: false,
    };
    items.push(Stored::Known(listed.clone()));
    FONTS.write(transaction, &items)?;
    Ok(entry_of(&listed, Path::new("")))
}

/// Copies the TTF, OTF or WOFF2 file `source` into `folder`, whole or not at
/// all (written beside it and renamed, LIC-009), under the name of the SHA-256
/// of its bytes. A file that is not a font is [`ReaderError::Font`], one that is
/// too big [`ReaderError::FontTooLarge`]. It reads only what it needs, with
/// limits, and trusts no length or offset of the file. **Made before the
/// transaction**: the list is not touched.
///
/// The family is the name of `source` without its extension, kept as it is (a
/// name that has nothing a family can hold gets the first eight digits of the
/// sum). A copy that no transaction lists afterwards stays in the folder, as a
/// font that was removed does: nothing is deleted, and the same file copied
/// again lands on the same name. [`Copied::existed`] says whether the file was
/// there before.
pub fn copy(folder: &Path, source: &Path) -> Result<Copied, ReaderError> {
    let (format, bytes) = read_font(source)?;
    let sum = digest(&bytes);
    let file = FontFile::new(&format!("{sum}.{}", format.extension())).ok_or(ReaderError::Font)?;
    let family = family_of(source)
        .or_else(|| FontFamily::new(&sum[..8]))
        .ok_or(ReaderError::Font)?;
    let existed = is_there(folder, &file);
    let variable = is_variable(&bytes, format);
    write_whole(folder, file.as_str(), &bytes)?;
    Ok(Copied {
        file,
        family,
        existed,
        variable,
    })
}

/// Adds the file that [`copy`] copied to the end of the list. One whose file or
/// family is in it already, or whose family is one of the seven that ship, is
/// [`ReaderError::FontDuplicate`], **except a font of the list whose file was
/// missing** (`copied.existed` is `false`): it answers the entry that exists,
/// now present, and the caller says the event.
pub fn import(
    transaction: &Transaction<'_>,
    folder: &Path,
    copied: &Copied,
) -> Result<FontEntry, ReaderError> {
    let mut items = stored(transaction)?.ok_or(LibraryError::InvalidData)?;
    if let Some(listed) = shown(&items).find(|one| one.file.as_ref() == Some(&copied.file)) {
        return if copied.existed {
            Err(ReaderError::FontDuplicate)
        } else {
            Ok(entry_of(listed, folder))
        };
    }
    if has_family(&items, &copied.family) {
        return Err(ReaderError::FontDuplicate);
    }
    let listed = Listed {
        family: copied.family.clone(),
        file: Some(copied.file.clone()),
        variable: copied.variable,
    };
    items.push(Stored::Known(listed.clone()));
    FONTS.write(transaction, &items)?;
    Ok(entry_of(&listed, folder))
}

/// Takes the font of `family` out of the list, and puts back to their default
/// the text, heading and code fonts that used it, all in `transaction`. The
/// file stays in the folder (rule 1 of the project). A family that is not in
/// the list is `ReaderError::Library(LibraryError::NotFound)`.
pub fn remove(
    transaction: &Transaction<'_>,
    folder: &Path,
    family: &FontFamily,
) -> Result<RemovedFont, ReaderError> {
    let mut items = stored(transaction)?.ok_or(LibraryError::InvalidData)?;
    let position = items
        .iter()
        .position(|item| item.known().is_some_and(|listed| &listed.family == family))
        .ok_or(LibraryError::NotFound)?;
    let entry = items
        .remove(position)
        .known()
        .map(|listed| entry_of(listed, folder))
        .ok_or(LibraryError::NotFound)?;
    FONTS.write(transaction, &items)?;

    let custom = TextFont::Custom(family.clone());
    let text_font = TEXT_FONT.read(transaction)? == custom;
    if text_font {
        TEXT_FONT.write(transaction, &TextFont::default())?;
    }
    let heading_font = HEADING_FONT.read(transaction)? == Some(custom);
    if heading_font {
        HEADING_FONT.write(transaction, &None)?;
    }
    let code_font = CODE_FONT.read(transaction)?.as_ref() == Some(family);
    if code_font {
        CODE_FONT.write(transaction, &None)?;
    }
    Ok(RemovedFont {
        entry,
        position,
        text_font,
        heading_font,
        code_font,
    })
}

/// Brings back a font that [`remove`] took out, to the place it had, and the
/// settings that used it, those that are still at the default the removal gave
/// them. A family that was added again meanwhile is
/// [`ReaderError::FontDuplicate`]. This is the Undo of the toast.
pub fn restore(transaction: &Transaction<'_>, removed: &RemovedFont) -> Result<(), ReaderError> {
    let family = &removed.entry.family;
    let mut items = stored(transaction)?.ok_or(LibraryError::InvalidData)?;
    let (file, variable) = match &removed.entry.source {
        FontSource::Installed => (None, false),
        FontSource::File { file, variable, .. } => (Some(file.clone()), *variable),
    };
    if has_family(&items, family) || (file.is_some() && shown(&items).any(|one| one.file == file)) {
        return Err(ReaderError::FontDuplicate);
    }
    let listed = Listed {
        family: family.clone(),
        file,
        variable,
    };
    items.insert(removed.position.min(items.len()), Stored::Known(listed));
    FONTS.write(transaction, &items)?;

    let custom = TextFont::Custom(family.clone());
    if removed.text_font && TEXT_FONT.read(transaction)? == TextFont::default() {
        TEXT_FONT.write(transaction, &custom)?;
    }
    if removed.heading_font && HEADING_FONT.read(transaction)?.is_none() {
        HEADING_FONT.write(transaction, &Some(custom))?;
    }
    if removed.code_font && CODE_FONT.read(transaction)?.is_none() {
        CODE_FONT.write(transaction, &Some(family.clone()))?;
    }
    Ok(())
}

/// Whether `name` is what [`copy`] gives a copy: 64 digits of the sum, a dot and
/// the extension of a font.
fn is_copy_name(name: &str) -> bool {
    name.split_once('.').is_some_and(|(sum, extension)| {
        sum.len() == 64
            && sum
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && ["ttf", "otf", "woff2"].contains(&extension)
    })
}

/// Takes out of `folder` the copies that no item of the list names, once, when
/// the core opens: a copy that was made and not listed (the import failed, or
/// the app closed between the copy and the list), and the file of a font that
/// was removed, whose Undo does not live past the app. It tells how many it
/// took.
///
/// **Only when the list is read whole**: a value that is not a list leaves the
/// folder as it is. An item that this version cannot read still keeps its file
/// (the name in its `file`). Only a regular file with the name that [`copy`]
/// gives is touched: never a link, a folder, a partial file or a name that
/// somebody put there. A file that cannot be taken away is left, and does not
/// stop the others.
pub fn sweep(connection: &Connection, folder: &Path) -> Result<usize, ReaderError> {
    let Some(items) = stored(connection)? else {
        return Ok(0);
    };
    let named: HashSet<&str> = items
        .iter()
        .filter_map(|item| match item {
            Stored::Known(listed) => listed.file.as_ref().map(FontFile::as_str),
            Stored::Unknown(value) => value.get("file").and_then(serde_json::Value::as_str),
        })
        .collect();
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(ReaderError::Io(error.kind())),
    };
    let mut taken = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !is_copy_name(name)
            || named.contains(name)
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            continue;
        }
        if fs::remove_file(entry.path()).is_ok() {
            taken += 1;
        }
    }
    Ok(taken)
}

/// The answer to `lectern://fonts/<file>`: the file in `shipped` (the folder
/// that the package installs, which an imported font never replaces) or, when
/// it is not there, in `imported`; `None` when neither has it, or what is there
/// is not a regular file (a link, a folder). A folder that does not exist is
/// not an error: the file is missing, as in a development tree that has not
/// installed the fonts.
pub fn read(
    shipped: &Path,
    imported: &Path,
    file: &FontFile,
) -> Result<Option<Found>, ReaderError> {
    for folder in [shipped, imported] {
        // The handle that is open says what it is and where, not the name that
        // was looked at: a pipe put there meanwhile is not read, and a link to
        // a file of somewhere else is not followed.
        let Some(opened) = open_inside(folder, Path::new(file.as_str()))
            .map_err(|error| ReaderError::Io(error.kind()))?
        else {
            continue;
        };
        return Ok(Some(Found {
            mime: file.format().media_type().to_owned(),
            body: read_limited(opened)?,
        }));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::error::Error;
    use std::fs;
    use std::io;
    use std::path::PathBuf;

    use super::*;

    type TestResult = Result<(), Box<dyn Error>>;

    // --- The catalog ----------------------------------------------------------

    fn is_sum(text: &str) -> bool {
        text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }

    #[test]
    fn the_catalog_is_the_seven_fonts_in_the_order_of_the_font_page() {
        let ids: Vec<&str> = catalog()
            .fonts
            .iter()
            .map(|font| font.id.as_str())
            .collect();
        assert_eq!(
            ids,
            [
                "literata",
                "source-serif",
                "newsreader",
                "charis",
                "atkinson",
                "lexend",
                "inter"
            ]
        );
        // The ids are the ones the settings write.
        for (font, choice) in catalog().fonts.iter().zip(TextFont::EMBEDDED) {
            let written = serde_json::to_value(&choice).expect("an id");
            assert_eq!(written, font.id.as_str());
            assert_eq!(catalog().font_for(&choice), Some(font));
        }
    }

    #[test]
    fn the_system_font_and_a_custom_family_are_not_in_the_catalog() {
        let custom = FontFamily::new("Noto Serif").expect("a family");
        assert_eq!(catalog().font_for(&TextFont::System), None);
        assert_eq!(catalog().font_for(&TextFont::Custom(custom)), None);
    }

    #[test]
    fn the_names_of_the_catalog_are_the_ones_the_design_gives() {
        let names: Vec<(&str, &str)> = catalog()
            .fonts
            .iter()
            .map(|font| (font.name.as_str(), font.family.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("Literata", "Literata"),
                ("Source Serif 4", "Source Serif 4 Variable"),
                ("Newsreader", "Newsreader"),
                ("Charis", "Charis"),
                ("Atkinson Hyperlegible Next", "Atkinson Hyperlegible Next"),
                ("Lexend", "Lexend"),
                ("Inter", "Inter Variable"),
            ]
        );
        let versions: Vec<&str> = catalog().fonts.iter().map(|f| f.version.as_str()).collect();
        assert_eq!(
            versions,
            ["3.103", "4.005", "1.003", "7.000", "2.001", "1.008", "4.1"]
        );
    }

    #[test]
    fn only_charis_source_serif_and_lexend_keep_a_reserved_name() {
        let reserved: Vec<&str> = catalog()
            .fonts
            .iter()
            .filter(|font| font.reserved)
            .map(|font| font.id.as_str())
            .collect();
        assert_eq!(reserved, ["source-serif", "charis", "lexend"]);
    }

    #[test]
    fn every_font_is_ofl_and_has_a_holder_and_a_home() {
        for font in &catalog().fonts {
            assert_eq!(font.license, "OFL-1.1", "{}", font.id);
            assert!(!font.copyright.is_empty(), "{}", font.id);
            assert!(font.home.starts_with("https://github.com/"), "{}", font.id);
        }
    }

    #[test]
    fn every_file_has_a_plain_name_a_secure_address_and_a_sum() {
        let mut names = HashSet::new();
        for file in catalog().fonts.iter().flat_map(|font| &font.files) {
            let name = &file.file;
            assert!(names.insert(name.clone()), "{name} is twice");
            assert!(
                !name.is_empty()
                    && !name.starts_with('.')
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.'),
                "{name}"
            );
            assert!(file.url.starts_with("https://"), "{name}");
            assert!(is_sum(&file.sha256), "{name}");
            if let Some(archive) = &file.archive {
                assert!(is_sum(&archive.sha256), "{name}");
                assert!(
                    !archive.member.starts_with('/') && !archive.member.contains(".."),
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn a_face_is_a_ttf_with_a_weight_and_a_style_and_a_license_is_a_text() {
        for font in &catalog().fonts {
            // Lexend has no italic: one face.
            assert!(
                font.faces().count() > usize::from(font.id != "lexend"),
                "{}",
                font.id
            );
            for face in font.faces() {
                assert_eq!(
                    FontFormat::of(Path::new(&face.file)),
                    Some(FontFormat::Ttf),
                    "{}",
                    face.file
                );
                assert!(matches!(face.style.as_deref(), Some("normal" | "italic")));
                let weight = face.weight.as_deref().expect("a weight");
                assert!(
                    weight
                        .split(' ')
                        .all(|n| n.parse::<u16>().is_ok_and(|n| (1..=1000).contains(&n))),
                    "{}: {weight}",
                    face.file
                );
            }
            let licenses: Vec<_> = font.licenses().collect();
            assert_eq!(licenses.len(), 1, "{}", font.id);
            assert!(licenses[0].file.ends_with("-OFL.txt"));
            assert_eq!(
                (licenses[0].weight.as_ref(), licenses[0].style.as_ref()),
                (None, None)
            );
        }
    }

    #[test]
    fn there_are_sixteen_faces_and_charis_has_five_static_ones() {
        let faces: usize = catalog()
            .fonts
            .iter()
            .map(|font| font.faces().count())
            .sum();
        assert_eq!(faces, 16);
        let charis = catalog().font_for(&TextFont::Charis).expect("charis");
        let described: Vec<(&str, &str)> = charis
            .faces()
            .map(|face| {
                (
                    face.weight.as_deref().unwrap_or(""),
                    face.style.as_deref().unwrap_or(""),
                )
            })
            .collect();
        assert_eq!(
            described,
            [
                ("400", "normal"),
                ("400", "italic"),
                ("600", "normal"),
                ("700", "normal"),
                ("700", "italic")
            ]
        );
    }

    #[test]
    fn a_face_is_found_by_its_name_and_a_license_or_a_stranger_is_not() {
        assert_eq!(
            catalog().face("Literata-VF.ttf").map(|face| face.role),
            Some(Role::Font)
        );
        for name in ["Literata-OFL.txt", "index.json", "../Literata-VF.ttf", ""] {
            assert_eq!(catalog().face(name), None, "{name}");
        }
    }

    // --- What travels with the fonts -------------------------------------------

    const NOTICES: &str = include_str!("fonts/notices.txt");
    const MESON: &str = include_str!("../../../../meson.build");
    const RELEASE: &str = include_str!("../../../../build-aux/io.github.paivaricardo.Lectern.json");
    const DEVEL: &str =
        include_str!("../../../../build-aux/io.github.paivaricardo.Lectern.Devel.json");

    #[test]
    fn the_notices_say_each_font_its_holder_and_its_reserved_names() {
        let blocks: Vec<&str> = NOTICES.split("\n== ").skip(1).collect();
        assert_eq!(blocks.len(), catalog().fonts.len());
        for (font, block) in catalog().fonts.iter().zip(blocks) {
            assert!(
                block.starts_with(&format!("{} ==\n", font.name)),
                "{}",
                font.id
            );
            assert!(
                block.contains(&format!("Version {}, from {}\n", font.version, font.home)),
                "{}",
                font.id
            );
            assert!(
                block.contains(&format!("Copyright {}", font.copyright))
                    || block.contains(&format!("Copyright (c) {}", font.copyright)),
                "{}",
                font.id
            );
            assert!(block.contains("License: OFL-1.1 (fonts/"), "{}", font.id);
            for license in font.licenses() {
                assert!(
                    block.contains(&format!("(fonts/{})", license.file)),
                    "{}",
                    font.id
                );
            }
            assert_eq!(
                block.contains("Reserved Font Name"),
                font.reserved,
                "{}",
                font.id
            );
        }
        assert!(NOTICES.contains(r#"Reserved Font Name "Source""#));
        assert!(NOTICES.contains(r#"Reserved Font Names "Charis" and "SIL""#));
    }

    #[test]
    fn the_license_and_the_notices_are_in_the_install_list_of_meson() {
        assert!(MESON.contains("'LICENSES/OFL-1.1.txt',"));
        assert!(MESON.contains("'crates/lectern-core/src/reader/fonts/notices.txt',"));
        assert!(MESON.contains("rename: 'fonts-notices.txt'"));
    }

    /// The module of the fonts in a manifest, by its text. What fails here says
    /// the name of the manifest and never its text: the Devel one is not to be
    /// printed.
    fn fonts_module(manifest: &str, name: &str) -> (String, serde_json::Value) {
        let manifest: serde_json::Value = serde_json::from_str(manifest).unwrap_or_default();
        let id = manifest["id"].as_str().unwrap_or_default().to_owned();
        let modules = manifest["modules"].as_array().cloned().unwrap_or_default();
        assert_eq!(
            modules
                .iter()
                .map(|m| m["name"].as_str().unwrap_or("?"))
                .collect::<Vec<_>>(),
            ["lectern-fonts", "lectern"],
            "the modules of {name}"
        );
        (id, modules[0].clone())
    }

    #[test]
    fn both_manifests_download_every_file_of_the_catalog_with_its_sum_and_install_it() {
        for (manifest, name) in [
            (RELEASE, "the release manifest"),
            (DEVEL, "the Devel manifest"),
        ] {
            let (id, module) = fonts_module(manifest, name);
            assert!(id.starts_with("io.github.paivaricardo.Lectern"), "{name}");
            let sources = module["sources"].as_array().cloned().unwrap_or_default();
            let commands: Vec<String> =
                module["build-commands"]
                    .as_array()
                    .map_or_else(Vec::new, |all| {
                        all.iter()
                            .filter_map(|c| c.as_str().map(str::to_owned))
                            .collect()
                    });
            let files: Vec<&CatalogFile> = catalog().fonts.iter().flat_map(|f| &f.files).collect();
            assert_eq!(commands.len(), files.len(), "{name}");
            for file in files {
                let target = match file.role {
                    Role::Font => "/app/share/lectern/fonts".to_owned(),
                    Role::License => format!("/app/share/licenses/{id}/fonts"),
                };
                let command = commands
                    .iter()
                    .find(|c| c.ends_with(&format!(" {target}/{}", file.file)));
                assert!(
                    command.is_some_and(|c| c.starts_with("install -Dm644 ")),
                    "{name}: {}",
                    file.file
                );
                let (url, sum) = file
                    .archive
                    .as_ref()
                    .map_or((&file.url, &file.sha256), |a| (&file.url, &a.sha256));
                let source = sources
                    .iter()
                    .find(|s| s["url"] == url.as_str() && s["sha256"] == sum.as_str());
                let source = source.unwrap_or(&serde_json::Value::Null);
                match &file.archive {
                    None => {
                        assert_eq!(source["type"], "file", "{name}: {}", file.file);
                        assert_eq!(source["dest-filename"], file.file.as_str(), "{name}");
                    }
                    Some(archive) => {
                        assert_eq!(source["type"], "archive", "{name}: {}", file.file);
                        let from = source["dest"].as_str().unwrap_or("?");
                        let wanted = format!("install -Dm644 {from}/{} ", archive.member);
                        assert!(
                            command.is_some_and(|c| c.starts_with(&wanted)),
                            "{name}: {}",
                            file.file
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_two_manifests_have_the_app_ids_that_their_licenses_go_under() {
        let (release, _) = fonts_module(RELEASE, "the release manifest");
        let (devel, _) = fonts_module(DEVEL, "the Devel manifest");
        assert_eq!(release, "io.github.paivaricardo.Lectern");
        assert_eq!(devel, "io.github.paivaricardo.Lectern.Devel");
    }

    // --- Reading a file that somebody chose ------------------------------------

    /// A length that fits the number that the format keeps it in.
    fn small<T: TryFrom<usize>>(length: usize) -> T {
        T::try_from(length).unwrap_or_else(|_| unreachable!("a short file"))
    }

    /// A table of a made-up font.
    struct Table(&'static [u8; 4], Vec<u8>);

    /// A font made by hand: the directory and the tables, each aligned to 4.
    fn sfnt(version: u32, tables: &[Table]) -> Vec<u8> {
        let mut bytes = version.to_be_bytes().to_vec();
        bytes.extend(small::<u16>(tables.len()).to_be_bytes());
        bytes.extend([0; 6]);
        let mut offset = 12 + 16 * tables.len();
        let mut body = Vec::new();
        for Table(tag, data) in tables {
            bytes.extend(*tag);
            bytes.extend([0; 4]);
            bytes.extend(small::<u32>(offset).to_be_bytes());
            bytes.extend(small::<u32>(data.len()).to_be_bytes());
            body.extend(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
            offset = 12 + 16 * tables.len() + body.len();
        }
        bytes.extend(body);
        bytes
    }

    fn head() -> Table {
        let mut data = vec![0; 54];
        data[12..16].copy_from_slice(&HEAD_MAGIC.to_be_bytes());
        Table(b"head", data)
    }

    /// A good TrueType font; `unique` makes its bytes differ from another's.
    fn truetype(unique: u8) -> Vec<u8> {
        sfnt(
            TRUE_TYPE,
            &[
                Table(b"cmap", vec![unique; 8]),
                Table(b"glyf", vec![unique; 8]),
                head(),
                Table(b"name", vec![unique; 8]),
            ],
        )
    }

    /// A WOFF2 file made by hand: the header, the `directory` as it is (the
    /// number of tables in the header is `tables`, and may lie) and 100 bytes
    /// of what is compressed.
    fn woff2_with(
        length: Option<u32>,
        flavor: u32,
        tables: u16,
        compressed: u32,
        directory: &[u8],
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(WOFF2.to_be_bytes());
        bytes.extend(flavor.to_be_bytes());
        bytes.extend([0; 4]); // the length, below
        bytes.extend(tables.to_be_bytes());
        bytes.extend([0; 2]); // reserved
        bytes.extend(2000u32.to_be_bytes()); // the size of the font, unpacked
        bytes.extend(compressed.to_be_bytes());
        bytes.resize(WOFF2_HEADER, 0);
        bytes.extend(directory);
        bytes.extend([7; 100]);
        let length = length.unwrap_or(small(bytes.len()));
        bytes[8..12].copy_from_slice(&length.to_be_bytes());
        bytes
    }

    /// A WOFF2 file of `tables` tables of no interest (`name`, not transformed,
    /// 16 bytes long each).
    fn woff2(length: Option<u32>, flavor: u32, tables: u16, compressed: u32) -> Vec<u8> {
        let directory = [5, 0x10].repeat(usize::from(tables));
        woff2_with(length, flavor, tables, compressed, &directory)
    }

    fn good_woff2() -> Vec<u8> {
        woff2(None, TRUE_TYPE, 9, 100)
    }

    #[test]
    fn a_font_made_by_hand_passes_for_what_it_is() {
        assert_eq!(check(&truetype(1), FontFormat::Ttf), Ok(()));
        let open_type = sfnt(
            OPEN_TYPE,
            &[
                Table(b"CFF ", vec![1; 8]),
                Table(b"cmap", vec![1; 8]),
                head(),
            ],
        );
        assert_eq!(check(&open_type, FontFormat::Otf), Ok(()));
        // The extension of a TTF or an OTF says little: the bytes say it.
        assert_eq!(check(&open_type, FontFormat::Ttf), Ok(()));
        assert_eq!(check(&truetype(1), FontFormat::Otf), Ok(()));
        assert_eq!(check(&good_woff2(), FontFormat::Woff2), Ok(()));
    }

    #[test]
    fn a_font_with_cff2_outlines_passes() {
        let font = sfnt(
            OPEN_TYPE,
            &[
                Table(b"CFF2", vec![1; 8]),
                Table(b"cmap", vec![1; 8]),
                head(),
            ],
        );
        assert_eq!(check(&font, FontFormat::Otf), Ok(()));
    }

    #[test]
    fn text_is_not_a_font_whatever_it_is_called() {
        for bytes in [
            &b"Once upon a time there was a font, not a font."[..],
            b"",
            b"\0\x01",
        ] {
            for format in [FontFormat::Ttf, FontFormat::Otf, FontFormat::Woff2] {
                assert_eq!(check(bytes, format), Err(ImportError::NotAFont));
            }
        }
    }

    #[test]
    fn the_first_bytes_must_fit_the_extension() {
        assert_eq!(
            check(&good_woff2(), FontFormat::Ttf),
            Err(ImportError::NotAFont)
        );
        assert_eq!(
            check(&truetype(1), FontFormat::Woff2),
            Err(ImportError::NotAFont)
        );
    }

    #[test]
    fn a_collection_and_an_old_apple_font_are_refused() {
        for version in [0x7474_6366, 0x7472_7565] {
            let font = sfnt(
                version,
                &[
                    Table(b"cmap", vec![1; 8]),
                    Table(b"glyf", vec![1; 8]),
                    head(),
                ],
            );
            assert_eq!(check(&font, FontFormat::Ttf), Err(ImportError::NotAFont));
        }
    }

    #[test]
    fn a_font_cut_short_is_refused_wherever_it_is_cut() {
        let font = truetype(1);
        // Cut at every byte but the last padding of the last table.
        for length in 0..font.len() - 4 {
            assert_eq!(
                check(&font[..length], FontFormat::Ttf),
                Err(ImportError::NotAFont),
                "cut at {length}"
            );
        }
        let font = good_woff2();
        for length in 0..font.len() {
            assert_eq!(
                check(&font[..length], FontFormat::Woff2),
                Err(ImportError::NotAFont),
                "woff2 cut at {length}"
            );
        }
    }

    #[test]
    fn a_font_that_lies_about_its_tables_is_refused() {
        let font = truetype(1);
        let count = |n: u16| {
            let mut lie = font.clone();
            lie[4..6].copy_from_slice(&n.to_be_bytes());
            lie
        };
        for lie in [0, 5, 257, 1000, 0xFFFF] {
            assert_eq!(
                check(&count(lie), FontFormat::Ttf),
                Err(ImportError::NotAFont),
                "{lie}"
            );
        }
        // The first table: its offset and its length, written in the directory.
        let first = |offset: u32, length: u32| {
            let mut lie = font.clone();
            lie[12 + 8..12 + 12].copy_from_slice(&offset.to_be_bytes());
            lie[12 + 12..12 + 16].copy_from_slice(&length.to_be_bytes());
            lie
        };
        let real = u32::from_be_bytes([font[20], font[21], font[22], font[23]]);
        assert_eq!(check(&first(real, 8), FontFormat::Ttf), Ok(()));
        for (offset, length) in [
            (real, 0xFFFF_FFFF),
            (0xFFFF_FFFF, 8),
            (0xFFFF_FFFF, 0xFFFF_FFFF),
            (real, 1 << 20),
            (small(font.len()), 1),
            (small::<u32>(font.len()) - 7, 8),
            (4, 8),
            (0, 8),
        ] {
            assert_eq!(
                check(&first(offset, length), FontFormat::Ttf),
                Err(ImportError::NotAFont),
                "{offset} {length}"
            );
        }
    }

    #[test]
    fn a_directory_of_256_tables_is_taken_and_one_of_257_is_not() {
        let many = |count: usize| {
            let mut tables = vec![
                Table(b"cmap", vec![1; 8]),
                Table(b"glyf", vec![1; 8]),
                head(),
            ];
            tables.extend((0..count - 3).map(|_| Table(b"zzzz", vec![1; 4])));
            sfnt(TRUE_TYPE, &tables)
        };
        assert_eq!(check(&many(256), FontFormat::Ttf), Ok(()));
        assert_eq!(
            check(&many(257), FontFormat::Ttf),
            Err(ImportError::NotAFont)
        );
        let mut none = truetype(1);
        none[4..6].copy_from_slice(&0u16.to_be_bytes());
        assert_eq!(check(&none, FontFormat::Ttf), Err(ImportError::NotAFont));
    }

    #[test]
    fn the_limit_is_twenty_mebibytes() {
        assert_eq!(MAX_BYTES, 20 * 1024 * 1024);
    }

    #[test]
    fn each_format_has_its_extension_and_its_media_type() {
        let formats = [
            (FontFormat::Ttf, "ttf", "font/ttf"),
            (FontFormat::Otf, "otf", "font/otf"),
            (FontFormat::Woff2, "woff2", "font/woff2"),
        ];
        for (format, extension, media_type) in formats {
            assert_eq!(format.extension(), extension);
            assert_eq!(format.media_type(), media_type);
            assert_eq!(
                FontFormat::of(Path::new(&format!("a.{extension}"))),
                Some(format)
            );
        }
    }

    #[test]
    fn a_table_may_end_where_the_file_ends() {
        let font = sfnt(
            TRUE_TYPE,
            &[
                Table(b"cmap", vec![1; 8]),
                Table(b"glyf", vec![1; 8]),
                head(),
            ],
        );
        assert_eq!(check(&font, FontFormat::Ttf), Ok(()));
        assert_eq!(check(&font[..font.len()], FontFormat::Ttf), Ok(()));
    }

    #[test]
    fn a_font_needs_its_head_its_cmap_and_its_outlines() {
        let without = |gone: &[u8; 4]| {
            let mut tables = vec![
                Table(b"cmap", vec![1; 8]),
                Table(b"glyf", vec![1; 8]),
                head(),
            ];
            tables.retain(|Table(tag, _)| *tag != gone);
            sfnt(TRUE_TYPE, &tables)
        };
        for gone in [b"head", b"cmap", b"glyf"] {
            assert_eq!(
                check(&without(gone), FontFormat::Ttf),
                Err(ImportError::NotAFont)
            );
        }
    }

    #[test]
    fn the_head_table_must_have_its_magic_number_and_its_size() {
        let mut wrong = vec![0; 54];
        wrong[12..16].copy_from_slice(&(HEAD_MAGIC + 1).to_be_bytes());
        // Too short, with the magic number where it should be.
        let mut short = vec![0; 53];
        short[12..16].copy_from_slice(&HEAD_MAGIC.to_be_bytes());
        for data in [wrong, short] {
            let font = sfnt(
                TRUE_TYPE,
                &[
                    Table(b"cmap", vec![1; 8]),
                    Table(b"glyf", vec![1; 8]),
                    Table(b"head", data),
                ],
            );
            assert_eq!(check(&font, FontFormat::Ttf), Err(ImportError::NotAFont));
        }
    }

    #[test]
    fn a_woff2_that_lies_about_its_header_is_refused() {
        let real = small::<u32>(good_woff2().len());
        for length in [real - 1, real + 1, 0, 0xFFFF_FFFF] {
            let lie = woff2(Some(length), TRUE_TYPE, 9, 100);
            assert_eq!(
                check(&lie, FontFormat::Woff2),
                Err(ImportError::NotAFont),
                "{length}"
            );
        }
        for tables in [0, 257, 0xFFFF] {
            let lie = woff2(None, TRUE_TYPE, tables, 100);
            assert_eq!(
                check(&lie, FontFormat::Woff2),
                Err(ImportError::NotAFont),
                "{tables}"
            );
        }
        for compressed in [0, 101, 0xFFFF_FFFF] {
            let lie = woff2(None, TRUE_TYPE, 9, compressed);
            assert_eq!(
                check(&lie, FontFormat::Woff2),
                Err(ImportError::NotAFont),
                "{compressed}"
            );
        }
        let lie = woff2(None, 0x1234_5678, 9, 100);
        assert_eq!(check(&lie, FontFormat::Woff2), Err(ImportError::NotAFont));
        // An unpacked size too small for its own directory of tables: 9 tables
        // need 12 + 9 * 16 = 156 bytes.
        for (size, fits) in [(11u32, false), (155, false), (156, true)] {
            let mut lie = good_woff2();
            lie[16..20].copy_from_slice(&size.to_be_bytes());
            let expected = if fits {
                Ok(())
            } else {
                Err(ImportError::NotAFont)
            };
            assert_eq!(check(&lie, FontFormat::Woff2), expected, "{size}");
        }
        // The reserved field is zero.
        for at in [14, 15] {
            let mut lie = good_woff2();
            lie[at] = 1;
            assert_eq!(
                check(&lie, FontFormat::Woff2),
                Err(ImportError::NotAFont),
                "{at}"
            );
        }
        // The compressed data is the whole of the body, and no more.
        assert_eq!(
            check(&woff2(None, OPEN_TYPE, 9, 100), FontFormat::Woff2),
            Ok(())
        );
    }

    #[test]
    fn what_is_read_stops_at_the_limit_whatever_the_length_said() {
        // A file that never ends, such as a device: the read stops.
        assert_eq!(read_limited(io::repeat(0)), Err(ImportError::TooLarge));
        let at_the_limit = io::repeat(0).take(MAX_BYTES);
        assert_eq!(
            read_limited(at_the_limit).map(|bytes| bytes.len() as u64),
            Ok(MAX_BYTES)
        );
        let beyond = io::repeat(0).take(MAX_BYTES + 1);
        assert_eq!(read_limited(beyond), Err(ImportError::TooLarge));
    }

    #[test]
    fn a_read_that_fails_is_unreadable_with_its_kind() {
        struct Failing;
        impl Read for Failing {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        }
        assert_eq!(
            read_limited(Failing),
            Err(ImportError::Unreadable(io::ErrorKind::PermissionDenied))
        );
    }

    fn folder() -> Result<tempfile::TempDir, Box<dyn Error>> {
        Ok(tempfile::tempdir()?)
    }

    #[test]
    fn a_file_is_read_by_its_extension_in_any_case_and_its_bytes() -> TestResult {
        let dir = folder()?;
        for (name, bytes, format) in [
            ("Noto.ttf", truetype(1), FontFormat::Ttf),
            ("Noto.TTF", truetype(1), FontFormat::Ttf),
            ("Noto.otf", truetype(1), FontFormat::Otf),
            ("Noto.Woff2", good_woff2(), FontFormat::Woff2),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, &bytes)?;
            assert_eq!(read_font(&path), Ok((format, bytes)), "{name}");
        }
        Ok(())
    }

    #[test]
    fn a_text_called_ttf_and_a_font_called_something_else_are_not_fonts() -> TestResult {
        let dir = folder()?;
        let text = dir.path().join("poem.ttf");
        fs::write(&text, "roses are red")?;
        assert_eq!(read_font(&text), Err(ImportError::NotAFont));
        for name in ["font.txt", "font", "font.ttf.zip", "font.woff", ".ttf"] {
            let path = dir.path().join(name);
            fs::write(&path, truetype(1))?;
            assert_eq!(read_font(&path), Err(ImportError::NotAFont), "{name}");
        }
        Ok(())
    }

    /// A good TrueType font with the table `fvar`.
    fn variable_truetype() -> Vec<u8> {
        sfnt(
            TRUE_TYPE,
            &[
                Table(b"cmap", vec![1; 8]),
                Table(b"fvar", vec![1; 8]),
                Table(b"glyf", vec![1; 8]),
                head(),
            ],
        )
    }

    /// A WOFF2 file with these entries in its directory.
    fn woff2_of(entries: &[&[u8]]) -> Vec<u8> {
        woff2_with(
            None,
            TRUE_TYPE,
            small(entries.len()),
            100,
            &entries.concat(),
        )
    }

    #[test]
    fn a_font_is_variable_when_it_has_the_table_fvar() {
        assert!(!is_variable(&truetype(1), FontFormat::Ttf));
        assert!(is_variable(&variable_truetype(), FontFormat::Ttf));
        // The bytes tell, not the extension.
        assert!(is_variable(&variable_truetype(), FontFormat::Otf));
        let open_type = |extra: Vec<Table>| {
            let mut tables = vec![
                Table(b"CFF ", vec![1; 8]),
                Table(b"cmap", vec![1; 8]),
                head(),
            ];
            tables.extend(extra);
            sfnt(OPEN_TYPE, &tables)
        };
        assert!(!is_variable(&open_type(vec![]), FontFormat::Otf));
        assert!(is_variable(
            &open_type(vec![Table(b"fvar", vec![1; 8])]),
            FontFormat::Otf
        ));
        // A table that only looks like it is not it.
        for tag in [b"fvaR", b"Fvar", b"avar", b"gvar"] {
            let font = sfnt(
                TRUE_TYPE,
                &[
                    Table(b"cmap", vec![1; 8]),
                    Table(tag, vec![1; 8]),
                    Table(b"glyf", vec![1; 8]),
                    head(),
                ],
            );
            assert!(!is_variable(&font, FontFormat::Ttf), "{tag:?}");
        }
        // The last of a directory counts, and a lie about the count does not
        // reach beyond the bytes.
        let mut last = variable_truetype();
        last[4..6].copy_from_slice(&0xFFFFu16.to_be_bytes());
        assert!(is_variable(&last, FontFormat::Ttf));
        assert!(!is_variable(&[], FontFormat::Ttf));
        assert!(!is_variable(&[0, 1, 0, 0], FontFormat::Ttf));
    }

    #[test]
    fn a_woff2_is_variable_when_its_directory_has_fvar_by_number_or_by_name() {
        let name: &[u8] = &[5, 0x10];
        assert!(!is_variable(&woff2_of(&[name, name]), FontFormat::Woff2));
        // By its number, 47.
        let by_number: &[u8] = &[47, 0x10];
        assert!(is_variable(
            &woff2_of(&[name, by_number]),
            FontFormat::Woff2
        ));
        // By its name, written out after the number 63.
        let by_name: &[u8] = &[63, b'f', b'v', b'a', b'r', 0x10];
        assert!(is_variable(&woff2_of(&[by_name]), FontFormat::Woff2));
        let other_name: &[u8] = &[63, b'f', b'v', b'a', b'R', 0x10];
        assert!(!is_variable(&woff2_of(&[other_name]), FontFormat::Woff2));
        // `glyf` and `loca` carry a second length when they are transformed (the
        // version 0), by number or by name: fvar is found after them.
        let glyf: &[u8] = &[10, 0x20, 0x20];
        let loca: &[u8] = &[11, 0x20, 0x00];
        let glyf_by_name: &[u8] = &[63, b'g', b'l', b'y', b'f', 0x20, 0x20];
        for before in [glyf, loca, glyf_by_name] {
            assert!(
                is_variable(&woff2_of(&[before, by_number]), FontFormat::Woff2),
                "{before:?}"
            );
        }
        // The version 3 of those has no second length, and another table has
        // one when its version is not 0.
        let glyf_not_transformed: &[u8] = &[0xC0 | 0x0A, 0x20];
        let name_transformed: &[u8] = &[0x40 | 5, 0x20, 0x20];
        assert!(is_variable(
            &woff2_of(&[glyf_not_transformed, name_transformed, by_number]),
            FontFormat::Woff2
        ));
        // A length of several bytes (0x81 0x00 is 128), up to five.
        let long: &[u8] = &[5, 0x81, 0x00];
        let longest: &[u8] = &[5, 0x81, 0x80, 0x80, 0x80, 0x00];
        assert!(is_variable(
            &woff2_of(&[long, longest, by_number]),
            FontFormat::Woff2
        ));
        // fvar transformed counts too, and has the second length.
        let transformed: &[u8] = &[0x40 | 0x2F, 0x10, 0x10];
        assert!(is_variable(&woff2_of(&[transformed]), FontFormat::Woff2));
    }

    #[test]
    fn a_woff2_whose_directory_does_not_fit_its_bytes_is_refused() {
        let name: &[u8] = &[5, 0x10];
        assert_eq!(check(&woff2_of(&[name, name]), FontFormat::Woff2), Ok(()));
        // A length of six bytes, or that starts with a zero, is not one.
        let six: &[u8] = &[5, 0x81, 0x80, 0x80, 0x80, 0x80, 0x00];
        let zero: &[u8] = &[5, 0x80, 0x01];
        // The own name of a table cut short by the end of the file.
        for entry in [six, zero] {
            assert_eq!(
                check(&woff2_of(&[entry]), FontFormat::Woff2),
                Err(ImportError::NotAFont),
                "{entry:?}"
            );
        }
        // More tables than the directory has: the walk goes past what the file
        // holds and stops.
        let lie = woff2_with(None, TRUE_TYPE, 256, 100, &[5, 0x10].repeat(10));
        assert_eq!(check(&lie, FontFormat::Woff2), Err(ImportError::NotAFont));
        // What is compressed cannot start before the directory ends.
        let crowded = woff2_with(None, TRUE_TYPE, 2, 100, &[5, 0x10].repeat(2));
        assert_eq!(check(&crowded, FontFormat::Woff2), Ok(()));
        let one_more = woff2_with(None, TRUE_TYPE, 2, 101, &[5, 0x10].repeat(2));
        assert_eq!(
            check(&one_more, FontFormat::Woff2),
            Err(ImportError::NotAFont)
        );
        // The file ends in the middle of the last entry.
        let mut cut = woff2_with(None, TRUE_TYPE, 1, 1, &[63, b'f']);
        cut.truncate(WOFF2_HEADER + 2);
        let length = small::<u32>(cut.len());
        cut[8..12].copy_from_slice(&length.to_be_bytes());
        assert_eq!(check(&cut, FontFormat::Woff2), Err(ImportError::NotAFont));
    }

    #[test]
    fn a_copy_knows_whether_the_font_is_variable_and_the_list_keeps_it() -> TestResult {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let mine = dir.path().join("mine");
        fs::create_dir_all(&mine)?;
        fs::write(mine.join("Static.ttf"), truetype(1))?;
        fs::write(mine.join("Variable.ttf"), variable_truetype())?;
        fs::write(mine.join("Variable Web.woff2"), woff2_of(&[&[47, 0x10]]))?;
        fs::write(mine.join("Static Web.woff2"), woff2_of(&[&[5, 0x10]]))?;
        let open_type = sfnt(
            OPEN_TYPE,
            &[
                Table(b"CFF ", vec![1; 8]),
                Table(b"cmap", vec![1; 8]),
                Table(b"fvar", vec![1; 8]),
                head(),
            ],
        );
        fs::write(mine.join("Variable Open.otf"), open_type)?;
        for (name, variable) in [
            ("Static.ttf", false),
            ("Variable.ttf", true),
            ("Static Web.woff2", false),
            ("Variable Web.woff2", true),
            ("Variable Open.otf", true),
        ] {
            assert_eq!(copy(&fonts, &mine.join(name))?.variable, variable, "{name}");
            let entry = imported(&mut connection, &fonts, &mine.join(name))?;
            let FontSource::File {
                variable: listed, ..
            } = entry.source
            else {
                panic!("a file")
            };
            assert_eq!(listed, variable, "{name}");
        }
        // It is kept in the list, and back from the dead with the font.
        let again = list(&connection, &fonts)?;
        assert_eq!(
            again
                .iter()
                .map(|entry| matches!(entry.source, FontSource::File { variable: true, .. }))
                .collect::<Vec<_>>(),
            [false, true, false, true, true]
        );
        let gone = removed(&mut connection, &fonts, "Variable")?;
        restored(&mut connection, &gone)?;
        assert_eq!(
            list(&connection, &fonts)?,
            again.clone().into_iter().collect::<Vec<_>>()
        );
        let text = raw(&connection)?.unwrap_or_default();
        assert_eq!(text.matches(r#""variable":true"#).count(), 3, "{text}");
        // An installed family has no file and is not variable, written or not.
        assert!(!text.contains(r#""variable":false"#));
        // A font that was stored before the field is a static one.
        put(
            &connection,
            r#"[{"family":"Old","file":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.ttf"}]"#,
        )?;
        assert!(matches!(
            list(&connection, &fonts)?[0].source,
            FontSource::File {
                variable: false,
                ..
            }
        ));
        Ok(())
    }

    /// The name that `copy` gives a copy of `unique`, and the file written.
    fn copy_of(folder: &Path, unique: u8) -> Result<String, Box<dyn Error>> {
        let bytes = truetype(unique);
        let name = format!("{}.ttf", digest(&bytes));
        fs::create_dir_all(folder)?;
        fs::write(folder.join(&name), bytes)?;
        Ok(name)
    }

    fn names_in(folder: &Path) -> Result<Vec<String>, Box<dyn Error>> {
        let mut names = fs::read_dir(folder)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
        names.sort();
        Ok(names)
    }

    #[test]
    fn what_a_copy_is_called_is_what_sweep_knows() {
        let sum = digest(b"a");
        for extension in ["ttf", "otf", "woff2"] {
            assert!(is_copy_name(&format!("{sum}.{extension}")), "{extension}");
        }
        for bad in [
            format!("{}.ttf", &sum[1..]),
            format!("{sum}0.ttf"),
            format!("{}.ttf", sum.to_uppercase()),
            format!("{sum}.exe"),
            format!("{sum}.ttf.partial"),
            format!(".{sum}.ttf"),
            format!("{}g.ttf", &sum[1..]),
            "Noto Serif.ttf".to_owned(),
            String::new(),
        ] {
            assert!(!is_copy_name(&bad), "{bad}");
        }
    }

    #[test]
    fn the_copies_that_nobody_lists_leave_the_folder_and_nothing_else_does() -> TestResult {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let mine = dir.path().join("mine");
        let listed = imported(&mut connection, &fonts, &font_file(&mine, "Kept.ttf", 1)?)?;
        let FontSource::File { path: kept, .. } = &listed.source else {
            panic!("a file")
        };
        let kept_name = names_in(&fonts)?;
        let nobody = copy_of(&fonts, 2)?;
        // The file of a font that was removed: its Undo does not live past the app.
        imported(
            &mut connection,
            &fonts,
            &font_file(&mine, "Removed.ttf", 3)?,
        )?;
        removed(&mut connection, &fonts, "Removed")?;
        // What a version that is not this one wrote, and what is not a copy.
        let newer = copy_of(&fonts, 4)?;
        put(
            &connection,
            &format!(
                r#"[{{"family":"Kept","file":"{}"}},{{"family":"Newer","file":"{newer}","pinned":true}},{{"family":"Odd","file":7}},7]"#,
                kept_name[0]
            ),
        )?;
        fs::write(fonts.join("Noto Serif.ttf"), "somebody put it here")?;
        fs::write(fonts.join(format!(".{nobody}-1.partial")), "half")?;
        fs::create_dir(fonts.join(format!("{}.otf", digest(b"a folder"))))?;
        std::os::unix::fs::symlink(
            dir.path().join("outside"),
            fonts.join(format!("{}.otf", digest(b"a link"))),
        )?;
        let before = names_in(&fonts)?;

        // The copy of nobody and that of the removed font go: two.
        assert_eq!(sweep(&connection, &fonts)?, 2);
        let after = names_in(&fonts)?;
        assert_eq!(before.len() - after.len(), 2);
        assert!(!after.contains(&nobody));
        assert!(after.contains(&newer));
        for stays in [
            kept_name[0].clone(),
            "Noto Serif.ttf".to_owned(),
            format!(".{nobody}-1.partial"),
            format!("{}.otf", digest(b"a folder")),
            format!("{}.otf", digest(b"a link")),
        ] {
            assert!(after.contains(&stays), "{stays}");
        }
        assert!(kept.exists());
        // Once is enough: a second time finds nothing, and the list is as it was.
        assert_eq!(sweep(&connection, &fonts)?, 0);
        assert_eq!(names_in(&fonts)?, after);
        Ok(())
    }

    #[test]
    fn a_list_that_does_not_read_whole_leaves_the_folder_as_it_is() -> TestResult {
        let (connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let name = copy_of(&fonts, 1)?;
        for value in [r#"{"version":2}"#, r#"[{"family":"Fira"#] {
            connection.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [FONTS.key(), value],
            )?;
            assert_eq!(sweep(&connection, &fonts)?, 0);
            assert_eq!(names_in(&fonts)?, std::slice::from_ref(&name));
        }
        // A list that is whole and empty takes the copy, a folder that is not
        // there is nothing to do.
        put(&connection, "[]")?;
        assert_eq!(sweep(&connection, &fonts)?, 1);
        assert_eq!(sweep(&connection, &dir.path().join("none"))?, 0);
        Ok(())
    }

    #[test]
    fn a_pipe_with_a_font_name_is_not_a_font_and_holds_nothing() -> TestResult {
        let dir = folder()?;
        let pipe = dir.path().join("Noto Serif.ttf");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status()?;
        assert!(made.success());
        // Nobody writes to it: opened by the name it would wait for ever.
        assert_eq!(read_font(&pipe), Err(ImportError::NotAFont));
        Ok(())
    }

    #[test]
    fn the_handle_that_is_open_says_whether_the_file_is_a_regular_one() -> TestResult {
        let dir = folder()?;
        let pipe = dir.path().join("pipe");
        assert!(std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()?
            .success());
        let regular = dir.path().join("regular");
        fs::write(&regular, "bytes")?;
        assert!(open_regular(&regular)?.is_some());
        assert!(open_regular(&pipe)?.is_none());
        assert!(open_regular(dir.path())?.is_none());
        assert_eq!(
            open_regular(&dir.path().join("none"))
                .map_err(|error| error.kind())
                .err(),
            Some(io::ErrorKind::NotFound)
        );
        // A pipe in the place of a shipped or imported font is not served.
        let font = file("pipe.ttf");
        assert!(std::process::Command::new("mkfifo")
            .arg(dir.path().join(font.as_str()))
            .status()?
            .success());
        assert_eq!(read(dir.path(), dir.path(), &font), Ok(None));
        Ok(())
    }

    #[test]
    fn a_file_that_is_not_there_is_unreadable_and_a_folder_is_not_a_font() -> TestResult {
        let dir = folder()?;
        assert_eq!(
            read_font(&dir.path().join("gone.ttf")),
            Err(ImportError::Unreadable(io::ErrorKind::NotFound))
        );
        let folder_named_ttf = dir.path().join("folder.ttf");
        fs::create_dir(&folder_named_ttf)?;
        assert_eq!(read_font(&folder_named_ttf), Err(ImportError::NotAFont));
        Ok(())
    }

    #[test]
    fn a_file_over_twenty_megabytes_is_too_large_and_one_at_the_limit_is_read() -> TestResult {
        let dir = folder()?;
        let path = dir.path().join("big.ttf");
        let file = fs::File::create(&path)?;
        file.set_len(MAX_BYTES + 1)?;
        assert_eq!(read_font(&path), Err(ImportError::TooLarge));
        file.set_len(MAX_BYTES)?;
        // At the limit it is read whole, and its zeros are not a font.
        assert_eq!(read_font(&path), Err(ImportError::NotAFont));
        Ok(())
    }

    #[test]
    fn the_family_is_the_name_of_the_file_without_its_extension() {
        let family = |name: &str| family_of(Path::new(name)).map(|f| f.as_str().to_owned());
        assert_eq!(family("Noto Serif.ttf").as_deref(), Some("Noto Serif"));
        assert_eq!(
            family("/home/me/Fonts/Vollkorn-Regular.woff2").as_deref(),
            Some("Vollkorn-Regular")
        );
        assert_eq!(family("  padded  .otf").as_deref(), Some("padded"));
        assert_eq!(family("two.dots.ttf").as_deref(), Some("two.dots"));
        assert_eq!(family("\u{7}\u{8}.ttf"), None);
        assert_eq!(family("a\u{7}b.ttf").as_deref(), Some("ab"));
        // The marks of direction and the characters of no width show nothing and
        // change what is around them: they are taken out.
        assert_eq!(
            family("Noto\u{202E}Serif.ttf").as_deref(),
            Some("NotoSerif")
        );
        assert_eq!(
            family("\u{2067}Fira\u{200B} Sans\u{FEFF}.ttf").as_deref(),
            Some("Fira Sans")
        );
        // A name of nothing that shows has no family: the caller takes the sum.
        for name in [
            "\u{200B}.ttf",
            "\u{202E}\u{200F}.ttf",
            " \u{200B} .otf",
            "\u{2060}\u{FEFF}.ttf",
        ] {
            assert_eq!(family(name), None, "{name:?}");
        }
        let long = format!("{}.ttf", "x".repeat(300));
        assert_eq!(family(&long).map(|f| f.len()), Some(FontFamily::MAX_CHARS));
    }

    #[test]
    fn what_cannot_be_read_says_why_without_a_path() {
        assert_eq!(ReaderError::from(ImportError::NotAFont), ReaderError::Font);
        assert_eq!(
            ReaderError::from(ImportError::TooLarge),
            ReaderError::FontTooLarge
        );
        assert_eq!(
            ReaderError::from(ImportError::Unreadable(io::ErrorKind::NotFound)),
            ReaderError::Io(io::ErrorKind::NotFound)
        );
        assert_eq!(
            ReaderError::from(ImportError::WriteFailed(io::ErrorKind::FileTooLarge)),
            ReaderError::Io(io::ErrorKind::FileTooLarge)
        );
    }

    #[test]
    fn the_digest_is_the_sha256_in_lower_case_hexadecimal() {
        assert_eq!(
            digest(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(digest(b"").len(), 64);
    }

    #[test]
    fn a_write_makes_the_folder_and_leaves_one_file_and_replaces_one() -> TestResult {
        let dir = folder()?;
        let inside = dir.path().join("fonts/inner");
        write_whole(&inside, "a.ttf", b"one")?;
        write_whole(&inside, "a.ttf", b"two")?;
        let names: Vec<_> = fs::read_dir(&inside)?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<Result<_, _>>()?;
        assert_eq!(names, ["a.ttf"]);
        assert_eq!(fs::read(inside.join("a.ttf"))?, b"two");
        Ok(())
    }

    #[test]
    fn a_write_that_cannot_take_its_place_leaves_nothing_of_its_own() -> TestResult {
        let dir = folder()?;
        // A folder where the file goes.
        fs::create_dir_all(dir.path().join("a.ttf"))?;
        assert_eq!(
            write_whole(dir.path(), "a.ttf", b"bytes"),
            Err(ImportError::WriteFailed(io::ErrorKind::IsADirectory))
        );
        let names: Vec<_> = fs::read_dir(dir.path())?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<Result<_, _>>()?;
        assert_eq!(names, ["a.ttf"]);
        Ok(())
    }

    #[test]
    fn a_folder_that_is_a_file_is_a_write_that_failed() -> TestResult {
        let dir = folder()?;
        let file = dir.path().join("fonts");
        fs::write(&file, "a file")?;
        let failed = write_whole(&file, "a.ttf", b"x");
        assert!(
            matches!(failed, Err(ImportError::WriteFailed(_))),
            "{failed:?}"
        );
        Ok(())
    }

    /// Set, with the folder, in the process that
    /// `a_write_on_a_full_disk_keeps_what_was_there_and_leaves_nothing` starts.
    const FULL_DISK: &str = "LECTERN_TEST_FONT_FOLDER";

    /// The test runs itself again in a process that cannot write one byte to a
    /// file, as on a full disk (LIC-009).
    #[test]
    fn a_write_on_a_full_disk_keeps_what_was_there_and_leaves_nothing() -> TestResult {
        if let Ok(folder) = std::env::var(FULL_DISK) {
            let result = write_whole(Path::new(&folder), "a.ttf", b"new bytes");
            assert_eq!(
                result,
                Err(ImportError::WriteFailed(io::ErrorKind::FileTooLarge))
            );
            let second = write_whole(Path::new(&folder), "b.ttf", b"new bytes");
            assert_eq!(
                second,
                Err(ImportError::WriteFailed(io::ErrorKind::FileTooLarge))
            );
            return Ok(());
        }
        let dir = folder()?;
        fs::write(dir.path().join("a.ttf"), "what was there")?;
        let output = std::process::Command::new("sh")
            .args(["-c", r#"trap '' XFSZ; ulimit -f 0; exec "$@""#, "sh"])
            .arg(std::env::current_exe()?)
            .args([
                "--exact",
                "reader::fonts::tests::a_write_on_a_full_disk_keeps_what_was_there_and_leaves_nothing",
            ])
            .env(FULL_DISK, dir.path())
            .output()?;
        let shown = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{shown}");
        assert!(shown.contains("1 passed"), "{shown}");
        let names: Vec<_> = fs::read_dir(dir.path())?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<Result<_, _>>()?;
        assert_eq!(names, ["a.ttf"]);
        assert_eq!(fs::read(dir.path().join("a.ttf"))?, b"what was there");
        Ok(())
    }

    // --- The list -------------------------------------------------------------

    use crate::library::testing::empty_library;

    fn family(name: &str) -> FontFamily {
        FontFamily::new(name).expect("a family")
    }

    /// A font file called `name` in a folder of its own, with bytes that
    /// `unique` makes different from another's.
    fn font_file(dir: &Path, name: &str, unique: u8) -> Result<PathBuf, Box<dyn Error>> {
        fs::create_dir_all(dir)?;
        let path = dir.join(name);
        fs::write(&path, truetype(unique))?;
        Ok(path)
    }

    /// The names of the files in `folder`, which may not be there.
    fn names(folder: &Path) -> Result<Vec<String>, Box<dyn Error>> {
        let mut names = Vec::new();
        if folder.exists() {
            for entry in fs::read_dir(folder)? {
                names.push(entry?.file_name().to_string_lossy().into_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    /// Copies and imports `name`, as the core does, with a transaction between.
    fn imported(
        connection: &mut Connection,
        folder: &Path,
        source: &Path,
    ) -> Result<FontEntry, ReaderError> {
        let copied = copy(folder, source)?;
        let transaction = connection.transaction().map_err(LibraryError::from)?;
        let entry = import(&transaction, folder, &copied)?;
        transaction.commit().map_err(LibraryError::from)?;
        Ok(entry)
    }

    fn added(connection: &mut Connection, name: &str) -> Result<FontEntry, ReaderError> {
        let transaction = connection.transaction().map_err(LibraryError::from)?;
        let entry = add_installed(&transaction, &family(name))?;
        transaction.commit().map_err(LibraryError::from)?;
        Ok(entry)
    }

    fn families(connection: &Connection, folder: &Path) -> Result<Vec<String>, ReaderError> {
        Ok(list(connection, folder)?
            .iter()
            .map(|entry| entry.family.as_str().to_owned())
            .collect())
    }

    #[test]
    fn nothing_is_added_at_first() -> TestResult {
        let connection = empty_library()?;
        assert_eq!(list(&connection, Path::new("/nonexistent")), Ok(Vec::new()));
        Ok(())
    }

    #[test]
    fn a_family_of_the_computer_is_added_at_the_end_and_listed_as_installed() -> TestResult {
        let mut connection = empty_library()?;
        let first = added(&mut connection, "Noto Serif")?;
        assert_eq!(first.family, family("Noto Serif"));
        assert_eq!(first.source, FontSource::Installed);
        added(&mut connection, "Fira Sans")?;
        assert_eq!(
            families(&connection, Path::new("/nonexistent"))?,
            ["Noto Serif", "Fira Sans"]
        );
        Ok(())
    }

    #[test]
    fn a_family_that_is_there_or_ships_cannot_be_added_again() -> TestResult {
        let mut connection = empty_library()?;
        added(&mut connection, "Noto Serif")?;
        // The page matches a family without regard to case.
        for name in [
            "Noto Serif",
            "noto serif",
            "NOTO SERIF",
            "Literata",
            "source serif 4",
        ] {
            assert_eq!(
                added(&mut connection, name),
                Err(ReaderError::FontDuplicate),
                "{name}"
            );
        }
        for name in [
            "Inter Variable",
            "Atkinson Hyperlegible Next",
            "Lexend",
            "lexend",
            "Charis",
            "Newsreader",
        ] {
            assert_eq!(
                added(&mut connection, name),
                Err(ReaderError::FontDuplicate),
                "{name}"
            );
        }
        assert_eq!(families(&connection, Path::new("/x"))?, ["Noto Serif"]);
        Ok(())
    }

    #[test]
    fn a_file_is_copied_by_its_sum_and_imported_with_the_name_the_person_gave_it() -> TestResult {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let source = font_file(&dir.path().join("mine"), "iA Writer Duospace.TTF", 1)?;

        let copied = copy(&fonts, &source)?;
        let sum = digest(&truetype(1));
        assert_eq!(copied.file.as_str(), format!("{sum}.ttf"));
        assert_eq!(copied.family, family("iA Writer Duospace"));
        assert_eq!(names(&fonts)?, [format!("{sum}.ttf")]);
        assert_eq!(fs::read(fonts.join(copied.file.as_str()))?, truetype(1));
        // The list is not touched by the copy.
        assert_eq!(list(&connection, &fonts), Ok(Vec::new()));

        let entry = imported(&mut connection, &fonts, &source)?;
        assert_eq!(entry.family, family("iA Writer Duospace"));
        assert_eq!(
            entry.source,
            FontSource::File {
                file: copied.file.clone(),
                path: fonts.join(copied.file.as_str()),
                status: FontStatus::Present,
                variable: false,
            }
        );
        assert_eq!(list(&connection, &fonts), Ok(vec![entry]));
        Ok(())
    }

    #[test]
    fn the_copy_has_nothing_of_the_persons_folders_in_its_name_or_its_family() -> TestResult {
        let dir = folder()?;
        let fonts = dir.path().join("fonts");
        let source = font_file(&dir.path().join("a secret folder"), "Vollkorn.otf", 2)?;
        let copied = copy(&fonts, &source)?;
        assert!(!copied.file.as_str().contains("secret"));
        assert_eq!(copied.file.format(), FontFormat::Otf);
        assert_eq!(copied.family, family("Vollkorn"));
        Ok(())
    }

    #[test]
    fn a_name_with_no_family_in_it_takes_the_first_digits_of_the_sum() -> TestResult {
        let dir = folder()?;
        let source = font_file(&dir.path().join("mine"), "\u{7}.ttf", 3)?;
        let copied = copy(&dir.path().join("fonts"), &source)?;
        assert_eq!(copied.family.as_str(), &digest(&truetype(3))[..8]);
        Ok(())
    }

    #[test]
    fn a_name_of_nothing_that_shows_takes_the_sum_and_one_with_marks_loses_them() -> TestResult {
        let dir = folder()?;
        let fonts = dir.path().join("fonts");
        let mine = dir.path().join("mine");
        let blank = copy(&fonts, &font_file(&mine, "\u{200B}.ttf", 4)?)?;
        assert_eq!(blank.family.as_str(), &digest(&truetype(4))[..8]);
        let turned = copy(&fonts, &font_file(&mine, "Noto\u{202E}Serif.ttf", 5)?)?;
        assert_eq!(turned.family.as_str(), "NotoSerif");
        Ok(())
    }

    #[test]
    fn what_is_not_a_font_is_refused_and_leaves_no_folder_behind() -> TestResult {
        let dir = folder()?;
        let fonts = dir.path().join("fonts");
        let text = dir.path().join("poem.ttf");
        fs::write(&text, "roses are red")?;
        assert_eq!(copy(&fonts, &text), Err(ReaderError::Font));
        let cut = dir.path().join("cut.ttf");
        fs::write(&cut, &truetype(1)[..40])?;
        assert_eq!(copy(&fonts, &cut), Err(ReaderError::Font));
        assert_eq!(
            copy(&fonts, &dir.path().join("gone.ttf")),
            Err(ReaderError::Io(io::ErrorKind::NotFound))
        );
        assert!(!fonts.exists());
        Ok(())
    }

    #[test]
    fn a_file_over_the_limit_is_too_large() -> TestResult {
        let dir = folder()?;
        let big = dir.path().join("big.ttf");
        fs::File::create(&big)?.set_len(MAX_BYTES + 1)?;
        assert_eq!(
            copy(&dir.path().join("fonts"), &big),
            Err(ReaderError::FontTooLarge)
        );
        assert!(!dir.path().join("fonts").exists());
        Ok(())
    }

    #[test]
    fn the_same_bytes_or_the_same_family_twice_is_a_duplicate() -> TestResult {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let mine = dir.path().join("mine");
        let first = font_file(&mine, "Noto Serif.ttf", 1)?;
        imported(&mut connection, &fonts, &first)?;

        // The same bytes under another name.
        let renamed = font_file(&mine, "Another Name.ttf", 1)?;
        assert_eq!(
            imported(&mut connection, &fonts, &renamed),
            Err(ReaderError::FontDuplicate)
        );
        // Other bytes under the same family name, in any case.
        let other = font_file(&mine.join("elsewhere"), "noto serif.otf", 2)?;
        assert_eq!(
            imported(&mut connection, &fonts, &other),
            Err(ReaderError::FontDuplicate)
        );
        // A family of the computer that has that name.
        added(&mut connection, "Fira Sans")?;
        let fira = font_file(&mine.join("again"), "Fira Sans.ttf", 3)?;
        assert_eq!(
            imported(&mut connection, &fonts, &fira),
            Err(ReaderError::FontDuplicate)
        );
        // One of the seven.
        let literata = font_file(&mine.join("six"), "Literata.ttf", 4)?;
        assert_eq!(
            imported(&mut connection, &fonts, &literata),
            Err(ReaderError::FontDuplicate)
        );

        assert_eq!(families(&connection, &fonts)?, ["Noto Serif", "Fira Sans"]);
        Ok(())
    }

    #[test]
    fn an_import_that_the_transaction_does_not_commit_is_not_listed() -> TestResult {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let source = font_file(&dir.path().join("mine"), "Noto Serif.ttf", 1)?;
        let copied = copy(&fonts, &source)?;
        {
            let transaction = connection.transaction()?;
            import(&transaction, &fonts, &copied)?;
            // The transaction is dropped: rolled back.
        }
        assert_eq!(list(&connection, &fonts), Ok(Vec::new()));
        // The copy stays, as nothing is deleted, and importing again lands on it.
        assert_eq!(names(&fonts)?.len(), 1);
        assert_eq!(
            imported(&mut connection, &fonts, &source)?.family,
            family("Noto Serif")
        );
        assert_eq!(names(&fonts)?.len(), 1);
        Ok(())
    }

    #[test]
    fn a_file_that_goes_away_is_missing_and_comes_back_when_the_file_does() -> TestResult {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let source = font_file(&dir.path().join("mine"), "Noto Serif.ttf", 1)?;
        let entry = imported(&mut connection, &fonts, &source)?;
        let FontSource::File { path, .. } = &entry.source else {
            panic!("a file")
        };
        let status = |connection: &Connection| -> Result<FontStatus, Box<dyn Error>> {
            match list(connection, &fonts)?.remove(0).source {
                FontSource::File { status, .. } => Ok(status),
                FontSource::Installed => Err("installed".into()),
            }
        };
        assert_eq!(status(&connection)?, FontStatus::Present);
        let kept = fs::read(path)?;
        fs::remove_file(path)?;
        assert_eq!(status(&connection)?, FontStatus::Missing);
        // A folder in its place is no font either.
        fs::create_dir(path)?;
        assert_eq!(status(&connection)?, FontStatus::Missing);
        fs::remove_dir(path)?;
        fs::write(path, kept)?;
        assert_eq!(status(&connection)?, FontStatus::Present);
        Ok(())
    }

    #[test]
    fn a_link_in_the_place_of_the_file_is_missing() -> TestResult {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let source = font_file(&dir.path().join("mine"), "Noto Serif.ttf", 1)?;
        let entry = imported(&mut connection, &fonts, &source)?;
        let FontSource::File { path, .. } = entry.source else {
            panic!("a file")
        };
        fs::remove_file(&path)?;
        std::os::unix::fs::symlink(&source, &path)?;
        assert!(matches!(
            list(&connection, &fonts)?[0].source,
            FontSource::File {
                status: FontStatus::Missing,
                ..
            }
        ));
        Ok(())
    }

    #[test]
    fn a_copy_says_whether_the_file_was_there_before() -> TestResult {
        let dir = folder()?;
        let fonts = dir.path().join("fonts");
        let source = font_file(&dir.path().join("mine"), "Noto Serif.ttf", 1)?;
        assert!(!copy(&fonts, &source)?.existed);
        assert!(copy(&fonts, &source)?.existed);
        // A folder in the place of the file is not a file that was there.
        let other = font_file(&dir.path().join("mine"), "Other.ttf", 2)?;
        fs::create_dir_all(fonts.join(format!("{}.ttf", digest(&truetype(2)))))?;
        assert_eq!(
            copy(&fonts, &other),
            Err(ReaderError::Io(io::ErrorKind::IsADirectory))
        );
        Ok(())
    }

    #[test]
    fn importing_again_a_font_that_was_missing_brings_it_back_and_a_font_that_was_there_is_a_duplicate(
    ) -> TestResult {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let source = font_file(&dir.path().join("mine"), "Noto Serif.ttf", 1)?;
        added(&mut connection, "Fira Sans")?;
        let entry = imported(&mut connection, &fonts, &source)?;
        let FontSource::File { path, .. } = &entry.source else {
            panic!("a file")
        };
        assert_eq!(
            imported(&mut connection, &fonts, &source),
            Err(ReaderError::FontDuplicate)
        );

        fs::remove_file(path)?;
        let missing = list(&connection, &fonts)?;
        assert!(matches!(
            missing[1].source,
            FontSource::File {
                status: FontStatus::Missing,
                ..
            }
        ));
        // The same file under another name brings the font that exists back.
        let renamed = font_file(&dir.path().join("mine"), "Renamed.ttf", 1)?;
        let back = imported(&mut connection, &fonts, &renamed)?;
        assert_eq!(back, entry);
        assert_eq!(list(&connection, &fonts)?[1], entry);
        assert_eq!(families(&connection, &fonts)?, ["Fira Sans", "Noto Serif"]);
        assert_eq!(fs::read(path)?, truetype(1));
        Ok(())
    }

    // --- Removing and bringing back ---------------------------------------------

    fn removed(
        connection: &mut Connection,
        folder: &Path,
        name: &str,
    ) -> Result<RemovedFont, ReaderError> {
        let transaction = connection.transaction().map_err(LibraryError::from)?;
        let removed = remove(&transaction, folder, &family(name))?;
        transaction.commit().map_err(LibraryError::from)?;
        Ok(removed)
    }

    fn restored(connection: &mut Connection, removed: &RemovedFont) -> Result<(), ReaderError> {
        let transaction = connection.transaction().map_err(LibraryError::from)?;
        restore(&transaction, removed)?;
        transaction.commit().map_err(LibraryError::from)?;
        Ok(())
    }

    #[test]
    fn a_removed_font_leaves_the_list_and_not_the_folder_and_comes_back_in_its_place() -> TestResult
    {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let mine = dir.path().join("mine");
        added(&mut connection, "Fira Sans")?;
        imported(
            &mut connection,
            &fonts,
            &font_file(&mine, "Noto Serif.ttf", 1)?,
        )?;
        added(&mut connection, "Roboto")?;

        let gone = removed(&mut connection, &fonts, "Noto Serif")?;
        assert_eq!(gone.position, 1);
        assert_eq!(gone.entry.family, family("Noto Serif"));
        assert_eq!(
            (gone.text_font, gone.heading_font, gone.code_font),
            (false, false, false)
        );
        assert_eq!(families(&connection, &fonts)?, ["Fira Sans", "Roboto"]);
        assert_eq!(names(&fonts)?.len(), 1, "nothing is deleted");

        restored(&mut connection, &gone)?;
        assert_eq!(
            families(&connection, &fonts)?,
            ["Fira Sans", "Noto Serif", "Roboto"]
        );
        assert_eq!(list(&connection, &fonts)?[1], gone.entry);
        Ok(())
    }

    #[test]
    fn a_font_that_is_not_in_the_list_cannot_be_removed() -> TestResult {
        let mut connection = empty_library()?;
        added(&mut connection, "Fira Sans")?;
        assert_eq!(
            removed(&mut connection, Path::new("/x"), "Nothing"),
            Err(ReaderError::Library(LibraryError::NotFound))
        );
        // The case counts for a removal: it is the family that the screen gave.
        assert_eq!(
            removed(&mut connection, Path::new("/x"), "fira sans"),
            Err(ReaderError::Library(LibraryError::NotFound))
        );
        Ok(())
    }

    #[test]
    fn removing_the_font_in_use_puts_the_defaults_back_and_restoring_it_puts_them_forth(
    ) -> TestResult {
        let mut connection = empty_library()?;
        let noto = TextFont::Custom(family("Noto Serif"));
        added(&mut connection, "Noto Serif")?;
        TEXT_FONT.write(&connection, &noto)?;
        HEADING_FONT.write(&connection, &Some(noto.clone()))?;
        CODE_FONT.write(&connection, &Some(family("Noto Serif")))?;

        let gone = removed(&mut connection, Path::new("/x"), "Noto Serif")?;
        assert_eq!(
            (gone.text_font, gone.heading_font, gone.code_font),
            (true, true, true)
        );
        assert_eq!(TEXT_FONT.read(&connection)?, TextFont::Literata);
        assert_eq!(HEADING_FONT.read(&connection)?, None);
        assert_eq!(CODE_FONT.read(&connection)?, None);

        restored(&mut connection, &gone)?;
        assert_eq!(TEXT_FONT.read(&connection)?, noto);
        assert_eq!(HEADING_FONT.read(&connection)?, Some(noto));
        assert_eq!(CODE_FONT.read(&connection)?, Some(family("Noto Serif")));
        Ok(())
    }

    #[test]
    fn a_font_that_other_settings_use_leaves_those_alone() -> TestResult {
        let mut connection = empty_library()?;
        added(&mut connection, "Noto Serif")?;
        added(&mut connection, "Fira Sans")?;
        TEXT_FONT.write(&connection, &TextFont::Custom(family("Fira Sans")))?;
        HEADING_FONT.write(&connection, &Some(TextFont::Inter))?;
        CODE_FONT.write(&connection, &Some(family("Fira Sans")))?;
        let gone = removed(&mut connection, Path::new("/x"), "Noto Serif")?;
        assert_eq!(
            (gone.text_font, gone.heading_font, gone.code_font),
            (false, false, false)
        );
        assert_eq!(
            TEXT_FONT.read(&connection)?,
            TextFont::Custom(family("Fira Sans"))
        );
        assert_eq!(HEADING_FONT.read(&connection)?, Some(TextFont::Inter));
        assert_eq!(CODE_FONT.read(&connection)?, Some(family("Fira Sans")));
        Ok(())
    }

    #[test]
    fn restoring_does_not_undo_what_the_person_chose_meanwhile() -> TestResult {
        let mut connection = empty_library()?;
        let noto = TextFont::Custom(family("Noto Serif"));
        added(&mut connection, "Noto Serif")?;
        TEXT_FONT.write(&connection, &noto)?;
        HEADING_FONT.write(&connection, &Some(noto))?;
        CODE_FONT.write(&connection, &Some(family("Noto Serif")))?;
        let gone = removed(&mut connection, Path::new("/x"), "Noto Serif")?;
        // Meanwhile the person chose other fonts for the text and the code.
        TEXT_FONT.write(&connection, &TextFont::Charis)?;
        CODE_FONT.write(&connection, &Some(family("Fira Mono")))?;
        restored(&mut connection, &gone)?;
        assert_eq!(TEXT_FONT.read(&connection)?, TextFont::Charis);
        assert_eq!(CODE_FONT.read(&connection)?, Some(family("Fira Mono")));
        assert_eq!(
            HEADING_FONT.read(&connection)?,
            Some(TextFont::Custom(family("Noto Serif")))
        );
        Ok(())
    }

    #[test]
    fn a_font_added_again_meanwhile_is_a_duplicate_when_restored() -> TestResult {
        let mut connection = empty_library()?;
        added(&mut connection, "Noto Serif")?;
        let gone = removed(&mut connection, Path::new("/x"), "Noto Serif")?;
        added(&mut connection, "Noto Serif")?;
        assert_eq!(
            restored(&mut connection, &gone),
            Err(ReaderError::FontDuplicate)
        );
        assert_eq!(families(&connection, Path::new("/x"))?, ["Noto Serif"]);
        Ok(())
    }

    /// What is stored under the key of the list, as the text it is.
    fn raw(connection: &Connection) -> Result<Option<String>, Box<dyn Error>> {
        use rusqlite::OptionalExtension as _;
        Ok(connection
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [FONTS.key()],
                |row| row.get(0),
            )
            .optional()?)
    }

    #[test]
    fn a_stored_value_that_is_not_a_list_is_offered_empty_and_never_written_over() -> TestResult {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let source = font_file(&dir.path().join("mine"), "Noto Serif.ttf", 1)?;
        let unread = RemovedFont {
            entry: FontEntry {
                family: family("Fira Sans"),
                source: FontSource::Installed,
            },
            position: 0,
            text_font: false,
            heading_font: false,
            code_font: false,
        };
        let invalid = ReaderError::Library(LibraryError::InvalidData);
        for value in [
            r#"{"version":2,"fonts":[{"family":"Fira Sans"}]}"#,
            r#"[{"family":"Fira"#,
            "7",
        ] {
            connection.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [FONTS.key(), value],
            )?;
            // The app still offers its fonts: the list is empty, no error.
            assert_eq!(list(&connection, &fonts)?, []);
            assert_eq!(added(&mut connection, "Fira Mono"), Err(invalid.clone()));
            assert_eq!(
                imported(&mut connection, &fonts, &source),
                Err(invalid.clone())
            );
            assert_eq!(
                removed(&mut connection, &fonts, "Fira Sans"),
                Err(invalid.clone())
            );
            assert_eq!(restored(&mut connection, &unread), Err(invalid.clone()));
            assert_eq!(raw(&connection)?.as_deref(), Some(value));
        }
        // With nothing stored the list is empty and a change writes it.
        connection.execute("DELETE FROM settings WHERE key = ?1", [FONTS.key()])?;
        added(&mut connection, "Fira Mono")?;
        assert_eq!(families(&connection, &fonts)?, ["Fira Mono"]);
        Ok(())
    }

    #[test]
    fn a_font_whose_file_was_imported_again_under_another_name_is_a_duplicate_when_restored(
    ) -> TestResult {
        let (mut connection, dir) = (empty_library()?, folder()?);
        let fonts = dir.path().join("fonts");
        let mine = dir.path().join("mine");
        imported(
            &mut connection,
            &fonts,
            &font_file(&mine, "Noto Serif.ttf", 1)?,
        )?;
        let gone = removed(&mut connection, &fonts, "Noto Serif")?;
        imported(
            &mut connection,
            &fonts,
            &font_file(&mine, "Renamed.ttf", 1)?,
        )?;
        assert_eq!(
            restored(&mut connection, &gone),
            Err(ReaderError::FontDuplicate)
        );
        assert_eq!(families(&connection, &fonts)?, ["Renamed"]);
        Ok(())
    }

    #[test]
    fn a_removal_that_the_transaction_does_not_commit_changes_nothing() -> TestResult {
        let mut connection = empty_library()?;
        added(&mut connection, "Noto Serif")?;
        TEXT_FONT.write(&connection, &TextFont::Custom(family("Noto Serif")))?;
        {
            let transaction = connection.transaction()?;
            remove(&transaction, Path::new("/x"), &family("Noto Serif"))?;
        }
        assert_eq!(families(&connection, Path::new("/x"))?, ["Noto Serif"]);
        assert_eq!(
            TEXT_FONT.read(&connection)?,
            TextFont::Custom(family("Noto Serif"))
        );
        Ok(())
    }

    // --- A list that this version cannot read in full ---------------------------

    fn stored(connection: &Connection) -> Result<serde_json::Value, Box<dyn Error>> {
        Ok(serde_json::to_value(FONTS.read(connection)?)?)
    }

    fn put(connection: &Connection, json: &str) -> TestResult {
        FONTS.write(connection, &serde_json::from_str::<Vec<Stored>>(json)?)?;
        Ok(())
    }

    #[test]
    fn a_line_that_this_version_cannot_read_is_not_shown_and_is_not_lost() -> TestResult {
        let mut connection = empty_library()?;
        let odd = r#"{"family":"Odd","file":"../../etc/passwd"}"#;
        let future = r#"{"kind":"variable","axes":[1,2]}"#;
        let known = r#"{"family":"Noto Serif"}"#;
        // A field that this version does not know makes the line unreadable
        // too, and it is kept whole.
        let newer = r#"{"family":"Fira Mono","hinting":"full"}"#;
        put(
            &connection,
            &format!("[{odd},{future},{newer},{known},7,null]"),
        )?;
        assert_eq!(families(&connection, Path::new("/x"))?, ["Noto Serif"]);

        // Every change writes the list again, and every line stays where it was.
        added(&mut connection, "Fira Sans")?;
        let after: serde_json::Value = serde_json::from_str(&format!(
            r#"[{odd},{future},{newer},{known},7,null,{{"family":"Fira Sans"}}]"#
        ))?;
        assert_eq!(stored(&connection)?, after);

        let gone = removed(&mut connection, Path::new("/x"), "Fira Sans")?;
        assert_eq!(gone.position, 6);
        let without: serde_json::Value =
            serde_json::from_str(&format!("[{odd},{future},{newer},{known},7,null]"))?;
        assert_eq!(stored(&connection)?, without);

        // Removing the line that is read puts the others in their order, and
        // bringing it back puts it in its place.
        let noto = removed(&mut connection, Path::new("/x"), "Noto Serif")?;
        assert_eq!(noto.position, 3);
        assert_eq!(
            stored(&connection)?,
            serde_json::from_str::<serde_json::Value>(&format!("[{odd},{future},{newer},7,null]"))?
        );
        restored(&mut connection, &noto)?;
        assert_eq!(
            stored(&connection)?,
            serde_json::from_str::<serde_json::Value>(&format!(
                r#"[{odd},{future},{newer},{{"family":"Noto Serif"}},7,null]"#
            ))?
        );
        Ok(())
    }

    #[test]
    fn a_line_with_a_file_that_is_not_of_the_alphabet_is_not_a_font() -> TestResult {
        let connection = empty_library()?;
        for file in ["a/b.ttf", "..", "x.exe", "A B.ttf", "a%2Fb.ttf", ""] {
            put(
                &connection,
                &format!(
                    r#"[{{"family":"Odd","file":{}}}]"#,
                    serde_json::to_string(file)?
                ),
            )?;
            assert_eq!(list(&connection, Path::new("/x")), Ok(Vec::new()), "{file}");
        }
        Ok(())
    }

    #[test]
    fn a_value_that_is_not_a_list_reads_as_an_empty_one() -> TestResult {
        let connection = empty_library()?;
        connection.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)",
            [FONTS.key(), r#"{"fonts": []}"#],
        )?;
        assert_eq!(list(&connection, Path::new("/x")), Ok(Vec::new()));
        Ok(())
    }

    // --- Answering the scheme ---------------------------------------------------

    fn file(name: &str) -> FontFile {
        FontFile::new(name).expect("a name")
    }

    #[test]
    fn a_font_is_read_from_the_shipped_folder_first_and_then_from_the_imported_one() -> TestResult {
        let dir = folder()?;
        let (shipped, imported) = (dir.path().join("shipped"), dir.path().join("imported"));
        fs::create_dir_all(&shipped)?;
        fs::create_dir_all(&imported)?;
        fs::write(shipped.join("Literata-VF.ttf"), "shipped bytes")?;
        fs::write(imported.join("Literata-VF.ttf"), "imported bytes")?;
        fs::write(imported.join("mine.woff2"), "mine")?;
        fs::write(imported.join("other.otf"), "other")?;

        let found = |name: &str| read(&shipped, &imported, &file(name));
        let font = found("Literata-VF.ttf")?.expect("found");
        assert_eq!(
            (font.mime.as_str(), font.body),
            ("font/ttf", b"shipped bytes".to_vec())
        );
        let font = found("mine.woff2")?.expect("found");
        assert_eq!(
            (font.mime.as_str(), font.body),
            ("font/woff2", b"mine".to_vec())
        );
        assert_eq!(
            found("other.otf")?.map(|f| f.mime),
            Some("font/otf".to_owned())
        );
        assert_eq!(found("gone.ttf")?, None);
        Ok(())
    }

    #[test]
    fn a_folder_that_is_not_there_is_a_font_that_is_missing_and_no_error() -> TestResult {
        let dir = folder()?;
        let nowhere = dir.path().join("nowhere");
        assert_eq!(read(&nowhere, &nowhere, &file("Literata-VF.ttf")), Ok(None));
        Ok(())
    }

    #[test]
    fn a_link_or_a_folder_is_not_served_as_a_font() -> TestResult {
        let dir = folder()?;
        let shipped = dir.path().join("shipped");
        fs::create_dir_all(shipped.join("dir.ttf"))?;
        let outside = dir.path().join("outside.ttf");
        fs::write(&outside, "a secret")?;
        std::os::unix::fs::symlink(&outside, shipped.join("link.ttf"))?;
        std::os::unix::fs::symlink(dir.path().join("none"), shipped.join("dangling.ttf"))?;
        for name in ["dir.ttf", "link.ttf", "dangling.ttf"] {
            assert_eq!(read(&shipped, &shipped, &file(name)), Ok(None), "{name}");
        }
        Ok(())
    }
}
