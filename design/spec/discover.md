<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Discover

Where new items arrive: the tree of groups, sites and feeds, the topics, the
list of a scope, keyboard triage, the preview, and the pages to add and
manage subscriptions. Status: approved by the owner on 2026-12-12 (DEC-061).
The frame around it (panes, headers, list row, breakpoints) is
[the shell](shell.md); this file says only what Discover adds or changes.

- Mockup: [`design/mockups/discover.html`](../mockups/discover.html), opened
  straight from disk in any recent browser.
- Screenshots: [`design/screenshots/discover/`](../screenshots/discover/).
- Its own styles and script: [`discover.css`](../mockups/discover.css) and
  [`discover.js`](../mockups/discover.js), loaded after the shell's.

## Principles

1. **Discover is a sieve, not a library.** Each item gets one decision: save
   it or dismiss it. Both take it off the list, and what nobody decides on
   expires, so the list can reach its end.
2. **A keystroke decides, and Undo forgives.** No action asks for
   confirmation; each one shows a toast with Undo.
3. **Counts are quiet, and count only new items.** A number drops as you
   look, and disappears at zero.
4. **Trouble shows where it is, with its fix beside it.** A failing feed has a
   warning in the tree, a reason over its list, and a button to the address
   that needs fixing.

## Words

The interface uses these words the same way in buttons, menus, tooltips,
toasts and the shortcuts dialog.

| Word                | Meaning |
| ------------------- | ------- |
| Scope               | What the list shows: All Items, a group, a site, a feed or a topic. Used in this spec and the code; the interface names the scope itself. |
| New                 | An item the user has not been on. Its title is weight 600, and it counts. |
| Seen                | The user went to it, and the preview showed it. Its title drops to weight 400; it stays in the list. See [Seen](#seen). |
| Dismiss Item        | Take the item off every list. Nothing is kept in To Read. |
| Save to To Read     | Keep the item: it leaves Discover and goes to To Read, with its full text and images downloaded. |
| Muted               | A site or topic whose items stay out of All Items and the groups. |
| Story               | The same news from several sites within 48 hours, shown once. |

An action has one name, ellipsis included, in its button, tooltip, accessible
label and menu item: Edit Subscription…, Manage Subscriptions…, Edit Topic…,
New Topic… and Add a Subscription… ask for more, so they always end in an
ellipsis. The title of what they open does not ("Manage Subscriptions").
Libadwaita calls the toast's close button "Dismiss", a name the app cannot
change; so the name of X is always **Dismiss Item**.

## Layout

```text
+-------------------+-------------------------+------------------------------------+
| Discover To Read  | [=]  All Items   (s)(+)(≡)| (save)(✓)  Item title   (↗)(⋮)(x)|
| Documents Books   |        19 new           |            The Morning Wire        |
+-------------------+-------------------------+------------------------------------+
| All Items      19 | (i) All Items           |   [M] The Morning Wire             |
| Groups         ⚙  |     14 subscriptions    |   Title of the Item                |
| v News          6 | New items from every... |   Standfirst in italics            |
|     City Desk   2 | Updated 10 minutes ago  |   Author  Today, 8:40  +2 sites    |
|     Harbor     🔇 |                         |   ------------------------------   |
|   v Morning W.  4 | Today                   |   What the feed published          |
|       Science   1 | [M] The Morning Wire    |   ------------------------------   |
| > Design        2 | Title of the item     ▢ |   The feed publishes only this     |
| Topics          + | Two lines of summary    |   excerpt. [Save to To Read]       |
| # Rust          2 | 4 min [+2 sites]   8:40 |   Also on 2 Sites                  |
+-------------------+ Yesterday               |   [C] Night Buses to Run...    >   |
| Updated 10 min  ⟳ | ...                     |   [N] Night Network Made...    >   |
| 1 feed could n... |                         |                                    |
+-------------------+-------------------------+------------------------------------+
```

The three children of the shell's `AdwMultiLayoutView`, as Discover fills
them:

```text
sections: AdwToolbarView
├── content: GtkScrolledWindow > GtkListView (.navigation-sidebar)
│   └── model: GtkSingleSelection > GtkFlattenListModel
│       ├── GtkTreeListModel: All Items (flat)
│       ├── GtkTreeListModel: group > site > feed
│       └── GtkTreeListModel: topics (flat)
│       row: GtkTreeExpander > icon, label, suffixes (warning, mute, count)
│       header factory: "Groups" with Manage Subscriptions, "Topics" with "+"
└── bottom: the status bar (two lines and Sync Now)

list: AdwToolbarView
├── top: AdwHeaderBar, GtkSearchBar, AdwBanner (offline), AdwBanner (feed error)
└── content: GtkListView (.navigation-sidebar)
    ├── model: GtkSingleSelection > GtkFlattenListModel
    │   ├── one scope header object, not selectable or activatable
    │   ├── one list model per day (or per site)
    │   └── one end note object, not selectable or activatable
    └── header factory: GtkListHeader per day, or per site

reader: AdwToolbarView
├── top: AdwHeaderBar
├── content: the reader's WebView: the preview and what follows it
└── bottom: the item actions (narrow only)
```

The facts below were checked on GTK 4.24.2 and libadwaita 1.10, the versions
of the GNOME 51 runtime.

**Sections.** Both list views get them from `GtkFlattenListModel`, which makes
each model inside it one section. It does not look further in: a
`GtkSortListModel` with a section sorter becomes a single section once
flattened, and `GtkTreeListModel` has no sections of its own. Hence one model
per day in the list, and three tree models in the sidebar. All Items and the
topics are tree models too, although nothing in them opens: a
`GtkTreeExpander` with no tree row reserves no room for the expander, and
their labels would start 20 px to the left of the groups'.

**Headers.** A section always gets a header widget. Even with no child it
takes 24 px, 18 above and 6 below, and its side padding is 2 px. Lectern moves
the spacing to the child, so a section without a title (All Items, the scope
header, the end note) takes no room at all:

```css
/* .discover is on both list views; .section-title on the header's child. */
.discover > header { padding: 0; }
.discover > header > .section-title { margin: 18px 12px 6px 12px; }
```

**Selection.** `GtkSingleSelection` with `autoselect` false and `can-unselect`
true, in both models. With `autoselect` on, the selection lands on row 0, the
scope header, when a scope opens, and may land on the end note when the last
item leaves. So the app always sets the cursor itself: see
[Triage and the keyboard](#triage-and-the-keyboard).

## Widgets

Beyond the shell's table:

| Element                  | Widget                                    | Notes |
| ------------------------ | ----------------------------------------- | ----- |
| Tree                     | `GtkListView`, `GtkTreeListModel`, `GtkTreeExpander` | The sections as in [Layout](#layout); Left and Right are Lectern's own (see [The sidebar](#the-sidebar)). 36 px rows, 50 px in the narrow window; 20 px of indent per level. |
| Tree context menu        | `GtkPopoverMenu`, `has-arrow` false       | Secondary click, long press or the Menu key on a row. |
| Scope header             | custom widget, the list's first row       | See [The scope header](#the-scope-header). |
| Day and site headers     | `GtkListHeader`                           | Site headers add the site's icon and its count. |
| "+N sites"               | the shell's chip, with up to three 13 px site icons | Not a button in the row; the preview has the list. |
| Feed error               | `AdwBanner`                               | Over the list of the failing scope only, with Edit Subscription…. Its `use-markup` is on by default: turn it off. |
| Feedback                 | `AdwToast` with Undo                      | `AdwToastOverlay` of the window; a second one inside the dialog. See [Toasts](#toasts). |
| Manage Subscriptions     | `AdwDialog` with an `AdwNavigationView`   | 600 x 720; a bottom sheet on a phone-sized window. |
| Its groups and rows      | `AdwPreferencesGroup`, `AdwActionRow`, `AdwButtonRow` | Group Options as the group's `header-suffix`; a drag handle as the row's prefix. Names come from feeds and from the user, "Panel & Pixel" among them: `use-markup` false on every row. A group's title has no such switch and is always markup: escape it. |
| A subscription           | `AdwEntryRow` (with `show-apply-button`), `AdwComboRow`, `AdwSwitchRow`, `AdwButtonRow` (`.destructive-action`) | A site with several feeds has an `AdwExpanderRow` for each, with `show-enable-switch`. |
| Add a Subscription       | `GtkMenuButton` + `GtkPopover`            | `GtkEntry`, `AdwSpinner`, `GtkCheckButton` per feed, `GtkDropDown` for the group. |
| New Topic, Edit Topic    | `GtkPopover`                              | Two `GtkEntry` and an `AdwWrapBox` of suggestions. |
| Drag between groups      | `GtkDragSource`, `GtkDropTarget`          | The group under the pointer shows an accent outline (`:drop(active)`). |

## The sidebar

Three parts, always in this order and always visible, even when empty of new
items:

- **All Items**: the new items of every subscription that is not muted.
- **Groups**: a tree of group, site and feed. Groups come in the user's order,
  set in [Manage Subscriptions](#manage-subscriptions); sites by name,
  ignoring a leading "The". A site opens into feeds only when more than one of
  its feeds is followed, such as the sections of a paper. The section title
  carries Manage Subscriptions….
- **Topics**: smart lists that cross all sites. The section title carries New
  Topic….

Each row has an icon, a name and a suffix:

| Row            | Icon                          | Suffix |
| -------------- | ----------------------------- | ------ |
| All Items      | feed                          | new items |
| Group          | folder                        | new items of its sites |
| Site           | the site's icon, 16 px        | new items, a warning or both (see [Feed errors](#feed-errors)); the mute icon when muted |
| Feed           | feed, dimmed                  | new items, or a warning when it fails |
| Topic          | a `#`                         | new items, or the mute icon |

- A site with no icon gets a rounded tile with its initial, in a color derived
  from its address, so it is the same on every screen.
- A count of zero shows nothing. A count never shows on a muted row.
- The expander opens and closes a row; a click anywhere else on the row
  selects it as the scope. Open groups are remembered.
- The status bar says when Discover was last updated and, in the warning
  color, how many feeds could not be updated. While updating it counts ("5 of
  14 subscriptions") and a spinner replaces Sync Now.

From the keyboard:

| Key       | In the tree |
| --------- | ----------- |
| Up, Down  | The previous or next row. With the list on screen, its scope opens too; in the narrow window only the focus moves, and Enter opens. |
| Home, End | The first or last row |
| Right     | Opens a closed row; on an open one, goes to its first child |
| Left      | Closes an open row; on a closed one, goes to its parent |
| Enter     | Opens the scope, as a click does; in the narrow window that is the next page |

`GtkTreeExpander` does not bind plain Left and Right: its own keys are
Shift+Left, Shift+Right, +, -, \*, / and Ctrl+Space. Lectern adds Left and Right
with a shortcut controller on the tree, which calls
`gtk_tree_list_row_set_expanded()`. `GtkListItem:focusable` is false, so the
focus goes to the expander and its keys work too; a screen reader then reads
the expander, which carries the row's label and its expanded state.

In the narrow window the rows are 50 px high and the expander's target 40 px
wide, for a finger. The slot that a row without an expander keeps is an
`indent` node, so it widens as well, or the labels no longer line up:

```css
/* .narrow is on the window while the 860 sp breakpoint applies. */
.narrow .discover treeexpander { min-height: 50px; }
.narrow .discover treeexpander > expander,
.narrow .discover treeexpander > indent:nth-last-child(2) { min-width: 40px; }
```

The context menu of a row:

| Row    | Entries |
| ------ | ------- |
| All Items | Mark All as Seen |
| Group  | Mark All as Seen; Rename Group…, Manage Subscriptions… |
| Site   | Mark All as Seen, Sync Site; Mute Site, Edit Subscription…, Open Website |
| Feed   | Mark All as Seen; Edit Subscription… |
| Topic  | Mark All as Seen; Edit Topic…, Mute Topic, Delete Topic |

## The scope header

The first row of the list says what the list is, and scrolls away with it:
a 32 px icon (the site's, or the symbol on a tile), the name, a line under it,
the description, and when it was last updated.

| Scope     | Line under the name         | Description                       | Button |
| --------- | --------------------------- | --------------------------------- | ------ |
| All Items | "14 subscriptions"          | Says which sites are muted        | none   |
| Group     | "4 sites"                   | The names of its sites            | Manage Subscriptions… |
| Site      | its address, as a link      | The site's own description        | Edit Subscription… |
| Feed      | "A feed of The Morning Wire"| The site's own description        | Edit Subscription… |
| Topic     | its words                   | What a topic collects             | Edit Topic… |

A site adds its frequency: "Updated 10 minutes ago, checks every 30 minutes".
When it fails, that line becomes the reason, in the warning color. The header
bar above keeps the name with the count of new items, or of all items when
nothing is new. During a search it counts the results instead: "3 items", or
"No items".

## The list

- **Order**: newest first, divided by day: Today, Yesterday, then the name of
  the weekday, then the date.
- **Row**: the shell's list row with its summary, which in Discover has the
  full strength of the text: it is what triage reads, and dimmed at 12 px it
  measures only about 3.1:1 in light. After the site's name comes the author
  or, without one, the feed's name when the site has several. The footer has
  the reading time, the "+N sites" chip and the time of day.
- **Group by Site**: a check item in the main menu, for All Items and for each
  group, remembered per scope; in the other scopes it is insensitive. The day
  headers give way to site headers (icon, name, count of new items), sites in
  the order of their newest item, and each row shows its time, or the day when
  it is not from today.
- **Search**: Ctrl+F searches inside the scope; the placeholder names it
  ("Search Technology"). As the results change, the cursor goes to the first
  one; Enter or Down in the entry moves the focus to it. With no results there
  is no cursor and the preview is empty, so no key acts on an item that is not
  on screen. Escape ends the search, and the cursor stays on its item.
- **End of the list**: "Items you don't save leave after 7 days. Change this
  in Preferences." The number follows the setting.

Empty states:

| Situation                | Icon  | Title                | Description and actions |
| ------------------------ | ----- | -------------------- | ----------------------- |
| First run                | feed  | No Subscriptions Yet | As in the shell. The sidebar shows only All Items. |
| Every item dealt with    | check | No Items Left        | "New items from News appear here." In All Items: "New items appear here when your sites publish." |
| No search results        | search| No Results Found     | "Try a different search, or look in another section." |
| Nothing open (preview)   | compass | No Item Open       | "Choose an item from the list to preview it." |

## The preview

The reader pane shows what the feed published, set in the reading type of
the reader spec, without downloading anything from the article's page.

- **Header bar**: Save to To Read and Dismiss Item at the start; Open in
  Browser and More Actions at the end. More Actions has Open in Browser, Copy
  Link, Mute Site and Edit Subscription….
- **End of the text**: a line that tells a full text from an excerpt, with
  Save to To Read and Open in Browser right there, where the decision is made:
  - "The feed publishes only this excerpt. Save it to download the whole
    article to To Read, for reading offline."
  - "The feed publishes the whole text. Save it to keep it in To Read, with
    its images, for reading offline."
- A site behind a paywall may give only part of the text. Lectern cannot know
  before saving, so To Read says it, not the preview.

What comes after the text (that line, its two buttons and Also on 2 Sites)
scrolls with it, so it is HTML inside the web page, not GTK widgets under the
WebView. The app sends its translated sentences with the content, and the
reader's stylesheet draws the buttons and the boxed list. Clicks come back as
messages over the reader's bridge, and the app runs the same actions as the
header bar's buttons:

| Message             | What the app does |
| ------------------- | ----------------- |
| save                | Save to To Read |
| open in browser     | Open in Browser |
| show version *id*   | Sends the page that version of the story |
| next item           | Moves to the next item: Space at the end of the page |

### The same story on several sites

The list shows a story once, under the site that published first, with a
"+2 sites" chip whose tooltip names the others. The preview ends with **Also
on 2 Sites**, a boxed list of the other versions; choosing one shows it in
the same pane.

- Dismiss Item removes the whole story. Save keeps the version on screen, and
  the story leaves the list.
- The decision covers the story, not only the versions that were there. When
  another site publishes it later, within the 48 hours in which Lectern
  matches stories, the new version stays hidden. It does not bring back a
  story that was saved or dismissed, nor make a seen one new.
- Seen is one state for the story: seen in All Items, it is seen in the list
  of each of its sites, and the other way around.
- A story counts once in All Items, in a group and in a topic. In the scope of
  a site or a feed, the row is that site's own version, so a site never looks
  emptier than it is. A group's count can therefore be lower than the sum of
  its sites'.
- A muted site never leads a story and is never listed in one.

## Triage and the keyboard

The cursor is the list's selection, and the preview follows it. The app sets
it (nothing is selected by itself, see [Layout](#layout)):

- When a scope opens, on its first new item, or on its first item when nothing
  is new.
- After Save or Dismiss Item, on the item that took the place of the one that
  left, so S and X can be pressed in a row.
- After Dismiss Seen Items, where it was; if that item left, on the next one.
- During a search, on the first result.
- After Undo, on the item that came back.

| Shortcut                | Action |
| ----------------------- | ------ |
| J, K                    | Next and previous item |
| Shift+J, Shift+K        | Next and previous site or feed with new items; opens its group and skips muted sites |
| Up, Down, Home, End     | In the list: the previous, next, first and last item. In the tree: see [The sidebar](#the-sidebar) |
| Left, Right             | In the tree: close and open a row |
| S                       | Save to To Read |
| X                       | Dismiss Item |
| Shift+X                 | Dismiss Seen Items: every seen item the list is showing |
| Space, Shift+Space      | Narrow list: opens the preview. With the preview on screen: one page down or up; at the end, the next item |
| Enter                   | In the list: opens the preview (narrow), or moves the focus to it (wide) |
| Ctrl+Z                  | Undo the last action, then the ones before it |
| Ctrl+F                  | Search in the scope |
| Ctrl+N                  | Add a Subscription… |
| Ctrl+R                  | Sync Now: the subscriptions, the feed service and Instapaper |
| Ctrl+O, Ctrl+L          | Open in Browser, Copy Link |
| F9, F10, Alt+Left       | Toggle Sidebar, Main Menu, Back |
| Ctrl+1 to Ctrl+4        | The four areas |
| Menu, Shift+F10         | The context menu of the focused row |

- The single letters work while the focus is in the list, the tree or the
  preview, never in an entry or an open popover. J, K, S and X go on a
  `GtkShortcutController` of the area, in the bubble phase, so an entry
  consumes them first. The WebView gets its keys before that phase, so the
  reader pane has the same shortcuts in the capture phase.
- `GtkListView` binds Space, Up, Down, Home and End itself, and its Home goes
  to the scope header. The list's own controller takes these keys in the
  capture phase and moves the cursor over items only. Home also scrolls to the
  very top, where the scope header is, and End to the note at the bottom.
- **Space** has one owner, the page in the WebView. With the focus in the
  page, its own script scrolls, and at the end sends "next item". With the
  focus in the list or the tree, the app takes Space and sends the page the
  same "read on" command. A focused button or link keeps its Space and Enter.
- J and K stop at the ends of the list, and never change the scope.

### Seen

Only the user makes an item seen, and only when the preview showed it:

- Moving to an item marks it: J, K, the arrows, a click, or Space at the end of
  a page.
- The item where the app put the cursor is still new, although the preview
  shows it. It becomes seen when the user reads on with Space, or moves on from
  it with J, K or the arrows.
- Opening a scope, the step after S, X or Shift+X, a search and Undo mark
  nothing. So Shift+X never takes an item that the app alone put on screen.
- In the narrow list nothing is marked, because moving there shows no preview.
  Opening the item marks it, and so do J and K inside the preview.

### Undo

| Action                | Toast |
| --------------------- | ----- |
| Save to To Read       | Saved to To Read |
| Dismiss Item          | Item dismissed; "Story dismissed from 3 sites" for a story |
| Dismiss Seen Items    | 5 seen items dismissed |
| Mark All as Seen      | 7 items marked as seen |
| Mute, unmute a site or topic | Harbor Gazette muted |
| Subscribe             | Subscribed to Tidewater Almanac |
| Unsubscribe           | Unsubscribed from Crumb Journal |
| Move a site           | Kernel Notes moved to News |
| New address of a feed | Opinion has a new address |
| Rename a site         | Renamed to Kernel Diary |
| Create, change or delete a group or topic | Group Food deleted |
| Import OPML           | Imported 23 subscriptions in 4 groups |

- Undo reverts its own action and nothing else. What became seen in the
  meantime stays seen, and Undo of Mark All as Seen spares the items the user
  has been on since.
- It goes back to the scope where the action happened, with the cursor on the
  item that came back. If a search hides that item, the search ends.
- Ctrl+Z reaches further back than the toast: to every action since Lectern
  opened, the last one first. In an entry it undoes typing, as usual.
- Manage Subscriptions has Ctrl+Z too. There it reaches only what was done in
  the dialog, because the rest happened out of sight, behind it.
- The frequency, the switch of a feed and the order of the groups have no
  toast: the same control puts them back.

### Toasts

- One at a time, for five seconds: a pile would lag behind somebody triaging
  fast. `AdwToastOverlay` queues toasts instead of replacing them, so the app
  keeps the last one and dismisses it before adding the next.
- `AdwToast` reads its title as Pango markup by default, and names come from
  feeds: create every toast with `use-markup` false.
- A toast about something done in the dialog appears in the dialog.

### Saving and Instapaper

The core owns this rule; the interface only asks to save and to undo.

- A save enters the persistent outbox at once, with an earliest send time a few
  seconds ahead. Closing Lectern or going offline only delays it: it goes out
  the next time Lectern can send.
- Undo before the send removes it from the outbox, and Instapaper never hears
  of it. Undo after the send queues a delete.
- Undo takes back only what the save created. An article that was already in To
  Read or on Instapaper stays there, and only the item returns to Discover.

## Feed errors

An error belongs to a feed, and shows in four places, each with a different
job:

1. **The tree**: a warning with the tooltip "Could not update since Monday".
   - A site with one feed followed: the warning takes the place of the count.
   - A site with several, open: the warning is on the row of the feed that
     fails, in place of its count. The site's row keeps its count.
   - The same site, closed: its row shows the warning and the count, since its
     other feeds still bring items. The tooltip names the feed: "Opinion could
     not update since Tuesday", or "2 feeds could not update". When all its
     feeds fail, the warning alone.
   - A group shows its count, never the warning.
2. **The status bar**: "1 feed could not be updated", so an error in a closed
   group is still noticed.
3. **The scope**: an `AdwBanner` over the list of the site or the feed, with the
   tooltip's words and Edit Subscription…. The scope header gives the reason,
   after the name of the feed when the site has several.
4. **The subscription's page**: the Feed Address in the warning style, with the
   reason and what to do. The page opens with that address in sight.

The warning appears after the feed has failed for a day, not at the first
timeout. Offline, only the shell's offline banner shows: the warnings, the
error banner and the reasons wait until Lectern is back online, the counts take
their places again, and Sync Now is insensitive.

### A new address

The address of each feed can be edited on the subscription's page. The button
Apply, part of `AdwEntryRow`, appears as soon as the text changes; Enter does
the same.

1. Apply checks the address at once. The row under the entry says "Checking
   this address…" with a spinner, and the feed keeps its old address.
2. **It works**: the new address replaces the old one, the items arrive, the
   warning leaves all four places, and a toast says "Opinion has a new address",
   with Undo.
3. **It does not**: the text stays for another try, the row gives the new
   reason ("There is no feed at this address. Check it on the site, then apply
   again."), and the feed still keeps its old address. Offline: "You're offline.
   Apply again when you reconnect."

## Muting and topics

- **Mute a site** with Mute Site, in its context menu, in More Actions in the
  preview or on its page. The site stays in the tree, dimmed, with the mute
  icon, and its own list keeps working.
- **A topic** is a name and a list of words, matched as whole words in the
  title and the summary. New Topic… suggests names from the categories the
  feeds publish.
- **Mute words by muting a topic**: its items leave All Items and the groups,
  and its own list still shows what it holds back. There is no second list of
  muted words to look after.

## Add a Subscription

A popover from the "+" of the list's header, like To Read's Save an Article….
A web address in the clipboard fills the entry.

| State     | What it shows |
| --------- | ------------- |
| Empty     | A hint: the address of a site, of a feed or of an RSS-Bridge feed |
| Searching | A spinner and "Looking for feeds on tidewater.example…", as soon as the text is an address |
| Found     | The site's icon and name, a check button per feed (the main ones already on), the group, and Subscribe |
| Not found | "No Feed Found", why, and how RSS-Bridge can help |

The group starts as the one of the current scope: the group itself, or the
group of the site or feed. All Items and the topics have none, so there it is
the first group. Subscribe closes the popover and opens the new site in the
list, and the toast offers Undo; from the dialog's "+" the dialog stays, with
the site in its group. The address of a site already followed opens that site.

## Manage Subscriptions

A dialog that is a page: opened from the Groups title, a group's scope header
or the main menu. It is the only place to reorganize; the sidebar stays a
place to read.

- **First page**: one `AdwPreferencesGroup` per group, one row per site: drag
  handle, icon, name, and a subtitle with its feeds and frequency, its mute or
  its error. Dragging a row over another group moves the site. Group Options has
  Rename Group…, Move Up, Move Down and Delete Group; New Group… is the last
  button, followed by Import OPML… and Export OPML…. Ctrl+F searches. Esc closes
  one thing at a time: the search, then a site's page, then the dialog.
- **The order of the groups** is the same here and in the sidebar, and Move Up
  and Move Down change it. They are insensitive at the ends.
- **A site's page**: Name, Group and Site; then Check for New Items (every 15
  or 30 minutes, 1 or 3 hours, once a day; 30 minutes by default), Mute Site
  and Last Update; then the feeds; then Unsubscribe.
- **The feeds** of a site with one: the Feed Address, with a row for the reason
  under it when it fails. Of a site with several: an `AdwExpanderRow` for each,
  with a switch to follow it and, inside, the same two rows. A feed that fails
  starts open. See [A new address](#a-new-address). The whole row opens and
  closes it, so there is no button to give a tooltip to: a screen reader reads
  the feed's name, which is the row's title, and whether it is expanded.
  libadwaita does both by itself.
- The Group row does what dragging does, for the keyboard and for screens
  where dragging is awkward.
- Deleting a group keeps its subscriptions, which move to "Ungrouped", shown
  only while it has sites.
- Groups in an imported OPML become groups; a group with the same name
  receives the sites.
- Changes apply at once; there is no Save button. Unsubscribe and Delete Group
  go through Undo, not a question.
- With a feed service connected, the same page edits the service's
  subscriptions; the service itself is a row in Preferences, under Accounts.

## Breakpoints

| Width         | Discover |
| ------------- | -------- |
| above 1180 sp | Three panes. |
| up to 1180 sp | The tree is an overlay; choosing a scope closes it, opening a group does not. |
| up to 860 sp  | Pages: the tree, then the list, then the preview. Save to To Read, Dismiss Item and Open in Browser move to a bottom bar. |

Setters added to the shell's, all at `max-width: 860sp`:

```text
tree: no selection tint (a row opens the next page); 50 px rows, 40 px expanders
list: no selection tint; the cursor is the focus ring
preview header actions hidden, preview bottom bar revealed
```

The narrow tree keeps its sidebar rows and expanders, while To Read, My
Documents and Books show boxed lists: three levels read better as one tree than
as three pages, and it costs no second widget.

`AdwDialog` turns into a bottom sheet by itself at 450 px wide or less.

## Icons

Every icon of this screen, with its name, source, tooltip and shortcut, is in
[the list of symbolic icons](icons.md#discover), and the mockup draws the same
ones. The symbol of All Items, of a group and of a topic also goes on the tile of
its scope header.

## Accessibility

- Every icon-only button has the tooltip and the label the shell asks for; the
  warning, the mute icon and the "+N sites" chip have them too, since they
  carry meaning without text.
- A tree row announces its count in words: "City Desk, 1 new item". A failing
  one: "Panel & Pixel, could not update since Monday"; a closed site with both:
  "The Morning Wire, 4 new items, Opinion could not update since Tuesday".
- New and seen differ by weight on screen; the row's accessible description
  says "New".
- A toast is announced; the cursor's new item is announced after it.
- The reason under a feed's address is announced when it changes, and the focus
  stays in the entry.

## Decided with the owner

The owner approved the recommendation of each one on 2026-12-12 (DEC-061), and the
mockup follows it. The alternatives stay here as a record.

1. **What Space does on a wide window.** The plan says Space opens the
   preview, but with three panes the preview is always open. Recommended: Space
   reads on, one page at a time, and goes to the next item at the end.
   Alternative: the preview stays empty until Space opens it, which keeps items
   new until you ask for them, at the cost of one more key per item.
2. **When an item becomes seen, and where the cursor starts.** Recommended: an
   item is seen when you move to it, or on from it, with the preview on
   screen, so J, J, J and then Shift+X clears what did not catch your eye. A
   scope opens on its first new item, shown but still new until you move or
   read on, and what the app does by itself never marks anything.
   Alternatives: mark after two seconds on an item, which protects items
   passed by quickly but makes Shift+X harder to predict; or open a scope with
   nothing selected, which is simpler to explain but costs one J at each
   scope.
3. **"Dismiss Item" instead of "Mark as Seen".** The shell named the preview's
   second button Mark as Seen. Recommended: Dismiss Item, because X takes the
   item off the list, while "seen" items stay until Shift+X. Alternative: keep
   the old name and let X only mark, which makes the list longer.
4. **Manage Subscriptions as a dialog.** Recommended: a dialog with pages, as
   libadwaita apps do, over the list you were reading. Alternative: a page that
   takes the list and preview panes, with more room for a large import, but a
   second kind of navigation in the window.
5. **The narrow tree.** Recommended: keep the tree, as drawn. Alternative:
   flatten it into pages like the other areas (groups, then sites, then feeds),
   more uniform, with one or two more taps to reach a site.
6. **The name twice at the top of the list.** The header bar and the scope
   header both say "Kernel Notes". Recommended: keep both, since the second one
   scrolls away. Alternative: show the header bar's title only after the scope
   header has scrolled out.
7. **How long a feed fails before Lectern warns.** Recommended: one day, since
   most failures are a server's bad hour and need nothing from you. The cost is
   that a site that really moved is noticed a day late. Alternative: warn after
   three failed checks in a row, which is an hour and a half at the default
   frequency, and brings more false alarms.
8. **The wait before a save goes to Instapaper.** Recommended: a few seconds
   (10), so an Undo right after the save leaves no trace there; a later Undo
   deletes the bookmark. The cost is that the article reaches your other devices
   a few seconds later. Alternative: send at once and let every Undo delete.

## The mockup

Open `design/mockups/discover.html`. The tree, the list, all the shortcuts
above, Undo, the menus, Add a Subscription (any address finds a feed; one with
"nofeed" in it finds none), New Topic and the whole of Manage Subscriptions
work, dragging and new addresses included (here too, "nofeed" fails). The other
areas open `shell.html`. The main menu has three mockup-only toggles: offline, a
failing feed in a site with several, and the first run.

Where the mockup is simpler than this spec: the versions of a story share one
text; the clipboard is not read; nothing expires; Import OPML… only shows its
toast; and nothing is sent anywhere, so there is no outbox.

URL parameters, besides the shell's `theme`, `accent`, `tooltip`, `popover`
and `controls`:

| Parameter                     | Effect |
| ----------------------------- | ------ |
| `scope=<id>`                  | `all`, `g:tech`, `s:kernel`, `f:wire-science`, `t:rust` … |
| `item=<id>` / `none`          | the item under the cursor |
| `page=<page>`                 | narrow: `sections`, `list` (the default), `preview` |
| `sidebar=open` / `hidden`     | the tree (narrow: its page) |
| `groupby=site`                | Group by Site in the scope |
| `expand=<ids>`, `collapse=<ids>` | groups or sites of the tree |
| `triage=demo` / `seen`        | after some triage, or after Shift+X, with the toast |
| `search=<text>`               | the search bar with this text |
| `state=empty`                 | the first run |
| `banner=offline`              | offline: the banner, and no warnings |
| `fail=<feed>`                 | that feed fails: `wire-opinion`, in a site with several |
| `updating=1`                  | the status bar while updating |
| `add=<state>`                 | `searching`, `found`, `missing`, with `popover=add-popover` |
| `context=<scope>`             | the context menu of a row |
| `manage=root` / `<site>`      | Manage Subscriptions |
| `drag=<site>:<group>`         | a site dragged over a group, with `manage=root` |
| `msearch=<text>`              | the search in Manage Subscriptions |
| `version=<n>`                 | another version of the story |
| `scroll=<0..1>`               | scroll the preview |

The screenshots come from `design/mockups/screenshot.sh`:

```sh
design/mockups/screenshot.sh design/mockups/discover.html design/screenshots/discover \
  "discover-wide-light 1400x900 theme=light" \
  "discover-wide-dark 1400x900 theme=dark" \
  "discover-site-dark 1400x900 theme=dark&scope=s:kernel" \
  "discover-feed-light 1400x900 theme=light&scope=f:wire-science" \
  "discover-error-light 1400x900 theme=light&scope=s:panel&tooltip=alert-panel" \
  "discover-feed-error-light 1400x900 theme=light&scope=s:wire&fail=wire-opinion&collapse=wire" \
  "discover-group-by-site-light 1400x900 theme=light&scope=g:tech&groupby=site&popover=main-menu" \
  "discover-group-by-site-dark 1400x900 theme=dark&scope=g:tech&groupby=site" \
  "discover-triage-light 1400x900 theme=light&triage=demo" \
  "discover-triage-dark 1400x900 theme=dark&triage=seen" \
  "discover-preview-stories-light 1400x900 theme=light&scroll=1" \
  "discover-preview-stories-dark 1400x900 theme=dark&version=1&scroll=1" \
  "discover-topic-dark 1400x900 theme=dark&scope=t:transit&popover=topic-popover" \
  "discover-context-light 1400x900 theme=light&context=s:kernel" \
  "discover-add-found-light 1400x900 theme=light&popover=add-popover&add=found" \
  "discover-add-searching-dark 1400x900 theme=dark&popover=add-popover&add=searching" \
  "discover-add-missing-dark 1400x900 theme=dark&popover=add-popover&add=missing" \
  "discover-manage-light 1400x900 theme=light&manage=root&drag=kernel:news" \
  "discover-manage-dark 1400x900 theme=dark&manage=root" \
  "discover-manage-site-light 1400x900 theme=light&manage=wire" \
  "discover-manage-site-dark 1400x900 theme=dark&manage=panel" \
  "discover-manage-feed-error-light 1400x900 theme=light&manage=wire&fail=wire-opinion" \
  "discover-empty-light 1400x900 theme=light&state=empty" \
  "discover-offline-light 1400x900 theme=light&scope=s:panel&banner=offline" \
  "discover-updating-dark 1400x900 theme=dark&updating=1&scope=g:news" \
  "discover-medium-light 1024x768 theme=light&sidebar=open" \
  "discover-medium-dark 1024x768 theme=dark&scope=s:wire" \
  "discover-narrow-sections-light 400x800 theme=light&page=sections" \
  "discover-narrow-sections-dark 400x800 theme=dark&page=sections" \
  "discover-narrow-list-light 400x800 theme=light" \
  "discover-narrow-list-dark 400x800 theme=dark&scope=s:kernel" \
  "discover-narrow-preview-light 400x800 theme=light&page=preview" \
  "discover-narrow-preview-dark 400x800 theme=dark&page=preview&scroll=1" \
  "discover-narrow-triage-light 400x800 theme=light&triage=demo" \
  "discover-narrow-add-dark 400x800 theme=dark&popover=add-popover&add=found" \
  "discover-narrow-manage-dark 400x800 theme=dark&manage=root" \
  "discover-narrow-manage-site-light 400x800 theme=light&manage=kernel"
```

All content in the mockup is made up: the sites, authors and articles are
fictional, on `.example` addresses.
