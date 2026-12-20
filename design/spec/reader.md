<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# The reader

The pane where the reading happens: the page and its typography, scrolled
and paged layouts, fullscreen, Zen mode, find, the selection bar, the
dictionary and the reading settings. Status: approved by the owner on
2026-12-12 (DEC-061).

- Mockup: [`design/mockups/reader.html`](../mockups/reader.html), opened
  straight from disk. Run `design/mockups/fetch-fonts.sh` once to see the six
  reading fonts; without them it falls back to the fonts you have.
- Screenshots: [`design/screenshots/reader/`](../screenshots/reader/).
- The frame around it is in [shell.md](shell.md). The selection bar, the five
  highlight colors, the notes and their panel are in
  [annotations.md](annotations.md) (TAR-025).

## Principles

1. **The text decides.** The column is as wide as the text needs, counted in
   characters, not as wide as the window allows. Change the size, the font or
   the spacing and the column follows.
2. **Every aid goes away.** Each step takes something out: the window has
   bars, fullscreen hides them until the pointer asks, Zen has none.
3. **Nothing moves the reader's place.** A new font, a wider window, another
   layout: the same sentence stays in view.
4. **One thing at a time closes.** Esc closes the topmost thing only: a page
   of the reading settings, a popover, the sections when they are drawn over
   the list, the find bar, the reattaching of an annotation, the annotations
   panel when it covers the page, Zen, then fullscreen.

## Structure and widgets

| Part              | Widget                                                          | Notes                                                                  |
| ----------------- | --------------------------------------------------------------- | ---------------------------------------------------------------------- |
| Pane              | `AdwToolbarView`                                                | Flat bars that take the reading background. In fullscreen: `extend-content-to-top-edge` and `-bottom-edge`, and `reveal-top-bars` and `-bottom-bars` follow the pointer. |
| Page              | `WebKitWebView`                                                 | The portable reader of Stage 4, with no context menu of its own and no navigation: links open in the browser. |
| Header            | `AdwHeaderBar` + `AdwWindowTitle`                               | Start: Archive ([Move to Inbox](shell.md#one-place-at-a-time) on an archived article), Favorite, Edit Tags. Title: the article and the time left. End: Find in Article, Toggle Annotations (annotations spec), Reading Settings, More Actions, window buttons; in fullscreen, Leave Fullscreen in their place. |
| Progress line     | `GtkProgressBar` with `.osd`                                    | 2 px at the header's bottom edge; at the window's top edge while fullscreen hides the header. |
| Find bar          | `GtkSearchBar` with a custom entry, two linked buttons          | A second top bar. `GtkSearchEntry` cannot hold a label, so the entry is a small widget with the CSS name `entry`: a search icon, a `GtkText`, the count as a dimmed label and Clear. `gtk_search_bar_connect_entry` takes the `GtkText`, an editable. GNOME Text Editor does the same. |
| Selection bar     | `GtkPopover` pointing to the selection                          | Specified in [annotations.md](annotations.md).                         |
| Footnote          | `GtkPopover` pointing to its mark                               | 340 sp wide, with a scroller above 240 sp of height; a `GtkLabel` with markup. See [Content](#content). |
| Context menu      | `GtkPopoverMenu`                                                | Replaces WebKit's menu, through its `context-menu` signal.             |
| Look Up           | `GtkPopover` with an `AdwInlineViewSwitcher` and `AdwViewStack` | 380 sp wide, with a scroller above 420 sp of height.                   |
| Reading Settings  | `GtkMenuButton` + `GtkPopover` with an `AdwNavigationView`      | 332 sp wide; pages slide inside the popover, and Esc goes back one page, as the view does by itself. |
| Backgrounds       | five `GtkToggleButton`s in a group                              | Round 42 px swatches with "Aa", the name below, a check on the active one. |
| Scrolled, Paged…  | `AdwToggleGroup`                                                | Icon above the label, as the toggle's `child`.                         |
| Text layout rows  | `GtkLabel` and two `.circular` buttons                          | `AdwSpinRow`'s look in a compact row; holding a button repeats.        |
| Font lists        | `GtkListBox`                                                    | Each name in its own face, a line about it, a check on the active one. The faces reach GTK through Pango (see [Fonts](#fonts)). |
| System fonts      | `GtkFontDialog`                                                 | `choose_family`: any installed family.                                 |
| Font files        | `GtkFileDialog`                                                 | TTF, OTF and WOFF2, through the portal.                                |
| Page-turn buttons | two `.circular` `.flat` buttons over the page's margins         | Paged layouts in wide panes only; a click leaves the focus in the page. |
| Status in Zen     | `GtkLabel`, `.caption`, in the background's secondary color     | Centered at the bottom edge; Leave Zen Mode, a `.pill` button, can take its place. |

## Typography

The defaults:

| Property        | Default                                                     |
| --------------- | ----------------------------------------------------------- |
| Text font       | Literata, a variable font with optical sizes                |
| Size            | 18 px at 100 %                                              |
| Line height     | 1.6                                                         |
| Column width    | 65 characters: 555 px in Literata at 18 px                  |
| Paragraphs      | 1 em of space between them, no indent                       |
| Alignment       | left, with hyphenation in the article's language            |
| Margins         | 24 px at least, on each side                                |
| Title           | 2.2 em, weight 650, line height 1.1, in the heading font    |
| Subtitle        | 1.15 em, the secondary color; italic where the font has one |
| Section heading | 1.36 em, weight 650                                         |
| Code            | the system's monospace font                                 |

Details that make the difference:

- **Column width in characters.** The reader measures the average character
  of the current face, size and spacing on a line in the article's language,
  and multiplies. `ch` would not do: it is the width of a zero.
- **The same size in every font.** `font-size-adjust: 0.5` gives every face
  the same x-height, so changing the font changes the voice and not the size.
- **Lighter text on dark pages.** Light text on a dark page looks heavier, so
  the weight drops from 400 to 370 on Dark and Black. Only variable fonts can;
  Charis stays at 400.
- **Text figures** (old-style, proportional) in the text; lining figures in
  code, tables, labels and the UI. Common ligatures and hanging punctuation.
- **`text-wrap: pretty` only with Justify and Hyphenate both off**, and `wrap`
  otherwise. In WebKitGTK it cancels hyphenation and, with Justify on, opens
  wide gaps between words.
- **Never a heading alone** at the bottom of a page or column: it takes its
  first lines along.
- Labels inside the page (the source line, the byline, captions) use the UI's
  font and ignore the spacing settings.

## Content

What an article can bring besides paragraphs, in the order of the specimen
(`content=specimen`). All of it was checked in WebKitGTK too.

| Element          | Look                                                                   | Too wide, or too long                                                  |
| ---------------- | ---------------------------------------------------------------------- | ---------------------------------------------------------------------- |
| Headings         | Level 2 at 1.36 em, level 3 at 1.18 em, level 4 at 1 em, levels 5 and 6 at 0.9 em; bold, with no capitals; level 6 in the secondary color | Break into lines, with no hyphen, and stay with the lines after them   |
| Tables           | The text font at 0.86 em, lining figures of one width, no hyphenation; a rule between rows, a stronger one under the header, none between columns; cells padded 0.55 em by 1 em, up to 16 em wide | Scroll sideways in their own box; the page never does. Paged: at most one page tall, and then scroll inside |
| Code block       | The code font at 0.8 em, a light tint, always left to right            | Scrolled: scrolls sideways. Paged: wraps, and goes on in the next page |
| Code in the text | The code font at 0.86 em, on the same tint                             | Breaks with no hyphen, and inside a word only when the word is longer than the line                                        |
| Footnotes        | The mark is a small raised figure in the link color; the notes close the article at 0.86 em, under a short rule | See below                                                              |
| Lists            | Nested ones lose their outer space                                     | Break between items                                                    |
| Rule             | Short and centered, for a change of scene                              |                                                                        |

- **The title is the only level 1.** A level 1 inside the text becomes level 2
  when the article is rendered.
- **Footnotes open in a popover at their mark**, so the reader does not lose
  the line. It holds text: bold, italic, code and links. A note with more than
  that (a list, a table, a block of code) is reached by going to it at the end
  of the article. The arrow after each note goes back to its mark.
- **A long address** in the text breaks inside the line instead of widening the
  page.
- **The wheel over a table** scrolls the table first, and turns the page or
  scrolls the article when the table can go no further. A table and a block of
  code take the focus with Tab, and then the arrows scroll them.

**Right-to-left text.** The article carries its language and direction
(`lang`, `dir`), and the page follows them; the app around it stays as it is.

- Styles use logical properties (`margin-inline`, `border-inline-start`,
  `text-align: start`), so quotes, lists and tables mirror by themselves. Code
  does not.
- **Pages run from right to left.** In Two Columns the first column is the right
  one. The next page is at the left: Left turns forward and Right back, and the
  page-turn buttons, the taps in the margins, the swipe and a sideways wheel
  follow. Space, Page Down, Home and End do not change.
- The page count is measured from the right edge of the article. Measured from
  the left, WebKit says "Page 1 of 1" for any length.
- The column width is measured on a line of the article itself. The six
  embedded fonts have no Arabic or Hebrew, so the letters come from the system's
  fonts. Arabic, Persian and Urdu ignore Letter Spacing, which would break
  words apart, and set emphasis in bold: they have no italic.
- Each label of the app inside the page (the date, "5 min read") keeps its own
  direction (`unicode-bidi: plaintext`).

## Backgrounds

The background is the reader pane's own: header, bars and page. The rest of
the window keeps the app's style, and the popovers too.

| Background | Page      | Text      | Secondary | Text   | Secondary | Links (blue accent) | On a highlight, at least |
| ---------- | --------- | --------- | --------- | ------ | --------- | ------------------- | ------------------------ |
| Light      | `#ffffff` | `#29292e` | `#69696d` | 14.5:1 | 5.5:1     | `#0461be`, 6.1:1    | 6.7:1                    |
| Sepia      | `#f5edda` | `#3f3122` | `#726656` | 10.8:1 | 4.8:1     | `#0461be`, 5.2:1    | 5.3:1                    |
| Dark       | `#1d1d20` | `#e4e4e4` | `#a8a8a9` | 13.2:1 | 7.1:1     | `#81d0ff`, 9.9:1    | 6.0:1                    |
| Black      | `#000000` | `#cccccc` | `#8f8f8f` | 13.1:1 | 6.5:1     | `#81d0ff`, 12.4:1   | 6.5:1                    |

- **System**, the default, is Light in the light style and Dark in the dark
  one; its page is libadwaita's view color.
- All text passes WCAG AA (4.5:1) and the body passes AAA (7:1). Pure black
  on white and pure white on black are avoided on purpose: both tire the eye.
- The secondary text is a fixed color, not libadwaita's 55 % opacity, which
  falls under 4.5:1 on Light and Sepia.
- Links, the progress line and the find matches take the system's accent,
  through libadwaita's own formula for text on light and dark.
- **A link inside a highlight or a find match takes the text color** and keeps
  its underline. In the accent it would fall to 2.6:1. The page marks a find
  match with the CSS Custom Highlight API, which sets `color` also over a link.
- The last column is the text on the hardest of the five highlight colors, with
  the fills in [annotations.md](annotations.md): purple on Light and Sepia,
  yellow on Dark and Black.
- The colors of code reach 4.5:1 on the code's own tint, on the four
  backgrounds; the lowest is a name on Sepia, 4.9:1.

## Reading settings

A change applies at once, behind the open popover, and is stored in the core's
settings. The same settings are in Preferences, on the Reading page.
Esc goes back one page, then closes the popover.

| Page        | Contents                                                               |
| ----------- | ---------------------------------------------------------------------- |
| Main        | Backgrounds; size (smaller, percentage, larger); Font; Scrolled, Paged, Two Columns; Text Layout; Advanced; Fullscreen; Zen Mode |
| Font        | The six embedded fonts and System Font; Custom, with the ones added by the owner, each with a button to remove it ("Remove Noto Serif"); Choose an Installed Font…; Import a Font File… |
| Text Layout | Line Height to Hyphenate, below, and Reset to Defaults, for these eight only |
| Advanced    | Heading Font (Same as Text by default), Code Font, Preferences |

| Setting           | Range                                                    | Default | CSS                                         |
| ----------------- | -------------------------------------------------------- | ------- | ------------------------------------------- |
| Size              | 70, 80, 90, 100, 110, 120, 135, 150, 175, 200 %          | 100 %   | `font-size`, of 18 px                       |
| Line Height       | 1.2 to 2.2, by 0.1                                       | 1.6     | `line-height`                               |
| Paragraph Spacing | 0 to 2, by 0.25; 0 is Indent: a 1.5 em first-line indent | 1       | paragraph `margin`, in em, or `text-indent` |
| Word Spacing      | −10 to +50 % of a space, by 5                            | Normal  | `word-spacing`                              |
| Letter Spacing    | −2 to +10 % of an em, by 1                               | Normal  | `letter-spacing`                            |
| Column Width      | 45 to 90 characters, by 5                                | 65      | `max-width`, measured                       |
| Margins           | 12 to 72 px, by 12                                       | 24 px   | `padding`                                   |
| Justify           | on or off                                                | off     | `text-align`                                |
| Hyphenate         | on or off                                                | on      | `hyphens`                                   |

Custom fonts:

- **Choose an Installed Font…** takes any installed family, including the ones
  in `~/.local/share/fonts`. **Import a Font File…** copies the file into the
  app's data folder and serves it to the page as `lectern://fonts/…`; variable
  fonts keep their axes.
- A character the font lacks falls back to the system's fonts.
- When a custom font is gone, the reader shows Literata and a toast says so:
  "“Vollkorn” is missing; showing Literata", with "Choose Font…". The setting
  stays, so the font comes back by itself when it is there again.

## Layouts

- **Scrolled.** One column, centered. Space and Page Down move a screen less
  two lines, so the eye finds its place.
- **Paged.** One column a page, with no scrolling: CSS columns, as foliate-js
  does. The arrows, Page Up, Page Down, Space, the wheel, the buttons in the
  margins, a tap in a margin and a swipe turn pages; the turn slides, or
  switches at once with reduced motion. It closes the popovers that point at
  the text.
- **Two Columns.** A spread, when each column still holds 50 characters; below
  that it is one page, and the setting stays. With the defaults it takes a pane
  of about 1050 px: fullscreen, or a wide window without the sidebar.
- Switching layouts, resizing and changing the type keep the place by the
  text, not by the percentage, and do not round it to a page: going back to the
  old layout goes back to the same line.

**Taps, in the paged layouts**, are checked in this order, the one in
[annotations.md](annotations.md): a note's marker, then a link, a footnote or a
highlight, then the margin, which turns the page. A tap anywhere else is free,
and fullscreen and Zen use it.

**Swipes in a narrow window.** There a sideways swipe could mean Back or a page
turn. In the paged layouts the page turn wins: the page's `can-pop` is off. That
also takes away the Back button that `AdwHeaderBar` adds and the shortcuts, so
the reader has its own Back button, with the `navigation.pop` action, and its
own Alt+Left. In Scrolled, `can-pop` is on and Back keeps its swipe.

## Progress

One rule, with one number for each end of the view.

- **The progress is the last visible line**: the share of the article down to
  it, in the text or in pages. It is what the line, the list's row and the
  minutes show.
  - It is 0 until the reader first moves, and then follows the view, up or
    down.
  - It stops at 99 % until the article is **finished**: its end has been in view
    for five seconds, or the reader pressed Space, Page Down or the key of the
    next page there. An article that fits on one screen follows the same rule.
  - Once finished, Space, the arrows and the wheel do nothing more at the end:
    no key opens the next article by surprise. Going back into the text lowers
    the progress again.
- **The place is the first visible line**: where to resume. A new layout keeps
  it, and it is what goes to and comes from Instapaper, whose API defines its
  progress as the top edge of the view. To send the other number would make
  Instapaper's apps, and Lectern on another device, resume one screen too far.
  A finished article sends 1.
- Under the title: "5 min read" at the start, "3 min left" on the way,
  "Finished" at the end; in the paged layouts, "Page 2 of 6". Minutes are the
  words left at 238 a minute, rounded, as in the list (DEC-059), and 1 at least.

## Fullscreen

F11 gives the whole screen to the article: no sidebar and no list. The bars
slide away, and the progress line stays at the top edge. They come back when
the pointer touches the top 6 px, as in Ptyxis, or when a popover or the find
bar opens; they leave when the pointer goes back to the text. They cover the
text instead of pushing it, so no line moves. Leave Fullscreen takes the place
of the window buttons. F11 or Esc leaves, and the panes come back as they were.

- **Narrow windows**: the bottom bar, with Archive, Favorite, Edit Tags, Find in
  Article and Toggle Annotations, hides and comes back together with the header.
- **Keyboard**: F10 brings the bars back and opens More Actions; F10 is for the
  main menu, which is in the list's header and is not on screen here. Ctrl+F, R
  and T bring the bars back too, for as long as what they open is open.
- **Touch**: a tap on the text, away from a link or a margin, brings the bars
  back, and another sends them away.
- **Find in the paged layouts**: its bar stays open, so the page starts below
  it, with 112 px of padding instead of 60. No match is ever under a bar.

## Zen mode

Nothing but the text, in the window or in fullscreen: no header, no bars, no
page-turn buttons, not even at the top edge. At the bottom, one small line in
the secondary color keeps the time left or the page; the text fades out above
it. The pointer hides after two seconds. The first time, a toast says "Press Esc
to leave Zen mode". Keys, find, selection and the dictionary work as usual; find
brings its own bar for as long as it is open.

Z or Esc leaves. Without a keyboard, a tap on the text, or the pointer at the
bottom edge, shows a Leave Zen Mode button in place of the line for four
seconds.

## Find in article

Ctrl+F opens the bar and focuses the entry. Matches are marked as you type,
ignoring case and accents: a light tint of the accent with a thin underline in
the accent, so that none looks like a blue highlight (a highlight of the page
takes no outline, only color, background and text decoration). The text keeps
the page's color, also over a link: 8:1 or more on the page, and 7:1 or more
over the tint of code, on the four backgrounds. The current one is solid, the
page's color on the accent (5.2:1 or more), and comes into view, or its page
does. The count reads "2 of 10", or "No results" with the entry in `.error`.
Enter and Ctrl+G go to the next match, Shift+Enter and Ctrl+Shift+G to the
previous one, and both wrap around. Esc closes the bar, clears the marks and
leaves the reader at the match.

**Find runs in the page**, with a search of its own (`reader/js/find.js`): the
text is folded once (no case, no accent in the scripts where a mark is an
accent, one space for any white space) and a match may cross an element.
foliate-js's search crosses inline elements, but joins the text of two blocks
(or around a `<br>`) with nothing between them, so "end the" is not found across
two paragraphs and "endthe" is; ours reads a block boundary as a space.
`WebKitFindController` does not fit either: it reports no index for the current
match, and has no option to ignore accents.

## Selection bar and context menu

Selecting text opens the selection bar. [annotations.md](annotations.md) owns
all of it: its buttons, keys, focus, size and behavior. This spec keeps only
what three of its buttons show:

- **Look Up** opens the popover [below](#look-up).
- **Copy Quote** copies a Markdown quote with the author, the title and the
  link.
- **Search the Web** opens the browser with the chosen engine; its address has a
  `%s` (Preferences). It has no shortcut on purpose: it sends the selection out
  of Lectern, and one stray letter should not. Tab reaches it in the bar, and
  the context menu has it too.

The context menu is the reader's own, with none of the browser's items: Copy,
Copy Quote; Highlight (in the last color used), Add Note; "Look Up “lectern”"
and "Search the Web for “lectern”". Without a selection it takes the word under
the pointer. On a link it adds Open Link and Copy Link.

Copy Quote gives, in plain text:

```text
> A good reading stand is a kind of silence you can put in a room.

Ines Carvalho, [In Praise of the Reading Stand](https://example.org/reading-stand)
```

## Look Up

The popover of Look Up (D), at the selection. Two tabs: Dictionary (Wiktionary)
and Wikipedia (the summary), in the article's language. The word is set in the
reading font; then the class, the pronunciation, the senses with an example, and
the origin. The footer names the source, as its license asks, and opens the full
entry in the browser.

| State     | What it shows                                                          |
| --------- | ---------------------------------------------------------------------- |
| Loading   | The word and an `AdwSpinner`, after 200 ms, so a fast answer does not flash. |
| Found     | The entry.                                                             |
| Not found | "No Definition Found", and Search the Web.                             |
| Offline   | "You're Offline. Definitions need a connection." Words looked up before come from the cache. |

## Keyboard shortcuts

All of them are in the `AdwShortcutsDialog`. Space, the arrows, Home, End and
the one-letter keys act only while the focus is **in the page**: never in an
entry, on a button or a switch, or while a popover is open. The selection bar is
the one exception, since it leaves the focus in the text. Opening an article and
closing a popover put the focus in the page, and a click on a button of the bars
does not take it away (`focus-on-click` off). With the focus in the list, [To
Read's keys](shell.md#to-reads-keys) apply: J, K, A, L, T, R and Delete do the same
there.

| Keys                                  | Action                                                             | Where                         |
| ------------------------------------- | ------------------------------------------------------------------ | ----------------------------- |
| Up, Down                              | Scroll                                                             | Scrolled                      |
| Left, Right                           | Previous and next page; the other way around in right-to-left text | Paged, Two Columns            |
| Space, Page Down                      | Next screen or page; at the end, finishes the article              |                               |
| Shift+Space, Page Up                  | Previous screen or page                                            |                               |
| Home, End                             | Start and end of the article                                       |                               |
| J, K                                  | Next and previous article                                          |                               |
| A, L, T                               | Archive or Move to Inbox, Favorite, Edit Tags                      |                               |
| R                                     | Reading Settings (new here)                                        | Not in Zen, which has no bars |
| Ctrl+Shift+A                          | Toggle Annotations: see [annotations.md](annotations.md#shortcuts) |                               |
| ], [                                  | Next and previous annotation                                       |                               |
| 1 to 5, H, N, D, Ctrl+C, Ctrl+Shift+C | The selection bar's: see [annotations.md](annotations.md)          | With a selection              |
| F7                                    | Caret browsing: see [Without a mouse](#without-a-mouse)            |                               |
| Ctrl+F                                | Find in Article (question 1)                                       | Focus in the reader           |
| Ctrl+G, Ctrl+Shift+G                  | Next and previous match; also Enter, Shift+Enter                   | Find bar                      |
| Ctrl+=, Ctrl+−, Ctrl+0                | Larger, smaller, reset the text size                               |                               |
| F11                                   | Fullscreen                                                         |                               |
| F10                                   | Main menu; More Actions, with the bars back                        | The second, in fullscreen     |
| Alt+Left                              | Back to the list                                                   | Narrow windows                |
| Z                                     | Zen mode (question 2)                                              |                               |
| Ctrl+O, Ctrl+L                        | Open in Browser, Copy Link                                         |                               |
| Delete                                | Delete, with Undo                                                  | Not with a highlight in focus |
| Ctrl+, and Ctrl+?                     | Preferences, on the Reading page; Keyboard Shortcuts               |                               |
| Esc                                   | Close one thing at a time, as in [Principles](#principles)         |                               |

### Without a mouse

F7 turns on WebKit's caret browsing, as in GNOME Web, and a toast says it is on.
While it is on:

- The four arrows, Home and End move the caret. Left and Right stop turning
  pages; Space, Page Up and Page Down still do, and take the caret along. When
  the caret leaves the page, the page that has it comes into view.
- Shift and the arrows select. The selection bar opens when Shift is released,
  with the keys above.
- Enter on a link, a footnote or a highlight opens it, as a click does.

F7 again turns it off.

## Breakpoints

| Window          | Change                                                                 |
| --------------- | ---------------------------------------------------------------------- |
| Above 860 sp    | The header as above; page-turn buttons in margins of at least 68 px.   |
| 860 sp and less | The reader is a page: Back at the start of the header; Archive, Favorite, Edit Tags, Find in Article and Toggle Annotations move to a bottom bar. No page-turn buttons: swipe, tap the margins or use the keys. Two Columns shows one. |
| 360 sp          | The smallest width: popovers keep 6 sp to the edges, and the font list scrolls. |

Crossing 860 sp gives the `WebKitWebView` a new parent (see the shell spec).
The reader must keep its place by the text and show no empty frame. The
annotations panel has its own breakpoint, on the reader and the panel together:
beside the page from 960 sp, over it at 959 sp and less.

## Accessibility

- Every icon-only button has a tooltip with its shortcut and an accessible
  label. The swatches are a radio group with names: color is never the only
  sign.
- Atkinson Hyperlegible Next, Lexend, sizes up to 200 % and wide letter and
  word spacing cover low vision and dyslexia without a special mode.
- With reduced motion, bars, pages and popover pages switch at once.
- With high contrast, the secondary text takes the text color and the swatches
  and bars get a border.
- Everything the pointer does has a key, and what hides has a way back by
  keyboard and by touch: see [Without a mouse](#without-a-mouse),
  [Fullscreen](#fullscreen) and [Zen mode](#zen-mode).

## Fonts

All six are under the SIL Open Font License 1.1, which allows bundling them
with a GPL app. Stage 4 ships the upstream files unmodified, each with its OFL
text and its REUSE annotation. `design/mockups/fetch-fonts.sh` has the exact
addresses and checksums; the font files never enter the repository in this
stage.

| Font                       | Family name in the files     | Version | Source                                                            | Files                        | Copyright holder, and reserved name                         |
| -------------------------- | ---------------------------- | ------- | ----------------------------------------------------------------- | ---------------------------- | ----------------------------------------------------------- |
| Literata                   | `Literata`                   | 3.103   | github.com/googlefonts/literata, tag 3.103                        | variable: size, weight       | The Literata Project Authors                                |
| Source Serif 4             | `Source Serif 4 Variable`    | 4.005   | github.com/adobe-fonts/source-serif, tag 4.005R                   | variable: size, weight       | Adobe; "Source" is reserved                                 |
| Newsreader                 | `Newsreader`                 | 1.003   | github.com/productiontype/Newsreader, commit cfcb4f7              | variable: size, weight       | The Newsreader Project Authors                              |
| Charis                     | `Charis`                     | 7.000   | github.com/silnrsi/font-charis, release v7.000                    | five static files            | SIL Global; "Charis" and "SIL" are reserved                 |
| Inter                      | `Inter Variable`             | 4.1     | github.com/rsms/inter, release v4.1                               | variable: size, weight       | The Inter Project Authors                                   |
| Atkinson Hyperlegible Next | `Atkinson Hyperlegible Next` | 2.001   | github.com/googlefonts/atkinson-hyperlegible-next, commit 7925f50 | variable: weight             | The Atkinson Hyperlegible Next Project Authors              |
| Lexend                     | `Lexend`                     | 1.008   | github.com/googlefonts/lexend, commit 7894f02                     | variable: weight (no italic) | The Lexend Project Authors; "RevReading Lexend" is reserved |

- A reserved name forbids a modified file under the same name; a subset or a
  converted file counts as modified. So: no subsetting of Charis, Source Serif 4
  and Lexend.
- **Charis SIL is now Charis**: SIL renamed it in version 7.000. The app shows
  "Charis" and accepts an installed "Charis SIL".
- **Lexend has no italic.** The page draws a slanted one, by the synthesis of
  the browser: no sheet of the reader sets `font-synthesis: none`, and a test
  keeps it so. The file is the variable one of the repository, with the axes
  weight (100 to 900) and `HEXP`, expansion, which stays at its default, 0. The
  name "RevReading Lexend" is reserved: the file is never cut or changed.
- Newsreader, Atkinson Hyperlegible Next and Lexend have no release with these
  files, so a commit is pinned.
- **GTK needs the fonts too**, for the font list, the "Aa" of the swatches and
  the word in Look Up; a page's `@font-face` does not reach it. At the start the
  app loads the same files with `pango_font_map_add_font_file` (Pango 1.56), so
  they are real files in the app's data folder, not GResources, and the page
  gets them through `lectern://fonts/…`. In Pango the family is the name in the
  file, which the table gives. The runtime's FreeType reads WOFF2, so an
  imported WOFF2 works there as well.

## WebKitGTK

The mockup also ran in WebKitGTK 2.54.4, in the app's runtime (GNOME 51),
without a display. What that settled:

- **Hyphenation** works for English, Portuguese, Spanish, French and German
  when Flatpak's locale extension for the language is installed. The runtime
  itself has only English, and Italian had none on the test machine. With no
  dictionary the text is ragged and nothing breaks.
- **`break-after: avoid` is ignored inside columns**, as in Firefox. Headings
  keep the invisible tail of three lines, and cannot be divided.
- **`font-size-adjust` and `hanging-punctuation` work.** `text-wrap: pretty`
  only as in [Typography](#typography).
- **`initial-letter` falls back badly**: the letter stands two lines tall in a
  space for three: one more reason to leave the drop cap out of Stage 4
  (question 9).
- **A box that scrolls cannot be divided** between pages. This is why code wraps
  in the paged layouts and a table is at most a page tall.

Still for Stage 4 to check, by hand: caret browsing across pages, swipes and
taps.

## Decided with the owner

The owner approved the recommendation of each one on 2026-12-12 (DEC-061), and the
mockup follows it. The alternatives stay here as a record. The first three come
from the icon list (TAR-028).

1. **Ctrl+F is both the list's Search and Find in Article.** Recommended:
   focus decides. In the list it searches the list, in the reader it finds in
   the article, and opening an article focuses the reader; with the focus in
   neither, the list. It is one key to remember, and in a narrow window only one
   of the two is on screen. Alternatives: Ctrl+F is always the article and
   Ctrl+Shift+F the list, or the other way around. Each mockup has its own half:
   the shell and Discover search the list, the reader the article.
2. **Zen mode on Z alone.** The plan gives it Ctrl+Shift+Z, which is Redo in
   the note editor. Recommended, and what the mockup does: Z, like the reader's
   other letters. Alternative: keep Ctrl+Shift+Z and let the focus decide, or
   give Redo Ctrl+Y.
3. **No Wikipedia button.** The plan has one, but its logo is a trademark.
   Recommended, and what the mockup does: Look Up opens one popover with a
   Dictionary and a Wikipedia tab. Alternative: a button of its own with the
   word "Wikipedia", in a bar that already has ten.
4. **Fullscreen shows the article alone.** Recommended, since one asks for
   fullscreen to read. Alternative: keep the list and the sidebar as they are,
   as Ptyxis keeps its tabs.
5. **One set of reading settings for everything.** Recommended for Stage 4.
   Alternative: let a book keep its own, later, in the Books stage.
6. **Ragged right with hyphenation** by default. Recommended: even word
   spaces, and Justify is one switch away. Alternative: justified, as in
   printed books, which opens gaps in narrow columns.
7. **Literata as the default font.** Recommended: drawn for long reading on
   screens, with optical sizes. Alternatives: Source Serif 4, more neutral;
   Newsreader, narrower and closer to a newspaper; or Inter, the interface's
   sans, for the text too, with a serif one step away in Reading Settings. The
   same page in the three serifs:
   [Literata](../screenshots/reader/reader-scrolled-light.png),
   [Source Serif 4](../screenshots/reader/reader-font-source-serif-light.png),
   [Newsreader](../screenshots/reader/reader-font-newsreader-light.png).
8. **Minutes left at a fixed 238 words a minute.** Recommended: simple and
   predictable. Alternative: learn the owner's pace from the progress, which
   takes more data and more code.
9. **Drop Cap** was a switch in Advanced, an extra the plan does not have.
   Recommended: leave it out of Stage 4, since WebKit draws it badly, and add it
   only if missed. Alternative: keep the switch, and draw it by other means.
10. **Notes in Zen mode.** Recommended, and described in
    [annotations.md](annotations.md): highlights stay, since they are part of
    the text; note markers and margin notes hide, and come back on leaving.
    Alternative: keep the markers, at the cost of buttons on a page that
    promises none.

## The mockup

Open `design/mockups/reader.html`. Select text, right-click a word, press the
shortcuts, change every setting. The dictionary knows one word, "lectern";
any other shows the not-found state. The sidebar and the list are stand-ins;
the shell mockup has the real ones. The notes, their panel and Toggle
Annotations are in the annotations mockup; here the button only says so.

What it leaves out:

- **Swipes and taps in the margins** do not turn pages; the other ways do.
- **F7** is the browser's own, with no change to the arrows. Up, Down and Tab
  are the browser's too.
- A new setting keeps the place by the percentage, and Space scrolls as the
  browser does.
- J, K, Ctrl+O, Ctrl+L, Ctrl+, Ctrl+? and Delete only say in a toast what they
  would do.
- Open Link, and Look Up's loading and offline states, are only described.

| Parameter                                             | Effect                                                                 |
| ----------------------------------------------------- | ---------------------------------------------------------------------- |
| `theme`, `accent`, `controls`, `tooltip`              | as in the shell mockup                                                 |
| `mode=fullscreen` / `zen`, `bars=shown`               | the modes; `bars` shows fullscreen's header                            |
| `layout=scrolled` / `paged` / `two`                   | the layout                                                             |
| `page=2`, `scroll=0.3`                                | the place in the article                                               |
| `content=specimen` / `arabic`                         | another article: every kind of block, or right-to-left text            |
| `bg=system` / `light` / `sepia` / `dark` / `black`    | the background                                                         |
| `font=<id>`, `heading=<id>`                           | `literata`, `source-serif`, `newsreader`, `charis`, `atkinson`, `lexend`, `inter`, `system` |
| `size`, `lineheight`, `paragraph`, `width`, `margins` | numbers, as in the settings                                            |
| `justify=on`, `hyphens=off`                           | the switches                                                           |
| `settings=<page>`                                     | open the settings: `main`, `font`, `layout`, `advanced`, `heading`, `code` |
| `select=quote` / `word`, `menu=context`               | the selection bar, the context menu                                    |
| `dict=dictionary` / `wikipedia`                       | the dictionary popover                                                 |
| `find=<text>`, `match=2`                              | the find bar, at a match                                               |
| `highlight=on`                                        | a highlighted passage                                                  |
| `sidebar=hidden`                                      | without the sections pane                                              |
| `toast=zen` / `font-missing`                          | the toasts                                                             |

The screenshots come from `design/mockups/screenshot.sh` (headless Firefox),
after `design/mockups/fetch-fonts.sh`:

```sh
design/mockups/screenshot.sh design/mockups/reader.html design/screenshots/reader \
  "reader-scrolled-light 1400x900 theme=light" \
  "reader-scrolled-dark 1400x900 theme=dark" \
  "reader-paged-light 1400x900 theme=light&layout=paged&page=2" \
  "reader-paged-dark 1400x900 theme=dark&layout=paged&page=2" \
  "reader-two-columns-light 1400x900 theme=light&mode=fullscreen&bars=shown&layout=two" \
  "reader-two-columns-dark 1400x900 theme=dark&mode=fullscreen&bars=shown&layout=two&page=2" \
  "reader-fullscreen-light 1400x900 theme=light&mode=fullscreen&scroll=0.25" \
  "reader-fullscreen-dark 1400x900 theme=dark&mode=fullscreen&scroll=0.25" \
  "reader-zen-light 1400x900 theme=light&mode=zen&scroll=0.3" \
  "reader-zen-dark 1400x900 theme=dark&mode=zen&layout=paged&page=3" \
  "reader-settings-light 1400x900 theme=light&settings=main" \
  "reader-settings-dark 1400x900 theme=dark&settings=main" \
  "reader-settings-font-dark 1400x900 theme=dark&settings=font" \
  "reader-settings-layout-light 1400x900 theme=light&settings=layout" \
  "reader-settings-advanced-dark 1400x900 theme=dark&settings=advanced" \
  "reader-selection-light 1400x900 theme=light&select=quote" \
  "reader-selection-dark 1400x900 theme=dark&select=quote" \
  "reader-context-menu-light 1400x900 theme=light&menu=context" \
  "reader-dictionary-light 1400x900 theme=light&dict=dictionary" \
  "reader-wikipedia-dark 1400x900 theme=dark&dict=wikipedia" \
  "reader-find-light 1400x900 theme=light&find=line&match=2" \
  "reader-find-dark 1400x900 theme=dark&find=line&match=2" \
  "reader-sepia-light 1400x900 theme=light&bg=sepia&highlight=on&scroll=0.12" \
  "reader-black-dark 1400x900 theme=dark&bg=black&highlight=on&scroll=0.12" \
  "reader-font-source-serif-light 1400x900 theme=light&font=source-serif" \
  "reader-font-newsreader-light 1400x900 theme=light&font=newsreader" \
  "reader-content-light 1400x2100 theme=light&content=specimen" \
  "reader-content-arabic-dark 1400x900 theme=dark&content=arabic&layout=paged&page=2" \
  "reader-narrow-light 400x800 theme=light" \
  "reader-narrow-dark 400x800 theme=dark" \
  "reader-narrow-paged-dark 400x800 theme=dark&layout=paged&page=2" \
  "reader-narrow-settings-light 400x800 theme=light&settings=main" \
  "reader-narrow-settings-dark 400x800 theme=dark&settings=layout" \
  "reader-narrow-selection-light 400x800 theme=light&select=quote" \
  "reader-narrow-dictionary-dark 400x800 theme=dark&dict=dictionary" \
  "reader-narrow-find-light 400x800 theme=light&find=reading&match=3" \
  "reader-narrow-zen-light 400x800 theme=light&bg=sepia&mode=zen&highlight=on&scroll=0.15" \
  "reader-narrow-buttons-dark 400x800 theme=dark&controls=all"
```
