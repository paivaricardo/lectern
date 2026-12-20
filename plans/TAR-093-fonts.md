<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# TAR-093, parts 3 and 4: the fonts in the core, and their delivery

Part 3 is `reader/fonts.rs`, `reader/fonts/catalog.json` and
`facade/reader/fonts.rs`. Part 4 is `build-aux/fetch-fonts.sh` and the two
Flatpak manifests. Parts 1 and 2 (the sheet and the settings in SQLite) are
another executor's.

## What was decided here

- **The app ships upstream TTF files, no WOFF2** (`plans/TAR-085.md`, question
  5: Pango does not take WOFF2). So the catalog does not copy the addresses of
  `design/mockups/fetch-fonts.sh`, which are WOFF2 for four of the six: it keeps
  its Literata and Atkinson ones, and takes the upstream TTF of the other four
  (15 faces, 11 301 140 bytes installed).
- **The catalog is the one source**: `fetch-fonts.sh`, the manifests and the
  tests read it. A font has files (a face each, with its CSS weight and style)
  and its license text; a file comes from an address by itself or from a member
  of an archive (Charis and Inter), and always has the SHA-256 of the file as
  installed.
- **The fonts are not in the repository.** The notice reaches whoever installs
  the Flatpak by two files in `share/licenses/<app id>/`: `OFL-1.1.txt` (the
  text) and `fonts-notices.txt` (each family's copyright line and reserved
  names), and each font's own license text in `fonts/`.
- **An imported font** (second contract, point 9): the copy is called by the
  SHA-256 of its bytes, `<64 digits>.<ttf|otf|woff2>`, in `Paths::fonts`; the
  key `reader.fonts` of the settings holds the whole list in order, installed
  families and imported files, each as `Listed`. The list is read line by line:
  a line this version cannot read is not shown and stays as it came, in its
  place, when the list is written again. A removed font leaves its file in the
  folder (nothing is deleted), so a copy that no transaction lists is left too:
  the same file copied again lands on the same name.
- The family of an imported font is the name of the file that was chosen,
  without its extension (the manager's decision: no crate reads the `name`
  table). The same bytes, or the same family in any case (or one of the six that
  ship), is `FontDuplicate`.
- The shipped fonts are read from `Paths::shipped_fonts` (`<PKGDATADIR>/fonts`),
  where the manifests install them; there is no variable for the folder.

## Steps

- [x] This plan, committed.
- [x] `catalog.json` and `fonts::catalog()`: six fonts, the files, the sums;
      tests that the catalog is whole (ids are the `TextFont` ones, names unique,
      sums are 64 hex digits, no file name with a separator, the reserved ones).
- [x] `fonts/notices.txt` and the test that each family and its license are in it
      and in the install list of `meson.build`.
- [x] The reading of a font file: the extension, the magic, the table
      directory with limits, 20 MB, a write whole or not at all (`ulimit -f 0`).
- [x] `fonts::{list, add_installed, copy, import, remove, restore, read}` on the
      list of the settings, with their tests (a line that cannot be read, the
      family in use that is removed and restored, the folder that is not there).
- [x] The door (`facade/reader/fonts.rs`): the five commands, the event.
- [ ] A font that is in the list and was `Missing` comes back when it is
      imported again (`Copied` says whether the file was there).
- [x] `build-aux/fetch-fonts.sh` (download, `--check`, the bad sum is deleted),
      with a test of it.
- [x] The two manifests, `LICENSES/OFL-1.1.txt`, `REUSE.toml`, `meson.build`.
- [ ] `make lint test` green.
- [ ] `make package`, with the size of the Flatpak before and after.
- [ ] Each rule of `fonts.rs` broken once with `build-aux/mutate.py`.

## Where this stopped (2026-12-20)

Done and green on this branch (`make lint`, and `make test` for `reader::fonts`
with 85 tests, the whole core lib with 1980 before the last commit): the
catalog and the manifests, the reading of a font file by the open handle, the
list in the settings read item by item (a value that is not a list is never
written over), `variable` from the table `fvar` (TTF, OTF and the directory of
WOFF2), the door of the fonts, the name of a font without marks of direction or
characters of no width (the sum when nothing shows), and `fonts::sweep` (a pure
function with its tests, **not called yet**).

Not done:

- `make package`, with the size of the Flatpak before and after (the 15 TTF are
  5.88 MB with `gzip -9`, 11.3 MB installed).
- The mutation of `fonts.rs`: five rules of the old list ran and were noticed.
  Put first the rules about data, hostile files and what leaves the folder.
- The two lines of the `Makefile` for the selftests (the manager integrates):
  `python3 -B build-aux/fetch-fonts-selftest.py` and
  `python3 -B build-aux/fonts-manifest.py --check`, after
  `shard-tests-selftest.py` in `test`.

Next week, from the review of 2026-12-20:

- [ ] Orphan files: call `fonts::sweep` in the turn of `order.articles()` in
      `lifecycle::start`, before the core answers. Clean only if the key
      `reader.fonts` exists and no item is `Stored::Unknown` (today `sweep` keeps
      the file that an unknown item names, and cleans with the key absent: make
      both as the review says). Only plain files with a name of 64 hex digits and
      an extension, or `.<name>-<16 hex>.partial`. Correct the texts of the
      doc comments that say the copy is "taken away" and of `copy`.
- [ ] A family whose file is gone does not accept a newer version of it: in
      `import`, change `file` and `variable` of the item in place (the same
      family, another sum).
- [ ] Rules with no test: the undo of a font that was not in use (the three
      `if removed.*` of `restore`), a heading font chosen after the removal
      (`restore` must not overwrite it), `position.min(len)` in `restore` taken
      out, `fvar` right after a `glyf` that is not transformed, and `fvar` out of
      the last place of the directory.

