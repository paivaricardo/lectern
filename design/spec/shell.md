<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# The shell

The frame every Lectern screen lives in: three panes (sections, list,
reader), the selector of the four areas, the list row, the headers, the
empty states and how all of it folds into a narrow window. Status: approved
by the owner on 2026-12-12 (DEC-061).

- Mockup: [`design/mockups/shell.html`](../mockups/shell.html), opened
  straight from disk in any recent browser.
- Screenshots: [`design/screenshots/shell/`](../screenshots/shell/).
- Shared foundation: [`design/mockups/base.css`](../mockups/base.css) (the
  libadwaita look in CSS) and [`design/mockups/mockup.js`](../mockups/mockup.js).

## Visual principles

The look is GNOME's: libadwaita's colors, type and widgets, with Papers,
Foliate and Ptyxis as references and the HIG as a guide, not a prison
(DEC-006). Within that, five rules decide the rest.

1. **The page is the plain surface; the chrome is tinted.** The panes step
   from the sidebar, through the list, to the reading page, which uses the
   view color: the lightest surface in the light style, the darkest in the
   dark one. Each step to the left moves further from it, so the chrome
   recedes and the text keeps the plainest ground.
2. **The accent marks, it never decorates.** It appears where something
   needs the eye: reading progress, the source link of an article, the one
   suggested action of an empty state, keyboard focus. Selection in lists and
   sidebars is a neutral tint, as in libadwaita.
3. **libadwaita first.** Every piece is a stock widget, except the list
   row, the progress ring, the tag chip and the reading page. Those use the
   same tokens, so nothing looks imported.
4. **Titles carry the weight; numbers stay quiet.** Counts, times and dates
   are small, dimmed and tabular. Item titles are the only bold text in a
   list.
5. **Every icon explains itself.** Each icon-only button has a tooltip with
   its name and shortcut (see [Tooltips](#tooltips)).

The one place that spends boldness is the reading page: a serif face for the
text and, larger, for its title, lines of about 65 characters and generous
leading. Everything around it stays plain.

## Layout

```text
+-------------------+------------------------+------------------------------------+
| Discover To Read  | [=]   Inbox    (s)(+)(≡)| (a)(*)(t) Title  (s)(n)(ab)(⋮)(x)  |
| Documents Books   |      12 articles        |            8 min left              |
+-------------------+------------------------+------------------------------------+
| Inbox          12 | Field Notes  Author     |   Field Notes                      |
| Favorites       5 | Title of the article  ▢ |   Title of the Article             |
| Archive         5 | 12 min [tag] [tag] Today|   Standfirst in italics            |
| Folders         + |                         |   Author  Today  12 min read [tag] |
| Long Reads      3 | ...                     |   ------------------------------   |
| Tags              |                         |   Body text, 18 px serif, 65       |
| history         4 |                         |   characters, centered.            |
+-------------------+                         |                                    |
| Synced 2 min ago ⟳|                         |                                    |
+-------------------+------------------------+------------------------------------+
  sections 296 sp     list 0.35 of the rest      reader: the rest
                       (320-400 sp)
```

The widget tree. An `AdwMultiLayoutView` holds two layouts and moves the
same three children, the sections pane, the list and the reader, between
them; the narrow breakpoint picks the layout.

```text
AdwApplicationWindow
└── AdwToastOverlay
    └── AdwMultiLayoutView
        ├── layout "split" (wide, medium)
        │   └── AdwOverlaySplitView
        │       ├── sidebar: slot "sections"
        │       └── content: AdwNavigationSplitView          list | reader
        │           ├── sidebar: AdwNavigationPage           slot "list"
        │           └── content: AdwNavigationPage           slot "reader"
        ├── layout "pages" (narrow)
        │   └── AdwNavigationSplitView      outer, collapsed: (sections | list) | reader
        │       ├── sidebar: AdwNavigationPage
        │       │   └── AdwNavigationSplitView  inner, collapsed: sections | list
        │       │       ├── sidebar: AdwNavigationPage       slot "sections"
        │       │       └── content: AdwNavigationPage       slot "list"
        │       └── content: AdwNavigationPage               slot "reader"
        ├── child "sections": AdwToolbarView     the sections pane
        │   ├── top: AdwHeaderBar                title widget: AdwViewSwitcher
        │   ├── content: AdwViewStack            one sidebar per area
        │   ├── bottom: the area's status bar
        │   └── bottom: AdwViewSwitcherBar       the areas, narrow only
        ├── child "list": AdwToolbarView
        │   ├── top: AdwHeaderBar, GtkSearchBar, AdwBanner
        │   └── content: GtkListView (or AdwStatusPage when empty)
        └── child "reader": AdwToolbarView
            ├── top: AdwHeaderBar + GtkProgressBar (.osd)
            ├── content: the reader's WebView (or AdwStatusPage)
            └── bottom: the item actions (narrow only)
```

The "pages" layout uses the nesting libadwaita documents for three panes
in its adaptive layouts guide: one `AdwNavigationSplitView` in the sidebar
of another. The inner view holds sections and list, the outer view holds
that pair and the reader. Back from the reader pops the outer view; Back
from the list pops the inner one, where the list is the content page and
not the root. So the header bars' automatic Back, the swipe and Alt+Left
each stay inside one view.

Fallback, if this nesting fights the shared slots: share two children
instead, the sections pane and a list | reader split view, and let the
"pages" layout put the sections in the outer view's sidebar and that split
view in its content. The list is then the root of the inner view and gets
no automatic Back, so it carries an explicit Back, shown only when narrow,
that sets `show-content` to false on the outer view. The mockup draws that
button either way, so it behaves the same with both trees.

libadwaita colors the panes by itself, and the colors depend on the
layout: the nested sidebar colors hold only in the wide layout. See
[Pane colors by width](#pane-colors-by-width).

## Grid and spacing

GNOME spaces in steps of 6 px, and so does Lectern.

| Token          | Value  | Where                                                         |
| -------------- | ------ | ------------------------------------------------------------- |
| `--space-xxs`  | 3 px   | gaps inside the view switcher, row-gap inside a list row      |
| `--space-xs`   | 6 px   | between buttons in a header bar, row margins, chip gaps       |
| `--space-s`    | 12 px  | content margins, between an icon and its label, row padding   |
| `--space-m`    | 18 px  | space above a sidebar section header                          |
| `--space-l`    | 24 px  | reader side margins, compact status pages                     |
| `--space-xl`   | 36 px  | status pages                                                  |
| `--space-xxl`  | 48 px  | reserved for the reader's top margin in roomy layouts         |

Fixed measures of the shell:

| Element                  | Measure                                                   |
| ------------------------ | --------------------------------------------------------- |
| Header bar               | 47 px tall, padding 6 / 7 px, 6 px between buttons         |
| Bottom bar               | 46 px tall                                                 |
| Sections pane            | 296 sp (fits the four labeled areas), or what they ask     |
| List pane                | 0.35 of its split view, 320 to 400 sp (see below)          |
| Sidebar row              | 36 px minimum, 6 px side margins, 14 px padding            |
| Sidebar row, page mode   | 50 px, in boxed lists with 12 px margins and 24 px gaps    |
| Window buttons           | 24 px circles in 34 px slots, 3 px apart                   |
| List row                 | about 100 to 112 px; 6 px side margins, 10 / 12 px padding |
| Thumbnail                | 64 x 64 px, radius 9; book covers 48 x 72 px, radius 4     |
| Reader column            | 65 characters: 555 px at the default 18 px, centered       |
| Radii                    | 6 (inner), 9 (controls, rows), 12 (cards), 15 (popovers)   |

The list's width is the inner split view's `sidebar-width-fraction`, which
is a fraction of that split view's own width: the window minus the 296 sp
sections pane when that pane is shown, the whole window when it is hidden or
an overlay. At 1400 sp that gives 386 sp; at 1024 sp, 358 sp; the minimum
and maximum hold it between 320 and 400 sp.

## Typography

The interface uses **Adwaita Sans** (GNOME's default since GNOME 48, derived
from Inter) at 11 pt, and **Adwaita Mono** for code; both follow the user's
font settings. The scale is libadwaita's own, by style class:

| Class              | Size  | Weight | Used in the shell for                               |
| ------------------ | ----- | ------ | --------------------------------------------------- |
| `.title-1`         | 181 % | 800    | status page titles                                  |
| `.title-2`         | 136 % | 800    | compact status pages (the list pane)                |
| `.heading`         | 100 % | 700    | header bar titles, popover headings                 |
| (row title)        | 100 % | 600    | list row titles: lighter than `.heading`, so a long list stays calm |
| `.body`            | 100 % | 400    | sidebar rows, menus, status page descriptions       |
| `.caption-heading` | 82 %  | 700    | sidebar section headers, list day headers, source names |
| `.caption`         | 82 %  | 400    | counts, authors, times, dates, chips, header subtitles |
| `.numeric`         | —     | —      | every count, time and date (tabular figures)        |

The reading page has its own type, owned by [the reader](reader.md#typography):
Literata by default, for the text and its title, 18 px at 1.6 line height, with
the UI face for the source line, the byline and the captions.

Capitalization follows the HIG: header capitalization for titles, buttons,
menu items and tooltips ("Toggle Sidebar"); sentence capitalization for
descriptions, subtitles and toasts ("Article archived"). Apostrophes, quotes and
the ellipsis are the typographic ones in the interface; these specs quote them
plain, except the ellipsis.

**The ellipsis.** An action that asks for something more before it is done ends
in an ellipsis, in its menu item, its button, its tooltip and the shortcuts
dialog alike: "Save an Article…", "New Folder…", "Export Annotations…". These
do not:

- what opens a place to look at or adjust, with nothing to confirm:
  Preferences, Keyboard Shortcuts, About Lectern, Reading Settings, Edit Tags;
- what acts at once and can be undone: Archive, Delete, Mute Site;
- the heading of what an action opens: the popover says "Save an Article".

## Color

Lectern defines no palette of its own: it uses libadwaita's named colors,
light and dark, and follows the system style and accent. `base.css` holds
them as CSS custom properties with libadwaita's names, read from the
stylesheet of libadwaita 1.10 in the GNOME 51 runtime.

| Surface               | Named color                      | Light     | Dark      |
| --------------------- | -------------------------------- | --------- | --------- |
| Sections pane (wide)  | `--sidebar-bg-color`             | `#ebebed` | `#2e2e32` |
| List pane (wide)      | `--secondary-sidebar-bg-color`   | `#f3f3f5` | `#28282c` |
| Collapsed panes       | `--window-bg-color`              | `#fafafb` | `#222226` |
| Reader (System)       | `--view-bg-color`                | `#ffffff` | `#1d1d20` |
| Popovers              | `--popover-bg-color`             | `#ffffff` | `#36363a` |
| Text                  | `--window-fg-color`              | 80 % black | white    |

### Pane colors by width

| Pane     | Wide (above 1180 sp) | Medium (up to 1180 sp) | Narrow (up to 860 sp) |
| -------- | -------------------- | ---------------------- | --------------------- |
| Sections | sidebar              | window (the overlay)   | window                |
| List     | secondary sidebar    | sidebar                | window                |
| Reader   | view                 | view                   | view                  |

All of it is libadwaita's default; Lectern adds no CSS for pane colors.

- **Wide**: the sections are the outer split view's `.sidebar-pane`; the
  list is a `.sidebar-pane` inside a `.content-pane`, which libadwaita
  paints in the secondary sidebar color.
- **Medium**: a collapsed `AdwOverlaySplitView` puts its sidebar in
  `.overlay-pane`, which takes the window color. The list's `.sidebar-pane`
  no longer sits under a `.content-pane`, so it takes the primary sidebar
  color.
- **Narrow**: collapsed `AdwNavigationSplitView`s put their pages straight
  into a `navigation-view`, with no `.sidebar-pane` or `.content-pane`, so
  the sections and list pages show the window color. Boxed lists on the
  window color are how `AdwSidebar`'s page mode is meant to look.
- **Reader**: the reader paints its own background, the view color with the
  System reading background, at every width.

- **Accent** (`--accent-bg-color`, the system accent, blue by default) for
  suggested buttons and the active toggle; `--accent-color`, its text-safe
  form, for links, the source line and progress.
- **Selection** is a 10 % tint of the text color, never the accent.
- **State colors**: `--success-color` for "Finished", `--warning-color` for
  a feed or an account that needs attention, `--destructive-color` for Delete.
- **Favicons**: the site's own icon; when a site has none, a tile with its
  initial on one of the GNOME accent colors, picked from the name.
- **Tags** are neutral chips. Instapaper tags have no colors, and color
  would compete with the thumbnails.
- **Reading backgrounds** (System, Light, Sepia, Dark, Black) change only the
  reader pane; the reader spec fixes their values.

## Widgets

| Element                  | Widget                                    | Notes |
| ------------------------ | ----------------------------------------- | ----- |
| Window                   | `AdwApplicationWindow`                    | Default size 1400 x 900; remembers its size in GSettings. |
| Layouts                  | `AdwMultiLayoutView`                      | Layouts "split" and "pages", switched by the narrow breakpoint; the sections pane, the list and the reader move between them. |
| Outer split              | `AdwOverlaySplitView` ("split")           | `min-sidebar-width` and `max-sidebar-width` 296; `show-sidebar` bound to the sidebar button. |
| Inner split              | `AdwNavigationSplitView` ("split")        | List and reader. `sidebar-width-fraction` 0.35, `min-sidebar-width` 320, `max-sidebar-width` 400, in sp. |
| Pages                    | two `AdwNavigationSplitView`s ("pages")   | Both always collapsed: the outer one holds the inner one (sections, then list) as its sidebar and the reader as its content. See [Layout](#layout). |
| Pane frames              | `AdwToolbarView`                          | Flat top bars; the shade line shows only when the content scrolls. |
| Header bars              | `AdwHeaderBar` with `AdwWindowTitle`      | Title and subtitle per pane, see [Headers](#headers). |
| Area selector            | `AdwViewSwitcher`, narrow policy          | Title widget of the sections header; switches an `AdwViewStack` of the four areas' sidebars. When narrow, an `AdwViewSwitcherBar` at the bottom of the sections page takes its place. |
| Sections                 | `AdwSidebar` (libadwaita 1.10)            | To Read, My Documents and Books. Flat sections with titles; an item's icon, then its count in the item's suffix, with the crossed cloud of a folder that is [only in Lectern](#folders); the "+" in the section's suffix. `mode=page` when narrow: boxed lists, an arrow on each row. |
| Discover's sections      | `GtkListView` + `GtkTreeListModel`        | AdwSidebar has no nested items, so Discover's tree is a list view with a `GtkTreeExpander` per row, styled `.navigation-sidebar`, with the same row metrics; section titles from its header factory. See [the note](#discover-my-documents-and-books-sketches). |
| A folder's menu          | `GtkPopoverMenu`, from `AdwSidebar`'s `menu-model` | Secondary click, long press or the Menu key. See [Folders](#folders). |
| Dragging into a folder   | `GtkDragSource` on the list row; `adw_sidebar_setup_drop_target()` | See [Folders](#folders). |
| Area status              | a bottom bar in the sections pane         | A two-line label and, when it applies, a button: Sync Now, or what solves a problem. See [the states](#the-area-status). |
| List                     | `GtkListView` (relm4 `TypedListView`)     | Style class `.navigation-sidebar`, which gives the rows their 9 px radius and 6 px margins and the neutral selection tint. Custom row widget (see [The list row](#the-list-row)); `GtkListHeader` for Discover's days: even empty, a header takes 24 px (18 above, 6 below), so the spacing goes to its child, as [Discover](discover.md#layout) explains. |
| Search                   | `GtkSearchBar` + `GtkSearchEntry`         | Under the list's header, over the core's FTS5. The placeholder says what it covers: see [the search](#the-search). |
| Offline and sync state   | `AdwBanner`                               | Under the list's header, for lasting states only. |
| Empty states             | `AdwStatusPage`                           | `.compact` in the list; a quiet style in the reader. |
| Feedback                 | `AdwToastOverlay` + `AdwToast`            | With "Undo" instead of a confirmation dialog. See [Toasts](#toasts). |
| Main Menu                | `GtkMenuButton` + `GtkPopoverMenu`        | With the style switcher at the top, as Text Editor and Ptyxis do. See [Menus](#menus). |
| More Actions             | `GtkMenuButton` + `GtkPopoverMenu`        | The menu of the open item; destructive items last. See [Menus](#menus). |
| Save an Article…         | `GtkMenuButton` + `GtkPopover`            | An entry and an `AdwSplitButton`: Save, and "Save Only in Lectern" in its menu. With nowhere else to save to, a plain Save. The states are in [preferences.md](preferences.md#the-save-popover). |
| Reading Settings         | `GtkMenuButton` + `GtkPopover`            | Backgrounds, text size, `AdwToggleGroup` for Scrolled, Paged and Two Columns; the rest in [the reader](reader.md#reading-settings). |
| Tags                     | `GtkPopover` with a `GtkFlowBox` of chips | Plus a `GtkEntry` with completion. |
| Reading progress         | `GtkProgressBar` with `.osd`              | The 2 px line under the reader's header bar. |
| Window buttons           | `GtkWindowControls` in `AdwHeaderBar`     | Follow the system's decoration layout: Close alone on GNOME; Minimize, Maximize and Close on Ubuntu. |
| Layout changes           | `AdwBreakpoint` (two)                     | See [Breakpoints](#breakpoints). |
| Keyboard Shortcuts       | `AdwShortcutsDialog`                      | Lists every shortcut of the app; [preferences.md](preferences.md#keyboard-shortcuts) has the table. |

### Toasts

One rule for the whole app, as Discover found it ([its
toasts](discover.md#toasts)):

- **One at a time.** `AdwToastOverlay` queues toasts instead of replacing them,
  so Lectern dismisses the one on screen before it adds the next.
- **Plain text.** `AdwToast` reads its title as Pango markup by default, and
  titles hold the names of articles, folders and sites: every toast is created
  with `use-markup` false.

## The area selector

Four areas, always visible at the top of the sections pane, as an
`AdwViewSwitcher` with icons over labels: Discover, To Read, Documents
(titled "My Documents" elsewhere) and Books, with Ctrl+1 to Ctrl+4. The
switcher's buttons are equal in width, which is what sets the pane to
296 sp: "Documents" in 11 px bold needs 62 px. A longer name is never cut: the
pane grows to it (321 sp in Portuguese, for "Documentos"). In a narrow window the
switcher moves to a bottom bar of the sections page (`AdwViewSwitcherBar`),
and the header shows the area's name; the header would not hold the switcher
and Ubuntu's three window buttons in 400 sp.

Choosing an area changes the sidebar below it, the list and the reader; each
area keeps its own selected section and item, so switching back returns to
where the reader was.

### To Read

| Group   | Rows                                    | List shows                                     |
| ------- | --------------------------------------- | ---------------------------------------------- |
| (none)  | Inbox, Favorites, Archive               | not archived and in no folder; liked; archived |
| Folders | one row per folder; "+" adds one        | the folder's articles                          |
| Tags    | the five most used; "Show All Tags (N)" | the articles with that tag                     |

Counts show only when they are not zero. The tag on screen stays in the list, also
when it is not one of the five, or when its last article has just lost it.

#### One place at a time

An article is in one place at a time, as on Instapaper (DEC-060): Inbox, one
folder, or the Archive. Favorites and tags do not depend on it.

| Action                                    | Where the article goes             | Toast                       |
| ----------------------------------------- | ---------------------------------- | --------------------------- |
| Archive (A)                               | the Archive, out of its folder too | Article archived            |
| Move to Inbox (A), on an archived article | Inbox                              | Article moved to Inbox      |
| Move to Folder…, or a drag onto a folder  | the folder, out of wherever it was | Article moved to Long Reads |
| Inbox, in Move to Folder…                 | Inbox                              | Article moved to Inbox      |

- **The button.** On an archived article, Archive becomes Move to Inbox: its icon
  is Inbox's, and the tooltip and A follow it.
- **The row** leaves the list of the place the article left, and the next article is
  selected. In Favorites, in a tag and in the results of [a search of the whole
  library](#the-search) the row stays, and so does the selection. There, an
  archived article has the Archive's icon among the marks at the end of its row,
  with the tooltip "Archived".
- **Undo** puts the article back where it was, and goes back to the section and the
  search where the action happened, with the same article open. Delete does the
  same.

#### The search

Search (Ctrl+F) opens a bar under the list's header.

- **From Inbox it covers the whole library**, folders and Archive included
  (question 4). A result that is not in Inbox says where it is, at the end of its
  row: the folder's icon and "Long Reads", or the Archive's icon and "Archive". Such
  a row shows one tag instead of two.
- **From any other section it covers that section alone**: Favorites, the Archive, a
  folder, a tag. My Documents and Books need no exception, since their first
  section already holds everything.
- **The placeholder** says which: "Search To Read" from Inbox, "Search Favorites",
  "Search Long Reads".
- **Ctrl+F with the search open** takes the keyboard to the entry, with the text
  selected, when it is elsewhere (the article, the results); with the keyboard in
  the entry it closes the search. The Search button opens and closes it wherever
  the keyboard is.
- **Closing it** (Esc, or Search again) gives the section back with its scroll, and
  the article that is open stays open, as in Discover. The section marks it if it
  is one of its rows; if it is not, no row is marked, and the keyboard goes on from
  the row that was chosen before.

#### The area status

The bottom bar of the sections says how To Read and Instapaper stand. What each
state does is in [preferences.md](preferences.md#accounts).

| State                         | The two lines                                              | Button   |
| ----------------------------- | ---------------------------------------------------------- | -------- |
| In sync                       | Synced with Instapaper · 2 minutes ago                     | Sync Now |
| Syncing                       | Syncing with Instapaper… · Last synced 30 minutes ago      | a spinner in its place |
| Offline                       | the two lines it had: Synced with Instapaper · 2 minutes ago | Sync Now, insensitive |
| The token stopped working     | Instapaper needs a new token · 5 changes wait to be sent   | Connect Instapaper Again, a warning sign in the warning color |
| Connected, with the sync off  | Not syncing with Instapaper · To Read stays in Lectern     | none     |
| No account                    | Not connected to Instapaper · To Read stays in Lectern     | none     |

- **Connect Instapaper Again** opens Preferences at Accounts, where the group
  asks for the new token. This is the only notice: no banner and no dialog, since
  reading goes on and nothing is lost.
- **Sync Now** (Ctrl+R) is one action with one name in every area: Instapaper, the
  feed service and the subscriptions, all at once. The status bar shows it
  working; a toast would say the same twice. Offline it is insensitive in every
  area and in Main Menu, and Ctrl+R does nothing; the banner over the list says
  why.

#### Folders

Instapaper's API has no way to rename a folder, and an article on Instapaper goes
only into a folder that is there too (DEC-052). With an account connected, a
folder is therefore one of two kinds, and the folder that is only in Lectern
carries the crossed cloud the annotations use, with "Only in Lectern" as its
tooltip. An article that is only in Lectern carries it too, beside its date.
Without an account everything is local, and nothing is marked.

|                           | On Instapaper                            | Only in Lectern |
| ------------------------- | ---------------------------------------- | --------------- |
| Its menu                  | Delete Folder                            | Rename Folder…, Delete Folder |
| Takes                     | any article                              | only articles that are only in Lectern |

- **The menu** starts with a title, "On Instapaper" or "Only in Lectern", which
  explains why one has Rename Folder… and the other does not. Rename Folder… is
  absent, not insensitive: nothing the reader does could turn it on.
  `AdwSidebar` has one `menu-model` for its items and tells which one opened it
  in `setup-menu`: the title and the entry come from there.
- **Move to Folder…**, in More Actions, lists Inbox and the folders that can
  take the article, and checks the one it is in; on an archived article, none.
  When some are left out, a line below says why: "This article is on Instapaper,
  so it goes only into the folders there."
- **Dragging** an article dims the folders that cannot take it and outlines the one
  under the pointer. The others refuse the drop: `drop-enter` returns no action,
  and the pointer says so.
- **Without a folder**, the section keeps its title and has one row, New Folder…
  with the "+" icon, which is never the selected one. The first folder takes its
  place, and the "+" goes back beside the title. Ctrl+Shift+N makes a folder from
  anywhere in To Read, since Tab does not reach that "+".
- **Delete Folder** acts at once, with Undo. The folder's articles go back to
  Inbox, as on Instapaper.

#### What is there offline

When it syncs, Lectern downloads the text and the images of everything that is
not archived, in a folder or out of one, and of the Favorites even when they are
archived (DEC-055). The rest of the Archive is downloaded when it is opened, and
archiving an article that is already here does not delete its text. The text goes
with its article, when that is deleted or another account takes this one's place;
Save to My Documents keeps a copy for good (DEC-054).

An archived article that was never opened here says "Not downloaded" in its row,
where the others have the reading time, which Lectern does not know yet. Opening
it shows a spinner and "Downloading the article…" in the reader; without a
connection, "Not Downloaded Yet" (see [Empty states](#empty-states)).

### Discover, My Documents and Books (sketches)

Their own specs will settle the details; the shell fixes the widget of
each sidebar and the row anatomy of the list. My Documents and Books use
`AdwSidebar`, as To Read does; Discover needs a tree.

- **Discover**: All Items; Groups as a tree (group, site, feed) with site
  icons and counts, a warning instead of the count when a feed fails;
  Topics. The list is divided by day, with a summary under each title and
  "+N sites" for the same story from several sites.
- **My Documents**: All Documents, Recent; Watched Folders; Bookmarks
  (imported from the browser); "Could Not Import", whose icon is the warning, with
  the number of links.
- **Books**: Library, Reading Now, Want to Read, Finished; Collections;
  Catalogs (OPDS). Rows show the cover.

**Discover's tree.** `AdwSidebar` cannot hold Discover's groups: its sections are
flat, and its items have no children and no expanded state (checked in
`Adw-1.gir` of the GNOME 51 SDK). [The Discover spec](discover.md#layout) settles
it:

- The sections are a `GtkListView` with the `.navigation-sidebar` style class, over
  a `GtkFlattenListModel` of three `GtkTreeListModel`s: All Items, the groups
  and the topics. The flatten model makes each one a section, and the header
  factory gives the titles ("Groups", with Manage Subscriptions…, and "Topics",
  with New Topic…).
- Each row is a `GtkTreeExpander`, also where nothing opens, so the labels line
  up. `base.css` draws it as `.tree-list`: the sidebar's 36 px rows, and 20 px of
  indent for each level.
- `GtkTreeExpander` does not bind plain Left and Right, so Lectern adds them: Right
  opens a row or goes to its first child, Left closes it or goes to its parent.
- The tree has no page mode. On the narrow sections page it stays a tree, with
  50 px rows, while the other areas show boxed lists.

## The list row

```text
[F] Field Notes  Ines Carvalho                       +--------+
The Small Web Is Having a Moment, up to two lines    | 64 px  |
and then an ellipsis                                 | thumb  |
(o) 5 min left   [web] [culture] +1            * Today  +--------+
```

- **Meta line** (caption): the site's icon, the source in bold, the author
  dimmed. The author ellipsizes first.
- **Title**: weight 600, two lines at most.
- **Summary** (Discover and documents only): two caption lines, at full strength.
  Dimmed, as they were in the first drawing, they measure about 3.1:1 in the
  light style at this size, and the summary is what one reads to choose. Side by
  side, the weight of the title is enough to keep the order, and the meta line
  and the footer stay dimmed around it.
- **Footer** (caption, tabular):
  - unread: the reading time, dimmed ("12 min");
  - started: a 16 px progress ring and the time left ("5 min left");
  - finished: a check and "Finished" in the success color;
  - never downloaded: "Not downloaded", dimmed (see [What is there
    offline](#what-is-there-offline));
  - books show a percentage, or "Not started";
  - then up to two tag chips and "+N", then, at the end, a star if the item
    is a favorite and the date (time of day in Discover, the chapter in
    Books); before them, the Archive's icon of [an archived
    article](#one-place-at-a-time), or the name of its place in [a
    search](#the-search), and the crossed cloud of an article that is [only in
    Lectern](#folders).
  - The row also counts the annotations, when there are any: question 9 of
    [annotations.md](annotations.md#decided-with-the-owner). The
    annotations mockup draws the count after the chips; this one leaves it out.
- **Thumbnail**: 64 px square on the right, top-aligned. Titles keep one left
  edge whether or not an item has an image; an item without one simply has
  a wider text column. Documents show their kind (PDF, MD, HTML); books
  their cover, 48 x 72 px.
- **States**: hover 7 % tint, selected 10 % (the `.navigation-sidebar`
  tint), no separators between rows (the rows are tall enough to read as
  units). In the narrow layout the row shows no selection, because the
  reader is a page and not a neighbor.

## Headers

| Pane     | Start                                   | Title and subtitle                                 | End |
| -------- | --------------------------------------- | -------------------------------------------------- | --- |
| Sections | —                                       | the area switcher; when narrow, the area's name    | window buttons when narrow |
| List     | Toggle Sidebar; Back when narrow        | the section ("Inbox"), the count ("12 articles"); "Search Results" while searching | Search, Save an Article… (To Read only), Main Menu; window buttons when narrow |
| Reader   | Back (narrow); the item's actions       | the item's title, then the time left (or the source, or the author) | Find in Article, Toggle Annotations, Reading Settings, More Actions, window buttons |

- The item's actions depend on the area: To Read has Archive ([Move to
  Inbox](#one-place-at-a-time) on an archived article), Favorite and Edit Tags;
  Discover has Save to To Read and Dismiss Item; My Documents has Favorite and
  Edit Tags; Books has Contents and Add Bookmark.
- Discover's preview is not the full reader: its header ends in Open in Browser and
  More Actions ([Discover](discover.md#the-preview)).
- When narrow, Find in Article and Toggle Annotations join the item's actions in the
  bottom bar.
- With nothing open, the reader's title says "Lectern", as it has since TAR-035,
  and its item buttons are hidden, not just insensitive.
- The window buttons sit in whichever header is at the top right, and their
  set follows the system's decoration layout: GNOME shows Close alone,
  Ubuntu shows Minimize, Maximize and Close. With all three at 400 sp, the
  list and reader headers still fit; their titles ellipsize first (see
  `shell-narrow-buttons-*.png`). A layout with the buttons at the start
  would put them in the sections header beside the area switcher, which
  then needs about 108 sp more; the mockup does not cover that case.

## Menus

**Main Menu** (F10) opens with the three styles, and has the same items in every
area, with Discover's own in their groups:

| Group    | Everywhere                                                          | In Discover, also |
| -------- | ------------------------------------------------------------------- | ----------------- |
| The list | —                                                                   | Group by Site, Dismiss Seen Items `Shift+X` |
| Content  | Sync Now `Ctrl+R`                                                   | Manage Subscriptions…, Import OPML…, Export OPML… |
| Lectern  | Preferences `Ctrl+,`, Keyboard Shortcuts `Ctrl+?`, About Lectern    | — |

**More Actions** (F10 in fullscreen) belongs to the open item. A dash divides its
groups:

| Area         | Items |
| ------------ | ----- |
| To Read      | Open in Browser `Ctrl+O`, Copy Link `Ctrl+L` — Move to Folder…, Export Annotations… — Delete `Delete` |
| Discover     | Open in Browser `Ctrl+O`, Copy Link `Ctrl+L` — Mute Site, Edit Subscription… |
| My Documents | a sketch: Open Original File `Ctrl+O`, Show in Folder — Send to Instapaper, Reconvert with Docling, Export Annotations… |
| Books        | a sketch: Book Details, Export Annotations… — Remove from Library |

- What has a button in the header is not repeated here, except Open in Browser in
  Discover, whose menu starts like To Read's.
- Save to My Documents (DEC-054) joins To Read's second group in the stage that
  builds it.
- A folder's menu is in [Folders](#folders).

## To Read's keys

| Shortcut                | Action |
| ----------------------- | ------ |
| J, K                    | Next and previous article |
| Up, Down, Home, End     | In the list: the previous, next, first and last article |
| Enter                   | In the list: opens the article (narrow), or moves the focus to it (wide) |
| A                       | Archive; on an archived article, Move to Inbox |
| L                       | Favorite, on and off |
| T                       | Edit Tags |
| R                       | Reading Settings |
| Delete                  | Delete, with Undo |
| Ctrl+Z                  | Undo the last action, then the ones before it (question 3) |
| Ctrl+O, Ctrl+L          | Open in Browser, Copy Link |
| Ctrl+F                  | In the list: Search (what it does in the article is question 1 of [reader.md](reader.md#decided-with-the-owner)) |
| Ctrl+N                  | Save an Article… |
| Ctrl+Shift+N            | New Folder… |
| Ctrl+R                  | Sync Now |
| F9, F10, Alt+Left       | Toggle Sidebar, Main Menu, Back |
| Ctrl+1 to Ctrl+4        | The four areas |
| Menu, Shift+F10         | The menu of the folder in focus |

- The single letters work while the focus is in the list or in the sections, never
  in an entry or an open popover. In the article they are [the
  reader's](reader.md#keyboard-shortcuts), which has the same ones and more.
- Delete works in the list and in the article, and not in the sections, where it would
  read as Delete Folder.
- The table of the whole app is in
  [preferences.md](preferences.md#keyboard-shortcuts).

## Empty states

Every empty state says what to do next. In the list they use the compact
status page (a 96 px icon and a title-2 title, as libadwaita's
`statuspage.compact`); the reader's empty state is quiet (a faint icon,
dimmed text, no actions), so it never competes with the list.

"Nothing to Read Yet" is for a library without a single article. An Inbox that was
read to the end is a small victory, and has the check of what is done, as
Discover's No Items Left.

| Situation                 | Icon      | Title                    | Description and actions |
| ------------------------- | --------- | ------------------------ | ----------------------- |
| First run, To Read        | bookmark  | Nothing to Read Yet      | "Save articles from the web to read them here, even offline." Save an Article… (suggested), Connect Instapaper… |
| First run, Discover       | feed      | No Subscriptions Yet     | "Paste the address of a site you like, and Lectern finds its feed." Add a Subscription…, Import OPML… |
| First run, My Documents   | document  | No Documents Yet         | Watch a Folder…, Import Bookmarks… |
| First run, Books          | book      | Your Library Is Empty    | Add Books…, Browse Catalogs |
| Inbox, read to the end    | check     | All Caught Up            | "Every article in Inbox has been read or put away. The next one you save appears here." |
| Empty Favorites           | star      | No Favorites Yet         | "Mark an article with the star, or press L, and it appears here, wherever it is kept." |
| Empty Archive             | box       | The Archive Is Empty     | "Archive an article when you are done with it, and it is kept here, out of the way." |
| Empty folder              | folder    | Someday Is Empty         | "Move articles here from their menu, or drag them onto the folder." When the folder is [only in Lectern](#folders): "It is only in Lectern, so articles on Instapaper cannot go in." |
| A tag without articles    | tag       | No Articles Tagged “design” | "Add the tag to an article with Edit Tags, or press T, and the article appears here." |
| No search results         | search    | No Results Found         | From Inbox: "Try a different search." From another section of To Read: "Try a different search, or look in all of To Read from Inbox." |
| Nothing open (reader)     | the area  | No Article Open          | "Choose an article from the list to start reading." (no description when the list is empty too) |
| Not downloaded, offline (reader) | download | Not Downloaded Yet  | "Lectern downloads an archived article when you open it. Open this one again when you are back online." |

## Breakpoints

Widths are in sp (1 sp = 1 px at the default text size), so the layout also
adapts when the user enlarges text.

| Width          | Layout                                                                                     |
| -------------- | ------------------------------------------------------------------------------------------ |
| above 1180 sp  | Three panes. Toggle Sidebar (F9) hides the sections pane for more reading room.             |
| up to 1180 sp  | `AdwOverlaySplitView` collapses: the sections pane becomes an overlay over the list, opened with Toggle Sidebar, closed by a click or Enter on a section, by Esc or by a click on the dimmed content. The arrows choose a section and leave it open. The list and the reader stay side by side. |
| up to 860 sp   | The plan's pages: sections, then list, then article. The "pages" layout nests the sections and list split view in the sidebar of the outer view, whose content is the reader; each page has Back (and the swipe gesture) to the one before. One exception: in the reader's paged layouts a swipe turns the page, so `can-pop` is off there and the reader brings its own Back button and Alt+Left ([the reader](reader.md#layouts)). The sections page shows each area's `AdwSidebar` in `mode=page` and the area switcher in a bottom bar. The window opens on the list of the last section used. The reader's item actions move to a bottom bar, within thumb reach. |

`AdwBreakpoint` setters, in order:

```text
max-width: 1180sp  →  split.collapsed = true
max-width: 860sp   →  layouts.layout-name = "pages"
                      sidebar.mode = page (each area's AdwSidebar)
                      sections header title-widget = none,
                      area switcher bar revealed
                      reader header actions hidden, reader bottom bar revealed
```

Both split views of the "pages" layout are collapsed in its definition,
not by setters.

**Note for Stages 3 and 4.** Each time the window crosses 860 sp, the
`AdwMultiLayoutView` moves its children into the other layout, so the
reader's WebView gets a new parent. The implementation must keep the
reader's scroll position across the move, by the reader's own position in
the text rather than in pixels, since the column reflows to the new width.
It must also avoid a flash: no blank or white frame while the view settles
in its new parent, in either style.

The mockup draws the same breakpoints in CSS; resize the browser window to
see them.

## Tooltips

The owner asked for this explicitly, and it is a rule for every screen:

- **Every icon-only button has a tooltip.** Buttons with a visible label may
  have one when it adds the shortcut (the area switcher does).
- **Format**: the button's name in header capitalization, then its shortcut,
  dimmed: "Search Ctrl+F". In GTK, `tooltip-markup` with the shortcut in a
  `<span alpha="60%">`; the name alone is also the button's accessible label.
- **Same words everywhere**: the tooltip, the accessible label, the menu item
  and the shortcuts dialog name an action the same way.
- In the mockups, a button carries `title="Name (Shortcut)"` and
  `aria-label="Name"`; `mockup.js` draws the tooltip like GTK's.

## Accessibility

- Contrast comes from libadwaita's colors; dimmed text uses its dim opacity
  (55 %, 90 % with high contrast).
- Keyboard: every control is reachable; the focus ring is libadwaita's
  (2 px of the accent at half strength). The keys are in [To Read's
  keys](#to-reads-keys).
- Motion: the overlay and the pages slide; with reduced motion they switch
  at once.

## Decided with the owner

The owner approved the recommendation of each one on 2026-12-12 (DEC-061), and the
mockup follows it. The alternatives stay here as a record.

1. **"Inbox", the name of To Read's main list.** It holds what you saved and have
   not archived or put in a folder. *Recommendation*: Inbox, which says that things
   arrive there and leave. *Alternatives*: "Unread", Instapaper's own name for it
   in its API, though an article read halfway stays in it; or "Reading List".
2. **The title of the article, twice.** With an article open, its title is small in
   the bar at the top and large on the page. *Recommendation*: keep both, so that
   the bar says what you are reading when the page has scrolled, and never changes
   while you read. *Alternative*: the bar shows it only after the large one has
   scrolled away, which is calmer at the start of an article.
3. **Ctrl+Z to undo in To Read.** Archiving, moving or deleting an article shows a
   message with an Undo button for five seconds. *Recommendation*: Ctrl+Z undoes
   too, and still does after the message is gone, one action after the other, as
   in Discover. *Alternative*: the button alone, which is less to build; a mistake
   noticed later is put right by hand.
4. **What a search looks through.** *Recommendation*: from Inbox, everything you
   saved, folders and Archive included, and each result says where it is; from any
   other section, only that section. *Alternative*: always the section on screen,
   which is one rule for all, but an article whose folder you forgot takes one
   search per folder.

Decided here, since they are about how it is built; say so if you disagree:

- **A narrow window has three pages**, sections, list and article, as the plan has
  it. Each one gets the whole width, and Back and the swipe work as everywhere in
  GNOME. Sections as an overlay over the list would save one tap, and cover three
  quarters of a 400 sp window.
- **The area switcher keeps its labels**, which sets the sections pane at 296 sp.
  With icons alone it would fit in 240 sp, with the four names hidden behind
  tooltips.

Decided in the other specs, and part of the shell too:

- what Ctrl+F searches: question 1 of
  [reader.md](reader.md#decided-with-the-owner);
- the reading face: question 7 of the same list;
- the annotation count in the list row: question 9 of
  [annotations.md](annotations.md#decided-with-the-owner);
- the name Dismiss Item: question 3 of
  [discover.md](discover.md#decided-with-the-owner);
- the name Sync Now: question 3 of
  [preferences.md](preferences.md#decided-with-the-owner).

## What the build keeps different (TAR-077)

Each line is a difference between the approved pictures and the window, kept on
purpose, with the reason. `plans/TAR-077-a.md` has the picture-by-picture table.

- **The header bars are 46 px, the mockup's 47.** Libadwaita's `AdwHeaderBar` is
  40 px with 3 px above and below, and the toolbar view adds nothing else, so
  everything under a header sits 1 px higher than drawn. A constant of the
  toolkit, left as it is.
- **The row's source is the domain**, `fieldnotes.example`, not the site name
  `Field Notes`, and its tile color comes from a hash of the domain, not a
  hand-picked color. Instapaper sends no name of the site, so most
  articles can only have the domain. The local extraction does read one
  (`og:site_name`), and the library does not store it yet: that takes a column
  and a field of the core. The tile of the reader's head has the same rule.
- **An article that has no title yet is called by its address**, without
  `https://`, `www.` and what follows a `?` or a `#`: an address that was just
  saved says what it is while its text comes. "Untitled" is only for what has no
  address either, as a file. The pictures draw no such row.
- **The tags of a row are in alphabetical order**: "culture, web" where the
  mockup has "web, culture". The mockup's is the order in which each article was
  tagged, which the library does not keep.
- **A search ranks by relevance** (`bm25`, the title first), where the mockup
  lists the same four results by date.
- **The menus of the toolkit keep their own gap** between a label and its key
  (the main menu is 246 px wide against 236) and `AdwBanner`, `AdwToast` and
  the shortcuts dialog keep their own sizes and words: the toast is wider, the
  keys in the dialog are not joined with a "+" and the Escape key reads
  "Escape".
- **The folder menu has Move Up and Move Down** (TAR-071): the keyboard way to
  order the folders, which the drag does not give. The mockup draws the drag
  only.
- **The text of the article is the provisional reader's** until Stage 4:
  serif fallback and not Literata, no Find in Article, Toggle Annotations or
  Reading Settings in the header. Its sizes are the spec's (18 px, a line of
  1.6, a 555 px column, a title of 2.2 em) and are set in `pt` so that large
  text scales them.
- **Save is off while the address is empty**, and the entry has the focus ring:
  the mockup draws both at rest. With an address typed the popover is the
  drawing.
- **The dimmed text is 3.2:1 on the light window** (55 % opacity), under 4.5:1;
  the spec's own value. With high contrast it is 8.7:1.

## The mockup

Open `design/mockups/shell.html`. Everything is clickable: the areas, the
sections (Someday is an empty folder, only in Lectern), the rows, the sidebar
button, search, the menus, Archive, Move to Inbox, Move to Folder… and Delete
(with Undo), Favorite, the tags editor, the reading settings, and the keys
above. A secondary click on a folder opens its menu, and an article can be
dragged onto one. "Walking the Old Post Roads", in the Archive, was never
downloaded. Main Menu has the style switcher and two mockup-only toggles
(offline banner, first-run state). Preferences, Keyboard Shortcuts and Connect
Instapaper Again open the preferences mockup.

URL parameters make every state reachable, and the screenshots deterministic:

| Parameter                    | Effect                                              |
| ---------------------------- | --------------------------------------------------- |
| `theme=light` / `dark`       | force a style (default: follow the system)          |
| `accent=teal` …              | a GNOME accent: blue, teal, green, yellow, orange, red, pink, purple, slate |
| `area=discover` …            | discover, toread, documents, books                  |
| `section=<id>`, `item=<id>`  | a section (`folder-someday`, `tag-history` …) and an item, or `item=none` |
| `page=<page>`                | narrow: `sections`, `list` (the default), `reader`  |
| `sidebar=open` / `hidden`    | the sections pane (narrow: the sections page)       |
| `search=<text>`              | open the search bar with this text                  |
| `state=empty`                | the first run                                       |
| `emptied=<section>`          | `inbox`, `favorites` or `archive` after its last article left |
| `banner=offline`             | the offline banner                                  |
| `instapaper=<state>`         | the area status: `connected` (the default), `syncing`, `expired`, `paused`, `disconnected` |
| `menu=<folder section>`      | a folder's menu (`folder-someday`, `folder-long` …) |
| `drag=<article>`             | an article held over a folder (`a1`)                |
| `toast=archived`             | the Undo toast                                      |
| `popover=<id>`               | `main-menu`, `save-popover`, `reading-popover`, `tags-popover`, `more-menu`, `folder-popover` (Move to Folder) |
| `savemenu=open`              | with the Save popover: the menu of its arrow        |
| `tooltip=<id>`               | show one tooltip (for example `sidebar-button`)     |
| `controls=all`               | Ubuntu's window buttons: Minimize, Maximize, Close  |
| `scroll=0.3`                 | scroll the reader, to show the progress line        |

The screenshots in `design/screenshots/shell/` come from
`design/mockups/screenshot.sh` (headless Firefox):

```sh
design/mockups/screenshot.sh design/mockups/shell.html design/screenshots/shell \
  "shell-wide-light 1400x900 theme=light" \
  "shell-wide-dark 1400x900 theme=dark" \
  "shell-narrow-sections-light 400x800 theme=light&page=sections" \
  "shell-narrow-sections-dark 400x800 theme=dark&page=sections" \
  "shell-narrow-list-light 400x800 theme=light" \
  "shell-narrow-list-dark 400x800 theme=dark" \
  "shell-narrow-reader-light 400x800 theme=light&page=reader" \
  "shell-narrow-reader-dark 400x800 theme=dark&page=reader&scroll=0.3" \
  "shell-narrow-buttons-list-light 400x800 theme=light&controls=all" \
  "shell-narrow-buttons-reader-dark 400x800 theme=dark&page=reader&controls=all" \
  "shell-medium-light 1024x768 theme=light" \
  "shell-medium-sidebar-dark 1024x768 theme=dark&sidebar=open" \
  "shell-empty-light 1400x900 theme=light&state=empty" \
  "shell-empty-inbox-light 1400x900 theme=light&emptied=inbox&item=none" \
  "shell-empty-favorites-dark 1400x900 theme=dark&section=favorites&emptied=favorites&item=none" \
  "shell-empty-archive-light 1400x900 theme=light&section=archive&emptied=archive&item=none" \
  "shell-empty-folder-dark 1400x900 theme=dark&section=folder-someday&item=none" \
  "shell-empty-tag-dark 1400x900 theme=dark&section=tag-reading&item=none" \
  "shell-archived-light 1400x900 theme=light&section=favorites&item=b2&tooltip=action-archive" \
  "shell-states-light 1400x900 theme=light&banner=offline&toast=archived&tooltip=action-tags" \
  "shell-menu-dark 1400x900 theme=dark&popover=main-menu" \
  "shell-search-dark 1024x768 theme=dark&search=carvalho" \
  "shell-save-light 1400x900 theme=light&popover=save-popover&savemenu=open" \
  "shell-token-light 1400x900 theme=light&instapaper=expired&tooltip=status-button" \
  "shell-narrow-token-dark 400x800 theme=dark&page=sections&instapaper=expired" \
  "shell-folder-local-light 1400x900 theme=light&menu=folder-someday" \
  "shell-folder-instapaper-dark 1400x900 theme=dark&menu=folder-long" \
  "shell-folder-move-light 1400x900 theme=light&popover=folder-popover" \
  "shell-folder-drag-light 1400x900 theme=light&drag=a1" \
  "shell-archive-offline-light 1400x900 theme=light&section=archive&item=b5&banner=offline" \
  "shell-discover-light 1400x900 theme=light&area=discover" \
  "shell-documents-dark 1400x900 theme=dark&area=documents" \
  "shell-books-light 1400x900 theme=light&area=books"
```

All content in the mockup is made up: the sources, authors and articles are
fictional, and the books are public domain classics quoted from their first
lines.
