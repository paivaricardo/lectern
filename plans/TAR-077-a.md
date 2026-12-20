<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# TAR-077 A: each screen beside its approved picture

The whole window, with the real screens and the library of the approved mockup
(`Fixture::with_mockup_library`), in the state, size and style of each picture
of `design/screenshots/shell/` (33) and `design/screenshots/preferences/` (32).
The tests are `window/mockup_pictures.rs` and `window/mockup_pictures/preferences.rs`;
the pictures go to `_build/pictures/p077-<name>.png` (git ignores them); the
drawings of the rows' thumbnails are made once, outside git, into
`_build/mockup-art/` (headless Firefox, from the mockup's SVGs). A popover is a
surface of its own: it is saved by itself (`-popN.png`, with `-popN.txt` for its
place) and compared on its own.

## Steps

- [x] The library of the mockup in a fixture, and the pictures of the whole window.
- [x] Every shell picture, light and dark, wide, medium and narrow.
- [x] The popovers and menus, one by one.
- [x] The Preferences, wide and narrow, in the window.
- [x] High contrast, large text (1.5) and the accent of the system.
- [x] The corrections of the look, one commit each; the kept differences in
      `design/spec/shell.md` and `design/spec/preferences.md`.

## The pictures

| Approved picture | State | What differed | What became of it |
| --- | --- | --- | --- |
| shell-wide-light | Wide, Inbox, a1 open | Row layout, chips, ring, headers, status bar, article page (size, column, bold headings, date) | corrected: 4d9369f d49a5d0 91c272b 0f3dbee; kept: 46 px bar, domain, tile color, tag order, Literata and the three header buttons (Stage 4), see spec |
| shell-wide-dark | Wide, dark | As the light one | same fixes; kept: the same |
| shell-medium-light | 1024, sidebar hidden | Sidebar button not pressed in the pane view: none; layout as drawn | same fixes |
| shell-medium-sidebar-dark | 1024, sidebar overlay open | Overlay and its dim as drawn; list as the wide | same fixes |
| shell-narrow-sections-light / dark | 400, the sections page | Titles of the boxed lists 2 to 3 px early; switcher bar 46 px | corrected: d49a5d0, narrow page titles; kept: 2 to 3 px of the toolkit |
| shell-narrow-list-light / dark | 400, the list page | Two Back arrows in the header | corrected: 0697e99 (one Back); rows as the wide ones |
| shell-narrow-reader-light / dark | 400, the reader page | Bottom bar had a second Back; the three item buttons are there, Find in Article and Toggle Annotations are Stage 4 | corrected: 0697e99; kept: the two Stage 4 buttons |
| shell-narrow-buttons-list-light / reader-dark | 400, Minimize, Maximize, Close | Header fits with the three buttons; titles ellipsize first | none needed |
| shell-narrow-token-dark | 400, expired token, sections page | Status line, warning icon and switcher as drawn (the tooltip cannot be photographed) | none needed |
| shell-token-light | Wide, expired token | Status line 'Instapaper needs a new token', 5 changes wait | none needed |
| shell-empty-light | First run, nothing saved | Subtitle 'To Read' missing; the quiet reader page 1 to 2 px lower; 'New Folder…' row in an empty folders section is the decided one | corrected: cc6f154 (subtitle) |
| shell-empty-inbox-light | Inbox emptied | Subtitle '0 articles' missing | corrected: cc6f154 |
| shell-empty-favorites-dark / archive-light / folder-dark / tag-dark | Sections with nothing | Subtitle '0 articles' missing; icon, title and text as drawn | corrected: cc6f154; words checked to the letter |
| shell-archive-offline-light | Archive, offline | Banner bold and 40 px where 46 px and regular | corrected: 86ef2d1 |
| shell-states-light | Offline banner, toast with Undo | Banner as above; the toast is wider (toolkit); the tooltip 'Edit Tags T' is not photographed | corrected: 86ef2d1; not proved: the tooltip |
| shell-archived-light | Favorites, an archived favorite open | The head said '3 weeks ago' where the drawing says 'Nov 25'; the tooltip 'Move to Inbox A' is not photographed | corrected: 0f3dbee; not proved: the tooltip |
| shell-menu-dark | Main menu | The 'Mockup Only' section is scaffolding; the menu is 246 px against 236 (gap label to key is the toolkit's) | kept, in the spec |
| shell-save-light | Save popover, with the split menu | Padding 9 against 12, entry 32 against 34, heading gap; Save off and the focus ring while empty | corrected: 15f4745; kept: Save off while empty (picture with an address typed matches) |
| shell-folder-local-light / instapaper-dark | Menu of a folder | Section name centered at 100 % where drawn left at 82 %; 185 px wide where drawn 236; Move Up and Move Down are not drawn | corrected: 3aeca0e; kept: Move Up and Move Down (TAR-071), in the spec |
| shell-folder-move-light | Move to Folder popover | Matches | none needed |
| shell-folder-drag-light | Drag of an article over the folders | Cannot be photographed (the drag icon is a surface of its own); the dim and the outline are CSS and tested by TAR-071 | not proved |
| shell-search-dark | 1024, search 'carvalho' | Matches; results ranked by relevance, not by date | kept, in the spec |
| shell-discover-light / documents-dark / books-light | The areas of later stages | 'Coming later' pages exist; the areas themselves are later stages | later stage |

| Approved picture | State | What differed | What became of it |
| --- | --- | --- | --- |
| preferences-accounts-light / dark | Not connected | Dialog header 'Preferences' without the three tabs and no Feed Service row (Stage 3 has one page); cards 532 px where 576; pencil on the token field | corrected: a7c4dd0 33d81fd (cards, pencil); later stage: tabs and Feed Service |
| preferences-accounts-connected-light / dark | Connected | As above; the dark one also has the FreshRSS feed service (later stage) | corrected: same; later stage: feed service |
| preferences-accounts-refused-light | Token refused | Toast as drawn; the dots of the field are larger (toolkit) and it has the focus ring | kept, in the spec |
| preferences-accounts-offline-dark | Offline | Toast 'You're offline' with Try Again as drawn | none needed |
| preferences-accounts-expired-light | Token expired | Avatar gray where drawn green (color from the name); placeholder dimmed | kept, in the spec |
| preferences-accounts-undo-dark | Disconnected, toast with Undo | Toast wider (toolkit) | kept |
| preferences-other-account-light / dark | The question of another account | Alert as drawn, words to the letter | none needed |
| preferences-narrow-accounts-light / dark | 400 | The list behind the dialog as drawn; no switcher at the bottom (later stage) | corrected: 33d81fd (narrow does not take the wide margins); later stage: switcher |
| preferences-narrow-other-account-dark | 400, alert | As drawn | none needed |
| preferences-shortcuts-light / dark | Keyboard Shortcuts | Only the sections that exist; keys without the '+' and 'Escape' for 'Esc' (toolkit) | kept, in the spec |
| preferences-narrow-shortcuts-light | 400 | Taken, as the wide one | as above |
| preferences-save-plain-light | Save without an account | Matches | none needed |
| preferences-save-menu-light / dark | Save with the split menu open | Matches (Save off while empty is kept) | none needed |
| preferences-narrow-save-menu-light | 400, Save menu | The popover fits at 400; not compared one by one | not proved |
| preferences-feed-service-light / address-light / refused-dark | The Feed Service subpage |  | later stage (Feed Service) |
| preferences-reading-light / dark / reading-end-light / dark / fonts-dark / narrow-reading-dark | The Reading page |  | later stage (Reading page) |
| preferences-general-light / dark | The General page |  | later stage |
| preferences-search-light | Search in the dialog |  | later stage |

## The three special pictures of the main window

- `p077-shell-high-contrast-light` and `-dark`: libadwaita's own (`ADW_DEBUG_HIGH_CONTRAST`
  inside the test). Borders on the selected rows and the buttons, dimmed text at
  90 % (8.7:1 on the light window, 12.2:1 on the dark). "Finished" is 4.8:1 in
  the light one (libadwaita's success color).
- `p077-shell-large-text-light` (a test marked `ignored`, because in the whole suite
  it sometimes takes Broadway down; run it with `-- --ignored shell_large_text`): text at 1.5 (`gtk-xft-dpi`), in a 2100 px window,
  which is 1400 sp. Everything scales, the article too. It was not so: the page's
  sizes were in `px`, which do not scale; they are in `pt` now (cfc07bd). Broadway
  stops on a window that opens already in the overlay arrangement at this scale,
  so the picture is taken in the wide one (a GTK defect, not ours).
- `p077-shell-accent-teal-light`: the accent is on the ring, the site name and
  the focus; selection stays neutral and "Finished" stays green.

## Decided on the way

- The sidebar button is a toggle that shows the pane is on (the drawing has it
  pressed in the wide arrangement).
- The sizes of the page of the article are the spec's, set in `pt`, in the
  provisional reader's CSS (`bridge.css`, `reader.css`) and in the 603 px
  clamp of the bridge and of the reader's head.
- A section emptied says "0 articles"; a library with nothing says "To Read".

## Strings

None new: "To Read" and "{} articles" were in `po/` already. The reader's date
now uses the row's formats (`%b %-d`), which have their pt_BR in `po/`.

## For the others

- B (what happens): the two Back buttons were one finding of the look and are
  fixed; no other. The toast of Undo in the Preferences depends on the core
  knowing the entry, which the harness had to say.
- C (keyboard, names, Portuguese): the shortcuts dialog says "Escape" where
  the spec says "Esc"; the pictures do not show tooltips, so those are for C.

## What was not proved

The tooltips (`shell-states`, `shell-archived`, the token's), the drag ghost, the
folder drop outline in a picture, the narrow Save menu, and everything later.
