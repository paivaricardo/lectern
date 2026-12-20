<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# DESIGN: the quality bar of Lectern

What Lectern looks like, how it speaks, how its code is built, and what makes the
result good. It is the summary; the details live in [`design/spec/`](design/spec/),
and where the two differ, the spec wins. The owner approved the whole design on
2026-12-12 (DEC-061).

**What exists today.** The design is complete and approved: five clickable mockups,
six specs, 167 screenshots, the app icon. The core library is mostly written. The GTK
screens are **not** built yet: `crates/lectern-gtk` opens a window with the empty page
"No Article Open" and the menu, and nothing else (the window inherited from Cauldron
left in TAR-063). Take the mockups as the reference.

| To see | Open |
| ------ | ---- |
| The window, To Read, the empty states, the folders | `design/mockups/shell.html`, `design/spec/shell.md` |
| The triage of feeds | `design/mockups/discover.html`, `design/spec/discover.md` |
| The reading page | `design/mockups/reader.html`, `design/spec/reader.md` |
| Highlights, notes, mind maps | `design/mockups/annotations.html`, `design/spec/annotations.md` |
| Accounts, reading settings, shortcuts | `design/mockups/preferences.html`, `design/spec/preferences.md` |
| The 80 icons | `design/mockups/icons.html`, `design/spec/icons.md` |
| The app icon | `design/icon/README.md`, `data/icons/` |

## What makes it beautiful

Seven ideas. When in doubt, go back to them.

1. **The page is the brightest, plainest thing on the screen.** The panes step from a
   tinted sidebar, through the list, to the reading page. The chrome recedes.
2. **All the boldness is spent in one place**: the reading page, with its serif, its
   large title and its generous leading. Everything around it is quiet.
3. **The accent marks, it never decorates.** It is on reading progress, links, keyboard
   focus and the one suggested action. Selection is a neutral tint.
4. **Titles carry the weight; numbers stay quiet.** Counts, times and dates are small,
   dimmed and tabular, and disappear at zero.
5. **The text decides its own width**: 65 characters, counted and not guessed.
6. **Nothing moves the reader's place.** Another font, another width, another layout:
   the same sentence stays in view.
7. **It forgives.** An action happens at once and can be undone, for as long as the app
   is open, instead of asking first.

## Visual identity

### Colors

Lectern has no palette of its own: libadwaita's named colors, light and dark, with the
system's accent.

| Surface             | Named color                    | Light     | Dark      |
| ------------------- | ------------------------------ | --------- | --------- |
| Sections pane       | `--sidebar-bg-color`           | `#ebebed` | `#2e2e32` |
| List pane           | `--secondary-sidebar-bg-color` | `#f3f3f5` | `#28282c` |
| Collapsed panes     | `--window-bg-color`            | `#fafafb` | `#222226` |
| Reading page        | `--view-bg-color`              | `#ffffff` | `#1d1d20` |
| Popovers            | `--popover-bg-color`           | `#ffffff` | `#36363a` |

State colors: success for "Finished", warning for an account or a feed that needs care,
destructive for Delete only.

The reading page has its own backgrounds, and only it changes:

| Background | Page      | Text      | Secondary | Text contrast |
| ---------- | --------- | --------- | --------- | ------------- |
| Light      | `#ffffff` | `#29292e` | `#69696d` | 14.5:1        |
| Sepia      | `#f5edda` | `#3f3122` | `#726656` | 10.8:1        |
| Dark       | `#1d1d20` | `#e4e4e4` | `#a8a8a9` | 13.2:1        |
| Black      | `#000000` | `#cccccc` | `#8f8f8f` | 13.1:1        |

Never pure black on white nor pure white on black. Body text passes AAA (7:1), all text
AA (4.5:1), on every highlight color too. The five highlights are GNOME's yellow, green,
blue, pink and purple, translucent, in the fills that
[annotations.md](design/spec/annotations.md#highlight-colors) fixes per background.

### Type

- **Interface:** Adwaita Sans and Adwaita Mono, through libadwaita's classes
  (`.title-1`, `.title-2`, `.heading`, `.body`, `.caption`, `.numeric`). Row titles are
  weight 600, lighter than `.heading`.
- **Reading:** Literata by default, 18 px, line height 1.6, 65 characters (555 px), 1 em
  between paragraphs, left aligned and hyphenated in the article's language. The title
  is 2.2 em at weight 650. Seven faces ship, all under the OFL: Literata, Source Serif 4,
  Newsreader, Charis, Atkinson Hyperlegible Next, Lexend and Inter.
- On dark pages the weight drops from 400 to 370. `font-size-adjust: 0.5` keeps the same
  apparent size in every face. Old-style figures in the text, lining ones in tables.

### Space and shape

Steps of 6 px: 3, 6, 12, 18, 24, 36, 48. Radii: 6 inner, 9 controls and rows, 12 cards,
15 popovers. Header bars are 47 px. The sections pane is 296 sp, the list 320 to 400 sp,
and the reader takes the rest. Breakpoints at 1180 sp and 860 sp.

### Icons

Symbolic, 16 px grid, 2 px strokes with round ends, one color. First Adwaita's, then the
Icon Library's, then one drawn here. [`icons.md`](design/spec/icons.md) says which icon
each action has: one meaning, one icon, in the whole app. The app icon is the lectern
(option A), with stripes on its stand in the development build.

## Components and patterns

- **libadwaita first.** Stock widgets everywhere, except the list row, the progress ring,
  the tag chip and the reading page. Those use the same tokens, so nothing looks imported.
- **Three panes that fold**: sections, list, reader; the sections become an overlay under
  1180 sp, and the three become pages under 860 sp.
- **The list row**: source and author, a title of two lines at most, a quiet footer
  (time or progress, two tags and "+N", marks, date) and a 64 px thumbnail.
- **Undo, not a question.** A toast with Undo, and Ctrl+Z for every action since the app
  opened. Only replacing the Instapaper account asks first, as it removes articles.
- **One toast at a time**, always with `use-markup` off: names come from outside.
- **Lasting states get a banner or the status bar**, never a toast or a dialog.
- **Every empty state says what to do next**, and an Inbox read to the end is a small
  victory ("All Caught Up"), not an absence.
- **Every icon-only button has a tooltip** with its name and its shortcut, and the name
  is the accessible label. The owner asked for this.
- **The keyboard does everything**: single letters in the list, Ctrl for the rest, Esc
  closes one thing at a time. The one table of shortcuts is in
  [preferences.md](design/spec/preferences.md#keyboard-shortcuts).
- **Only a refusal is an error.** No network never paints a field red.
- **Reduced motion and high contrast** are followed; nothing depends on color alone.

## The voice

The interface is in English, translatable, with pt_BR complete in the same commit.

- **Plain and short.** "Choose an article from the list to start reading."
- **Say what happens to the user's things.** "They stay on Instapaper, but 3 changes that
  were not sent yet will be lost."
- **Never blame, never shout.** No exclamation marks, no "Oops", no "Error:". Not
  "Connection failed", but "Instapaper is not answering", with Try Again.
- **Header Capitalization** for titles, buttons, menu items and tooltips; sentence case
  for descriptions and toasts ("Article archived").
- **One name for one action**, in its button, tooltip, menu, shortcut and toast.
- **An ellipsis only when more is asked**: "New Folder…", but "Archive", "Preferences".
- Typographic quotes, apostrophes and ellipsis. Plurals through `ngettext`.
- The places are Discover, To Read (Inbox, Favorites, Archive), My Documents, Books.

Docs, comments and commits are in English too, in short declarative sentences that say
why. `README.md` and the specs are the tone to match.

## Architecture

```text
crates/lectern-gtk   screens, gettext, GTK 4.24, libadwaita 1.10, relm4 0.11
        │  commands, queries, a stream of events (the facade, TAR-060: not built yet)
crates/lectern-core  no GTK, GLib, GIO, relm4 or WebKit; no sentence for the user
        ├─ library     SQLite with FTS5, on one thread of its own
        ├─ instapaper  API v2 behind traits, with a fake of the whole service
        ├─ sync        account, pull, outbox, prefetch
        ├─ content     HTML to Markdown, extraction, metrics, image cache
        ├─ secrets     the keyring behind a trait
        └─ facade      the one door for any interface (GTK now, Qt in 2028)
```

Why: the interface will be replaced by Qt in 2028 (DEC-007, DEC-008), and a core with no
screen can be tested whole, in memory, in seconds.

## Code patterns

- **No panic in shipped code.** `unwrap`, `expect`, `panic`, `todo` and prints are denied
  by lint, and `unsafe` is forbidden. A wrong lint takes
  `#[expect(…, reason = "…")]` on that one item.
- **Typed errors that carry no private value**: no URL, title, token or path in an error
  or a log. The interface owns every sentence.
- **Types for what must not be mixed**: ids, `Secret`, `Place`, `Instant`.
- **Library functions are free functions on `&Connection`**, called inside
  `Library::call`, so that the caller puts several in one transaction.
- **Small modules with a doc that explains the decisions**: what the reference says, what
  it does not say, and what the caller must do after each failure.
- **No dependency without a reason** in a comment beside it, and through `cargo deny`.
- **Test first, against fakes**: the fake Instapaper, SQLite in memory, temporary folders,
  a child process for a full disk. Never the real account, library or keyring.
- **Test names are sentences**: `a_move_leaves_the_item_in_one_place_and_can_be_undone`.
- **A green test proves nothing until it has failed.** Break each rule once with
  `build-aux/mutate.py`; a rule that no test notices needs one (LIC-006).
- **A second pair of eyes.** Whoever reviews did not write the code, breaks rules of their
  own choice, and brings cases that run.

## Before calling a screen done

1. It is beside its approved screenshot, in light, dark and narrow, and the differences
   are fixed or written in the spec with the reason.
2. It works with the keyboard alone, and every control has a name.
3. Offline, empty, loading and refused each have their state.
4. Nothing waits on the GTK thread: no database, no network, no keyring.
5. Every action has its Undo, tested three times in a row.
6. pt_BR is complete, plurals included, and the longest sentence fits at 400 sp.
7. `make lint test` is green, the new rules were broken once, and someone else reviewed it.
