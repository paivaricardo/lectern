// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the tests of the library's modules share: an empty library, and what
//! it holds.

use jiff::Timestamp;
use rusqlite::types::Value;
use rusqlite::{Connection, Params};

use super::schema::migrations;
use super::types::ItemId;

/// A library in memory at the latest schema, with the foreign keys on, as the
/// connection opens one.
pub fn empty_library() -> Result<Connection, Box<dyn std::error::Error>> {
    let mut connection = Connection::open_in_memory()?;
    connection.pragma_update(None, "foreign_keys", true)?;
    migrations().to_latest(&mut connection)?;
    Ok(connection)
}

pub fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

/// Every row `query` returns, with every column.
pub fn rows(connection: &Connection, query: &str) -> rusqlite::Result<Vec<Vec<Value>>> {
    let mut statement = connection.prepare(query)?;
    let columns = statement.column_count();
    let rows = statement.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())?;
    rows.collect()
}

/// The ids of the items whose text matches `query`, in order.
pub fn search(connection: &Connection, query: &str) -> rusqlite::Result<Vec<ItemId>> {
    let mut statement = connection
        .prepare("SELECT rowid FROM items_fts WHERE items_fts MATCH ?1 ORDER BY rowid")?;
    let ids = statement.query_map([query], |row| row.get(0))?;
    ids.collect()
}

/// How SQLite runs `query`, one line per step.
pub fn plan(connection: &Connection, query: &str, params: impl Params) -> rusqlite::Result<String> {
    let mut statement = connection.prepare(&format!("EXPLAIN QUERY PLAN {query}"))?;
    let steps = statement.query_map(params, |row| row.get::<_, String>(3))?;
    Ok(steps.collect::<rusqlite::Result<Vec<_>>>()?.join("\n"))
}

/// Fails unless the full-text index holds exactly what an index built now
/// from the tables would: every term, with its item, column and place.
pub fn check_index(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE VIRTUAL TABLE temp.rebuilt USING fts5 (
             title, author, description, domain, body, tags,
             content = '', contentless_delete = 1,
             tokenize = 'unicode61 remove_diacritics 2'
         );
         INSERT INTO temp.rebuilt (rowid, title, author, description, domain, body, tags)
         SELECT item_id, title, author, description, domain, body, tags
         FROM items_fts_source;
         CREATE VIRTUAL TABLE temp.terms_rebuilt USING fts5vocab (temp, rebuilt, instance);
         CREATE VIRTUAL TABLE temp.terms_stored USING fts5vocab (main, items_fts, instance);",
    )?;
    let terms = |table: &str| {
        rows(
            connection,
            &format!("SELECT doc, col, offset, term FROM temp.{table} ORDER BY 1, 2, 3"),
        )
    };
    let (stored, rebuilt) = (terms("terms_stored")?, terms("terms_rebuilt")?);
    connection.execute_batch(
        "DROP TABLE temp.terms_stored;
         DROP TABLE temp.terms_rebuilt;
         DROP TABLE temp.rebuilt;",
    )?;
    assert_eq!(stored, rebuilt, "the full-text index is out of step");
    Ok(())
}
