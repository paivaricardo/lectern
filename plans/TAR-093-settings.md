<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# TAR-093, parts 1 and 2: the settings as CSS and in the database

Branch `tar-093-settings-css`. The fonts (parts 3 and 4) are in `tar-093-fonts`.
The contract is `plans/TAR-088.md`, as changed by the review (CONTRACT-2: points
2, 7, 8 and 9).

## Part 1: `reader/style.rs`

- [x] One test for each row of `reader/css/VARIABLES.md`: a setting changes only
  its property.
- [x] The wrap (`pretty` only with Justify and Hyphenate both off) and the weight
  (370 on a dark page, 400 on a light one).
- [x] The fonts: the six stacks, a custom family before Literata, `@font-face`
  of an imported font, once for a family, none for a font whose file is gone.
- [x] Every name that comes from outside goes through `quoted`; hostile names,
  every character below U+3000, and the file of a font percent-encoded.
- [x] Snapshots `style_*` for each background and each layout.
- [x] `stylesheet(settings, fonts, dark) -> Styles { css, attrs: PageAttrs }`
  and `FontEntry { family, source }`; the `src` of a face through `Route::Font`.
- [x] The worst case (200 fonts, every setting at an extreme) fits the limits
  of the protocol; a face only for the fonts that the settings use.
- [ ] Mutation run over `style.rs`.

## Part 2: `reader/store.rs`, `facade/reader/settings.rs`

- [x] `store::read`: the defaults, a value out of the range, damaged JSON.
- [x] `store::write`: round trip, only the keys that changed.
- [x] `zen_hint_seen`, `mark_zen_hint_seen`; `reset_text_layout` writes only the
  eight.
- [x] A write that fails (a database with no room left: `SQLITE_FULL`, since a WAL file does not open under `ulimit -f 0`) gives a typed error and changes nothing.
- [x] `change_reader_settings`: reads, changes and writes in one transaction;
  the event only if a key changed; two quick changes make two steps.
- [ ] Mutation run over `store.rs`.

## Where this stopped (2026-12-20)

Done and green (`make lint`; `make test TEST_ARGS='-p lectern-core --lib reader::'`
except the one test named below): the review's three required changes.

- The faces of the six fonts reach the sheet: the text font and the heading
  font, each once, with the file, weight and style of the catalog; Literata too
  when either is a font of the person. One test reads one face for each file of
  each of the six.
- A static imported font is declared at `400`, a variable one over `100 900`
  (the `variable` field of `FontSource::File`).
- "System Monospace" is `monospace` alone and "System Font" is `sans-serif`, the
  document font of the system; `VARIABLES.md` says so. TAR-100 gives both
  generics the families of the system's settings.
- Suggestions taken: one snapshot for the three layouts, one arm for the control
  characters of `quoted`, `MAX_CSS_CHARS` in the worst-case test, and the
  "default over a value that does not read writes nothing" rule is said in the
  doc of `store::change`.

Left:

- [ ] The mutation rounds over `store.rs` (the first 18 rules of `store-short`
  were all noticed) and `style.rs`; the lists are in `_build/` (git-ignored).
- [ ] The test `contract_tests::the_files_of_the_reader_name_who_writes_them`
  fails on `stage-4` itself: the `//!` of `protocol.rs` no longer says "Written
  by TAR-089". It is TAR-089's file.
