// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The values of the library: its items, folders, tags and content, and the
//! views of Para ler.
//!
//! Their SQL conversions live here too, so that no two tasks write the same
//! `impl`: an id is stored as its integer, and each enum as the code its
//! column's `CHECK` allows in `schema/0001_initial.sql`. Instants are stored
//! as Unix seconds (`Timestamp::as_second` and `Timestamp::from_second`).

use jiff::Timestamp;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

use crate::instapaper::types as remote;

/// The local id of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId(pub i64);

/// The local id of a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FolderId(pub i64);

/// The local id of a tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TagId(pub i64);

/// Where an item came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// Saved on Instapaper, from any device, and pulled into the library.
    Instapaper,
    /// A URL saved in Lectern.
    Url,
    /// An entry of a feed, set aside in Descobrir (Stage 5).
    Feed,
    /// A document of Meus documentos (Stage 7).
    Document,
    /// A book (Stage 8).
    Book,
}

/// Where an item or a folder lives.
///
/// An item on Instapaper has its bookmark id in [`Item::remote_id`] once the
/// server gave it one: one saved offline with the switch on lives on
/// Instapaper before the outbox pushes it, with no id yet. A local item has
/// none (the schema checks it). The same goes for a folder and its
/// [`Folder::remote_id`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Residence {
    /// Only in Lectern.
    Local,
    /// In Lectern and on Instapaper, kept in sync while the switch is on.
    Instapaper,
}

/// An item of the library, from any origin.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: ItemId,
    pub origin: Origin,
    pub residence: Residence,
    /// Instapaper's id of the bookmark, when it lives there and has one.
    pub remote_id: Option<remote::BookmarkId>,
    /// `None` for content saved without one, such as an uploaded file.
    pub url: Option<String>,
    /// The URL's host, for the list and the search.
    pub domain: Option<String>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    /// The thumbnail.
    pub image_url: Option<String>,
    /// `None` outside a folder.
    pub folder_id: Option<FolderId>,
    pub archived: bool,
    pub liked: bool,
    /// `None` before the item is first opened.
    pub progress: Option<Progress>,
    /// The order of the lists.
    pub saved_at: Timestamp,
    pub published_at: Option<Timestamp>,
}

/// How far through an item the reader has got.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    /// From 0.0 to 1.0, as on Instapaper.
    pub percentage: f64,
    /// When that position was recorded: in a conflict, the newer one wins.
    pub timestamp: Timestamp,
}

/// A list of Para ler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    /// Para ler itself.
    ToRead,
    /// Favoritos: the liked items.
    Liked,
    /// Arquivo: the archived items.
    Archive,
    /// The items in a folder.
    Folder(FolderId),
    /// The items with a tag.
    Tag(TagId),
}

/// A folder of Para ler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: FolderId,
    /// Only a local folder can be renamed, and only a folder on Instapaper
    /// takes the items that live there (DEC-052).
    pub residence: Residence,
    /// Instapaper's id of the folder, when it lives there too and the server
    /// gave it one.
    pub remote_id: Option<remote::FolderId>,
    /// Unique, ignoring the case of ASCII letters.
    pub title: String,
    /// The sort key, ascending.
    pub position: i64,
}

/// A tag of Para ler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub id: TagId,
    /// Instapaper's id of the tag, when it lives there too.
    pub remote_id: Option<remote::TagId>,
    /// Unique, ignoring the case of ASCII letters.
    pub name: String,
}

/// The text of an item, to read offline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Content {
    /// The article, in Markdown (DEC-021).
    pub markdown: String,
    /// The Markdown's text without its syntax, which the search indexes:
    /// the URLs of links and images are not in it. TAR-043 strips it.
    pub plain_text: String,
    pub words: Option<u32>,
    /// The page looked paywalled, so the text may be a preview.
    pub paywalled: bool,
    pub direction: Option<TextDirection>,
    /// The language, when it was detected with confidence: a BCP 47 primary
    /// language subtag, the ISO 639-1 code where one exists (such as "pt"),
    /// otherwise the ISO 639-3 one. TAR-043 converts whatlang's codes.
    pub language: Option<String>,
    /// The URLs of the images the Markdown cites, in order.
    pub images: Vec<String>,
    pub source: ContentSource,
    /// When the text was fetched.
    pub fetched_at: Timestamp,
}

/// Whether an item's text is stored, or cannot be had.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContentState {
    /// The text is stored.
    Ready,
    /// Instapaper's parse found no readable text (its 400): the prefetch
    /// does not try again on every cycle.
    Unavailable,
}

/// Where an item's text came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContentSource {
    /// Instapaper's parse, the same text its other apps show.
    Instapaper,
    /// Lectern's own extraction.
    Local,
}

/// The direction of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextDirection {
    LeftToRight,
    RightToLeft,
}

// --- SQL --------------------------------------------------------------------

/// `ToSql` and `FromSql` for ids: the integer inside.
macro_rules! sql_id {
    ($($id:ty),+ $(,)?) => {$(
        impl ToSql for $id {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(ToSqlOutput::from(self.0))
            }
        }

        impl FromSql for $id {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                i64::column_result(value).map(Self)
            }
        }
    )+};
}

sql_id!(
    ItemId,
    FolderId,
    TagId,
    remote::UserId,
    remote::BookmarkId,
    remote::FolderId,
    remote::TagId,
);

/// The SQL codes of an enum, `ToSql` and `FromSql` for it; an unknown code
/// is an invalid type.
macro_rules! sql_code {
    ($enum:ident { $($variant:ident => $code:literal),+ $(,)? }) => {
        impl $enum {
            /// The code of the value in the database.
            pub const fn code(self) -> &'static str {
                match self {
                    $(Self::$variant => $code,)+
                }
            }

            /// The value of a code of the database.
            pub fn from_code(code: &str) -> Option<Self> {
                match code {
                    $($code => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl ToSql for $enum {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(ToSqlOutput::from(self.code()))
            }
        }

        impl FromSql for $enum {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                Self::from_code(value.as_str()?).ok_or(FromSqlError::InvalidType)
            }
        }
    };
}

sql_code!(Origin {
    Instapaper => "instapaper",
    Url => "url",
    Feed => "feed",
    Document => "document",
    Book => "book",
});

sql_code!(Residence {
    Local => "local",
    Instapaper => "instapaper",
});

sql_code!(ContentState {
    Ready => "ready",
    Unavailable => "unavailable",
});

sql_code!(ContentSource {
    Instapaper => "instapaper",
    Local => "local",
});

sql_code!(TextDirection {
    LeftToRight => "ltr",
    RightToLeft => "rtl",
});

#[cfg(test)]
mod tests {
    use rusqlite::{params, Connection};

    use super::*;
    use crate::library::schema::migrations;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn library() -> Result<Connection, Box<dyn std::error::Error>> {
        let mut connection = Connection::open_in_memory()?;
        connection.pragma_update(None, "foreign_keys", true)?;
        migrations().to_latest(&mut connection)?;
        Ok(connection)
    }

    #[test]
    fn item_codes_fit_the_schema() -> TestResult {
        let connection = library()?;
        let origins = [
            Origin::Instapaper,
            Origin::Url,
            Origin::Feed,
            Origin::Document,
            Origin::Book,
        ];
        let residences = [Residence::Local, Residence::Instapaper];
        let mut id = 0;
        for origin in origins {
            for residence in residences {
                id += 1;
                connection.execute(
                    "INSERT INTO items (id, origin, residence, saved_at) VALUES (?1, ?2, ?3, 0)",
                    params![ItemId(id), origin, residence],
                )?;
                let stored: (Origin, Residence) = connection.query_row(
                    "SELECT origin, residence FROM items WHERE id = ?1",
                    [ItemId(id)],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                assert_eq!(stored, (origin, residence));
            }
        }
        assert!(Origin::from_code("elsewhere").is_none());
        Ok(())
    }

    #[test]
    fn content_codes_fit_the_schema() -> TestResult {
        let connection = library()?;
        let cases = [
            (
                ContentState::Ready,
                ContentSource::Instapaper,
                TextDirection::LeftToRight,
            ),
            (
                ContentState::Unavailable,
                ContentSource::Local,
                TextDirection::RightToLeft,
            ),
        ];
        for (id, (state, source, direction)) in (1..).zip(cases) {
            connection.execute(
                "INSERT INTO items (id, origin, residence, saved_at) VALUES (?1, 'url', 'local', 0)",
                [ItemId(id)],
            )?;
            let markdown = (state == ContentState::Ready).then_some("Text");
            let plain_text = markdown.unwrap_or_default();
            connection.execute(
                "INSERT INTO content
                     (item_id, state, markdown, plain_text, direction, source, fetched_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
                params![ItemId(id), state, markdown, plain_text, direction, source],
            )?;
            let stored: (ContentState, ContentSource, TextDirection) = connection.query_row(
                "SELECT state, source, direction FROM content WHERE item_id = ?1",
                [ItemId(id)],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            assert_eq!(stored, (state, source, direction));
        }
        Ok(())
    }
}
