<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Symbolic icons

Every symbolic icon Lectern shows, screen by screen: its name, where it comes
from, its license, where it appears, and the tooltip, the accessible name and
the shortcut that go with it. Status: approved by the owner on 2026-12-12
(DEC-061). The app icon is not here: it is option A, the lectern, colored and
symbolic, in [`design/icon/`](../icon/README.md) (TAR-027).

The list covers the five mockups and their specs: [the shell](shell.md),
[Discover](discover.md), [the reader](reader.md),
[annotations](annotations.md) and [preferences](preferences.md), in all their
states and widths. The mockups draw these icons, with these names. They are all on
one sheet, in the [light](../screenshots/icons/icons-light.png) and the
[dark](../screenshots/icons/icons-dark.png) style. In all, 80 icons:

| Source                                          | Icons | License                                        | How Lectern uses them                          |
| ----------------------------------------------- | ----- | ---------------------------------------------- | ---------------------------------------------- |
| Adwaita, the icon theme of the GNOME 51 runtime | 53    | LGPL-3.0 or CC-BY-SA-3.0, at the user's choice | by name; nothing is copied                     |
| libadwaita 1.10, from its own resources         | 5     | LGPL-2.1                                       | by name; nothing is copied                     |
| The Icon Library (the Icon Development Kit)     | 16    | CC0-1.0                                        | copied into the gresource                      |
| To be drawn for Lectern                         | 6     | GPL-3.0-or-later                               | in the gresource, with a substitute until then |

GTK and libadwaita draw 12 of the 58 system icons by themselves, inside their
widgets; Lectern names the other 46.

## How it was checked

- **The mockups.** They share one file of drawings,
  [`icons.js`](../mockups/icons.js), with one symbol per icon: `i-edit-find` is
  `edit-find-symbolic`. A script compared the names in their HTML and JavaScript
  with the tables below, then opened the 165 states of the specs' screenshot
  lists in a browser and read each icon on screen with its tooltip and its
  accessible name. Only `edit-clear` is in no mockup: GTK shows it once a search
  entry has text.
- **The drawings.** The mockups' symbols are drawings of their own, and not the
  files the app takes. The 74 that exist were compared with what GTK draws under
  the same name, at 64 px: they differ in small details only.
- **The system's icons.** Each name was looked up by GTK 4.24.2 and
  libadwaita 1.10.0 inside the GNOME 51 runtime, in both text directions. All
  58 exist, in the source given here. What a widget draws by itself was read from
  the widgets, running without a screen.
- **The Icon Library** (`gitlab.gnome.org/World/design/icon-library`, commit
  `53def9e`, September 2026). Each of the 16 carries the CC0 license in its own
  metadata, the kit's README says the same, and the app labels them CC0 when it
  exports them. GTK 4.24.2 found and drew all 16 from a test gresource.

| Mockup                                          | Icons | Adwaita | libadwaita | Icon Library | To be drawn |
| ----------------------------------------------- | ----- | ------- | ---------- | ------------ | ----------- |
| [shell.html](../mockups/shell.html)             | 44    | 30      | 1          | 11           | 2           |
| [discover.html](../mockups/discover.html)       | 32    | 23      | 4          | 4            | 1           |
| [reader.html](../mockups/reader.html)           | 40    | 31      | 0          | 8            | 1           |
| [annotations.html](../mockups/annotations.html) | 53    | 37      | 0          | 11           | 5           |
| [preferences.html](../mockups/preferences.html) | 41    | 29      | 4          | 7            | 1           |

## How to read the tables

- **Source.** "By GTK" and "by libadwaita" mark an icon that a widget draws by
  itself: Lectern sets nothing, and the name is here to keep the rest
  consistent. "Legacy" is explained in the rules.
- **Tooltip and accessible name.** One text for both, unless the cell says
  otherwise. "—" is an icon that is not a button: a row's icon, a decoration
  beside words, or a label that already says it. A state's tooltip is a
  sentence, in quotes.
- **Shortcut.** From [the table of every
  shortcut](preferences.md#keyboard-shortcuts), which wins over this one.
- The names of the actions are those of each spec, ellipsis included.

## Rules

1. **The system first.** An Adwaita icon costs nothing to ship and follows the
   system's look. The Icon Library fills what Adwaita lacks; Lectern draws only
   what neither has.
2. **The mockups follow this list.** A new icon enters its table here first, then
   `icons.js` under the same name, and only then a mockup uses it.
3. **One icon, one meaning; one meaning, one icon**, across all the areas. See
   [Clashes](#clashes).
4. **Adwaita's legacy icons.** Adwaita still ships them, for older apps, and a
   later GNOME may drop them. Lectern uses two: `web-browser-symbolic` and
   `accessories-dictionary-symbolic`. The Icon Library has a twin of each, so
   the gresource carries the twins under the same two names. GTK looks in the
   theme first: the twins show only if Adwaita drops its own.
5. **Menu items carry no icons**, as in GNOME. That is why Fullscreen, Zen
   Mode, Dismiss Seen Items, Delete and Move to Folder… have none.
6. **A faded part cannot carry the meaning**, and an icon with one is never
   dimmed. See [Contrast](#contrast).
7. **Icons on the reader's page** (a note's marker, a document's source line,
   the rows of Also on 2 Sites) are in the WebView, out of reach of GTK's icon
   theme. The reader serves them as its own SVG files. The CC0 icons may be copied
   there freely.

## Shell

The frame shared by every area.

| Action or element             | Icon                                                                            | Source                 | License                 | Where                                                                                          | Tooltip and accessible name                                          | Shortcut                      |
| ----------------------------- | ------------------------------------------------------------------------------- | ---------------------- | ----------------------- | ---------------------------------------------------------------------------------------------- | -------------------------------------------------------------------- | ----------------------------- |
| Toggle Sidebar                | `sidebar-show-symbolic`                                                         | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | List header, start; above 860 sp                                                               | Toggle Sidebar                                                       | F9                            |
| Back                          | `go-previous-symbolic`                                                          | Adwaita, by libadwaita | LGPL-3.0 / CC-BY-SA-3.0 | Narrow: start of the list's and the reader's headers; a subpage of a dialog                    | Back                                                                 | Alt+Left                      |
| Search                        | `edit-find-symbolic`                                                            | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | List header, end; the header of Manage Subscriptions                                           | Search                                                               | Ctrl+F                        |
| Main Menu                     | `open-menu-symbolic`                                                            | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | List header, end                                                                               | Main Menu                                                            | F10                           |
| Find in Article               | `edit-find-symbolic`                                                            | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | Reader header, end; narrow: the bottom bar                                                     | Find in Article                                                      | Ctrl+F                        |
| Toggle Annotations            | `sidebar-show-right-symbolic`                                                   | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | Reader header, end; narrow: the bottom bar; the panel's own header while it is over the reader | Toggle Annotations                                                   | Ctrl+Shift+A                  |
| Reading Settings              | `font-x-generic-symbolic`                                                       | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | Reader header, end                                                                             | Reading Settings                                                     | R                             |
| More Actions                  | `view-more-symbolic`                                                            | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | Reader and preview headers, end                                                                | More Actions                                                         | F10, in fullscreen            |
| Sync Now                      | `view-refresh-symbolic`                                                         | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | Sections pane, status bar of To Read and Discover; Preferences, a connected account            | Sync Now                                                             | Ctrl+R                        |
| Area: Discover                | `compass-symbolic`                                                              | Icon Library           | CC0-1.0                 | Area switcher; narrow: the bottom bar                                                          | Discover (labeled)                                                   | Ctrl+1                        |
| Area: To Read                 | `user-bookmarks-symbolic`                                                       | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | Area switcher; narrow: the bottom bar                                                          | To Read (labeled)                                                    | Ctrl+2                        |
| Area: My Documents            | `text-x-generic-symbolic`                                                       | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | Area switcher, labeled "Documents"; narrow: the bottom bar                                     | My Documents (labeled)                                               | Ctrl+3                        |
| Area: Books                   | `book-symbolic`                                                                 | Icon Library           | CC0-1.0                 | Area switcher; narrow: the bottom bar                                                          | Books (labeled)                                                      | Ctrl+4                        |
| Nothing open                  | the area's icon                                                                 | as above               | as above                | Reader, quiet status page                                                                      | —                                                                    | —                             |
| No Results Found              | `edit-find-symbolic`                                                            | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | List, status page                                                                              | —                                                                    | —                             |
| The chosen one of a set       | `object-select-symbolic`                                                        | Adwaita                | LGPL-3.0 / CC-BY-SA-3.0 | The style circles of Main Menu, the background swatches, the highlight colors, the font lists  | the choice's own: "Dark Style", "Sepia Background", "Yellow"         | 1 to 5, the colors            |
| Search entry                  | `system-search-symbolic`, `edit-clear-symbolic`                                 | Adwaita, by GTK        | LGPL-3.0 / CC-BY-SA-3.0 | Every `GtkSearchEntry`; the find bar's own entry sets the same two                             | the second: Clear Entry, GTK's own name                              | —                             |
| Drop-down arrow               | `pan-down-symbolic`                                                             | Adwaita, by GTK        | LGPL-3.0 / CC-BY-SA-3.0 | Menu buttons, drop-downs, combo rows, Filter by Type; the arrow of More Save Options           | More Save Options, on the split button; Filter by Type, in the panel | —                             |
| Row of a narrow sections page | `go-next-symbolic`                                                              | Adwaita, by libadwaita | LGPL-3.0 / CC-BY-SA-3.0 | `AdwSidebar` in page mode                                                                      | —                                                                    | —                             |
| Close, Minimize, Maximize     | `window-close-symbolic`, `window-minimize-symbolic`, `window-maximize-symbolic` | Adwaita, by GTK        | LGPL-3.0 / CC-BY-SA-3.0 | The header at the top right, per the system's layout; Close also in the dialogs                | GTK names them                                                       | Esc, on a dialog's first page |
| Close a toast                 | `window-close-symbolic`                                                         | Adwaita, by libadwaita | LGPL-3.0 / CC-BY-SA-3.0 | `AdwToast`                                                                                     | Dismiss, libadwaita's own name                                       | —                             |

- `AdwViewStackPage` has no tooltip property in libadwaita 1.10 (checked in
  `Adw-1.gir`), and the area switcher's buttons are labeled. The four tooltips
  of the areas, which add the shortcut, need a workaround in Stage 3 or are
  left out.

## To Read

| Action or element           | Icon                       | Source       | License                 | Where                                                                                                                                      | Tooltip and accessible name                                      | Shortcut |
| --------------------------- | -------------------------- | ------------ | ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------- | -------- |
| Save an Article…            | `list-add-symbolic`        | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | List header, end                                                                                                                           | Save an Article…                                                 | Ctrl+N   |
| Web address                 | `globe-equator-symbolic`   | Icon Library | CC0-1.0                 | Start of the entry in the popovers Save an Article and Add a Subscription                                                                  | —                                                                | —        |
| Archive                     | `box-symbolic`             | Icon Library | CC0-1.0                 | Reader header, start; narrow: the bottom bar                                                                                               | Archive                                                          | A        |
| Move to Inbox               | `inbox-symbolic`           | Icon Library | CC0-1.0                 | The same button, on an archived article                                                                                                    | Move to Inbox                                                    | A        |
| Favorite, off               | `star-symbolic`            | Icon Library | CC0-1.0                 | Reader header, start; narrow: the bottom bar                                                                                               | Favorite                                                         | L        |
| Favorite, on                | `starred-symbolic`         | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | The same button                                                                                                                            | Favorite                                                         | L        |
| Edit Tags                   | `tag-symbolic`             | Icon Library | CC0-1.0                 | Reader header, start; narrow: the bottom bar                                                                                               | Edit Tags                                                        | T        |
| Remove Tag                  | `window-close-symbolic`    | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Tags popover, each chip                                                                                                                    | Remove Tag; the accessible name has the tag, "Remove tag design" | —        |
| New tag                     | `tag-symbolic`             | Icon Library | CC0-1.0                 | Tags popover, start of the entry                                                                                                           | —                                                                | —        |
| New Folder…                 | `list-add-symbolic`        | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar, the Folders title                                                                                                                 | New Folder…                                                      | —        |
| The token stopped working   | `dialog-warning-symbolic`  | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Status bar of the sections, a button in the warning color                                                                                  | Connect Instapaper Again                                         | —        |
| Inbox                       | `inbox-symbolic`           | Icon Library | CC0-1.0                 | Sidebar row                                                                                                                                | —                                                                | —        |
| Favorites                   | `starred-symbolic`         | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar row                                                                                                                                | —                                                                | —        |
| Archive                     | `box-symbolic`             | Icon Library | CC0-1.0                 | Sidebar row                                                                                                                                | —                                                                | —        |
| A folder                    | `folder-symbolic`          | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar rows; the status page of an empty folder                                                                                           | —                                                                | —        |
| A tag                       | `tag-symbolic`             | Icon Library | CC0-1.0                 | Sidebar rows                                                                                                                               | —                                                                | —        |
| Only in Lectern             | `cloud-disabled-symbolic`  | to be drawn  | GPL-3.0-or-later        | A folder's row in the sidebar, an article's row in the list; only with an account connected                                                | Only in Lectern                                                  | —        |
| A favorite                  | `starred-symbolic`         | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | List row, footer                                                                                                                           | —; accessible name Favorite                                      | —        |
| Archived                    | `box-symbolic`             | Icon Library | CC0-1.0                 | List row, footer, in Favorites and in a tag                                                                                                | Archived                                                         | —        |
| A result in a folder        | `folder-symbolic`          | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | List row, footer, in a search of the whole library, before the folder's name                                                               | —                                                                | —        |
| A result in the Archive     | `box-symbolic`             | Icon Library | CC0-1.0                 | The same place, before "Archive"                                                                                                           | —                                                                | —        |
| Finished                    | `object-select-symbolic`   | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | List row, footer, in the success color, beside the word                                                                                    | —                                                                | —        |
| Annotations of the article  | `note-symbolic`            | Icon Library | CC0-1.0                 | List row, footer, before their number, when there are any | Annotations                                                      | —        |
| Nothing to Read Yet         | `user-bookmarks-symbolic`  | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | List, status page of the first run                                                                                                         | —                                                                | —        |
| All Caught Up               | `object-select-symbolic`   | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | List, status page of an Inbox read to the end                                                                                              | —                                                                | —        |
| No Favorites Yet            | `starred-symbolic`         | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | List, status page                                                                                                                          | —                                                                | —        |
| The Archive Is Empty        | `box-symbolic`             | Icon Library | CC0-1.0                 | List, status page                                                                                                                          | —                                                                | —        |
| No Articles Tagged “design” | `tag-symbolic`             | Icon Library | CC0-1.0                 | List, status page                                                                                                                          | —                                                                | —        |
| Not Downloaded Yet          | `folder-download-symbolic` | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Reader, status page of an archived article opened offline                                                                                  | —                                                                | —        |

No icon: "Not downloaded", in the list row, is words in the place of the
reading time; a sync or a download in progress is an `AdwSpinner`; a started
article has a progress ring.

## My Documents

Favorite, Edit Tags and their icons are To Read's.

| Action or element       | Icon                            | Source       | License                 | Where                                                                       | Tooltip and accessible name                | Shortcut |
| ----------------------- | ------------------------------- | ------------ | ----------------------- | --------------------------------------------------------------------------- | ------------------------------------------ | -------- |
| Watch a Folder…         | `list-add-symbolic`             | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar, the Watched Folders title                                          | Watch a Folder…                            | —        |
| Import Bookmarks…       | `list-add-symbolic`             | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar, the Bookmarks title                                                | Import Bookmarks…                          | —        |
| All Documents           | `text-x-generic-symbolic`       | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar row; the status page No Documents Yet                               | —                                          | —        |
| Recent                  | `document-open-recent-symbolic` | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar row                                                                 | —                                          | —        |
| A watched folder        | `folder-symbolic`               | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar rows; a document's source, in its list row and on the reader's page | —                                          | —        |
| The browser's bookmarks | `globe-equator-symbolic`        | Icon Library | CC0-1.0                 | Sidebar row ("Firefox Bookmarks"); the source of an imported document       | —                                          | —        |
| Could Not Import        | `dialog-warning-symbolic`       | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar row, with the number of links at its end; the status page           | the row: "2 links could not be downloaded" | —        |

## Books

| Action or element     | Icon                        | Source       | License                 | Where                                             | Tooltip and accessible name | Shortcut |
| --------------------- | --------------------------- | ------------ | ----------------------- | ------------------------------------------------- | --------------------------- | -------- |
| Contents              | `view-list-bullet-symbolic` | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Reader header, start; narrow: the bottom bar      | Contents                    | Ctrl+T   |
| Add Bookmark          | `bookmark-new-symbolic`     | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Reader header, start; narrow: the bottom bar      | Add Bookmark                | Ctrl+D   |
| New Collection…       | `list-add-symbolic`         | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar, the Collections title                    | New Collection…             | —        |
| Add a Catalog…        | `list-add-symbolic`         | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar, the Catalogs title                       | Add a Catalog…              | —        |
| Library               | `library-symbolic`          | Icon Library | CC0-1.0                 | Sidebar row                                       | —                           | —        |
| Reading Now           | `catlog-symbolic`           | Icon Library | CC0-1.0                 | Sidebar row                                       | —                           | —        |
| Want to Read          | `clock-plus-symbolic`       | Icon Library | CC0-1.0                 | Sidebar row                                       | —                           | —        |
| Finished              | `object-select-symbolic`    | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar row; list row, footer                     | —                           | —        |
| A collection          | `folder-symbolic`           | Adwaita      | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar rows                                      | —                           | —        |
| A catalog             | `globe-equator-symbolic`    | Icon Library | CC0-1.0                 | Sidebar rows; the status page Browse This Catalog | —                           | —        |
| Your Library Is Empty | `book-symbolic`             | Icon Library | CC0-1.0                 | List, status page of the first run                | —                           | —        |

My Documents and Books are sketches in the shell's mockup. Stages 7 and 8 add
the icons of their own screens here, with their mockups.

## Discover

| Action or element       | Icon                                    | Source                    | License                 | Where                                                                   | Tooltip and accessible name                                                                             | Shortcut    |
| ----------------------- | --------------------------------------- | ------------------------- | ----------------------- | ----------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- | ----------- |
| Save to To Read         | `user-bookmarks-symbolic`               | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Preview header, start; narrow: the bottom bar                           | Save to To Read                                                                                         | S           |
| Dismiss Item            | `object-select-symbolic`                | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Preview header, start; narrow: the bottom bar                           | Dismiss Item                                                                                            | X           |
| Open in Browser         | `adw-external-link-symbolic`            | libadwaita                | LGPL-2.1                | Preview header, end; narrow: the bottom bar                             | Open in Browser                                                                                         | Ctrl+O      |
| Add a Subscription…     | `list-add-symbolic`                     | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | List header, end; the header of Manage Subscriptions                    | Add a Subscription…                                                                                     | Ctrl+N      |
| Manage Subscriptions…   | `sliders-symbolic`                      | Icon Library              | CC0-1.0                 | Sidebar, the Groups title; a group's scope header                       | Manage Subscriptions…                                                                                   | —           |
| New Topic…              | `list-add-symbolic`                     | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar, the Topics title                                               | New Topic…                                                                                              | —           |
| Edit Subscription…      | `document-edit-symbolic`                | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Scope header of a site or a feed                                        | Edit Subscription…                                                                                      | —           |
| Edit Topic…             | `document-edit-symbolic`                | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Scope header of a topic                                                 | Edit Topic…                                                                                             | —           |
| All Items               | `application-rss+xml-symbolic`          | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar row; its scope header; the status page No Subscriptions Yet     | —                                                                                                       | —           |
| A feed                  | `application-rss+xml-symbolic`          | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar tree, dimmed; its scope header shows the site's icon            | —                                                                                                       | —           |
| A group                 | `folder-symbolic`                       | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar tree; its scope header                                          | —                                                                                                       | —           |
| A topic                 | `topic-symbolic`                        | to be drawn               | GPL-3.0-or-later        | Sidebar rows; its scope header                                          | —                                                                                                       | —           |
| Open and close a row    | `pan-end-symbolic`, `pan-down-symbolic` | Adwaita, by GTK           | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar tree, the `GtkTreeExpander`                                     | —                                                                                                       | Left, Right |
| Feed error              | `dialog-warning-symbolic`               | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar tree, in place of the count or before it                        | "Could not update since Monday", "Opinion could not update since Tuesday" or "2 feeds could not update" | —           |
| Muted                   | `audio-volume-muted-symbolic`           | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Sidebar tree, a muted site or topic; its row in Manage Subscriptions    | Muted                                                                                                   | —           |
| No Feed Found           | `dialog-warning-symbolic`               | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Popover Add a Subscription                                              | —                                                                                                       | —           |
| No Items Left           | `object-select-symbolic`                | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | List, status page                                                       | —                                                                                                       | —           |
| No Item Open            | `compass-symbolic`                      | Icon Library              | CC0-1.0                 | Preview, quiet status page                                              | —                                                                                                       | —           |
| New Group…              | `list-add-symbolic`                     | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Manage Subscriptions, start of the last button                          | — (labeled)                                                                                             | —           |
| Group Options           | `view-more-symbolic`                    | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Manage Subscriptions, each group's title                                | Group Options                                                                                           | —           |
| Drag a site             | `list-drag-handle-symbolic`             | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Manage Subscriptions, start of each row                                 | Drag to Another Group                                                                                   | —           |
| A row that opens a page | `go-next-symbolic`                      | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Manage Subscriptions, each site; Also on 2 Sites, on the preview's page | —                                                                                                       | —           |
| Open Website            | `adw-external-link-symbolic`            | libadwaita                | LGPL-2.1                | A subscription's page                                                   | Open Website                                                                                            | —           |
| Open and close a feed   | `adw-expander-arrow-symbolic`           | libadwaita, by its widget | LGPL-2.1                | A subscription's page, the `AdwExpanderRow` of each feed                | no tooltip: the whole row is the button; the accessible name is the feed's, with its expanded state     | Enter       |
| Apply a new address     | `adw-entry-apply-symbolic`              | libadwaita, by its widget | LGPL-2.1                | A subscription's page, the `AdwEntryRow` of the address                 | Apply, libadwaita's own name                                                                            | Enter       |

No icon:

- **The same story on several sites** is the "+2 sites" chip, with the sites'
  own icons, and the list Also on 2 Sites.
- **Dismiss Seen Items** (Shift+X) is an item of the main menu. Undo is the
  toast's button.
- **A site** shows its own icon, or a tile with its initial.
- **Import OPML… and Export OPML…** open a file dialog, not a page, so no arrow at
  their end.

## Reader

The header's buttons are in the [Shell](#shell); the selection bar's are in
[Annotations](#annotations).

| Action or element       | Icon                                                 | Source  | License                 | Where                                                           | Tooltip and accessible name                                                    | Shortcut     |
| ----------------------- | ---------------------------------------------------- | ------- | ----------------------- | --------------------------------------------------------------- | ------------------------------------------------------------------------------ | ------------ |
| Previous Page           | `go-previous-symbolic`                               | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | The page's margin, in the paged layouts above 860 sp            | Previous Page                                                                  | Left         |
| Next Page               | `go-next-symbolic`                                   | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | The page's other margin                                         | Next Page                                                                      | Right        |
| Previous Match          | `go-up-symbolic`                                     | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | Find bar                                                        | Previous Match                                                                 | Ctrl+Shift+G |
| Next Match              | `go-down-symbolic`                                   | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | Find bar                                                        | Next Match                                                                     | Ctrl+G       |
| Leave Fullscreen        | `view-restore-symbolic`                              | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | Reader header, end, in place of the window buttons              | Leave Fullscreen                                                               | F11          |
| Scrolled                | `view-continuous-symbolic`                           | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | Reading Settings, above the label                               | Scrolled                                                                       | —            |
| Paged                   | `view-paged-symbolic`                                | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | Reading Settings, above the label                               | Paged                                                                          | —            |
| Two Columns             | `view-dual-symbolic`                                 | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | Reading Settings, above the label                               | Two Columns                                                                    | —            |
| A row that opens a page | `go-next-symbolic`                                   | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | Reading Settings: Font, Text Layout, Advanced and its two fonts | —                                                                              | —            |
| Back, in the popover    | `go-previous-symbolic`                               | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | Reading Settings, start of each page                            | Back                                                                           | Esc          |
| Decrease and Increase   | `value-decrease-symbolic`, `value-increase-symbolic` | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | Reading Settings, the six rows of Text Layout                   | "Decrease Line Height", "Increase Line Height", and so on with each row's name | —            |
| Remove a font           | `user-trash-symbolic`                                | Adwaita | LGPL-3.0 / CC-BY-SA-3.0 | Reading Settings, each custom font                              | the font's: "Remove Noto Serif"                                                | —            |

No icon: the two tabs of Look Up, Dictionary and Wikipedia, are words, and so
are its states; the text sizes are letters (Smaller Text, Reset Text Size,
Larger Text); Leave Zen Mode is a labeled button.

## Annotations

The selection bar, the annotation popover, the notes, the panel and the note
editor.

| Action or element       | Icon                              | Source          | License                 | Where                                                                                                                      | Tooltip and accessible name                                                         | Shortcut                     |
| ----------------------- | --------------------------------- | --------------- | ----------------------- | -------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- | ------------------------- ---|
| Add Note                | `note-symbolic`                   | Icon Library    | CC0-1.0                 | Selection bar; annotation popover without a note                                                                           | Add Note                                                                            | N                            |
| Copy                    | `edit-copy-symbolic`              | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Selection bar                                                                                                              | Copy                                                                                | Ctrl+C                       |
| Look Up                 | `accessories-dictionary-symbolic` | Adwaita, legacy | LGPL-3.0 / CC-BY-SA-3.0 | Selection bar                                                                                                              | Look Up                                                                             | D                            |
| Copy Quote              | `quotation-symbolic`              | Icon Library    | CC0-1.0                 | Selection bar                                                                                                              | Copy Quote                                                                          | Ctrl+Shift+C                 |
| Search the Web          | `web-browser-symbolic`            | Adwaita, legacy | LGPL-3.0 / CC-BY-SA-3.0 | Selection bar                                                                                                              | Search the Web                                                                      | —                            |
| Edit Note               | `document-edit-symbolic`          | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Annotation popover                                                                                                         | Edit Note                                                                           | E                            |
| Copy Passage            | `edit-copy-symbolic`              | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Annotation popover                                                                                                         | Copy Passage                                                                        | Ctrl+C                       |
| Delete Annotation       | `user-trash-symbolic`             | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Annotation popover                                                                                                         | Delete Annotation                                                                   | — (Delete only in the panel) |
| A note's marker         | `note-symbolic`                   | Icon Library    | CC0-1.0                 | The reader's page, in the margin, on the highlight's color                                                                 | Open the Annotation; the accessible name is "Yellow note on “Reading is not only…”" | Enter                        |
| Search Annotations      | `edit-find-symbolic`              | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Panel header                                                                                                               | Search Annotations                                                                  | —                            |
| Annotations Menu        | `view-more-symbolic`              | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Panel header                                                                                                               | Annotations Menu                                                                    | —                            |
| Annotation Menu         | `view-more-symbolic`              | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Panel, each row                                                                                                            | Annotation Menu                                                                     | —                            |
| Waiting to sync         | `mail-send-receive-symbolic`      | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Panel row, footer; the editor's line on the sync                                                                           | Waiting to sync with Instapaper                                                     | —                            |
| Only in Lectern         | `cloud-disabled-symbolic`         | to be drawn     | GPL-3.0-or-later        | Panel row, footer; the editor's line on the sync, also when it says that the sketch, the image or the map stays in Lectern | "Only in Lectern: over the free Instapaper plan's 5 highlights a month"             | —                            |
| Not Found               | `dialog-warning-symbolic`         | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Panel, title of the last group                                                                                             | —                                                                                   | —                            |
| No Annotations Yet      | `highlighter-symbolic`            | to be drawn     | GPL-3.0-or-later        | Panel, status page                                                                                                         | —                                                                                   | —                            |
| No Matching Annotations | `edit-find-symbolic`              | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Panel, status page                                                                                                         | —                                                                                   | —                            |
| Undo                    | `edit-undo-symbolic`              | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Editor header                                                                                                              | Undo                                                                                | Ctrl+Z                       |
| Redo                    | `edit-redo-symbolic`              | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Editor header                                                                                                              | Redo                                                                                | Ctrl+Shift+Z                 |
| Note Menu               | `view-more-symbolic`              | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Editor header                                                                                                              | Note Menu                                                                           | —                            |
| Add Text                | `insert-text-symbolic`            | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Editor, bottom bar, labeled "Text"; the block's title                                                                      | Add Text                                                                            | Ctrl+Shift+T                 |
| Add Image               | `insert-image-symbolic`           | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Editor, bottom bar, labeled "Image"; the block's title                                                                     | Add Image                                                                           | Ctrl+Shift+P                 |
| Add Sketch              | `brush-symbolic`                  | Icon Library    | CC0-1.0                 | Editor, bottom bar, labeled "Sketch"; the block's title                                                                    | Add Sketch                                                                          | Ctrl+Shift+S                 |
| Add Mind Map            | `mind-map-symbolic`               | to be drawn     | GPL-3.0-or-later        | Editor, bottom bar, labeled "Mind Map"; the block's title                                                                  | Add Mind Map                                                                        | Ctrl+Shift+M                 |
| Move Up                 | `go-up-symbolic`                  | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Editor, title of each block                                                                                                | Move Up                                                                             | Alt+Up                       |
| Move Down               | `go-down-symbolic`                | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Editor, title of each block                                                                                                | Move Down                                                                           | Alt+Down                     |
| Delete Block            | `user-trash-symbolic`             | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Editor, title of each block                                                                                                | Delete Block                                                                        | —                            |
| Pen                     | `draw-symbolic`                   | Icon Library    | CC0-1.0                 | Sketch tools                                                                                                               | Pen                                                                                 | P                            |
| Eraser                  | `eraser-symbolic`                 | Icon Library    | CC0-1.0                 | Sketch tools                                                                                                               | Eraser                                                                              | E                            |
| Add Child               | `mind-map-add-child-symbolic`     | to be drawn     | GPL-3.0-or-later        | Mind map tools                                                                                                             | Add Child                                                                           | Tab                          |
| Add Sibling             | `mind-map-add-sibling-symbolic`   | to be drawn     | GPL-3.0-or-later        | Mind map tools                                                                                                             | Add Sibling                                                                         | Enter                        |
| Delete Node             | `list-remove-symbolic`            | Adwaita         | LGPL-3.0 / CC-BY-SA-3.0 | Mind map tools                                                                                                             | Delete Node                                                                         | Delete                       |

A note's marker shows the lines of `note-symbolic` without its frame: the colored
box of the marker is the frame, and a box inside a box reads worse at that size.

No icon: **Reattach Here** and Reattach… are labeled. The editor's inks and pen
widths are dots of color and size.

## Preferences

| Action or element                  | Icon                                                 | Source                    | License                 | Where                                                      | Tooltip and accessible name              | Shortcut |
| ---------------------------------- | ---------------------------------------------------- | ------------------------- | ----------------------- | ---------------------------------------------------------- | ---------------------------------------- | -------- |
| Page: Accounts                     | `avatar-default-symbolic`                            | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Page switcher; narrow: the bar at the bottom               | — (labeled)                              | —        |
| Page: Reading                      | `font-x-generic-symbolic`                            | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Page switcher; narrow: the bar at the bottom               | — (labeled)                              | —        |
| Page: General                      | `preferences-system-symbolic`                        | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Page switcher; narrow: the bar at the bottom               | — (labeled)                              | —        |
| Search                             | `edit-find-symbolic`                                 | Adwaita, by libadwaita    | LGPL-3.0 / CC-BY-SA-3.0 | Header of Preferences and of Keyboard Shortcuts            | Search                                   | Ctrl+F   |
| Get a Token; How to Set Up Docling | `adw-external-link-symbolic`                         | libadwaita                | LGPL-2.1                | End of the two rows that open the browser                  | — (labeled)                              | —        |
| Show Password, Hide Password       | `view-reveal-symbolic`, `view-conceal-symbolic`      | Adwaita, by libadwaita    | LGPL-3.0 / CC-BY-SA-3.0 | Personal Token and API Password, the `AdwPasswordEntryRow` | Show Password; Hide Password             | —        |
| The account                        | `adw-avatar-default-symbolic`                        | libadwaita, by its widget | LGPL-2.1                | Accounts, the `AdwAvatar` of a connected account           | —                                        | —        |
| The token stopped working          | `dialog-warning-symbolic`                            | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Accounts, the account's row                                | Needs a New Token                        | —        |
| The feed service                   | `application-rss+xml-symbolic`                       | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Feed Service, the connected service                        | —                                        | —        |
| A row that opens a page            | `go-next-symbolic`                                   | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Feed Service, Custom Fonts                                 | —                                        | —        |
| An editable row                    | `adw-entry-edit-symbolic`                            | libadwaita, by its widget | LGPL-2.1                | Every `AdwEntryRow` out of focus                           | —                                        | —        |
| Apply                              | `adw-entry-apply-symbolic`                           | libadwaita, by its widget | LGPL-2.1                | Search Address, Service Address                            | Apply, libadwaita's own name             | Enter    |
| Decrease and Increase              | `value-decrease-symbolic`, `value-increase-symbolic` | Adwaita, by GTK           | LGPL-3.0 / CC-BY-SA-3.0 | Every `AdwSpinRow`                                         | none: `AdwSpinRow` has no way to set one | —        |
| Remove a font                      | `user-trash-symbolic`                                | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Custom Fonts, each row                                     | the font's: "Remove Quire Serif"         | —        |
| Docling answers                    | `object-select-symbolic`                             | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Service Address                                            | Docling Is Running                       | —        |
| Docling does not answer            | `dialog-warning-symbolic`                            | Adwaita                   | LGPL-3.0 / CC-BY-SA-3.0 | Service Address                                            | No Docling Service at This Address       | —        |

The spinner while Lectern looks for Docling has a tooltip too, "Looking for
Docling…". The shortcuts dialog has no icon of its own besides Search and
Close. The Save popover is in [To Read](#to-read). `AdwPasswordEntryRow` can show
one icon the mockup does not draw, `caps-lock-symbolic`, with libadwaita's own
tooltip, "Caps Lock is on".

## Clashes

Where the first mockups used one drawing for two meanings, or two drawings for
one, and what was decided. The mockups and the tables follow it.

| #  | The clash                                                                      | Decided                                                                                                                                                                                                          |
| -- | ------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1  | The bookmark: To Read, Reading Now and Add Bookmark                            | The bookmark is To Read's, with Save to To Read. Reading Now is an open book seen from above (`catlog-symbolic`, the kit's own spelling); Add Bookmark, the bookmark with a plus.                                |
| 2  | The clock: Recent and Want to Read                                             | Recent keeps the clock; Want to Read is the clock with a plus.                                                                                                                                                   |
| 3  | The refresh arrow: Sync Now, Waiting to sync and the editor's line on the sync | The arrow is only the button that syncs. Waiting to sync is the two arrows. The editor's "Text syncs with Instapaper; the sketch stays in Lectern" has the crossed cloud, since what it announces is what stays. |
| 4  | The speech bubble: Toggle Annotations and the number of annotations            | The button is a pane at the right, the pair of Toggle Sidebar. The number has the note, as the markers do.                                                                                                       |
| 5  | The sliders: Manage Subscriptions…, Edit Subscription… and the General page    | The sliders are Manage's. Edit Subscription… is the pencil, as Edit Topic… and Edit Note. General is Adwaita's tools.                                                                                            |
| 6  | Removing a font: a cross or a trash can                                        | The trash can. The cross only closes, or takes a tag off.                                                                                                                                                        |
| 7  | A document's source: a folder, a page or a globe                               | The folder for a watched folder, the globe for the browser's bookmarks, everywhere.                                                                                                                              |
| 8  | The outlined star: Favorite when off, and the Favorites section                | The outline only says "not a favorite". The section has the filled star.                                                                                                                                         |
| 9  | The plus and the minus: adding, and increasing a value                         | Adding is `list-add-symbolic`, and taking away is its pair, `list-remove-symbolic`. Increase and Decrease are the two icons that `AdwSpinRow` draws, in Reading Settings too.                                    |
| 10 | The trash can, twice in a note: Delete Block and, right below it, Delete Node  | The trash can is the block's. Delete Node is the minus, after the two pluses of Add Child and Add Sibling.                                                                                                       |
| 11 | The warning, twice in one row: Could Not Import                                | The icon of the row is the warning; at its end, the number of links.                                                                                                                                             |

Two more pairs have names apart: **Sketch** is a brush and the **Pen** tool is the
nib, beside the eraser; **a web address** is a plain globe and **Search the Web**
is the globe with the pointer.

One icon in several places, since the meaning is one:

- **The check** is "done" or "the chosen one": Finished, Dismiss Item, No Items
  Left, All Caught Up, Docling Is Running, a set's current choice. With its new
  name Dismiss Item could take a cross, but the window's Close is in the same
  header.
- **The lens** searches the pane it is in: the list, the article, the panel, the
  dialog.
- **The warning** is something that needs the reader: a feed, a link, a token, a
  passage or Docling. It is a button in one place, Connect Instapaper Again.
- **The box** is the Archive, as a place, as an action and as a mark; **the tray** is
  Inbox, in the sidebar and on the button that takes an article back there.
- **The crossed cloud** is "Only in Lectern" for a folder, an article and an
  annotation alike.
- **The three dots** open the menu of what they sit on; **the folder** holds
  things; **the box with an arrow** leaves Lectern; **up and down** go one step.

## To be drawn

On the 16 px grid, in Adwaita's style: 2 px strokes with round ends, one color.
The mockups and the top of the sheet ([light](../screenshots/icons/icons-light.png),
[dark](../screenshots/icons/icons-dark.png)) have the six as proposed. The final
SVG files are made in the stage that first shows each one: `cloud-disabled-symbolic`
is done (TAR-062), with Adwaita's own gap, 1.4 px, where the mockup has 1.7.

| Icon                            | For                         | Until then                              | The drawing                                                                                                                                                                                      |
| ------------------------------- | --------------------------- | --------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `cloud-disabled-symbolic`       | Only in Lectern             | `computer-symbolic` (Adwaita)           | The Icon Library's `cloud-symbolic`, cut by a stroke from the top left corner to the bottom right one. The stroke has a 1 px gap beside it, as in Adwaita's `view-conceal-symbolic`.             |
| `topic-symbolic`                | A topic                     | `tag-symbolic` (Icon Library)           | A number sign: two upright strokes that lean a little to the right, crossed by two level ones. 12 px high, centered.                                                                             |
| `mind-map-symbolic`             | Mind Map, a block of a note | `cluster-symbolic` (Icon Library)       | A small filled node at the left; a line leaves it, parts in two and ends in two smaller nodes at the right. It grows sideways, as the maps do, and shares the node and the line of the next two. |
| `mind-map-add-child-symbolic`   | Add Child                   | `format-indent-more-symbolic` (Adwaita) | A small filled node at the top left; a line leaves its bottom edge, turns right and stops 1 px before a plus. It reads "one level further".                                                      |
| `mind-map-add-sibling-symbolic` | Add Sibling                 | `list-add-symbolic` (Adwaita)           | A filled node with a plus right below it; a line at their left, the parent's branch, leaves the node and stops 1 px before the plus. It reads "one more at this level".                          |
| `highlighter-symbolic`          | No Annotations Yet          | `note-symbolic` (Icon Library)          | A marker held at 45 degrees, its slanted tip down at the left. Under the tip, the short thick stroke it has just drawn.                                                                          |

The highlighter is the least needed: it shows in one empty state, and the note
can stay there for good.

## Contrast

An icon that carries a meaning needs 3:1 against what is behind it (WCAG 2.2,
1.4.11). Measured on the mockups, in the 165 states:

- **At full strength**, icons in the text color pass 5:1 everywhere, a note's
  marker on its color included, and 11:1 on the window's plain surfaces. The
  colored ones are lower and still pass: a feed's warning has 4.3:1 on the light
  sidebar, the green check of Finished 4.5:1, and the arrow on the blue Save
  button and the folder on a document's tile 3.8:1.
- **Dimmed to 55 %**, the lowest is 3.05:1, the feeds in the light tree; in the
  dark style, 3.9:1. There is no room left: no icon with a meaning goes below
  55 %.
- **Below 3:1**: the insensitive buttons and the faint icon of "Nothing open",
  which WCAG leaves out; a row while it is dragged; and, at 2.8:1, the pencil and
  the eye of libadwaita's entry rows, as the mockup copies them.
- **Not measured**: two icons that sit on a gradient, the check on the System
  background swatch and the person in the account's avatar.

Some Adwaita icons have a part drawn at 35 %, which leaves about 2:1 in the
light style:

- **`non-starred-symbolic`**, Adwaita's outlined star, is all at 35 %: 2.0:1 on a
  light header and 3.0:1 on a dark one. Favorite, when off, takes the Icon
  Library's `star-symbolic` instead, at full strength.
- **`network-offline-symbolic`** is mostly faded too, so it cannot stand in for
  the crossed cloud, which is always dimmed. `computer-symbolic` can.
- **`view-continuous`, `view-paged`, `view-dual`, `sidebar-show` and
  `web-browser`** have a faded detail, but the shape that tells them apart is at
  full strength, and the first three have a label.

With high contrast, the dimmed icons go to 90 %, with the rest of the dimmed
text.

## Right to left

GTK picks `<name>-symbolic-rtl` by itself when the widget's direction is right to
left.

- **Adwaita brings the mirrored version** of 11 icons of this list (12 with the
  substitute of Add Child): `sidebar-show`, `sidebar-show-right`, `go-previous`,
  `go-next`, `pan-end`, `edit-undo`, `edit-redo`, `edit-clear`,
  `view-list-bullet`, `view-paged` and `audio-volume-muted`. Nothing to do.
- **Lectern adds four mirrored files**, since neither source has them:
  `note-symbolic-rtl`, whose lines of text start at the left, and the three of the
  mind map, which in right-to-left text [grows to the left](annotations.md#the-note-editor).
- **The others do not mirror**, as in GNOME: tools held in the hand (pen, eraser,
  brush, pencil), circular arrows, clocks, checks, letters, the quotation marks
  and the arrow that leaves Lectern.
- **The article has its own direction.** The page-turn buttons follow the
  article, not the interface: each arrow points to its own margin, and what
  swaps is the action, the tooltip and the key ("Next Page", Left, in an Arabic
  article). Two things keep GTK from mirroring them by the interface: name the
  icon by the side, and set the direction of both buttons to left-to-right. A
  note's marker, on the page, takes the mirrored file from the article's
  direction.

## The sheet

[`design/mockups/icons.html`](../mockups/icons.html) shows the 80 icons with their
names and uses, the six new ones first, then by the area that shows each first:

```sh
design/mockups/screenshot.sh design/mockups/icons.html design/screenshots/icons \
  "icons-light 1400x1680 theme=light" \
  "icons-dark 1400x1680 theme=dark"
```

## Decided with the owner

The owner approved the recommendation on 2026-12-12 (DEC-061). The alternative stays
here as a record.

1. **Six icons drawn for Lectern.** Neither source has them. You can see them in
   the mockups and at the top of the sheet ([light](../screenshots/icons/icons-light.png),
   [dark](../screenshots/icons/icons-dark.png)), in place of their substitutes (see
   [To be drawn](#to-be-drawn)). *Recommendation:* ship these six drawings.
   *Alternative:* keep the substitutes for good. It costs nothing, but topics
   look like tags, the mind map like a network, and "Only in Lectern" says "on this
   computer".

Decided here, since the answer is the usual one:

- The two legacy Adwaita icons are used, with their twins in the gresource in
  case they go (rule 4).
- Books is a closed book: open books are Reading Now and the dictionary of Look
  Up.
- Dismiss Item keeps the check (see [Clashes](#clashes)).
- Zen Mode, Fullscreen and Reattach Here have no icon.

Decided in the other specs, and part of this list too: what Ctrl+F searches, Zen
Mode on Z, and Wikipedia without a button (questions 1 to 3 of
[reader.md](reader.md#decided-with-the-owner)); where Delete deletes an
annotation, and the number of annotations in the list row (questions 1 and 9 of
[annotations.md](annotations.md#decided-with-the-owner)); the name Dismiss
Item (question 3 of [discover.md](discover.md#decided-with-the-owner)).

## Bundling in the gresource

A Stage 3 task:

```text
/io/github/paivaricardo/Lectern/icons/scalable/actions/<name>-symbolic.svg
```

`main.rs` sets the resource base path to `/io/github/paivaricardo/Lectern/`,
and `GtkApplication` adds its `icons/` folder to the icon theme by itself, so
the code names a bundled icon exactly like a system one. The files go to
`data/resources/icons/scalable/actions/` and are listed in
`data/resources/resources.gresource.xml` with `preprocess="xml-stripblanks"`.

From the Icon Library at commit `53def9e`, all CC0-1.0:

| Icon                                                              | Used for                                             |
| ----------------------------------------------------------------- | ---------------------------------------------------- |
| `book-symbolic`                                                   | Books                                                |
| `box-symbolic`                                                    | Archive, an archived article                         |
| `brush-symbolic`                                                  | Sketch                                               |
| `catlog-symbolic`                                                 | Reading Now                                          |
| `clock-plus-symbolic`                                             | Want to Read                                         |
| `compass-symbolic`                                                | Discover                                             |
| `draw-symbolic`                                                   | Pen                                                  |
| `eraser-symbolic`                                                 | Eraser                                               |
| `globe-equator-symbolic`                                          | a web address, the browser's bookmarks, a catalog    |
| `inbox-symbolic`                                                  | Inbox, Move to Inbox                                 |
| `library-symbolic`                                                | Library                                              |
| `note-symbolic`                                                   | Add Note, a note's marker, the number of annotations |
| `quotation-symbolic`                                              | Copy Quote                                           |
| `sliders-symbolic`                                                | Manage Subscriptions…                                |
| `star-symbolic`                                                   | Favorite, off                                        |
| `tag-symbolic`                                                    | Edit Tags, a tag; a topic, until its icon is drawn   |
| `web-browser-symbolic`                                            | the twin of Adwaita's                                |
| `dictionary-symbolic`, saved as `accessories-dictionary-symbolic` | the twin of Adwaita's                                |

With the six to be drawn and the four mirrored files, 28 files in all. Only
what a stage shows goes in with it.

Notes for Stage 3:

- **Status pages.** libadwaita thins the icon of a status page
  (`-gtk-icon-weight: 134`, in its own CSS). Only icons in GTK's newer format
  follow it: the Icon Library's compass would be thin in "No Item Open" and
  Adwaita's bookmark thick in "No Article Open". One rule in the app's CSS gives
  all of them the full weight, as the mockups have:
  `statuspage .icon { -gtk-icon-weight: 400; }`.
- **Format.** The Icon Library's SVGs use GTK's newer symbolic format: the
  `gpa:` attributes, with strokes instead of filled shapes. GTK 4.24 draws them
  right. ImageMagick does not: use `rsvg-convert` to look at them.
- **REUSE.** The files keep their metadata, so they get an annotation in
  `REUSE.toml` with the CC0-1.0 license and their authors: Jakub Steiner for
  all but `quotation-symbolic`, by Wartybix. `LICENSES/CC0-1.0.txt` is already
  in place.
- **What is there today.** The eight icons that Stage 3 shows (TAR-062):
  `book`, `box`, `cloud-disabled`, `compass`, `globe-equator`, `inbox`, `star` and
  `tag`. The two inherited from Cauldron, the shoe box and its compass, are gone.
  `plans/TAR-062.md` says which stage brings each of the others.
- **A name that Adwaita has too** never shows the app's file: GTK asks the system's
  theme first, and says nothing. A test in `crates/lectern-gtk/src/icons.rs`
  compares where each name comes from. The two twins (rule 4) are on purpose, and
  need an exception there.
- **Tooltips in the code.** Today's ("Search articles", "Add bookmark", "Close
  search") follow neither this list nor header capitalization; Stage 3 replaces
  them, with pt_BR kept up to date.
