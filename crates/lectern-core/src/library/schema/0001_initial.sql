-- SPDX-FileCopyrightText: 2026 Ricardo Paiva
-- SPDX-License-Identifier: GPL-3.0-or-later

-- The first schema of the library (TAR-036; DEC-020 and DEC-021).
--
-- This migration never changes once it ships: a later change is a new
-- migration, written by the manager. The tables are STRICT, so a value of the
-- wrong type fails instead of being stored. Booleans are INTEGER 0 or 1,
-- instants are Unix seconds, and each code column checks its values, which
-- are the SQL codes of the types in `library/types.rs`.
--
-- The ids are AUTOINCREMENT, so none is ever used again: the outbox keeps
-- local ids that outlive their rows, and an old action would otherwise act on
-- whatever took the id.

-- The user's folders, local or mirroring Instapaper's.
CREATE TABLE folders (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    -- Where it lives, as an item says it: a folder created with the switch on
    -- lives on Instapaper before the outbox pushes it, with no remote id yet,
    -- and takes the items that live there at once (DEC-052).
    residence TEXT NOT NULL CHECK (residence IN ('local', 'instapaper')),
    -- Instapaper's id of the folder, when it lives there too.
    remote_id INTEGER UNIQUE,
    -- Unique, ignoring the case of ASCII letters, as on Instapaper.
    title     TEXT NOT NULL COLLATE NOCASE UNIQUE CHECK (title <> ''),
    -- The sort key, ascending; gaps are fine.
    position  INTEGER NOT NULL,
    CHECK (residence = 'instapaper' OR remote_id IS NULL)
) STRICT;

-- The user's tags, local or mirroring Instapaper's. The API v2 cannot delete
-- a tag, but Instapaper's own apps can, and a tag can be renamed there: the
-- pull reconciles the tags by remote id first, then by name, and never fails
-- a cycle on a duplicate.
CREATE TABLE tags (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    -- Instapaper's id of the tag, when it lives there too.
    remote_id INTEGER UNIQUE,
    name      TEXT NOT NULL COLLATE NOCASE UNIQUE CHECK (name <> '')
) STRICT;

-- To Read: everything the user set aside, from any origin.
CREATE TABLE items (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    -- Where it came from.
    origin       TEXT NOT NULL
                 CHECK (origin IN ('instapaper', 'url', 'feed', 'document', 'book')),
    -- Where it lives: only here, or on Instapaper too. An item saved with the
    -- switch on lives on Instapaper before the outbox pushes it, with no
    -- remote id yet.
    residence    TEXT NOT NULL CHECK (residence IN ('local', 'instapaper')),
    -- 1 when the owner chose that it stays in Lectern: "Save Only in Lectern",
    -- or "Keep in Lectern" as the answer to the question that comes when the
    -- sync is turned on (DEC-061). The question counts the local items that
    -- have no mark, so it asks once for each item. Not part of what Instapaper
    -- has: the pull never writes it, and an item that goes there keeps it.
    stays_local  INTEGER NOT NULL DEFAULT 0 CHECK (stays_local IN (0, 1)),
    -- Instapaper's bookmark id; the pull upserts on it. Instapaper answers
    -- the save of a URL it already holds with that bookmark, so a save can
    -- return an id another item already has: then the outbox (TAR-058)
    -- merges the new item into that one, and never breaks this UNIQUE.
    remote_id    INTEGER UNIQUE,
    -- NULL for content saved without one, such as an uploaded file. Saving a
    -- URL looks for an item with it first (`items_by_url`).
    url          TEXT,
    -- The URL's host, for the list and the search.
    domain       TEXT,
    title        TEXT,
    author       TEXT,
    description  TEXT,
    -- The thumbnail.
    image_url    TEXT,
    -- NULL outside a folder. A deleted folder sends its items back to
    -- Inbox, as on Instapaper.
    --
    -- An item is in a folder, in the Archive or in Inbox, which is neither
    -- (DEC-060), and `library/items.rs` sees to it. No CHECK does, as what
    -- Instapaper sends is stored as it comes, even archived and in a folder.
    folder_id    INTEGER REFERENCES folders (id) ON DELETE SET NULL,
    archived     INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
    liked        INTEGER NOT NULL DEFAULT 0 CHECK (liked IN (0, 1)),
    -- From 0.0 to 1.0, and when it was recorded: both, or neither.
    -- The place: the first visible line, which is what goes to and comes from
    -- Instapaper (whose progress is the top edge of the view).
    progress     REAL CHECK (progress BETWEEN 0.0 AND 1.0),
    progress_at  INTEGER,
    -- What was seen: the last visible line. It is what a row, the thin line and
    -- the minutes show, and it never goes to Instapaper. Never behind the
    -- place, which the triggers below see to; going back in the text lowers it.
    seen         REAL CHECK (seen BETWEEN 0.0 AND 1.0),
    -- The order of the lists.
    saved_at     INTEGER NOT NULL,
    published_at INTEGER,
    CHECK (residence = 'instapaper' OR remote_id IS NULL),
    CHECK ((progress IS NULL) = (progress_at IS NULL))
) STRICT;

CREATE INDEX items_by_saved_at ON items (saved_at);
-- Inbox, for its list and its count (DEC-058).
CREATE INDEX items_by_place ON items (folder_id, archived, saved_at);
-- A folder, which shows its archived items too, in the order of their times.
CREATE INDEX items_by_folder ON items (folder_id, saved_at);
CREATE INDEX items_by_url ON items (url);

CREATE TABLE item_tags (
    item_id INTEGER NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    tag_id  INTEGER NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (item_id, tag_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX item_tags_by_tag ON item_tags (tag_id);

-- The text to read offline, in Markdown, one row per item: either ready, or
-- unavailable (Instapaper's parse answered 400), so that the prefetch does
-- not try again on every cycle.
CREATE TABLE content (
    item_id    INTEGER PRIMARY KEY REFERENCES items (id) ON DELETE CASCADE,
    state      TEXT NOT NULL CHECK (state IN ('ready', 'unavailable')),
    -- The URLs of the images the Markdown cites, in order: a JSON array. It
    -- comes before the texts because SQLite reads a long row from its start:
    -- after them, listing the images of the library would read every text.
    images     TEXT NOT NULL DEFAULT '[]' CHECK (json_type(images) = 'array'),
    markdown   TEXT,
    -- The Markdown's text without its syntax, which the search indexes, so
    -- that the URLs of links and images match nothing. TAR-043 strips it and
    -- TAR-054 stores it, '' when the text is unavailable. No default: every
    -- insert names it, so a writer cannot leave a body unsearchable.
    plain_text TEXT NOT NULL,
    words      INTEGER CHECK (words >= 0),
    paywalled  INTEGER NOT NULL DEFAULT 0 CHECK (paywalled IN (0, 1)),
    direction  TEXT CHECK (direction IN ('ltr', 'rtl')),
    -- The language, when it was detected with confidence: a BCP 47 primary
    -- language subtag, the ISO 639-1 code where one exists ('pt'), otherwise
    -- the ISO 639-3 one.
    language   TEXT,
    -- Instapaper's parse, or Lectern's own extraction.
    source     TEXT NOT NULL CHECK (source IN ('instapaper', 'local')),
    fetched_at INTEGER NOT NULL,
    CHECK ((state = 'ready') = (markdown IS NOT NULL))
) STRICT;

-- Which items have a row in `content`, apart from the texts, for the prefetch:
-- it asks about every item, and the rows of twenty thousand texts are some
-- thousands of pages. SQLite would rather look an id up in the table itself,
-- so the query names this index.
CREATE INDEX content_items ON content (item_id);

-- What is still to be fetched of each item, for the prefetch (TAR-059), which
-- says when to try again and when to give up; here are only the attempts that
-- failed and the time of the next one. The triggers keep the table.
CREATE TABLE fetches (
    item_id    INTEGER NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    -- 'text': the attempts at a text. A text is still to be fetched when the
    -- item has no row in `content`, so one never tried has no row here, and a
    -- row in `content` takes this one away.
    -- 'images': the cover and the images that the text cites are not all
    -- downloaded, as far as the library knows. No row: there is nothing to
    -- do.
    kind       TEXT NOT NULL CHECK (kind IN ('text', 'images')),
    attempts   INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    -- The earliest time of the next attempt. NULL: at once.
    not_before INTEGER,
    PRIMARY KEY (item_id, kind)
) STRICT, WITHOUT ROWID;

-- A cover that is new, or another one: the images of the item are to be
-- fetched, whatever was tried before. Writing the same cover changes nothing,
-- as the pull does on every cycle.
CREATE TRIGGER fetches_after_item_insert AFTER INSERT ON items
WHEN NEW.image_url IS NOT NULL BEGIN
    INSERT INTO fetches (item_id, kind) VALUES (NEW.id, 'images');
END;

CREATE TRIGGER fetches_after_cover_update AFTER UPDATE OF image_url ON items
WHEN NEW.image_url IS NOT NULL AND NEW.image_url IS NOT OLD.image_url BEGIN
    INSERT INTO fetches (item_id, kind) VALUES (NEW.id, 'images')
    ON CONFLICT DO UPDATE SET attempts = 0, not_before = NULL;
END;

-- A text, or the mark that there is none: it is no longer to be fetched, and
-- its images are, even those of a text stored again.
CREATE TRIGGER fetches_after_content_insert AFTER INSERT ON content BEGIN
    DELETE FROM fetches WHERE item_id = NEW.item_id AND kind = 'text';
    INSERT INTO fetches (item_id, kind) SELECT NEW.item_id, 'images' WHERE NEW.images <> '[]'
    ON CONFLICT DO UPDATE SET attempts = 0, not_before = NULL;
END;

CREATE TRIGGER fetches_after_content_update AFTER UPDATE OF item_id, images ON content BEGIN
    DELETE FROM fetches WHERE item_id = NEW.item_id AND kind = 'text';
    INSERT INTO fetches (item_id, kind) SELECT NEW.item_id, 'images' WHERE NEW.images <> '[]'
    ON CONFLICT DO UPDATE SET attempts = 0, not_before = NULL;
END;

-- Another URL or another bookmark is another place to fetch the text from: the
-- attempts at the old one say nothing of it, and a text that failed three
-- times through a save's URL would start Instapaper's parse nearly spent. The
-- same value written again, as the pull does on every cycle, changes nothing.
CREATE TRIGGER fetches_after_new_home AFTER UPDATE OF url, remote_id ON items
WHEN NEW.url IS NOT OLD.url OR NEW.remote_id IS NOT OLD.remote_id BEGIN
    DELETE FROM fetches WHERE item_id = NEW.id AND kind = 'text';
END;

-- What was seen is never behind the place. A place that comes from Instapaper
-- (it has only the place), or the reader's own, that is further on takes what
-- was seen along; one that goes back leaves it where it is.
CREATE TRIGGER items_seen_after_insert AFTER INSERT ON items
WHEN NEW.progress IS NOT NULL AND (NEW.seen IS NULL OR NEW.seen < NEW.progress) BEGIN
    UPDATE items SET seen = NEW.progress WHERE id = NEW.id;
END;

CREATE TRIGGER items_seen_after_update AFTER UPDATE OF progress, seen ON items
WHEN NEW.progress IS NOT NULL AND (NEW.seen IS NULL OR NEW.seen < NEW.progress) BEGIN
    UPDATE items SET seen = NEW.progress WHERE id = NEW.id;
END;

-- The app's settings, by key. The keys and the encoding of the values belong
-- to `library/settings.rs`. Never a secret: those live in the keyring.
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT, WITHOUT ROWID;

-- Where the pull of each service stands ('instapaper').
CREATE TABLE sync_state (
    service    TEXT PRIMARY KEY,
    -- The id of the account the synced data belongs to (`/me`'s user id),
    -- recorded on connect (TAR-056), so the core can tell whether a new
    -- token belongs to the same account or to another one. NULL before the
    -- first connection.
    account_id INTEGER,
    -- Until when a 429 of Instapaper asks Lectern to leave it alone (the outbox,
    -- TAR-058). It belongs to the account: connecting or disconnecting clears
    -- it. A time further ahead than a day does not count.
    paused_until INTEGER,
    -- The `since` of the next incremental pull: when the last whole pull
    -- began. NULL until a pull completes, so the next one is complete.
    since      INTEGER,
    -- When the last whole pull ended: the time of the last sync that the user
    -- sees, and what the outbox reads to tell whether a pull ran after a save.
    pulled_at  INTEGER,
    -- When the library was last known to hold all that the account has, which
    -- is what the undo of a save needs to tell a bookmark that the save made
    -- from one that was there (TAR-082): a save reads it when it is made, and
    -- counts on it if it is less than two days old. A whole pull
    -- writes it, but one that came to nothing, and one that was cut and taken
    -- for whole with more than a few missing, which clears it; a pull from a
    -- `since` only moves it when it is there. NULL before a proof, and when the
    -- account goes.
    known_at   INTEGER,
    -- How many changes less than the service counted came in the last pull,
    -- which was cut; NULL after a whole one, and whenever `since` is cleared.
    -- As many missing again from the same `since`, when that is a few, or any
    -- cut once the first one is a day old: the count is wrong, and the pull
    -- is whole (TAR-057).
    missing    INTEGER CHECK (missing > 0),
    -- When the first of the cuts since the last whole pull was, whatever each
    -- one missed; NULL with `missing`.
    missing_at INTEGER
) STRICT, WITHOUT ROWID;

-- The actions waiting to reach Instapaper, in `id` order.
CREATE TABLE outbox (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    -- NULL for an action on no item (a folder, a tag), and once the item is
    -- deleted: a queued delete outlives its item.
    item_id    INTEGER REFERENCES items (id) ON DELETE SET NULL,
    -- The bookmark the action targets, when its id is known: a delete or a
    -- move still knows it after the item is gone. NULL for a save not yet
    -- pushed and for an action on no bookmark.
    remote_id  INTEGER,
    -- The action's name; the names and their data belong to
    -- `sync/outbox.rs`.
    action     TEXT NOT NULL CHECK (action <> ''),
    -- The action's data, as a JSON object. An action on an item also keeps
    -- the item's local id here, which outlives `item_id`, so the outbox can
    -- merge the actions on one item: a save not yet pushed and then a
    -- delete cancel out.
    data       TEXT NOT NULL DEFAULT '{}' CHECK (json_type(data) = 'object'),
    -- The file of an upload.
    attachment BLOB,
    created_at INTEGER NOT NULL,
    attempts   INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    -- The earliest time of the next attempt: after a 429 or a 5xx, or so that
    -- an undo can come first.
    not_before INTEGER,
    -- When a request for it left whose answer is not known. NULL while
    -- Instapaper surely has nothing of it.
    sent_at    INTEGER
) STRICT;

CREATE INDEX outbox_by_item ON outbox (item_id);
CREATE INDEX outbox_by_remote_id ON outbox (remote_id);
-- The time of the next request, without reading the file of an upload.
CREATE INDEX outbox_by_not_before ON outbox (not_before);

-- The full-text index of the search, over the title, the author, the
-- description, the domain, the plain text (`body`) and the tag names. The
-- tokenizer folds diacritics, so "acucar" finds "açúcar". The table is
-- contentless (the text is not stored twice), and `contentless_delete`
-- deletes a row by its rowid, the item's id; `bm25()` and column filters
-- work, `snippet()` and `highlight()` do not.
--
-- `prefix` indexes the beginnings of one and two letters too, as the search
-- takes each word typed for the beginning of one. Without it, a short one reads
-- every word that begins with it: in 20,000 long articles, two letters take 230
-- ms instead of 23, and one letter 830 instead of 43. It costs an index some 1.7
-- times larger and half as much time again to write it. With three letters too,
-- it would be 2.4 times larger, for 19 ms instead of 55 (TAR-055).
CREATE VIRTUAL TABLE items_fts USING fts5 (
    title,
    author,
    description,
    domain,
    body,
    tags,
    content = '',
    contentless_delete = 1,
    prefix = '1 2',
    tokenize = 'unicode61 remove_diacritics 2'
);

-- The row of `items_fts` for each item, gathered from its three tables. The
-- tokenizer parts a word at the marks that nobody sees, which a title copied
-- from a page may have: a soft hyphen (U+00AD), a word joiner (U+2060) and a
-- byte order mark (U+FEFF). So they are left out; the plain text has none, as
-- TAR-043 does the same.
CREATE VIEW items_fts_source AS
SELECT
    items.id AS item_id,
    replace(replace(replace(items.title, char(0xAD), ''), char(0x2060), ''), char(0xFEFF), '')
        AS title,
    replace(replace(replace(items.author, char(0xAD), ''), char(0x2060), ''), char(0xFEFF), '')
        AS author,
    replace(replace(replace(items.description, char(0xAD), ''), char(0x2060), ''), char(0xFEFF), '')
        AS description,
    items.domain AS domain,
    (SELECT content.plain_text FROM content WHERE content.item_id = items.id) AS body,
    (
        SELECT replace(replace(replace(
            group_concat(tags.name, ' '), char(0xAD), ''), char(0x2060), ''), char(0xFEFF), '')
        FROM item_tags JOIN tags ON tags.id = item_tags.tag_id
        WHERE item_tags.item_id = items.id
    ) AS tags
FROM items;

-- The triggers keep `items_fts` in step, so no code has to: each one deletes
-- the index row of the items it touched and inserts it again from
-- `items_fts_source`. An item already deleted has no source row, so the
-- cascades of a delete leave no row behind, in any order.
--
-- Never write `items`, `tags`, `folders` or `content` with `INSERT OR
-- REPLACE` or `REPLACE`: REPLACE deletes the row it replaces, and with
-- `recursive_triggers` off that delete fires no trigger. On `items`, it
-- cascades away the item's `content` and `item_tags`, and the index keeps a
-- stale row for an item replaced under another id; on `folders`, it sets
-- `items.folder_id` to NULL; on `tags`, it drops the tag's links. Writers
-- use `INSERT ... ON CONFLICT ... DO UPDATE`.

CREATE TRIGGER items_fts_after_insert AFTER INSERT ON items BEGIN
    DELETE FROM items_fts WHERE rowid = NEW.id;
    INSERT INTO items_fts (rowid, title, author, description, domain, body, tags)
    SELECT item_id, title, author, description, domain, body, tags
    FROM items_fts_source WHERE item_id = NEW.id;
END;

CREATE TRIGGER items_fts_after_update
AFTER UPDATE OF id, title, author, description, domain ON items BEGIN
    DELETE FROM items_fts WHERE rowid IN (OLD.id, NEW.id);
    INSERT INTO items_fts (rowid, title, author, description, domain, body, tags)
    SELECT item_id, title, author, description, domain, body, tags
    FROM items_fts_source WHERE item_id = NEW.id;
END;

CREATE TRIGGER items_fts_after_delete AFTER DELETE ON items BEGIN
    DELETE FROM items_fts WHERE rowid = OLD.id;
END;

CREATE TRIGGER content_fts_after_insert AFTER INSERT ON content BEGIN
    DELETE FROM items_fts WHERE rowid = NEW.item_id;
    INSERT INTO items_fts (rowid, title, author, description, domain, body, tags)
    SELECT item_id, title, author, description, domain, body, tags
    FROM items_fts_source WHERE item_id = NEW.item_id;
END;

CREATE TRIGGER content_fts_after_update AFTER UPDATE OF item_id, plain_text ON content BEGIN
    DELETE FROM items_fts WHERE rowid IN (OLD.item_id, NEW.item_id);
    INSERT INTO items_fts (rowid, title, author, description, domain, body, tags)
    SELECT item_id, title, author, description, domain, body, tags
    FROM items_fts_source WHERE item_id IN (OLD.item_id, NEW.item_id);
END;

CREATE TRIGGER content_fts_after_delete AFTER DELETE ON content BEGIN
    DELETE FROM items_fts WHERE rowid = OLD.item_id;
    INSERT INTO items_fts (rowid, title, author, description, domain, body, tags)
    SELECT item_id, title, author, description, domain, body, tags
    FROM items_fts_source WHERE item_id = OLD.item_id;
END;

CREATE TRIGGER item_tags_fts_after_insert AFTER INSERT ON item_tags BEGIN
    DELETE FROM items_fts WHERE rowid = NEW.item_id;
    INSERT INTO items_fts (rowid, title, author, description, domain, body, tags)
    SELECT item_id, title, author, description, domain, body, tags
    FROM items_fts_source WHERE item_id = NEW.item_id;
END;

CREATE TRIGGER item_tags_fts_after_update AFTER UPDATE ON item_tags BEGIN
    DELETE FROM items_fts WHERE rowid IN (OLD.item_id, NEW.item_id);
    INSERT INTO items_fts (rowid, title, author, description, domain, body, tags)
    SELECT item_id, title, author, description, domain, body, tags
    FROM items_fts_source WHERE item_id IN (OLD.item_id, NEW.item_id);
END;

CREATE TRIGGER item_tags_fts_after_delete AFTER DELETE ON item_tags BEGIN
    DELETE FROM items_fts WHERE rowid = OLD.item_id;
    INSERT INTO items_fts (rowid, title, author, description, domain, body, tags)
    SELECT item_id, title, author, description, domain, body, tags
    FROM items_fts_source WHERE item_id = OLD.item_id;
END;

-- A tag that many items have is slow to rename, as each of them is indexed
-- again, with its text: for 5,000 articles, some 17 seconds in one call.
CREATE TRIGGER tags_fts_after_rename AFTER UPDATE OF name ON tags BEGIN
    DELETE FROM items_fts
    WHERE rowid IN (SELECT item_id FROM item_tags WHERE tag_id = NEW.id);
    INSERT INTO items_fts (rowid, title, author, description, domain, body, tags)
    SELECT item_id, title, author, description, domain, body, tags
    FROM items_fts_source
    WHERE item_id IN (SELECT item_id FROM item_tags WHERE tag_id = NEW.id);
END;
