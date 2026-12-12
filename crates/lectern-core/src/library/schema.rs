// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The library's schema: its migrations, oldest first.
//!
//! `schema/0001_initial.sql` is the schema of Stage 3 (TAR-036). A migration
//! never changes once it ships: a later change of the schema is a new
//! migration, appended here by the manager. The connection (TAR-038) brings
//! a database to the latest with [`migrations`].

use rusqlite_migration::{Migrations, M};

/// Every migration of the library, oldest first.
pub fn migrations() -> Migrations<'static> {
    Migrations::new(vec![M::up(include_str!("schema/0001_initial.sql"))])
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::instapaper::types::UserId;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A database in memory at the latest schema, with the foreign keys on,
    /// as the connection opens one.
    fn library() -> Result<Connection, Box<dyn std::error::Error>> {
        let mut connection = Connection::open_in_memory()?;
        connection.pragma_update(None, "foreign_keys", true)?;
        migrations().to_latest(&mut connection)?;
        Ok(connection)
    }

    /// The ids of the items that match `query`, in order.
    fn search(connection: &Connection, query: &str) -> rusqlite::Result<Vec<i64>> {
        let mut statement = connection
            .prepare("SELECT rowid FROM items_fts WHERE items_fts MATCH ?1 ORDER BY rowid")?;
        let ids = statement.query_map([query], |row| row.get(0))?;
        ids.collect()
    }

    #[test]
    fn migrations_are_valid() -> Result<(), rusqlite_migration::Error> {
        migrations().validate()
    }

    #[test]
    fn search_without_accents_finds_accented_words() -> TestResult {
        let connection = library()?;
        connection.execute(
            "INSERT INTO items (id, origin, residence, title, saved_at)
             VALUES (1, 'url', 'local', 'Pão de açúcar', 0),
                    (2, 'url', 'local', 'Another article', 0)",
            [],
        )?;
        assert_eq!(search(&connection, "acucar")?, [1]);
        assert_eq!(search(&connection, "PAO")?, [1]);

        connection.execute(
            "INSERT INTO content (item_id, state, markdown, plain_text, source, fetched_at)
             VALUES (2, 'ready', 'Uma [receita](https://example.org/bolo) da avó',
                     'Uma receita da avó', 'local', 0)",
            [],
        )?;
        assert_eq!(search(&connection, "body:avo")?, [2]);
        // The search indexes the plain text, not the Markdown and its URLs.
        assert_eq!(search(&connection, "example OR bolo")?, Vec::<i64>::new());
        connection.execute(
            "UPDATE content SET plain_text = 'Um bolo da avó' WHERE item_id = 2",
            [],
        )?;
        assert_eq!(search(&connection, "bolo")?, [2]);

        connection.execute("INSERT INTO tags (id, name) VALUES (1, 'Culinária')", [])?;
        connection.execute("INSERT INTO item_tags (item_id, tag_id) VALUES (1, 1)", [])?;
        assert_eq!(search(&connection, "tags:culinaria")?, [1]);
        connection.execute("UPDATE tags SET name = 'Cozinha' WHERE id = 1", [])?;
        assert_eq!(search(&connection, "culinaria")?, Vec::<i64>::new());
        assert_eq!(search(&connection, "tags:cozinha")?, [1]);

        connection.execute("DELETE FROM items WHERE id = 1", [])?;
        assert_eq!(search(&connection, "acucar OR cozinha")?, Vec::<i64>::new());
        assert_eq!(search(&connection, "avo")?, [2]);
        Ok(())
    }

    #[test]
    fn content_must_name_its_plain_text() -> TestResult {
        let connection = library()?;
        connection.execute(
            "INSERT INTO items (id, origin, residence, saved_at) VALUES (1, 'url', 'local', 0)",
            [],
        )?;
        let insert = |columns: &str, values: &str| {
            connection.execute(
                &format!(
                    "INSERT INTO content (item_id, state, source, fetched_at{columns})
                     VALUES (1, 'unavailable', 'local', 0{values})"
                ),
                [],
            )
        };
        assert!(insert("", "").is_err());
        assert_eq!(insert(", plain_text", ", ''")?, 1);
        Ok(())
    }

    #[test]
    fn a_queued_action_keeps_its_bookmark_after_the_item_is_deleted() -> TestResult {
        let connection = library()?;
        connection.execute(
            "INSERT INTO items (id, origin, residence, remote_id, saved_at)
             VALUES (1, 'instapaper', 'instapaper', 500, 0)",
            [],
        )?;
        connection.execute(
            "INSERT INTO outbox (item_id, remote_id, action, data, created_at)
             VALUES (1, 500, 'delete', '{\"item\":1}', 0)",
            [],
        )?;
        connection.execute("DELETE FROM items WHERE id = 1", [])?;

        let row: (Option<i64>, Option<i64>, i64) = connection.query_row(
            "SELECT item_id, remote_id, data ->> '$.item' FROM outbox",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        assert_eq!(row, (None, Some(500), 1));
        Ok(())
    }

    /// A folder created offline lives on Instapaper before it has an id
    /// there; one only in Lectern never has one.
    #[test]
    fn a_folder_says_where_it_lives() -> TestResult {
        let connection = library()?;
        let insert = |residence: Option<&str>, remote_id: Option<i64>, title: &str| {
            connection.execute(
                "INSERT INTO folders (residence, remote_id, title, position)
                 VALUES (?1, ?2, ?3, 0)",
                rusqlite::params![residence, remote_id, title],
            )
        };
        insert(Some("local"), None, "Local")?;
        insert(Some("instapaper"), Some(7), "Pushed")?;
        insert(Some("instapaper"), None, "Not pushed yet")?;
        assert!(insert(Some("local"), Some(8), "Local with an id").is_err());
        assert!(insert(Some("elsewhere"), None, "Unknown place").is_err());
        assert!(insert(None, None, "Nowhere").is_err());
        Ok(())
    }

    /// The outbox keeps local ids in its data, which outlive their rows, and
    /// a push on its way still knows its own row's id.
    #[test]
    fn an_id_is_never_used_again() -> TestResult {
        let connection = library()?;
        for (table, insert) in [
            (
                "items",
                "INSERT INTO items (origin, residence, saved_at) VALUES ('url', 'local', 0)",
            ),
            (
                "folders",
                "INSERT INTO folders (residence, title, position) VALUES ('local', 'Recipes', 0)",
            ),
            ("tags", "INSERT INTO tags (name) VALUES ('rust')"),
            (
                "outbox",
                "INSERT INTO outbox (action, created_at) VALUES ('save', 0)",
            ),
        ] {
            connection.execute(insert, [])?;
            let first = connection.last_insert_rowid();
            connection.execute(&format!("DELETE FROM {table}"), [])?;
            connection.execute(insert, [])?;
            assert!(connection.last_insert_rowid() > first, "{table}");
        }
        Ok(())
    }

    #[test]
    fn the_sync_state_keeps_the_account() -> TestResult {
        let connection = library()?;
        let account = UserId(42);
        connection.execute(
            "INSERT INTO sync_state (service, account_id) VALUES ('instapaper', ?1)",
            [account],
        )?;
        let stored: (UserId, Option<i64>) = connection.query_row(
            "SELECT account_id, since FROM sync_state WHERE service = 'instapaper'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(stored, (account, None));
        Ok(())
    }

    #[test]
    fn lookups_by_url_and_by_bookmark_use_an_index() -> TestResult {
        let connection = library()?;
        for (query, index) in [
            (
                "SELECT id FROM items WHERE url = 'https://example.org/'",
                "items_by_url",
            ),
            (
                "SELECT id FROM outbox WHERE remote_id = 500",
                "outbox_by_remote_id",
            ),
        ] {
            let plan: String =
                connection
                    .query_row(&format!("EXPLAIN QUERY PLAN {query}"), [], |row| row.get(3))?;
            assert!(plan.contains(index), "{query}: {plan}");
        }
        Ok(())
    }
}
