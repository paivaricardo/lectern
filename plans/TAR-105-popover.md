<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# TAR-105 · The reading settings popover, and its pages of text (parts 1 and 3)

Parts 1 (`reading/popover.rs`) and 3 (`reading/layout_pages.rs`), and the fake `ReaderDoor` for every screen (`testing/scripted_reader.rs`). Part 2, the fonts, is another executor's.

## Steps

- [x] `Live`: the settings as the screen shows them. A change shows at once, goes to the core as a function, and the truth (the answer of the core, or the event) replaces what is shown when no change is waiting; a refused change goes back with a toast.
- [x] The main page: five swatches, the size row, Font, the layout toggle group, Text Layout, Advanced, Fullscreen, Zen Mode.
- [x] The navigation: the header of each pushed page, Esc back one page and then close, back to the main page when it closes.
- [x] The button of the header, `win.reading-settings`, and the size actions (`larger-text`, `smaller-text`, `reset-text-size`).
- [x] Two Columns off, with its explanation, when the pane cannot hold it.
- [x] The CSS of the popover in `data/resources/css/reader.css`.
- [x] Text Layout: six rows with Decrease and Increase (hold to repeat), Justify, Hyphenate, the note of the missing dictionary, Reset to Defaults.
- [x] Advanced: Heading Font, Code Font, Preferences.
- [x] `testing/scripted_reader.rs`, committed alone (after the contract is merged).
- [x] Tests of the popover, of the pages, with the fake door.
- [x] Pictures: light and dark, wide and narrow, each page, looked at.
- [x] `make lint test` green.

## Decisions and open points

- `Live` is the one model of the popover and of its pages: a change is a function of the settings, shown at once and sent to the core; the answer (or, when it is refused, the stored copy) is what shows when no change waits.
- A page that is pushed has its title and its content only; `popover::push` puts the back header around it.
- Two Columns is judged by an estimate of the width of a character (0.467 of the size of the text, as the mockup does) and by the arrangement of the window; the page has the real measure.
- The hyphenation note needs a feeder: `layout_pages::Hyphenation::set_missing`, which the reader calls with the answer of the page. Nothing calls it yet.
- The Preferences row on Advanced fires `win.preferences`; opening on the Reading page needs a hook of TAR-106.
- The swatches are a group of toggle buttons (their accessible role is a toggle button, not a radio).

## Where this stopped (2026-12-20)

Done and merged with `reader-next`: the popover (swatches, size, layout, Text Layout, Advanced), the pages of text, the fake `ReaderDoor`, `make lint` and `reading::` green, pictures in `_build/pictures/` (never committed).

- The popover ships without the row of the Font and without Fullscreen and Zen Mode: `popover::FONT_ROW` and `popover::MODES` are `false`; the mounting sets them to `true` when the font page and the modes exist.
- The notice on hyphenation is gone (TAR-106 decided that the reader says none).
- Next week:
  - [ ] The sample of "System" and its diagonal.
  - [ ] Two Columns: when the page is open, its `columns` is the truth; the estimate `two_columns_fit` goes.
  - [ ] One module for what is written twice with TAR-106 (the rows of the fonts and the names).
  - [ ] Break each rule of the code once (two done: the age of a read, and a read during a change); `tools/schemata.py` does a list with one build.
  - [ ] The popover at 360 by 294.

### What the owner tries by hand

- Hold the minus or plus of a row of Text Layout with the pointer: it must go on, one step each 100 ms after the first 400 ms. A reviewer saw one step only with a real pointer: a `cancel` of the gesture about 50 ms after the press, as when a label changes in a plain popover. The values now have a fixed width (`width_chars(14)`), so that the page does not lay itself out again when a value changes. The display of the tests cannot show a real pointer: if one step is still all there is, the cancel is not from the layout, and the next try is to take the label out of the press (a fixed text and the value in a tooltip).
- Hold Space or Enter on the last step of a size or of a row: it stops at the end (the focus goes to the row, not to the other button).
