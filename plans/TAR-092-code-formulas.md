<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# TAR-092, parts 2 and 3 · The formulas and the colours of the code

The article is somebody else's text. What leaves `math::mathml` and
`highlight::highlight` is a closed list of elements and attributes that we
write, never a copy of the source. The page (part 1) is another executor's, in
`tar-092-article-page`; it calls the two functions with the signatures of the
contract (TAR-088), which are `mathml(tex, display)` and `highlight(code,
language)`, both `Result<String, ReaderError>`.

## Part 3: the formulas (`reader/math.rs`)

- [x] The fixtures of TAR-083: the 94 good formulas of the review, the 34 of its
      own author, the 69 hostile ones (`reader/fixtures/math/`).
- [x] Tests first: the closed list one rule at a time (the 38 hostile outputs
      and the 6 that must pass, and more), the limits, the panic, the three
      corpora.
- [x] The body: limits (10 000 characters, nesting 64), the conversion under
      `catch_unwind` on a thread of its own with a 64 MiB stack (a thousand
      `\sqrt` in a row overflow the 2 MiB of a test thread, and a stack
      overflow aborts the process, which no `catch_unwind` takes back), with a
      hook that never prints the text, the output read by a closed-list reader
      that writes its own copy.
- [x] `style` written by the crate is dropped when it has the exact form of the
      crate (colours, negative space, row gap); any other `style` refuses.
- [x] Time of the worst formula measured: 4 to 18 ms in a debug build for 10 000
      characters, thread included.
- [x] `make lint test` green; commit.

### What can come out of a formula (for the style sheet of TAR-097)

- Elements: `math mrow mi mn mo mtext mspace msup msub msubsup mfrac msqrt
  mroot munder mover munderover mtable mtr mtd`.
- `class`, only these tokens (all of the crate, `math::CLASSES`): `cell-left
  cell-right menv-align menv-alignlike menv-arraylike menv-border-only
  menv-cases menv-cells-left menv-cells-right menv-hdashline menv-hline
  menv-left-dashed menv-left-solid menv-multline menv-nonumber
  menv-right-dashed menv-right-solid menv-with-eqn mop-negated small`. They
  are the classes of `styles.css` of `pulldown-latex`, which the page has to
  restate (TAR-097): the table environments (`menv-*`), the alignment of a
  cell, a negated operator and the small size.
- Other attributes: `display` (`block` or `inline`), `xmlns`,
  `displaystyle largeop movablelimits symmetric stretchy` (`true` or `false`),
  `scriptlevel` (0 to 2), `mathvariant` (`normal`), and the dimensions
  `linethickness width height depth minsize maxsize`. Never `style`, `href`
  or `on*`.

### The commands of the crate that were read (`pulldown-latex` 0.8.0)

The review found that the crate expands macros and checks its own limit of
expansion only after it allocated: 4 400 characters overflow the stack and 2 228
take 8.7 s and 1.1 GB, and neither `catch_unwind` nor a big stack stops it. The
whole list of the primitive control sequences, the arms of the `match` in
`src/parser/primitives.rs`, was read: 842 names (sha256 of the sorted names,
first 16 digits: `48f4f29c6531f539`), kept in
`reader/fixtures/math/commands-pulldown-latex-0.8.0.txt`. The only ones that
define, store or expand are `def let futurelet newcommand renewcommand
providecommand` (`math::MACROS`, refused before the crate runs, by a search in
the plain text). `begingroup`, `endgroup`, `relax` and `char` keep no state that
grows; the others write one element or take a bounded number of arguments. The
nesting of arguments with no brace (`\sqrt\sqrt\sqrt…`, 10 000 characters, 16
shapes, a 9 900-column array) runs in a child with 800 MB of address space and
ends well.

When `pulldown-latex` is updated: make the list again with the same reading,
compare it with the file, and put into `MACROS` any new command that defines,
stores or repeats.

## Part 2: the colours of the code (`reader/highlight.rs`)

- [x] Tests first: Rust, shell, JSON and ten other languages of the pack,
      unknown language, a block past each limit (200 KiB, 5 000 lines, a line of
      2 000 characters, the time), `<` and `&`, hostile markup, no `style=`.
- [x] The body: the pack loaded once from the binary (`OnceLock`), the language
      by `find_syntax_by_token`, our own scope to class table (a closed list),
      the limits of size and of time, a block past a limit plain and whole.
- [x] First call measured (debug, loaded machine): 166 ms and +17 MB of
      resident memory for the pack and the first regexes; the second call of a
      one-line block, 0.3 ms.
- [x] `make lint` and the tests of the file green; commit.

### What can come out of a block of code (for the style sheet of TAR-097)

Only `<span class="hl-…">` and `</span>`, and text with `&`, `<`, `>`, `"` and
`'` escaped. The text of no class has no span. A span is a run of one class,
also over several lines, and a line comment takes its newline. The class is
the first scope of the grammar, from the outermost, that the table of
`highlight.rs` knows, so the quotes of a string are `hl-string` and the
markers of a comment are `hl-comment`; punctuation is `hl-punctuation` only
outside a string or a comment. The classes are `highlight::CLASSES`:

| Class | What it is |
| ----- | ---------- |
| `hl-comment` | a comment, with its markers |
| `hl-string` | a string or a regular expression, with its quotes |
| `hl-number` | a number |
| `hl-constant` | a constant of the language: true, null, a named constant |
| `hl-keyword` | a keyword, a storage word (fn, let, class) or self and this |
| `hl-operator` | an operator: + - = && and the words that act as one |
| `hl-function` | the name of a function or a call |
| `hl-type` | the name of a type, a class, a trait or a built-in type |
| `hl-tag` | the name of a tag (HTML, XML) or a key of a YAML mapping |
| `hl-attribute` | an attribute of a tag, a decorator or an annotation |
| `hl-property` | the name of a property: a CSS property |
| `hl-variable` | a variable or a parameter |
| `hl-punctuation` | punctuation that is not part of a string or a comment |
| `hl-inserted` | a line added, in a diff |
| `hl-deleted` | a line removed, in a diff |

## Closing

- [x] `build-aux/mutate.py` on each file, one rule at a time: 61 + 36 rules of
      `math.rs` and 44 + 19 of `highlight.rs`. The survivors were either given
      a test (the attributes, the colours, the dimensions, the groups that
      close, the six names of the macros, the spans of plain text, the
      nicknames) or are equivalent: `catch_unwind` inside the thread (the join
      already catches it), a missing space that is not after a quote (the name
      of the attribute is then not on the list), `>` against `>=` on a time of
      zero, an empty token of a fence (no syntax has it), and the wait of the
      caller (`recv_timeout`), whose result is the same because the thread
      stops by its own clock.
- [x] Lint: the files of this task are clean under `clippy -D warnings`; `make
      lint` stops at `fmt --check` of `facade/items.rs` and
      `facade/reader/mod.rs` (the contract's, not touched here) and at one
      `items_after_statements` in the latter.
- [x] The line of `machete`: `[package.metadata.cargo-machete] ignored =
      ["pulldown-latex"]` of `crates/lectern-core/Cargo.toml` (with the comment
      above it) is no longer needed, and the warning `unused dependency
      syntect` goes away.
