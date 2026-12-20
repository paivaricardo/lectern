<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# The custom properties of the reader

The contract between the code that turns the reading settings into a sheet
(`crates/lectern-core/src/reader/style.rs`, TAR-093) and the style sheets of the
page (TAR-097). Neither side invents a name: it is here, and a test of the core
(`reader::settings`) fails when the file and `reader::settings::css` differ, or
when a key below is not the one the code stores.

The values come from `design/spec/reader.md`, "Reading settings", and the names
from the mockup (`design/mockups/base.css`, `reader.js`), which is what the
design was approved on.

## How it is used

- The generator writes one rule, `:root { ... }`, in a style sheet that the
  shell puts in the page's `adoptedStyleSheets`; the article carries no style of
  its own, since its policy has no `style-src 'unsafe-inline'`.
- A setting that is outside its range never reaches the generator: the types of
  `reader::settings` hold only values in range.
- The page's style sheets read the properties with `var(...)` and write none.
  The two that the page's own script writes are marked below.

## The fonts

- The generator writes the `@font-face` of every face of the font in use: the
  text font and the heading font, each once, with the file, weight and style
  that the catalog of the fonts says; Literata too when the text or the heading
  font is the person's, as it is the one in reserve. An imported font has one
  face, `lectern://fonts/<file>`, over the range `100 900` when the file is a
  variable one and over `400` when it is not. The code font has none of the six.
- "System Font" and "System Monospace" are the generic families `sans-serif` and
  `monospace` of the page, never a name: the shell gives them the families of the
  system's settings (the document font and the monospace font, TAR-100). "System
  Font" is the **document** font of the system, not the one of the interface.

## The settings

| Setting | Storage key | CSS property | Range, by step | Default | Written by |
| --- | --- | --- | --- | --- | --- |
| Size | `reader.size` | `--reader-font-size` | 70, 80, 90, 100, 110, 120, 135, 150, 175, 200 (% of 18 px) | 100 (18 px) | generator, in `px` |
| Line Height | `reader.line_height` | `--reader-line-height` | 1.2 to 2.2, by 0.1 | 1.6 | generator, a number |
| Paragraph Spacing | `reader.paragraph_spacing` | `--reader-paragraph-spacing` | 0 to 2, by 0.25 (em); 0 is Indent | 1 | generator, a number in em |
| Word Spacing | `reader.word_spacing` | `--reader-word-spacing` | -10 to +50, by 5 (% of a space); 0 is Normal | 0 | generator, in `em` (the percentage times 0.25) |
| Letter Spacing | `reader.letter_spacing` | `--reader-letter-spacing` | -2 to +10, by 1 (% of an em); 0 is Normal | 0 | generator, in `em` (the percentage over 100) |
| Column Width | `reader.column_width` | `--reader-column-width` | 45 to 90, by 5 (characters) | 65 | generator, a number of characters |
| Margins | `reader.margins` | `--reader-margin` | 12 to 72, by 12 (px) | 24 | generator, in `px` |
| Justify | `reader.justify` | `--reader-text-align` | off, on | off | generator, `start` or `justify` |
| Hyphenate | `reader.hyphenate` | `--reader-hyphens` | off, on | on | generator, `manual` or `auto` |
| Layout | `reader.layout` | none: the `data-layout` attribute of the page | `scrolled`, `paged`, `two` | `scrolled` | generator, as the value of the attribute |
| Background | `reader.background` | none: the `data-bg` attribute of the page | `system`, `light`, `sepia`, `dark`, `black` | `system` | generator, as the value of the attribute |
| Text Font | `reader.text_font` | `--reader-font-family` | the six that ship, System Font, or a custom family | Literata | generator, a `font-family` list: the name of the font and its fallbacks; System Font is the generic `sans-serif` |
| Heading Font | `reader.heading_font` | `--reader-heading-font-family` | the same, or none (Same as Text) | none | generator, a `font-family` list |
| Code Font | `reader.code_font` | `--reader-code-font-family` | a custom family, or none (System Monospace) | none | generator, a `font-family` list: a custom family before the generic `monospace`; System Monospace is `monospace` alone |
| Search Engine | `reader.search_engine` | none: not a style | DuckDuckGo, Startpage, Ecosia, Google, Bing, or a custom address with `%s` | DuckDuckGo | not in the sheet |

Two more keys are stored beside them, and are no reading settings:

| Key | What it says | Default |
| --- | --- | --- |
| `reader.zen_hint_seen` | whether the toast of the first time in Zen mode was shown; it is not in the sheet | off |
| `reader.fonts` | the fonts that the owner added, in order: the families of the computer and the font files that were imported, each with its family and, for a file, the name of its copy; the list is the truth, and the sheet has an `@font-face` only for a file | none |

## What is derived

These are no settings. The generator or the page's script writes them from the
settings and from what the page measures.

| CSS property | What it is | Written by |
| --- | --- | --- |
| `--reader-measure` | The width of the column in pixels: Column Width times the width of a character of the text face, which only the page can measure | the page's script, never the generator |
| `--reader-wrap` | `wrap`, or `pretty` only when Justify and Hyphenate are both off | generator |
| `--reader-weight` | The weight of the text: 400, and 370 on the Dark and Black backgrounds, where light text on dark looks heavier | generator |

## The rules that the style sheets follow

- The class `indent` is on the article when Paragraph Spacing is 0: the space
  between paragraphs is none and each paragraph after the first has a first-line
  indent of 1.5 em. Its spacing is not `--reader-paragraph-spacing: 0`, which
  would also close the space around lists and quotes.
- `--reader-column-width` is a number of characters; the page turns it into the
  pixels of `--reader-measure` when the font is ready and again when the window
  or the font changes. A style sheet never multiplies the characters by a width
  of its own.
- A page that is `paged` or `two` is laid out by foliate-js, which sets its own
  properties (`--page-width`, `--page-gap` and the others); they are not in this
  file, and the generator never writes them.
