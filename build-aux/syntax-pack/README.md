<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# The language pack of the reader

`crates/lectern-core/src/reader/syntaxes.packdump` holds the syntaxes that color
the code of an article (DEC-070, DEC-071): the 75 that come with `syntect`, plus
TypeScript, TSX, TOML, SCSS, Sass, Kotlin, Swift, Dockerfile and PowerShell,
84 in all (Sass only because SCSS includes it). This folder makes it. It is a
Cargo project of its own, out of the workspace, run by hand; only the pack goes
into the app. That keeps `yaml-rust` (RUSTSEC-2024-0320, unmaintained), which
`syntect` needs to read `.sublime-syntax` files, out of the app's lock and out
of `cargo deny`.

- `sources.tsv`: the manifest. For each of the nine files, the repository, the
  commit, the path, the license, the copyright lines and the sha256; and a row
  for each of the files of syntect's 75 that has a license of its own (YAML,
  Rust, C#) and one for the rest of them.
- `fetch.sh FOLDER`: downloads the nine files at their commits and checks the
  sums. Needs `curl`.
- `src/main.rs`: loads the 75, adds the nine and writes the pack, not
  compressed (it loads in half a millisecond, and git compresses it anyway),
  and the notices of all the syntaxes, from `sources.tsv`.
- The one change: PowerShell's `` `u{...} `` escape uses a subroutine call
  (`\g<1>{1,5}`), which `fancy-regex` does not implement. `main.rs` writes
  `[0-9a-fA-F]{1,5}` in its place, which matches the same strings. The change
  is made only where the text is found exactly once.

## To make the pack again

From the root of the repository:

```sh
build-aux/syntax-pack/fetch.sh _build/syntax-sources
make cargo ARGS='run --release --manifest-path build-aux/syntax-pack/Cargo.toml --target-dir _build/syntax-pack-target -- _build/syntax-sources crates/lectern-core/src/reader/syntaxes.packdump crates/lectern-core/src/reader/syntaxes-notices.txt'
make test TEST_ARGS='-p lectern-core --test syntax_pack'
```

The pack is `bincode` of `syntect`'s own structures, so the `syntect` of this
project (pinned to `=5.3.0`) must be the one of `crates/lectern-core`. Move both
together, then make the pack again: the test fails at once if they drift. The
same goes for the day `syntect` replaces `bincode`. Git keeps every version of
the pack, so make it again only when a syntax or the dump format changes.

## Licenses

The notices of every syntax are in `sources.tsv`, in `REUSE.toml` and in
`crates/lectern-core/src/reader/syntaxes-notices.txt`, which the package installs
in `share/licenses/<app id>/` with the license texts (`MIT.txt`, `Apache-2.0.txt`,
`Unlicense.txt` and `LicenseRef-sublimehq-Packages.txt`, the license of the 75).
The About dialog shows them from TAR-109 on. The test `syntax_pack` fails when
a row of `sources.tsv` has no notice, or its license is not installed. Known
limits of the syntaxes (not of the pack): the Swift one leaves its function
declaration open on a `func` with no body, such as a protocol requirement, and
colors what follows as part of it.
