<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Library follow-ups

One round on the library of Stage 3, between the account (TAR-056) and the
pull, the outbox and the prefetch (TAR-057 to TAR-059), which rest on it. It
belongs to no single task: each commit names the one it serves. Nothing that
opens this library has shipped, so `schema/0001_initial.sql` itself changes,
and there is no second migration. `items_fts` and `library/search.rs` belong
to TAR-055, and stay as they are.

## Steps

### 1. One place per article (DEC-058 and DEC-060, for TAR-050)

- [x] Inbox (`View::ToRead`) is "not archived and in no folder", in `list`
      and in `count`, with an index of its own.
- [x] `Place`, `set_place`, and what `set_archived` and `set_folder` answer.
- [x] The place after a `merge`, and how the outbox copies one.
- [x] Break each rule once.

### 2. What is still to be fetched (for TAR-059)

- [x] The table `fetches`.
- [x] The text: `content::postpone`, and `content::unfetched` with the time.
- [x] The images: `images::unfetched`, `images::of_item`, `images::fetched`
      and `images::postpone`.
- [x] Break each rule once, and time the queries.

### 3. Every image address the library cites (for TAR-059)

- [x] `images::cited`, and its time with 20,000 items.

### 4. Shared helpers

- [x] `Instant` in `types.rs`, read and written.
- [x] One capture of the log for the crate; one empty library and one
      `check_index` for the tests of the library.

### 5. English

- [x] The names of the lists in the comments of the core.

### 6. The review's findings (see `library-follow-ups-review.md`)

- [x] M1: `images::refetch_all`, for the prefetch to call when the cache folder is lost.
- [x] M2: `content::LONGEST_WAIT`, and a wait further than that from now is due.
- [x] L2: the trigger `fetches_after_new_home`.
- [x] Break each rule once.

## Design

### One place

```rust
pub struct Place { pub archived: bool, pub folder_id: Option<FolderId> }

pub fn set_archived(connection: &Connection, id: ItemId, archived: bool) -> Result<Place, LibraryError>;
pub fn set_folder(connection: &Connection, id: ItemId, folder: Option<FolderId>) -> Result<Place, LibraryError>;
pub fn set_place(connection: &Connection, id: ItemId, place: Place) -> Result<Place, LibraryError>;
```

- Each setter leaves the item in exactly one place, whatever it had: an item
  that Instapaper sent archived and in a folder goes to Inbox with
  `set_folder(None)` as with `set_archived(false)`.
- **Undo.** The three answer the place the item had, and `set_place` gives it
  back. The answer is better than the item of the list, which can be older
  than the library. `Place` has two fields, and not three variants, because
  the server can send both: an item that had both gets both back.
- The two setters applied in turn copy no place any more, as the second undoes
  the first: whoever copied one (the outbox before a `merge`, the tests of the
  search) uses `set_place`.
- `upsert` stores what it is given, and the schema has no `CHECK`.

### The place after a merge

`merge` gives the kept item the whole place of the duplicate. Before, it took
the duplicate's `archived` and the folder of either, which now would join the
place of one with the place of the other. The duplicate in Inbox takes the kept
item out of its folder, as it already took it out of the Archive: it is
what the save did on Instapaper (the fake's "A URL saved again" in
`instapaper/fake.rs`), and the next pull would say the same.

### The counts

On 20,000 items (Python's SQLite 3.46, in memory, rows of some 500 bytes),
Inbox as `archived = 0 AND folder_id IS NULL`:

| Library                                  | Query | `items_by_folder` | with `items_by_place` |
| ---------------------------------------- | ----- | ----------------- | --------------------- |
| half archived, a quarter in folders      | count | 6.3 ms            | 0.1 ms                |
| half archived, a quarter in folders      | page  | 0.1 ms            | 0.1 ms                |
| all but 30 archived                      | count | 6.3 ms            | 0.0 ms                |
| all but 30 archived                      | page  | 6.6 ms            | 0.0 ms                |

SQLite picks the index of the folders for `folder_id IS NULL`, and then visits
every item out of a folder. So `items_by_place (folder_id, archived,
saved_at)` gives Inbox an index of its own, for the first screen of the app:
most of an old account is archived. The count of the Archive, which scans, now
scans that index instead of the rows: 0.4 ms instead of 2. `items_by_folder`
stays, as the list of a folder has its archived items too, in the order of
their times.

### What is still to be fetched

```sql
CREATE TABLE fetches (
    item_id    INTEGER NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    kind       TEXT NOT NULL CHECK (kind IN ('text', 'images')),
    attempts   INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    not_before INTEGER,
    PRIMARY KEY (item_id, kind)
) STRICT, WITHOUT ROWID;
```

- A text is still to be fetched when the item has no row in `content`, as
  before; its row in `fetches` says only that an attempt failed. The images
  are still to be fetched while their row is there, and no row means done:
  nothing else in the library knows it.
- **Triggers keep it**, as they keep `items_fts`. Three functions write a
  cover (`upsert`, `set_details`, `merge`) and two a text (`store`, `merge`);
  a trigger is in the same statement, so each write is still whole without a
  transaction, and no writer can forget it. The triggers fire:
  - a new item with a cover, or an item whose cover is another one: its
    images are pending, with no attempt. The pull writes the same cover on
    every cycle, which is no change;
  - a text stored, or moved by a merge: the row of the text goes, and with
    images in it the item's images are pending, with no attempt. The same
    text stored again counts, as the user asked for it again.
- An archived item is pending too, and only the query leaves it out: when it
  becomes a favorite or comes back, the prefetch finds it.
- **A new home.** Another `url` or another `remote_id` is another place to fetch
  the text from, so a trigger drops the attempts at the text (only them: the images
  keep theirs). The pull writes the same values on every cycle, which is no change.
  An item already marked `unavailable` has no attempts left to forget: the mark took
  them away.
  `content::postpone` and `mark_unavailable` take only the id, so the caller (TAR-059)
  checks in the same transaction that the item still has the `url` and `remote_id` it
  tried, or a failure of the old address is charged to the new home.
- **A lost cache.** The library takes the images as downloaded when `fetched` says
  so, and cannot see their files. `images::refetch_all` makes every item with a cover
  or cited images pending again, with no attempt and no wait. The prefetch (TAR-059)
  calls it once per loss, not once per cycle that finds the folder missing: the
  folder only comes back with the first image downloaded, so a cycle in which every
  download fails would reset the attempts and the waits for ever. It calls it before
  any download of the session, with none in flight (a `fetched` of a download that
  began before would delete the new row), and before an open article downloads an
  image (the folder would exist again). It records that the loss was handled, for
  example by creating the folder with a marker right after. Repeating the call resets
  the attempts and the waits.
- **A wrong clock.** `content::LONGEST_WAIT` (a day, as the outbox of TAR-058 will use)
  is the longest the caller may postpone anything, texts and images alike. Both `unfetched` queries take an item whose
  `not_before` is further than that from `now` as due, since only a clock that was far
  ahead can have written it.

```rust
// library/content.rs
pub struct Unfetched { /* as before */ pub attempts: u32 }
pub fn unfetched(connection: &Connection, now: Timestamp, after: Option<&Unfetched>, limit: u32) -> Result<Vec<Unfetched>, LibraryError>;
pub fn postpone(connection: &Connection, id: ItemId, not_before: Timestamp) -> Result<(), LibraryError>;

// library/images.rs
pub struct Unfetched { pub id: ItemId, pub saved_at: Timestamp, pub addresses: Vec<String>, pub attempts: u32 }
pub fn unfetched(connection: &Connection, now: Timestamp, after: Option<&Unfetched>, limit: u32) -> Result<Vec<Unfetched>, LibraryError>;
pub fn of_item(connection: &Connection, id: ItemId) -> Result<Option<Unfetched>, LibraryError>;
pub fn fetched(connection: &Connection, item: &Unfetched) -> Result<(), LibraryError>;
pub fn postpone(connection: &Connection, item: &Unfetched, not_before: Timestamp) -> Result<(), LibraryError>;
pub fn refetch_all(connection: &Connection) -> Result<(), LibraryError>;
pub fn cited(connection: &Connection) -> Result<Vec<String>, LibraryError>;
```

- `fetched` and `postpone` take the item as the query gave it: a download
  takes seconds, and the cover or the text can change meanwhile. If the
  addresses are no longer those, the item stays pending as it is, for the new
  ones.
- `of_item` tells the images of one item, for an archived article that opens:
  it is in no page of `unfetched`, and needs the same two ends.
- `unfetched` of the texts asks every item whether it has a text, in every
  cycle. The rows of `content` are long, so that alone read some thousands of
  pages: a median of 75 ms in one run and 245 in another, for 20,000 items with
  SQLite's default cache. The index `content_items` is the same list without
  the texts: 18 and 19 ms in the same runs. SQLite prefers the table whatever
  the index, so the query names it.
- The policy is TAR-059's: the library stores the attempts and the time, and
  the caller says both what time it is and when to try again.

### Every address

`cited` reads the covers and the `images` of the texts through the same strict
type as `content::get`, so what is not a list of texts is an error. Its time
depends on the order of the columns: SQLite keeps a long row in a chain of
pages, and reads it from the start to reach a column after the texts. With
20,000 texts of 10 kB twice (420 MB), reading `images` after `markdown` and
`plain_text` took 145 to 370 ms with the file in the memory of the system, and
20 ms before them. So `images` goes before the texts in `content`.

## Notes

- **Verification.** `make lint test` green before each commit; at the end, with
  `stage-3` merged in (after the review's fixes), 553 tests in `lectern-core`, 168
  in `lectern-gtk` and 5 doctests.
- **Rules broken**, one at a time, each one noticed by at least one test: 18 of
  the places, the lists and the merge; 15 of the texts that wait; 29 of the
  images; 19 of the table and its triggers; 13 of the last commits (the images
  of one item, the log, the instants and the search index).
  Five went unnoticed at first, and the tests now tell the wait of a text from
  the wait of its images, the order of a page with statistics, and a cover
  already downloaded.
- **Times in Rust**, through `Library`, in a debug build (SQLite unoptimized too)
  with other builds running: a file of 430 MB, with 20,000 items and 120,000
  addresses.

  | What                                           | Time          |
  | ---------------------------------------------- | ------------- |
  | `images::cited`                                | 230 to 340 ms |
  | the count of Inbox, 5,000 items                | 0.7 ms        |
  | the count of the Archive, 10,000 items         | 2.4 ms        |
  | the count of Favorites, which reads every item | 9.4 ms        |
  | a page of Inbox                                | 0.4 ms        |
  | a page of Inbox, nearly all archived           | 0.1 ms        |
  | `content::unfetched`, with nothing to fetch    | 64 ms         |
  | `images::unfetched`, with nothing to download  | 42 ms         |
  | either of them, a page of 20                   | 0.2 to 0.4 ms |

  With an optimized SQLite (Python's 3.46), on a file of 441 MB and nothing to
  fetch, the query of `content::unfetched` takes a median of 18 ms and the one
  of `images::unfetched` 14.
- **The log.** `crate::testing::LogCapture` is the one of `instapaper/client.rs`,
  now with a line for each event; the settings, the content, the account and
  the image cache had one each. The keyring's stays: it captures every crate.
- **The search index.** The tests of the tags now check it whole at each search.
- `library/search.rs` (TAR-055) was not in the stage yet. Its tests put items in
  place with `set_archived` and then `set_folder`, where now the last one wins:
  `set_place` says both.
