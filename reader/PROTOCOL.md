<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# The protocol between the page and the app

What the shell in the page and the app say to each other, written once. The
transport is replaceable (the WebKit script message handler today, another one in
2028, DEC-013): it carries the text of one message and nothing else. The types,
the limits and the decoder are `crates/lectern-core/src/reader/protocol.rs`; one
example of every message is in `reader/protocol/golden/`, which the tests of the
core and the tests of the page both read (`index.json` lists the files, since a
page cannot list a folder). A test fails if the table of limits differs from the
constants, if a type has no example, or if an example does not read and write
back equal; the rules of the page below are for its modules to keep, and no test
of the core reads them.

## The shape of a message

One JSON object, in UTF-8, on one line:

```json
{"v": 1, "type": "relocate", "visit": 3, "place": 0.41, "seen": 0.5, "end_in_view": false, "columns": 1}
```

- `v` is the version of the protocol, an integer; it is 1.
- `type` is the name of the message, in lower case with `-`.
- The other fields belong to the type, in `snake_case`. A field that is optional
  is left out when it has no value (never `null`); a flag that is `false` may be
  left out where the tables say "default false".
- `visit` says **which opening of which article** a message is from: a whole
  number from 1 to 2^53 - 1 that the app raises by one at each `open` (also when
  the same article is opened again) and sends in it. The shell keeps the one of
  its last `open` and **stamps it in `ctx.send`**: a module never sees it. From
  the moment the shell takes a new `open` until the `load` of its section, it
  drops everything a module sends, except `error`. The app drops every message
  whose `visit` is not the current one (`Intake`). Every message below carries
  it, except `ready` (it is not from an article) and `error`, which may. The app writes its `open` with `Intake::open`, which raises
  the visit only after the command was written: if the protocol refuses the
  `open` (a limit, a bad address), the article on the screen keeps its visit and
  is still heard.
- The order of the keys means nothing. Numbers are JSON numbers. **A whole
  number has no point**: a version, a visit, an id, a count or a number of pages
  written `24.0` is refused as malformed, and so is one that has a fraction. A
  fraction (a place, a coordinate) may be written `1` or `1.0`.
- Coordinates are CSS pixels from the top left of the viewport of the shell, and
  are **not** multiplied by the zoom of the view: the app does that (TAR-084,
  part 2, question 2).
- A place is a fraction of the text, 0 to 1, as `ReadingPlace` holds it: `seen`
  is never behind `place`.

The page writes a message with `ctx.send({type: 'relocate', ...})`: the shell
adds `v` and `visit`. The app gets the text through `Message::decode` and writes
one with `Command::encode`.

**How a message travels.** The page sends the JSON text through its script
message handler, as a string. The app calls `window.lectern.receive("<text>")`
in the isolated world of the page, with the JSON **as a string, never as an
object**: the page parses it itself, so that what the app wrote is what the
decoder read.

**A flood.** A page that sends without stopping is stopped by the app's side of
the view (TAR-100), not by the protocol: it keeps only the last `relocate` and
the last `selection` of a turn of the loop, and ends the page's process if it
goes on. The decoder only answers for one message at a time.

**What is logged.** The app logs the rule that a message broke and the name of
its field, never its text. The `text` and the `module` of an `error` go to the
log with the control characters escaped, since a page may write anything.
A `ready` (or any message) of another `v` is logged as a `warn`; a message
that is merely refused, or from another visit, as a `debug`.

**Text is never cut in the middle of a pair.** A page that cuts a text to a limit
(a selection, a note) cuts it between characters: never between the two halves
of a pair of UTF-16 (a character outside the basic plane, such as an emoji, is
one character and counts as one). The limits below count characters.

## What the page sends (`Message`)

| `type` | Fields | When |
| --- | --- | --- |
| `ready` | none | The shell is loaded and its modules are installed; it takes commands. The shell sends it only when `position`, `page-style`, the view of foliate-js and the three style sheets have loaded: if one of them does not, it sends an `error` with its name and never `ready`, and the app shows that the reader could not start, with a way to try again. Any other module that fails leaves an `error` in the log, and the article opens without it. |
| `relocate` | `visit`, `place`, `seen`, `page` (optional: `page`, `pages`, from 1), `end_in_view`, `moved` (default false), `columns` | The view moved. `place` is the first visible line and `seen` the end of the last one (TAR-084, part 3); `end_in_view` is whether the end of the article is in view (its last block, not the text a box hides). `moved` is true only after a gesture of the person (a key, the wheel, a touch, the caret, a link), and false for the page's own moves (a restore, a new layout, a late image): **the app saves a place only when it is true**. `columns` is 1 or 2, the number in use. When a place is told: in the paged modes, as soon as the queue of turns is empty; in the scrolled one, at most every 300 ms while it moves, and once at the end. Nothing is told at an `open`, as the app would drop it: no more than 300 ms of scrolling can be lost. |
| `selection` | `visit`, `text`, `rects`, `collapsed`, `truncated` (default false) | The selection changed. `rects` has one rectangle for each line that is in view (the bar points at what is on the screen); with more than 64 of them, the page keeps the first 32 and the last 32 of those in view. `collapsed` is the selection gone, with no text and no rectangle. A text over the limit is cut by the page, which says `truncated`. |
| `context-menu` | `visit`, `x`, `y`, `on_selection`, `link` (optional), `word` (optional) | The reader asked for a menu (right click, long touch). `link` is the address of an external link under the pointer (`http`, `https` or `mailto`; an address over the limit, or of another scheme, is left out and the rest is sent); `word` is the word under it when nothing is selected. |
| `key` | `visit`, `key`, `ctrl`, `alt`, `shift`, `meta`, `repeat` (all default false) | A key that the page does not consume and gives back. `key` is the `key` of the DOM event. Space or Page Down at the end of the article is one of them: the page turns no further and gives the key back, the app finishes the article and never opens the next one (`design/spec/reader.md`). `repeat` is true while the key is held: the app never finishes an article, nor goes to another, for a key that repeats. |
| `link` | `visit`, `target`, `rect` (optional) | A click on a link. `target` is `{kind: "external", href}`, `{kind: "internal", href}` (the page goes there by itself; a notice only) or `{kind: "footnote", href, note}`. `note` is a list of spans, `{text, bold, italic, code, href}` with the marks default false and `href` optional: the text of the note with the marks of the design and no HTML. `rect` is where the link is, for a popover to point at. |
| `find-result` | `visit`, `id`, `index` (optional), `total` | The answer to a `find`: `id` is the command's; `index` is the current match, counted from 0 (left out when there are none), and `total` how many there are. The page stops counting at 10,000: a `total` of 10,000 means "10,000 or more", and the app asks `Message::match_count()` (`Exact` or `AtLeast`) so that no screen knows the number; the bar shows "10,000+". |
| `fonts-missing` | `visit`, `families` | Fonts that the style asked for and the page could not load. |
| `error` | `visit` (optional), `module` (optional, no control character), `text` | A module failed or is missing. For the log only: the text is the name of the module and the message of the exception, never shown to the reader, never stored. |

**Addresses.** An `external` link, the `link` of a `context-menu` and the `href` of
a span accept `http`, `https` and `mailto` (the scheme in any case, and
something after it) and nothing else: any other address makes the decoder refuse
the message, and the page never sends one. An `internal` link and the `href` of
a footnote are as the text wrote them (`#section-2`). The app opens an
`external` address once: the guard of TAR-100 and `links.js` both send the same
`external`, and the app opens it on the first and drops the other. The guard
also posts `lectern-guard:<address>` through the same handler. That text is
outside this protocol (it is not JSON, and it has no `visit`): the app reads it
apart, and takes the address only if it is of the three schemes.

## What the app sends (`Command`)

| `type` | Fields | What the page does |
| --- | --- | --- |
| `open` | `visit`, `address`, `language` (optional), `dir` (`ltr` or `rtl`), `place` (optional) | Opens the article at `address`, which is `lectern://reader/article/<id>`; sets the book's `dir`; goes to `place` when there is one. The page answers with `relocate`. |
| `style` | `css`, `attrs` | Puts the sheet in the page's `adoptedStyleSheets` and the attributes on its root and in the paginator. `attrs` is `style::PageAttrs`: `layout` (`scrolled`, `paged`, `two`), `background` (`system`, `light`, `sepia`, `dark`, `black`), `theme` (`light`, `dark`), `indent` (the class of the article), `margin` (pixels, the paginator's margin) and `column_width` (characters, which the page turns into pixels). It is sent after `open` and whenever a setting or the system's style changes; the page keeps its place. It may also come before the first `open`: the page keeps it and applies it to the article when it opens. |
| `goto` | `to`: `"next"`, `"previous"`, `"start"`, `"end"` or `{"place": 0.25}` | Turns the page (a screen when scrolled), or jumps. |
| `find` | `id`, `query`, `step` (`"first"`, `"next"` or `"previous"`) | Searches, ignoring case and accents, and answers with `find-result`. `first` is a new search from where the reader is. A `find` that a newer one overtakes gets no answer, or a late one: the app keeps the `id` of the last `find` it sent and takes only the `find-result` that carries that `id` (the answer does not carry the query; the `id` is what tells them apart). |
| `wheel` | `x`, `y`, `dx`, `dy`, `notch` | The wheel, in CSS pixels of the view, in the paged layouts, where GTK takes it: the page scrolls the table, the code or the formula under the pointer if it still can, and turns the page otherwise (module `modes`). `notch` is true for a notch of a mouse wheel (GTK's unit `Wheel`) and false for a touchpad (`Surface`): the page cannot tell them apart by the pixels. A notch is 53 pixels of `dx` or `dy` and turns one page each; an event that holds two of them (106) turns two pages. A touchpad adds its pixels up to 53, turns one page, and turns no other until it is quiet for 150 ms or goes the other way. A box under the pointer that can still scroll takes every event, with no hold. In the scrolled layout the wheel is WebKit's and this is not sent. |
| `find-clear` | none | Clears the marks of the search. |
| `clear-selection` | none | Clears the selection. |
| `caret` | `on` | Turns the text cursor (F7) on or off. |

## The limits

The text of a message that arrives is hostile: the page shows somebody else's
article. The decoder refuses what passes a limit, with a typed error and no
panic; the app drops it and counts it. The encoder refuses the same, so the app
cannot send what the page would not read.

| What | Limit |
| --- | --- |
| A whole message | 1 MiB (`MAX_MESSAGE_BYTES`) |
| Depth of the brackets, the object counted as 1 | 6 |
| Text of a selection | 50,000 characters |
| Rectangles of a selection | 64: the first 32 and the last 32 of the lines in view |
| The word under the pointer | 128 characters |
| An address (a link, a span) | 2,048 characters, none of them a control character |
| The `key` of a key event | 32 characters, none of them a control character |
| Spans of a note; one span; the whole note | 128; 4,000 characters; 16,000 characters |
| Families of `fonts-missing`; one family | 16; 128 characters |
| Text of an `error`; its module | 2,000; 64 characters |
| What is searched for | 256 characters |
| The style sheet | 131,072 characters |
| Margin and column width of the style | at most 200 pixels, and from 1 to 200 characters |
| Language tag | 35 characters of `A-Z a-z 0-9 -` |
| Digits of the id of an article | 20 |
| Pages; matches | 100,000; 10,000 (where the count stops) |
| A coordinate; a width or a height | at most 1,000,000 pixels from 0 |

**The limits are data.** `reader/protocol/limits.json` holds every number of this
table (`max_selection_chars`, `max_rects`, and so on). The Rust constants are
tested against it, and the numbers written in `reader/js/protocol.js` are tested
against it by name and by value in the bench (the page cannot fetch the file
when it runs: its policy lets it read `lectern://reader/css/` and nothing else,
so nothing of `reader/protocol/` is installed). Beside the
examples, `reader/protocol/golden/refused/*.json` holds the messages that are
refused, one for each rule: `why`, `direction` (`message` or `command`), the
`input` (or a `text` that is not JSON), the `refused` reason (`malformed`,
`version`, `unknown-type`, `too-deep`, or `field` with the `field` and the
`problem`: `too-long`, `too-many`, `not-finite`, `out-of-range`, `invalid`) and,
for a limit, its `limit` name in `limits.json` and a `fill` that builds the long
text (`length: "limit+1"` is one past the limit, and the same file built at the
limit must be read). `index.json` of each folder lists its files, for a test of
the bench, which cannot list a folder. The JavaScript of the page refuses the
same messages, and both sides compare the reason. A file with `core_only` is for
the core alone, because a page cannot see it (`JSON.parse` reads `1.0` as `1`).
In a `fill`, `path` is the way to the field (names, and positions in a list),
`with` is the text that is repeated, `length` is how long the result is (a
number, or `limit+1`), `prefix` is a text put before it (an address starts with
`https://`), `prefix_counts` says that the prefix is part of the length (an
address of 2,048 characters has its scheme in them; without it, only the
repeated text is counted), and `as: "array"` makes a list of `length` copies of
`with` instead of a text. A message of a megabyte is not kept in a
file: `max_message_bytes` and an input that is not UTF-8 are tested in Rust.

Limits count characters, not bytes. A text field has no NUL. A number is finite;
a fraction is from 0 to 1.

## Versions and compatibility

- The page and the app ship in one package, so they are never of two versions.
  The rules are for the day they are.
- **Unknown field: ignore it.** Both ends read what they know and leave the rest.
- **Unknown `type`: drop the message** and count it. The page logs an unknown
  command and goes on; the app counts an unknown message in `Intake`.
- **A new optional field or a new type does not change `v`.** Renaming or
  removing a field, changing what it means, or making an optional field required
  does: `v` goes up, and an end that gets another `v` drops the message.
- A message with no `v`, or whose `v` is not an integer, is malformed; one whose
  `v` is another integer is of another version.

## The modules of the page

Every file of `reader/js/` that handles one part of the page (the place, the
modes, the keys, the selection, the search, the links) exports one function:

```js
export function install(ctx) { ... }
```

`ctx` is the same object for all of them:

| Member | What it is |
| --- | --- |
| `ctx.view` | The foliate-js `View` of the open article. |
| `ctx.send(message)` | Sends a message to the app: an object with `type` and its fields, with no `v`. The shell checks it against the limits above and drops (and logs) what the app would refuse. |
| `ctx.on(type, handler)` | Registers the handler of a command, called with the command's object (no `v`). One handler for each `type`: a second one for the same `type` is an error, reported as an `error` message, and the first stays. |
| `ctx.log(text)` | Writes a line to the console of the page. It sends nothing. |

The shell (TAR-096) loads each module by name, `reader/js/<name>.js`, and calls
`install(ctx)`. A module that is missing, does not export `install`, or throws
becomes an `error` message, and the others still load. A module keeps to its
own messages, so that nobody edits the shell to add one:

| Module | Sends | Handles |
| --- | --- | --- |
| the shell itself | `ready`, `error`, `fonts-missing` | `open`, `style` |
| `position` | `relocate` | `goto` |
| `modes` | none | `caret`, `wheel` |
| `keys` | `key` | none |
| `selection` | `selection`, `context-menu` | `clear-selection` |
| `find` | `find-result` | `find`, `find-clear` |
| `links` | `link` | none |

A module is told its messages by name, never by a table in the shell; a new part
of the page is a new file and a line in this table.
