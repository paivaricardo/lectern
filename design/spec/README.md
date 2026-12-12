<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Lectern's visual spec

How Lectern looks and behaves, screen by screen, written during Stage 2
before the screens are built. Each part has a clickable mockup in
`design/mockups/`, screenshots in `design/screenshots/`, and a spec here.
The owner approved all of them on 2026-12-12 (DEC-061). The GTK code follows
them; where the code and the spec must differ, the spec is updated first.

## Parts

| Spec                             | Covers | Status   |
| -------------------------------- | ------ | -------- |
| [shell.md](shell.md)             | Visual principles, grid, spacing, type and color; the three panes, the area selector, To Read's sections, folders, search, menus and keys, the area status, what is there offline, the list row, headers, empty states, breakpoints, toasts, tooltips and the rule of the ellipsis | approved |
| [discover.md](discover.md)       | Discover: All Items, the group, site and feed tree, Topics, the list divided by day, keyboard triage, the preview, stories on several sites, feed errors, managing subscriptions | approved |
| [reader.md](reader.md)           | The reader: the page and its type, backgrounds, reading settings and fonts, the scrolled and paged layouts, progress, fullscreen, Zen mode, Find in Article, Look Up | approved |
| [annotations.md](annotations.md) | Highlight colors, the selection bar, notes beside the text, the annotations panel and the note editor, with sketches and mind maps | approved |
| [preferences.md](preferences.md) | Preferences: Accounts (Instapaper and the feed service), Reading, General; the Save popover; the table of every shortcut | approved |
| [icons.md](icons.md)             | The list of symbolic icons, screen by screen: name, source, license, tooltip and shortcut; the six drawn for Lectern. The app icon is apart, in [`design/icon/`](../icon/README.md) | approved |

Each spec ends with the questions its design raised, what was decided and the
alternative. A question is in one spec only; the others point to it.

## Shared ground

Every mockup builds on the same four files, so the parts look alike and
the screenshots are reproducible:

- [`design/mockups/base.css`](../mockups/base.css): libadwaita's named
  colors (light and dark), Adwaita Sans and Adwaita Mono, the type, spacing,
  radius and shadow scales, the libadwaita components in CSS, and Lectern's
  own pieces (the list row, chips, thumbnails, the reading page with its
  backgrounds and type, the highlight colors, the shell frame with its
  breakpoints, the popovers that more than one mockup opens). Its header
  explains how to use it.
- [`design/mockups/mockup.js`](../mockups/mockup.js): the theme and accent
  from the URL, GTK-style tooltips, popovers and context menus, toasts, the
  first page of Reading Settings, the shell's sidebar and pages, and Ubuntu's
  three window buttons with `?controls=all`.
- [`design/mockups/icons.js`](../mockups/icons.js): the symbolic icons, one
  drawing for each icon of [the list](icons.md), under its own name.
  [`icons.html`](../mockups/icons.html) shows them all on one sheet.
- [`design/mockups/screenshot.sh`](../mockups/screenshot.sh): renders PNGs
  with headless Firefox, at fixed sizes and URL states.

The reading page uses the reader's six fonts.
[`design/mockups/fetch-fonts.sh`](../mockups/fetch-fonts.sh) brings them once into
a folder that git ignores; without them the mockups work with the fonts of the
system. The screenshots were made with them.

Conventions for a new part:

- A mockup is one HTML file in `design/mockups/`, plain HTML, CSS and a
  little JS, with no build step and no network resources.
- Its icons come from `icons.js`. A new one enters [the list](icons.md) first,
  which says what each icon means already and where the app takes it from.
- A mockup does not copy what GTK does by itself with the focus: keeping it in a
  list whose rows change, giving it back when a menu or a dialog closes, holding it
  inside a dialog. Where the focus jumps in a mockup, the spec decides nothing.
- Light and dark from the start: the page follows the system, and
  `?theme=light|dark` forces a style for screenshots.
- Every icon-only button has a tooltip (`title="Name (Shortcut)"`) and an
  accessible name (`aria-label="Name"`).
- The interface language is English, the app's source language, and the
  content is made up.
- Screenshots go to `design/screenshots/<part>/`, named
  `<part>-<view>-<light|dark>.png`, at least wide (1400 x 900) and narrow
  (400 x 800) in both styles; the spec lists the exact command that made
  them. Check the narrow view with `?controls=all` as well: the owner's
  Ubuntu shows Minimize, Maximize and Close.
