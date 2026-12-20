<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# foliate-js

A copy of the files of foliate-js that the reader uses, byte for byte. Nothing
in this folder is edited by hand, except this file.

- **Source:** <https://github.com/johnfactotum/foliate-js>
- **Commit:** `78914aef4466eb960965702401634c2cb348e9b1`
- **Date of the commit:** 2026-05-01 ("Use original hrefs for external links and add isExternal in fb2.js (#129)")
- **License:** MIT, "Copyright (c) 2022 John Factotum" (the `LICENSE` here; the
  REUSE annotation is in `REUSE.toml` and the text in `LICENSES/MIT.txt`)
- **Copied by:** `build-aux/update-foliate-js.sh`, in TAR-087 (Stage 4)
- **Why a copy and not a submodule** (DEC-069): the whole project is 13 MB, 12.7
  of them the `pdf.js` that only Stage 8 uses; and a submodule does not come
  with every worktree nor into the offline build of the Flatpak.

## The files

`view.js` (`<foliate-view>`), `paginator.js` (scrolled and paged text),
`epubcfi.js`, `progress.js`, `overlayer.js` (highlights and search matches),
`text-walker.js` and `search.js` (loaded on the first search), 98,793 bytes in
all, and the `LICENSE`. They are the files that the page asked for while a book
of one section was opened, scrolled, paged and searched (TAR-084).
`SHA256SUMS` has the sum of each; check it with `sha256sum -c SHA256SUMS`.

## Left out

- `epub.js`, `mobi.js`, `fb2.js`, `comic-book.js`, `pdf.js`: the loaders of
  books. Lectern hands `<foliate-view>` a book object it builds itself, so
  `makeBook` never runs. `view.js` names them in dynamic imports that are never
  reached.
- `vendor/` (`pdfjs`, `zip.js`, `fflate.js`): only the loaders use it. `pdf.js`
  comes back with Stage 8, with its own commit and size.
- `fixed-layout.js` (only for pre-paginated books), `footnotes.js`, `tts.js`,
  `dict.js`, `quote-image.js`, `opds.js`, `uri-template.js`.
- `reader.html`, `reader.js`, `ui/`, `tests/`, `rollup/`, `package.json`,
  `package-lock.json`, `eslint.config.js`, `rollup.config.js` and the
  README: the demo reader and the project's tooling.

## No patch

foliate-js goes in as it is. If a day it needs a fix, the fix is a `.patch` file
beside the files, and this file tells it: what it changes, why, and that
`SHA256SUMS` describes the files before it.

## To update

1. Pick a commit of upstream and run `build-aux/update-foliate-js.sh COMMIT`,
   with the full 40-character hash. It downloads that commit, checks that every
   file of the list is there and imports nothing outside it, copies the files and
   writes `SHA256SUMS`.
2. Edit the commit and its date above, and the size if it changed.
3. Read the diff: a change in a file that the reader depends on needs the tests
   of the reader run (`make test`) and a look at the page by hand.
4. `make lint`.
