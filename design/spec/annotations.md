<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Annotations

Highlights in five colors, rich notes tied to a passage, the notes beside
the text, the annotations panel and the note editor (DEC-027). Status:
approved by the owner on 2026-12-12 (DEC-061).

- Mockup: [`design/mockups/annotations.html`](../mockups/annotations.html),
  opened straight from disk in any recent browser. Select text, click a
  highlight, draw in the sketch: everything works, nothing is saved.
- Screenshots: [`design/screenshots/annotations/`](../screenshots/annotations/).
- Styles and script: [`annotations.css`](../mockups/annotations.css) and
  [`annotations.js`](../mockups/annotations.js), over the shared
  [`base.css`](../mockups/base.css) and [`mockup.js`](../mockups/mockup.js).
- The frame around it: [the shell](shell.md). The page, its layouts and its
  settings are in the reader spec, `reader.md` (TAR-024).

Words used below: an **annotation** is a passage, a color and a **note**; a
note is a list of **blocks** and may be empty (a plain highlight).

## Principles

1. **The text stays the plainest thing on the page.** A highlight is a tint
   under the words; a note is small, in the UI face, and outside the column.
2. **A note lives beside its passage.** With room, it is in the margin, in
   full view; without room, a 20 px marker stands in for it, one click away.
3. **One click from a thought to a color.** The selection bar offers the five
   colors themselves, not a Highlight button that asks for a color next.
4. **Color is never the only sign.** Each color has a name, which the panel
   prints and a screen reader says; the current color has a ring and a check.
5. **Nothing is lost.** Changes save as they are made, each deletion has an
   Undo, and an annotation whose passage is gone waits in the panel.
6. **The keyboard never loses its place.** What opens takes the focus, and
   what closes gives it back.

## Highlight colors

Five colors, with fixed names. Each has a **fill**, drawn under the text,
and an **ink**, for rules, marker borders, swatches and the underline of the
highlight in focus.

| Color  | Fill, light pages | Fill, dark pages  | Ink, light | Ink, dark | Key |
| ------ | ----------------- | ----------------- | ---------- | --------- | --- |
| Yellow | `#f6d32d` at 62 % | `#f6d32d` at 30 % | `#e5a50a`  | `#f6d32d` | 1   |
| Green  | `#57e389` at 55 % | `#33d17a` at 34 % | `#2ec27e`  | `#57e389` | 2   |
| Blue   | `#62a0ea` at 46 % | `#3584e4` at 48 % | `#3584e4`  | `#62a0ea` | 3   |
| Pink   | `#f17cac` at 48 % | `#e66aa0` at 42 % | `#d56199`  | `#f17cac` | 4   |
| Purple | `#a050e6` at 55 % | `#884599` at 45 % | `#9141ac`  | `#a347ba` | 5   |

"Light pages" are the System background in the light style, Light and Sepia;
"dark pages" are System in the dark style, Dark and Black. The fill is
translucent, so each page gives it its own tone. Yellow's swatch on light
surfaces is `#f5c211` with a ring of its ink, since the ink alone reads as
orange. The hues are GNOME's palette, with pink from the pink accent.

The contrast of the text on the highlight, then of the highlight on the page
(WCAG 2 formula), with the reader's page and text colors:

| Background                    | Yellow      | Green       | Blue       | Pink       | Purple     |
| ----------------------------- | ----------- | ----------- | ---------- | ---------- | ---------- |
| Light, `#29292e` on `#ffffff` | 11.3 / 1.28 | 10.8 / 1.34 | 9.4 / 1.54 | 9.3 / 1.55 | 6.7 / 2.15 |
| Sepia, `#3f3122` on `#f5edda` | 9.2 / 1.16  | 8.7 / 1.24  | 7.4 / 1.45 | 7.4 / 1.46 | 5.3 / 2.02 |
| Dark, `#e4e4e4` on `#1d1d20`  | 6.0 / 2.21  | 6.3 / 2.10  | 6.6 / 2.00 | 6.6 / 2.01 | 8.9 / 1.49 |
| Black, `#cccccc` on `#000000` | 6.5 / 2.01  | 6.7 / 1.96  | 6.6 / 1.98 | 6.7 / 1.95 | 8.8 / 1.48 |

- The text passes AA (4.5:1) everywhere. The hardest cases are Purple on
  Sepia (5.3:1) and Yellow on Dark (6.0:1).
- The second number is low on purpose: a highlight is a tint, and hue does
  the rest. Yellow on Sepia is the faintest (1.16:1).
- **If a background changes, check the text again.** The mockup computes the
  table from what the browser draws: main menu, Highlight Colors.

**Without the hues.** Purple is the darkest fill of the five on purpose: a
reader who does not see red or green sees it as a blue, and only lightness
tells the two apart. The closest pairs, as the color difference ΔE (CIEDE2000)
between the fills on the page, with each deficiency at its strongest (Machado
2009):

| Reader who does not see | Closest pair on light pages | Closest pair on dark pages       |
| ----------------------- | --------------------------- | -------------------------------- |
| Green (deuteranopia)    | Blue and Purple, 9.2        | Blue and Purple, 8.6             |
| Red (protanopia)        | Blue and Pink, 7.5          | Yellow and Green, 7.8            |
| Blue (tritanopia)       | Green and Blue, 9.0         | Green and Blue, 6.3 (the lowest) |

A difference of 2 is just visible side by side; these are 6 or more, but a
highlight is often alone on the page, so the name is always at hand too.

**Overlaps.** Where two highlights share words, only the newest is drawn
there, and the older one goes on around it. Two fills on top of each other
would take the text down to 3.7:1. A click on the shared words opens the
newest; the older one opens from its own words, its marker or margin note, the
panel, or `]` and `[`. The reader cuts the ranges before it draws them.

**How it is drawn.** foliate-js draws a highlight as an overlay, one
rectangle per line. The overlay must sit **under** the text, or use
`mix-blend-mode: multiply` on light pages and `screen` on dark ones; a plain
overlay above the text would lower the contrast in the table. An overlay is
only a drawing, so each passage also needs a `<mark>` in the text, with no
background of its own, for the focus and for screen readers. Corners are 3 px;
a highlight in focus or under the pointer gains a 2 px line of its ink, and so
does its marker or note, so the pair is easy to follow.

## Making a highlight

Selecting text opens the **selection bar**, a `GtkPopover` above the first
line (below the last one, if there is no room above). It is one popover and
this spec owns all of it; the reader spec describes what its last two buttons
and Look Up show.

| In the bar          | Key          | What it does                                           |
| ------------------- | ------------ | ------------------------------------------------------ |
| Five color swatches | 1 to 5       | Highlights the selection in that color; the bar closes |
| —                   | H            | Highlights in the last color used                      |
| Add Note            | N            | Highlights in the last color used and opens the editor |
| Copy                | Ctrl+C       | Copies the text                                        |
| Look Up             | D            | Opens the Look Up popover in the bar's place           |
| Copy Quote          | Ctrl+Shift+C | Copies a Markdown quote with the article's link        |
| Search the Web      | —            | Opens the browser with the chosen engine               |

Two separators make three groups: the colors; the note, the copy and Look Up;
and what leaves Lectern. At 500 sp and below the swatches narrow from 34 to
28 sp, so the ten buttons fit a 360 sp window.

**Look Up** has two tabs, Dictionary (Wiktionary) and Wikipedia. Their
content, states and sources are in the reader spec; the mockup shows them with
a word of this article.

**Without a mouse**: F7 turns on WebKit's caret browsing; then Shift and the
arrows select, and the bar opens when Shift is released.

Clicking a highlight, or Enter on the one in focus, opens the **annotation
popover**: the note, if it is not already in the margin, then the swatches
(the current one marked), Edit Note (E) or Add Note (N), Copy Passage (Ctrl+C)
and Delete Annotation. Clicking the note opens the editor. Delete Annotation
removes the passage's color and its note, with "Annotation deleted" and Undo
in a toast.

**Staying inside the reader.** GTK keeps a popover inside the screen, not
inside a pane, so it could cover the list. Code does it: measure the popover,
and shift it with `gtk_popover_set_offset` by what passes the pane's edge.
When the pane is narrower than the popover, it is left alone.

**Imported highlights.** One that comes from Instapaper is Yellow, unless it
was made in Lectern and has its color there. It then behaves like any other:
it can be recolored (colors stay in Lectern), its note becomes a Text block,
and a passage that is not in the text goes to Not Found. For Stage 6 to check:
what the service returns to place a passage, and what happens to a note
edited on both sides.

## Notes beside the text

In the scrolled layout, notes step into the margin when everything fits in the
reader's own area (not the window, so the sections pane and the panel count):

| Part                                        | Width         | With the defaults |
| ------------------------------------------- | ------------- | ----------------- |
| The text column (the reader's Column Width) | 65 characters | 555 sp            |
| The column's margins (the reader's setting) | 2 × 24        | 48 sp             |
| A gap                                       | 12 sp         | 12 sp             |
| The notes                                   | 264 sp        | 264 sp            |
| A margin at the end                         | 24 sp         | 24 sp             |
| **Notes in the margin from**                |               | **903 sp**        |

555 sp is what 65 characters of Literata measure at the default size (see
[the reader](reader.md), "Typography"). The sum follows the font, the column
width and the text size: at 135 % it is about 1097 sp. The reader's page
measures its real column and decides by itself, since the notes are part of
it.

- **With room: in the margin.** The text and its notes are centered together.
- **Without room: markers.** A 20 px button in the margin after the text, at
  the passage's first line; it opens the annotation popover.

At 1400 px the sections pane leaves the reader 718 px, so it shows markers;
F9 hides the pane, gives it 1000 px, and the notes step into the margin.

- **A margin note** has a 3 px rule in the ink of its color, aligned with
  the passage's first line. If two would overlap, the second moves down,
  14 px after the first. Text is 13 px in the UI face; sketches, images and
  maps are thumbnails 132 px high. Past 280 px the note fades out.
- Clicking a margin note opens the editor. Pointing at a note underlines its
  passage, and the reverse.
- **Markers** use the fill with a border of the ink, and the lines of the note
  icon: the colored box is its frame. They sit 2 px after the text column. Two on
  the same line stack, 4 px apart. The tooltip is "Open the Annotation (Enter)",
  the action's name in [the table of every
  shortcut](preferences.md#keyboard-shortcuts); the accessible name says which
  one it is (see Accessibility).
- **Margins under 24 sp.** The reader lets them go down to 12, where the
  marker does not fit. It becomes a tab 6 px wide and 20 px high, filled with
  the ink and with no glyph, and the whole strip of margin beside it takes the
  click. The highlight itself opens the same popover and is the larger target.
- A highlight with no note has neither.
- In right-to-left text the margin of the notes is the left one.
- Markers and margin notes are part of the reader's page (the WebView): they
  scroll with the text. Popovers, panel and editor are GTK.

### Paged and Two Columns

- **Notes show only as markers**, at any width. A page has no room to grow
  beside or below, and the pair of columns already takes the margins.
- A marker sits 2 px after the text of **its own column**: in Two Columns, the
  left column's markers are in the gap between the two, the right column's in
  the outer margin. Gap and margins under 24 sp get the tab above.
- It shows on the page where the passage starts. The highlight goes on to the
  next page; the marker is not repeated.
- **A marker wins over a page turn.** A tap is checked against the marker
  first, then links and highlights, and only then turns the page. The marker is
  also above the page-turn button, where both are in the same margin. A swipe
  that starts on a marker is still a swipe.
- `]`, `[`, Go to Passage and a row of the panel turn to the page where the
  passage starts. Turning the page closes the selection bar and the annotation
  popover, whose passage may be gone.

**In Zen mode**, highlights stay, since they are part of the text; markers and
margin notes hide, and come back on leaving. Clicking a highlight still opens
its popover, note included.

## The annotations panel

A pane at the right of the reader, opened with Toggle Annotations
(Ctrl+Shift+A) in the reader's header, or in its bottom bar in a narrow
window. It is an `AdwOverlaySplitView` with `sidebar-position = end`, around
the reader alone.

| Reader and panel together | Panel                                                          |
| ------------------------- | -------------------------------------------------------------- |
| from 960 sp               | Beside the reader, 340 sp wide, in the secondary sidebar color |
| 959 sp and less           | Over the reader, 340 sp wide                                   |
| 399 sp and less           | Over the reader, 300 sp wide, so 60 sp of a 360 sp window show |

The panel starts closed, and only the user opens or closes it: resizing the
window, F9 or crossing 960 sp never do. Over the reader it has its own Toggle
Annotations button, and Esc, a click on the dimmed page or going to a passage
close it. Beside the reader it stays.

From top to bottom:

1. **Header**: the title and the count ("11 annotations", or "3 of 11
   annotations" while filtering); Search; a menu with the order (Reading
   Order, Newest First), Copy All as Markdown and Export Annotations….
2. **Filters**: the five colors, each turned on and off by itself, and a menu
   of types: All Types, Highlights Only, With Notes, Text, Images, Sketches,
   Mind Maps. Colors add up (blue or pink); the type narrows the result.
   Search looks in the passages and in the text of the notes.
3. **The list**, in reading order, under the article's own headings.
4. **Not Found**, always last.

**A row**: the passage in the reading face on its tint (three lines), the
first text of the note (two lines, dimmed), thumbnails of the other blocks,
and a footer with the color's name, the sync mark when there is one, and the
date. Clicking goes to the passage, which flashes once. The row's menu has the
swatches, Edit Note or Add Note, Go to Passage, Copy Passage, Copy as Markdown
and Delete Annotation.

**Not Found.** When an article is downloaded again and its text changed, an
annotation may lose its passage. It is kept, its passage on a plain
background with a rule in its color, under "The text changed since these
were made. Reattach each one to a passage, or delete it."

**Reattach…**, in the row's menu, shows an `AdwBanner` over the reader that
quotes the old passage, cut at a word near 48 characters, with Cancel: "Select
the new passage for “Some readers kept commonplace books instead…”". The row
gets an outline in the accent color and the word "Reattaching…". The selection
bar then offers only Reattach Here and Cancel, and a toast offers Undo.

**Empty states** (`AdwStatusPage`, compact), each with its own words:

| When                             | Title                   | Text                                                        | Button        |
| -------------------------------- | ----------------------- | ----------------------------------------------------------- | ------------- |
| The article has none             | No Annotations Yet      | Select text to highlight it in a color or add a note to it. | —             |
| The filters find none            | No Matching Annotations | Try other colors or types.                                  | Clear Filters |
| A search finds none              | No Matching Annotations | Try another search.                                         | Clear Search  |
| A search with filters finds none | No Matching Annotations | Try another search, or other colors and types.              | Clear Filters |

## The note editor

An `AdwDialog`, 640 × 820 sp; in a small window libadwaita turns it into a
bottom sheet. There is no Save button: each change is saved as it is made,
and closing (Esc) drops empty text blocks. Adding a note and closing without
writing leaves a plain highlight.

From top to bottom: the header (Undo and Redo; "Note" and when it was made; a
menu with Copy as Markdown, Go to Passage and Delete Annotation); the passage,
its five colors and, when it matters, one line on what stays only in Lectern;
the blocks; and a bottom bar that adds a block: Text, Image, Sketch, Mind Map.

Each block has a slim header with its kind, Move Up, Move Down and Delete
Block. Move Up is off on the first block, Move Down on the last.

**Undo and Redo** cover the whole note, in the order things were done:

- One step is one stroke, one pass of the eraser, one node added, edited,
  moved or deleted (with its branch), one block added, moved or deleted, one
  image, one edit of a caption, or one change of color.
- **While a text block is being edited, its own typing comes first.** When
  there is no more typing to undo, Ctrl+Z goes on with the note. Leaving the
  text turns all that typing into one step of the note.
- After an undo the focus goes to the block that changed, in sight.
- The history lasts while the editor is open. Since the note is a small tree
  of values, each step can keep the whole note as it was.

| Block    | What it is                                                                                                                                                                                                                                                                                                |
| -------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Text     | Markdown, shown rendered. A click turns it into its source, with the marks dimmed and the styles already visible; leaving it renders it again. Ctrl+B, Ctrl+I and Ctrl+K wrap the selection.                                                                                                              |
| Image    | Dropped, pasted or chosen; a caption below and Replace….                                                                                                                                                                                                                                                  |
| Sketch   | A 4:3 sheet with a dot grid, tied to the passage; it is not ink over the text. Pen and eraser; four inks (Ink, Blue, Red, Green); three widths. The width follows the stylus pressure; a mouse draws at a steady one, and the stylus's eraser end erases.                                                 |
| Mind Map | A tree that grows to the right, or to the left in right-to-left text, and lays itself out. Its root takes the highlight's color. Keyboard first (see below); a drag onto another node moves a branch. Esc while a node is being edited gives it its old text back; on a new node, it takes the node away. |

**A stroke is not a swipe.** On the bottom sheet, a downward stroke must not
close it: the canvas claims the gesture at the first contact
(`gtk_gesture_set_state`, `CLAIMED`). Stage 6 tests it with a finger and with a
stylus, since the sheet has a swipe of its own.

**Inks are names, not colors.** "Ink" is the text color, so a sketch made in
the light style is readable in the dark one. The others have a light and a
dark value: Blue `#1c71d8` / `#62a0ea`, Red `#c01c28` / `#f66151`, Green
`#26a269` / `#57e389`.

**Sync.** Instapaper takes the passage and the text of a note; colors,
images, sketches and maps stay in Lectern. The editor says so in one line, and
only when it applies. A row of the panel has a mark only when its annotation is
not in Instapaper, and the tooltip says why:

| State           | Mark                            | Tooltip                                                               |
| --------------- | ------------------------------- | --------------------------------------------------------------------- |
| Synced          | None                            | —                                                                     |
| Waiting to sync | Two arrows, one up and one down | Waiting to sync with Instapaper                                       |
| Over the limit  | A crossed cloud                 | Only in Lectern: over the free Instapaper plan's 5 highlights a month |

"Waiting" shows only while a change is still to be sent: offline, or after a
failure. It goes away by itself.

## Focus

| What opens             | `autohide` | The focus goes to                                                         | On closing, it goes back to            |
| ---------------------- | ---------- | ------------------------------------------------------------------------- | -------------------------------------- |
| Selection bar          | Off        | Nowhere: it stays in the text, so the selection lives; Tab enters the bar | The text                               |
| Annotation popover     | On         | The note, or the current color if there is no note to show                | The marker or the highlight it is from |
| Look Up                | On         | The Dictionary tab                                                        | The text, at the word                  |
| A row's menu           | On         | Its first item                                                            | The row                                |
| Panel, by Ctrl+Shift+A | —          | The selected row, or the first                                            | Toggle Annotations, in the reader      |
| Note editor            | —          | Its first block; a new note, the text, ready to type                      | What opened it, or else the highlight  |
| Reattaching (a banner) | —          | The text of the article                                                   | The row, if the panel is open          |

What opens the editor is a marker, a margin note, a highlight or a row.

- With `autohide` off, the selection bar does not get the keys: the reader
  listens to them while the bar is open, and closes it on Esc, on a click
  elsewhere and when the selection ends.
- **Enter on a row** goes to the passage. Beside the reader, the focus stays on
  the row, to go on down the list; over it, the panel closes and the focus goes
  to the highlight.
- Turning a filter on or off keeps the focus on it. Delete on a row moves the
  focus to the row that takes its place.
- The markers, the margin notes and the highlights are inside the WebView, so
  giving them the focus is a message to the reader's page.

## Shortcuts

| Keys                   | Where                                               | Action                            |
| ---------------------- | --------------------------------------------------- | --------------------------------- |
| Ctrl+Shift+A           | Reader and panel                                    | Toggle Annotations                |
| `]` and `[`            | Reader                                              | Next and previous annotation      |
| Enter                  | Reader, an annotation in focus                      | Open the Annotation, its popover  |
| F7                     | Reader                                              | Caret browsing, to select by keys |
| 1 to 5                 | Selection bar, annotation popover                   | Yellow, Green, Blue, Pink, Purple |
| H                      | Selection bar                                       | Highlight in the last color used  |
| N                      | Selection bar, annotation popover, panel row        | Add Note                          |
| E                      | Annotation popover, panel row                       | Edit Note                         |
| D                      | Selection bar                                       | Look Up                           |
| Ctrl+C                 | Selection bar; annotation popover, panel row        | Copy; Copy Passage                |
| Ctrl+Shift+C           | Selection bar                                       | Copy Quote                        |
| Tab                    | Reader, with the selection bar open                 | Into the bar                      |
| Up, Down, Home, End    | Panel                                               | Move through the list             |
| Enter                  | Panel row                                           | Go to Passage                     |
| Delete                 | Panel row only                                      | Delete Annotation                 |
| Ctrl+Shift+T, P, S, M  | Note editor                                         | Add Text, Image, Sketch, Mind Map |
| Alt+Up, Alt+Down       | Note editor, a block                                | Move Up, Move Down                |
| Ctrl+Z, Ctrl+Shift+Z   | Note editor                                         | Undo, Redo                        |
| Ctrl+B, Ctrl+I, Ctrl+K | Text block                                          | Bold, Italic, Link                |
| P, E                   | Sketch, with the canvas in focus                    | Pen, Eraser                       |
| Tab, Enter             | Mind map node                                       | Add Child, Add Sibling            |
| Arrows                 | Mind map node                                       | Move through the tree             |
| F2, or typing          | Mind map node                                       | Edit Node                         |
| Delete                 | Mind map node                                       | Delete Node and its branch        |
| Esc                    | A node being edited                                 | Give it its old text back         |
| Esc                    | Popover, editor, reattaching, panel over the reader | Close it                          |

- Single letters act only while their popover is open or their row has the
  focus. Delete Annotation in the popover has no shortcut (see question 1), and
  Delete does nothing while a highlight has the focus or its popover is open: it
  must not take the article either.
- The editor's own keys (add, move, undo) work from any block, a map node
  included, so the editor takes them before the block does.
- **Alt+Up and Alt+Down** are free in a `GtkTextView`. They move lines only in a
  `GtkSourceView`, which the editor does not use (see Widgets). Ctrl+Shift+Up
  and Ctrl+Shift+Down are taken there: they select by paragraph.
- The letter of Add Image is P, for picture: Ctrl+Shift+I opens the GTK
  Inspector.
- In the mind map each arrow goes where it points: in right-to-left text, where
  the map grows to the left, Left goes to the children.
- In the mind map Tab adds a child, so Ctrl+Tab and Shift+Tab leave the map,
  as in a `GtkTextView`.

## Icons

Every icon of these screens, with its name, source, tooltip and shortcut, is in
[the list of symbolic icons](icons.md#annotations), and the mockup draws the same
ones. Three things have no button, so no icon: clearing a sketch, which Undo and
Delete Block cover; filtering, since the filters are always visible; and the
Markdown toolbar, which question 6 covers.

## Widgets

| Piece                       | Widget                                                                                                                                  |
| --------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| Reader and panel            | `AdwOverlaySplitView` inside an `AdwBreakpointBin`, with the properties below                                                           |
| Panel                       | `AdwToolbarView`; the filters are a second top bar                                                                                      |
| Panel list                  | `GtkListView` with `.navigation-sidebar`, section headers from its header factory, over a `GtkFilterListModel` and a `GtkSortListModel` |
| Color filters               | Five `GtkToggleButton`s with **no** group, so each turns on and off alone; a group and `AdwToggleGroup` allow only one                  |
| Color of an annotation      | Five `GtkToggleButton`s in one group (popover, row menu, editor): exactly one is on                                                     |
| Colors in the selection bar | Five `GtkButton`s: nothing is current yet                                                                                               |
| Selection bar, popovers     | `GtkPopover` on the WebView, `pointing-to` the rectangle the reader reports; `autohide` as under Focus                                  |
| Row menu                    | `GtkPopoverMenu` with the swatches as a custom child                                                                                    |
| Reattach                    | `AdwBanner`                                                                                                                             |
| Note editor                 | `AdwDialog` with its own `AdwToastOverlay`                                                                                              |
| Text block                  | `GtkTextView` with tags; labels with Pango markup when rendered                                                                         |
| Image block                 | `GtkPicture`, `GtkDropTarget`, `GtkFileDialog`, `GtkEntry` for the caption                                                              |
| Sketch block                | Custom widget: `GtkGestureStylus` and `GtkGestureDrag`, strokes drawn with `GskPath`                                                    |
| Sketch tools                | `AdwToggleGroup` for the tool and the width                                                                                             |
| Mind map block              | Custom widget: a layout manager places the nodes, `GskPath` draws the links                                                             |

Four pieces are custom: the swatch, the sketch, the mind map and, in the
reader's page, the markers with the margin notes.

**The split view**, with the widths measured in libadwaita 1.10:

| Property                 | Value   | Why                                                                 |
| ------------------------ | ------- | ------------------------------------------------------------------- |
| `sidebar-position`       | `end`   | The panel is at the right                                           |
| `show-sidebar`           | `false` | It starts closed (the default is `true`)                            |
| `pin-sidebar`            | `true`  | Otherwise leaving the collapsed state opens it without being asked  |
| `min-sidebar-width`      | 300     | In sp, the default unit                                             |
| `max-sidebar-width`      | 340     | When collapsed, libadwaita uses this width and ignores the fraction |
| `sidebar-width-fraction` | 0.36    | 340 sp from 945 sp up, so always 340 beside the reader              |

The bin has two breakpoints. The last one that fits wins, so the second
repeats the first's setter:

1. `max-width: 959sp` sets `collapsed = true`. `max-width` includes its own
   value, so at 960 the panel is beside the reader.
2. `max-width: 399sp` sets `collapsed = true` and `max-sidebar-width = 300`.

An `AdwBreakpointBin` has no minimum size of its own and needs both requests:
`width-request = 360`, the smallest window, and `height-request = 200`.

**The text block** is a `GtkTextView`, not a `GtkSourceView`. The
Markdown language of GtkSourceView gives `*emphasis*` one style, asterisks
included, so dimming the marks would take tags anyway; its crate would also be
a new dependency. What it takes: one `GtkTextTag` for each of mark (dimmed), strong, emphasis, code, link
and heading; after each change, parse the block and apply the tags to the
ranges. The parser has to give the source range of each element, as
`pulldown-cmark` does. A note is short, so it can be parsed again whole. Undo
is the buffer's own.

## What the core needs

- An annotation has an anchor (the quote with its prefix and suffix, and the
  position in the text), a color **name**, its dates, a sync state (synced,
  waiting, only in Lectern and why) and its blocks in order.
- Finding a passage again: the exact quote first, the position to choose
  between repeats; otherwise the annotation is "not found", never dropped.
- The highlights of a page, in order and cut where they overlap, with the
  newest on top: the reader draws what it gets.
- Sketches are strokes (ink name, width, points with pressure) plus a
  rendered thumbnail; maps are a tree. Thumbnails need a light and a dark
  version, or symbolic inks.
- Search covers the passages and the text blocks. Map nodes should be in it
  too.
- Deleting must be undoable while the toast is up.
- Export gives one Markdown file per article: each passage as a quote, its
  text, and the images, sketches and maps as files beside it.

## Accessibility

- Every icon-only button has a tooltip with its shortcut and an accessible
  name; swatches are announced by color name and state.
- **The color's name is always there**, for people who do not see the hues: in
  the footer of each row, in the name of each marker and margin note ("Yellow
  note on “Reading is not only…”") and in the description of the passage in the
  text ("Blue highlight, with a note"). The closest pairs are under Highlight
  colors.
- The check mark on a swatch has at least 3:1 with it: dark on yellow and
  green, white on purple; on blue and pink, white in the light style and dark
  in the dark one.
- Everything works without a mouse, F7 included, and the focus always has a
  place to go (see Focus).
- The panel is a full list of the notes in reading order, so a screen reader
  user never has to find a marker.
- The flash on a passage is not animated with reduced motion.
- Sketches and maps need a text alternative: the map's is its outline; the
  sketch's could be the note's text (to settle in Stage 6).

## Decided with the owner

The owner approved the recommendation of each one on 2026-12-12 (DEC-061), and the
mockup follows it. The alternatives stay here as a record.

1. **Where does Delete delete an annotation?** (raised by TAR-028) The plan
   gives Delete to the open item. *Recommendation*: only on a focused row of
   the annotations panel; Delete Annotation in the popover has no shortcut,
   so Delete never removes an article, or a note, by surprise. *Alternative*:
   Delete also works while the popover is open, which is quicker but puts two
   meanings on one key in the same place.
2. **Fixed color names, or your own?** *Recommendation*: fixed names
   (Yellow, Green…) now; they are short, translated and need no setup.
   *Alternative*: a meaning for each color in Preferences ("Blue: to
   check"), shown in tooltips and filters. It can be added later without
   changing the data.
3. **The panel at the right of the reader.** *Recommendation*: as drawn,
   since the list of articles stays in sight and the notes stay near the
   text. *Alternatives*: in place of the article list, which needs less
   width; or a separate window.
4. **Notes in the margin when they fit.** *Recommendation*: as drawn, from
   903 sp of reader with the default text; on a 1400 px window they appear
   when F9 hides the sections. *Alternatives*: a narrower column of notes,
   200 sp, shown from 860 sp; or always markers, with the panel for reading
   the notes.
5. **The editor as a dialog.** *Recommendation*: the dialog, because
   sketches and maps need the room. *Alternatives*: text-only notes edited
   in the margin itself, with the dialog for the rest (the best second
   step, at the cost of two editors); or the editor as a page of the panel,
   with a small canvas.
6. **Text blocks: rendered until you click.** *Recommendation*: as drawn,
   with Ctrl+B, Ctrl+I and Ctrl+K and no toolbar. *Alternatives*: a toolbar
   with the Markdown buttons, for those who do not know the marks; or Write
   and Preview as two tabs.
7. **Passages not found: reattached by hand.** *Recommendation*: by hand,
   with the old passage in sight, so a note never moves to the wrong
   sentence. *Alternative*: Lectern proposes the most similar sentence and
   you confirm it, which is worth adding if articles change often.
8. **Sync shown only when something does not sync.** *Recommendation*: as
   drawn. *Alternative*: a mark on every row, which is clearer about the
   service and noisier.
9. **How many annotations, in the list of articles?** The mockup shows a
   small note glyph and the number in the row ("11"), only for articles that
   have any; the shell's mockup leaves it out until this is settled.
   *Recommendation*: as drawn, since it tells which articles you worked on and
   costs little room.
   *Alternative*: leave it out, and count only in the panel's header, for a
   quieter list.

Decided in [reader.md](reader.md#decided-with-the-owner), and part of this
spec too: who gets Ctrl+Shift+Z, Redo or Zen mode (question 2), and the notes in
Zen mode (question 10).

## The mockup

| Parameter                                      | What it shows                                                                                   |
| ---------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| `theme=light` or `dark`                        | The style                                                                                       |
| `sidebar=hidden` or `open`                     | The sections pane                                                                               |
| `background=light`, `sepia`, `dark` or `black` | The reading background                                                                          |
| `panel=open`                                   | The annotations panel                                                                           |
| `filter=blue,pink` and `type=notes`            | Its filters                                                                                     |
| `scroll=n4`, `note=n4`, `editor=n4`            | An annotation: in the text, its popover, its editor (`n1` to `n9`; `x1` and `x2` are not found) |
| `edit=0`                                       | In the editor, a text block in its source                                                       |
| `select=1`, `lookup=1`                         | The selection bar, the Look Up popover                                                          |
| `margins=12`                                   | The reader's margins, 12 to 72 (24); under 24 the markers are tabs                              |
| `row-menu=x1`, `reattach=x1`                   | A row's menu, the reattach banner                                                               |
| `state=empty`, `specimen=1`                    | No annotations; the table of colors                                                             |

`annotations.js` lists them all. The reader can take the highlight colors
(section 25 of `base.css`, with sections 1 to 4 of `annotations.css`) and
`window.Annotations` (anchoring, Markdown, sketch and map drawing, contrast) as
they are. The article and its notes are made up. Find in Article is in the reader
mockup; here its button only says so.

The screenshots come from `design/mockups/screenshot.sh` (headless Firefox).
Leave out the lines that did not change:

```sh
design/mockups/screenshot.sh design/mockups/annotations.html design/screenshots/annotations \
  "annotations-wide-light 1400x900 theme=light&sidebar=hidden&scroll=n4" \
  "annotations-wide-dark 1400x900 theme=dark&sidebar=hidden&scroll=n4" \
  "annotations-popover-light 1400x900 theme=light&scroll=n5&note=n5" \
  "annotations-narrow-light 400x800 theme=light&scroll=n1" \
  "annotations-narrow-note-light 400x800 theme=light&scroll=n4&note=n4" \
  "annotations-narrow-note-dark 400x800 theme=dark&scroll=n4&note=n4" \
  "annotations-narrow-margins-light 400x800 theme=light&margins=12&scroll=n4&select=1" \
  "annotations-panel-light 1400x900 theme=light&sidebar=hidden&panel=open&scroll=n1" \
  "annotations-panel-dark 1400x900 theme=dark&sidebar=hidden&panel=open&scroll=n1" \
  "annotations-panel-filter-light 1400x900 theme=light&panel=open&scroll=n4&filter=blue,pink&type=notes" \
  "annotations-panel-not-found-light 1400x900 theme=light&sidebar=hidden&panel=open&scroll=n7&panel-scroll=end&row-menu=x1" \
  "annotations-panel-empty-dark 1400x900 theme=dark&sidebar=hidden&panel=open&state=empty" \
  "annotations-panel-narrow-light 400x800 theme=light&panel=open&scroll=n4" \
  "annotations-reattach-dark 1400x900 theme=dark&sidebar=hidden&panel=open&reattach=x1&panel-scroll=end&scroll=n2" \
  "annotations-editor-light 1400x900 theme=light&sidebar=hidden&scroll=n4&editor=n4&edit=0" \
  "annotations-editor-dark 1400x900 theme=dark&sidebar=hidden&scroll=n4&editor=n4" \
  "annotations-editor-mind-map-dark 1400x900 theme=dark&sidebar=hidden&scroll=n5&editor=n5" \
  "annotations-editor-image-light 1400x900 theme=light&sidebar=hidden&scroll=n7&editor=n7" \
  "annotations-editor-narrow-light 400x800 theme=light&scroll=n4&editor=n4" \
  "annotations-selection-light 1400x900 theme=light&scroll=n5&select=1" \
  "annotations-dictionary-dark 1400x900 theme=dark&lookup=1" \
  "annotations-ultrawide-dark 2560x1080 theme=dark&panel=open&scroll=n4" \
  "annotations-sepia-light 1400x900 theme=light&sidebar=hidden&background=sepia&scroll=n4" \
  "annotations-black-dark 1400x900 theme=dark&sidebar=hidden&background=black&scroll=n4" \
  "annotations-colors-light 1400x900 theme=light&specimen=1"
```
