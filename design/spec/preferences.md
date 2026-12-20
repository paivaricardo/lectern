<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# The preferences

The preferences dialog (Accounts, Reading, General), the Save button's menu
and the keyboard shortcuts dialog. Instapaper and the feed service are both
optional (DEC-020, DEC-024): Lectern works whole without them, and each can
come and go without losing an article. Status: approved by the owner on
2026-12-12 (DEC-061).

- Mockup: [`design/mockups/preferences.html`](../mockups/preferences.html),
  opened straight from disk in any recent browser.
- Screenshots: [`design/screenshots/preferences/`](../screenshots/preferences/).
- Foundation: the shell's ([shell.md](shell.md)), plus
  [`preferences.css`](../mockups/preferences.css) and
  [`preferences.js`](../mockups/preferences.js).

## Principles

1. **One dialog, three short pages.** Everything is a stock libadwaita row.
   What a person changes once (the feed service, custom fonts) sits one
   subpage down.
2. **Changes apply at once.** There is no Save or OK in the dialog. An
   address applies with its row's own Apply button, or Enter.
3. **Undo instead of asking.** Disconnecting and removing a font act at once
   and show a toast with Undo. Only one thing here asks first: replacing the
   Instapaper account, because it removes articles.
4. **Say what happens to the articles.** Every account state tells, in the
   group's description, where the articles are and what still syncs.
5. **Only a refusal is a wrong secret.** No connection, or a server that
   does not answer, never turns a token or a password red.

## Widgets

| Piece                  | Widget                          | Notes                                   |
| ---------------------- | ------------------------------- | --------------------------------------- |
| The dialog             | `AdwPreferencesDialog`          | `search-enabled`; content width 640 (the default), content height 700 |
| Pages                  | `AdwPreferencesPage`            | Accounts, Reading, General, in this order, each with an icon |
| Groups                 | `AdwPreferencesGroup`           | a title, and a description where one is needed |
| Feed Service, Custom Fonts | `AdwNavigationPage` pushed with `push_subpage` | opened by an activatable `AdwActionRow` with a "go next" arrow |
| Get a Token, How to Set Up Docling | activatable `AdwActionRow` | an external link icon; opens the browser with `GtkUriLauncher` |
| Personal Token, API Password | `AdwPasswordEntryRow`     | brings its own Show Password / Hide Password button |
| Search Address, Service Address | `AdwEntryRow`          | `.error` while invalid, with `show-apply-button` off: the widget has no insensitive Apply |
| Server Address, User Name | `AdwEntryRow`                | no Apply: Connect takes them            |
| Connect, Disconnect    | `AdwButtonRow`                  | `.suggested-action`, `.destructive-action` |
| On and off             | `AdwSwitchRow`                  |                                         |
| Choices                | `AdwComboRow`                   | font names are drawn in their own face, with a list item factory |
| Numbers                | `AdwSpinRow`                    | its `output` and `input` signals turn the value into words ("Indent", "65 characters") and back; for Size, whose steps are not even, the adjustment counts them and a typed number takes the nearest |
| Background             | `AdwActionRow` with the reader popover's swatches | the same widget as in Reading Settings, 32 px wide and with the names in the tooltips |
| Layout                 | `AdwActionRow` with an `AdwToggleGroup` | Scrolled, Paged, Two Columns    |
| Account                | `AdwActionRow` with an `AdwAvatar` prefix | 32 px; a Sync Now button as suffix |
| Another account        | `AdwAlertDialog`                | over the preferences                    |
| Toasts                 | the dialog's own `add_toast`    | the window's overlay is behind the dialog |
| Save                   | `AdwSplitButton` in the Save popover | its menu holds "Save Only in Lectern" |
| Shortcuts              | `AdwShortcutsDialog`            | from `shortcuts-dialog.ui`, opened by `app.shortcuts` |

The sheets and rows follow libadwaita 1.10's own sizes: page clamp 600,
24 between groups, boxed rows at least 50 high.

## Accounts

### Instapaper

**Where the token comes from.** Lectern signs in with a personal token, never
with a password. Instapaper's documentation
([Authentication](https://www.instapaper.com/developers/overview/authentication),
read on 2026-12-12) settles it:

- A person registers an application on Instapaper's site, opens it and
  chooses "Generate access token". The token is shown once, does not expire,
  and can be regenerated or revoked there.
- Signing in with email and password (xAuth, API 1) is deprecated and will
  be removed on September 30, 2027. The inherited code uses it, so it has to
  change.

The **Get a Token** row opens `https://www.instapaper.com/developers/applications`
in the browser. Its subtitle gives the steps and the warning: "On Instapaper's
site, create an app, open it and choose Generate access token. It is shown
only once, so copy it right away."

| State        | The group shows                                                   |
| ------------ | ----------------------------------------------------------------- |
| Disconnected | Get a Token, Personal Token and Connect, which is insensitive while the field is empty |
| Connecting   | the token insensitive, with a spinner as suffix; the button reads "Connecting…" |
| Refused      | the token row in `.error`, the text kept for correction, and the toast "Instapaper did not accept this token"; typing clears the error |
| Offline      | nothing red, the text kept, and the toast "You're offline" with Try Again |
| Not answering (no answer, or a server error) | the same, with the toast "Instapaper is not answering" |
| Connected    | the account with the time of the last sync and Sync Now, the switch, and Disconnect |
| Token stopped working | the account with a warning icon, "Instapaper no longer accepts the token", the three rows for a new token, with "Connect Again", and Disconnect |
| Disconnected, with copies | the first state, with a description that names the account, says its articles stay as local copies and how many changes wait |

The two Try Again toasts stay until they are closed: they are the only trace
of what happened.

**A connected account that cannot reach Instapaper** stays connected and shows
no error. The changes wait, and the subtitle keeps the time of the last sync.

**A token that stops working** (Instapaper answers 401, because the token was
regenerated or revoked) pauses the sync and loses nothing. The area status in
the sections pane reads "Instapaper needs a new token", with a button that
opens this page, and the Save popover says "Goes to Instapaper once it is
connected again". A new token for the same account resumes; one for another
account asks, as below.

**The secrets.** Instapaper's token and the feed service's API password live
in the keyring and nowhere else. Both fields go back to bullets and empty on
success and when the dialog closes.

**Closing the dialog while connecting** cancels the attempt and discards the
token. An answer that arrives later is ignored.

**Sync To Read with Instapaper** turns on whenever an account connects, the
same one included. Off pauses everything and keeps the account: nothing goes
to Instapaper, Sync Now is insensitive, the area status reads "Not syncing
with Instapaper", and new articles stay in Lectern. Its subtitle says what
the current position does:

- on: "Articles you save also go to Instapaper. Progress, favorites,
  archive, tags and highlights sync both ways."
- off: "Nothing goes to Instapaper. What you change in its articles waits
  until you turn this on again."

What waits is every change to an article that is on Instapaper: archive,
favorites, tags, folder and progress. It goes when the switch is on again,
or when the same account connects again (DEC-056). An article saved with the
switch off is only in Lectern, and nothing waits for it.

**Disconnect removes nothing** (DEC-053). It acts at once, with an Undo
toast:

1. With the switch on, Lectern tries to send the queued changes first. What
   does not go waits for the same account. With the switch off, nothing is
   sent: all of it waits.
2. The articles stay in Lectern as local copies, no longer synced.
3. The disconnection is recorded on disk at once. The token is deleted from
   the keyring when the Undo toast closes (closing the dialog closes it),
   when the app quits, or at the next start if one was left over.
4. Undo brings back the account and the position of the switch, with no new
   token.
5. Starting a new connection closes the toast and finishes the disconnection
   first, so Undo can never bring back an account over another one.

**The same account again** resumes where it stopped: the waiting changes
go, and nothing is duplicated or deleted. Lectern asks nothing. It
recognizes the account by Instapaper's user ID, not by the address, which
can change.

**A different account** replaces the previous one's articles, after a
confirmation (DEC-053). The question appears once Instapaper accepts the
token, since only then does Lectern know whose it is; behind it, the group
still reads "Connecting…":

> **Connect a Different Account?**
>
> The 214 articles from helena.varga@example.org will be removed from
> Lectern. They stay on Instapaper, but 3 changes that were not sent yet
> will be lost.
>
> What is only in Lectern stays, such as articles that were never sent.
>
> [Cancel] [Remove and Connect]

- **An article saved but never sent exists only in Lectern**, so it is not
  removed: it stays as a local article. The alert counts only what really
  leaves. In the mockup, 5 changes wait; 2 of them are such articles, so 3
  would be lost.
- Both numbers are real counts, with plural forms. Without changes to lose,
  the second sentence is just "They stay on Instapaper."
- **Cancel** is the default and the close response (Esc). Nothing changes:
  the new token is discarded, and the copies and the waiting changes stay.
- **Remove and Connect** is the destructive response.
- **The folders** go the same way. One that is left empty leaves with its
  articles. One that still holds local articles stays, as a local folder, and can
  then be renamed. So does a folder that never reached Instapaper, even when it is
  empty: it exists only in Lectern. None of them shows in the alert, which counts
  articles.

### What the account decides elsewhere

These rules belong to other screens; they are written here because the
account creates them.

- **Folders** (DEC-052): only folders local to Lectern can be renamed, and an
  article on Instapaper goes only into a folder on Instapaper. How the menu, Move to
  Folder… and the drag say it is in [the shell](shell.md#folders).
- **What is there offline** (DEC-055): everything not archived, plus the
  Favorites; the rest of the Archive when it is opened. See [the
  shell](shell.md#what-is-there-offline).
- **Save to My Documents** (DEC-054, a later stage) makes a native local
  copy; the original stays on Instapaper. It never moves an article out of
  To Read.

### Feed Service

One row under Instapaper: "None. Lectern checks each site itself.", or the
service and its server ("FreshRSS at rss.example.org"). It opens a subpage:

- Service: FreshRSS or Miniflux, both through the Google Reader API.
- Server Address, User Name and API Password. The group's description
  changes with the service, because in both the password is not the one for
  signing in:
  - FreshRSS: "Use the API password from your FreshRSS profile, not the one
    you sign in with."
  - Miniflux: "Use the Google Reader user name and password from Miniflux's
    integrations, not the ones you sign in with."
- Connect, insensitive until the address is valid and the other two fields
  have text.

| State        | The subpage shows                                                 |
| ------------ | ----------------------------------------------------------------- |
| Connecting   | the four rows insensitive, a spinner in the password's, and "Connecting…" |
| Bad address  | the address in `.error` once the field is left, and the description "The server address is a web address, such as https://rss.example.org." |
| No service there (the server answers, but not the API) | the address in `.error`, the toast "No FreshRSS at this address", and a description that says which address to use |
| Refused      | User Name and API Password in `.error`, and the toast "FreshRSS did not accept this user name or password" |
| Unreachable  | nothing red, and the toast "rss.example.org is not answering" with Try Again |
| Connected    | the server, the last sync, Sync Now and Disconnect                |

- An address is valid when it is an `http` or `https` URL with a host.
  Without a scheme, Lectern adds `https://`.
- Leaving the subpage or closing the dialog cancels the attempt and empties
  the password. The address and the user name stay for the next try.
- A connected service that later refuses the password behaves as Instapaper
  does with a token that stopped working: a warning, the same fields with
  the address and the name filled in, and the changes wait.
- Disconnect follows Instapaper's rules: at once, with Undo, and the password
  leaves the keyring when the toast closes.

## Reading

This page holds the reader's settings, with the names, the order and the values of
its popover; [the reader](reader.md#reading-settings) owns the fonts, the ranges
and the defaults. It adds the subpage for custom fonts, the search engine and
Docling.

| Group       | Row                     | Control                                        |
| ----------- | ----------------------- | ---------------------------------------------- |
| Appearance  | Background              | the five swatches: System, Light, Sepia, Dark, Black |
|             | Size                    | spin, the reader's ten sizes, 70% to 200%      |
|             | Font                    | combo: the six embedded fonts, System Font, then the custom ones |
|             | Layout                  | Scrolled, Paged, Two Columns                   |
| Text Layout | Line Height             | spin, 1.2 to 2.2                               |
|             | Paragraph Spacing       | spin, 0 to 2; 0 reads "Indent"                 |
|             | Word Spacing            | spin, −10% to +50%; 0 reads "Normal"           |
|             | Letter Spacing          | spin, −2% to +10%; 0 reads "Normal"            |
|             | Column Width            | spin, 45 to 90 characters                      |
|             | Margins                 | spin, 12 to 72 px                              |
|             | Justify, Hyphenate      | two switches                                   |
| Advanced    | Heading Font            | combo: Same as Text, then the fonts of Font    |
|             | Code Font               | combo: System Monospace, then the custom ones  |
|             | Custom Fonts            | opens the subpage                              |
| Web Search  | Search Engine           | DuckDuckGo (default), Startpage, Ecosia, Google, Bing, Custom |
|             | Search Address          | only with Custom                               |
| Docling     | Convert PDFs with Docling | switch, off by default                       |
|             | Service Address         | `http://localhost:5001`, with a status icon    |
|             | How to Set Up Docling   | opens the guide in the browser                 |

- **Custom Fonts** lists the fonts the owner added, each with a button to
  remove it (with Undo), and two ways to add one: Choose an Installed Font… (GTK's
  font dialog) and Import a Font File… (the file chooser, for `.ttf`,
  `.otf` and `.woff2`). Lectern copies an imported file. Removing a font in
  use returns the text to the default one.
- **Search Address** must be a web address with `%s`, which stands for the
  selected text. Without it the row is in `.error` and has no Apply button:
  `AdwEntryRow` cannot make Apply insensitive, so Lectern turns
  `show-apply-button` off while the text is invalid, and Enter does nothing.
  Service Address works the same way. The group's description explains `%s`
  only while Custom is chosen.
- **Docling** converts in the background whenever the service answers.
  Turning the switch on, or applying an address, checks the service; the
  icon beside the address tells the result, with a tooltip: a spinner
  ("Looking for Docling…"), a check ("Docling Is Running") or a warning
  ("No Docling Service at This Address"). A missing service is not an
  error: Lectern's own converter does the work.

## General

| Group    | Row                | Control                                          |
| -------- | ------------------ | ------------------------------------------------ |
| Updates  | Check for New Items | Every 15 Minutes, 30 Minutes (default), Hour, 3 Hours; Once a Day; Manually. A site can have its own interval ([Discover's spec](discover.md)) |
| Discover | Days to Keep Items | spin, 1 to 60, 7 by default: items that are not saved leave Discover after this time. The end of Discover's list names the number |
| Storage  | Cache              | its size and Clear; only pages and images from Discover, never a saved article |

The light and dark style is in Main Menu, not here.

## Search in the dialog

The magnifier in the header, or Ctrl+F, turns the title into a search entry.
Results are rows with the page and group below ("Reading → Advanced");
activating one opens the page at that row. With none: "No Results Found",
"Try a different search". This is `AdwPreferencesDialog`'s own search: rows
only need good titles and subtitles.

## The Save popover

Opened by "+" in the list's header, or Ctrl+N.

- **Connected, with sync on:** a split button. Save also sends the article
  to Instapaper, as the caption says ("Also goes to Instapaper"). The
  arrow's menu has one item, "Save Only in Lectern".
- **Otherwise:** a plain Save and no caption. There is nowhere else to
  save to.

Enter in the field is Save. The toast is "Article saved" or "Article saved
in Lectern", with Undo.

## Keyboard shortcuts

The dialog (Ctrl+?, or Main Menu) has a search entry as its title and
eight sections. With at least four sections and twenty shortcuts,
`AdwShortcutsDialog` starts with a row of buttons, one per section, that
scroll to it.

This is the one table of every shortcut in the app, and the source for
`shortcuts-dialog.ui`. It does not decide the keys: each section follows the spec
that owns it, and changes with it.

- General, Navigation and Items: [the shell](shell.md), and this spec for
  Preferences and Keyboard Shortcuts;
- Discover: [its spec](discover.md#triage-and-the-keyboard);
- Reading: [the reader](reader.md#keyboard-shortcuts);
- Annotations and Note Editor: [the annotations](annotations.md#shortcuts);
- Books: the Books stage.

| Section     | Action                               | Keys                             | Below it in the dialog                                  |
| ----------- | ------------------------------------ | -------------------------------- | ------------------------------------------------------- |
| General     | Save an Article…                     | `Ctrl+N`                         | In To Read                                              |
|             | Sync Now                             | `Ctrl+R`                         | Instapaper, the feed service and your subscriptions     |
|             | Main Menu                            | `F10`                            |                                                         |
|             | Preferences                          | `Ctrl+,`                         |                                                         |
|             | Keyboard Shortcuts                   | `Ctrl+?`                         |                                                         |
|             | Close One Thing at a Time            | `Esc`                            | A popover, a search, a panel, Zen mode, then fullscreen |
|             | Close Window                         | `Ctrl+W`                         |                                                         |
|             | Quit                                 | `Ctrl+Q`                         |                                                         |
| Navigation  | Discover                             | `Ctrl+1`                         |                                                         |
|             | To Read                              | `Ctrl+2`                         |                                                         |
|             | My Documents                         | `Ctrl+3`                         |                                                         |
|             | Books                                | `Ctrl+4`                         |                                                         |
|             | Toggle Sidebar                       | `F9`                             |                                                         |
|             | Next Item                            | `J`                              |                                                         |
|             | Previous Item                        | `K`                              |                                                         |
|             | Open the Item                        | `Enter`                          | In the list                                             |
|             | Search                               | `Ctrl+F`                         | In the list                                             |
|             | Context Menu                         | `Menu` / `Shift+F10`             | Of the folder, the site or the text in focus            |
|             | Back                                 | `Alt+Left`                       |                                                         |
| Items       | Archive                              | `A`                              | On an archived article, Move to Inbox                   |
|             | Favorite                             | `L`                              |                                                         |
|             | Edit Tags                            | `T`                              |                                                         |
|             | Open in Browser                      | `Ctrl+O`                         | For a document, its original file                       |
|             | Copy Link                            | `Ctrl+L`                         |                                                         |
|             | Delete                               | `Delete`                         |                                                         |
|             | Undo                                 | `Ctrl+Z`                         | The last action, then the ones before it                |
|             | New Folder…                          | `Ctrl+Shift+N`                   | In To Read                                              |
| Discover    | Save to To Read                      | `S`                              |                                                         |
|             | Dismiss Item                         | `X`                              |                                                         |
|             | Dismiss Seen Items                   | `Shift+X`                        |                                                         |
|             | Next Site with New Items             | `Shift+J`                        |                                                         |
|             | Previous Site with New Items         | `Shift+K`                        |                                                         |
|             | Open the Preview or Go Down One Page | `Space`                          | At the end of the preview, the next item                |
|             | Go Up One Page                       | `Shift+Space`                    |                                                         |
|             | Close or Open a Group                | `Left` / `Right`                 | In the sidebar                                          |
|             | Add a Subscription…                  | `Ctrl+N`                         |                                                         |
| Reading     | Scroll                               | `Up` / `Down`                    | In Scrolled                                             |
|             | Previous Page                        | `Left`                           | In Paged and Two Columns                                |
|             | Next Page                            | `Right`                          | In Paged and Two Columns                                |
|             | Next Screen or Page                  | `Space` / `Page Down`            |                                                         |
|             | Previous Screen or Page              | `Shift+Space` / `Page Up`        |                                                         |
|             | Start of the Article                 | `Home`                           |                                                         |
|             | End of the Article                   | `End`                            |                                                         |
|             | Find in Article                      | `Ctrl+F`                         |                                                         |
|             | Next Match                           | `Ctrl+G`                         |                                                         |
|             | Previous Match                       | `Ctrl+Shift+G`                   |                                                         |
|             | Reading Settings                     | `R`                              |                                                         |
|             | Larger Text                          | `Ctrl+=`                         |                                                         |
|             | Smaller Text                         | `Ctrl+−`                         |                                                         |
|             | Reset Text Size                      | `Ctrl+0`                         |                                                         |
|             | Caret Browsing                       | `F7`                             | A cursor in the text, to select with the keyboard       |
|             | Fullscreen                           | `F11`                            |                                                         |
|             | More Actions                         | `F10`                            | In fullscreen                                           |
|             | Zen Mode                             | `Z`                              |                                                         |
| Annotations | Highlight                            | `H`                              | The selected text, in the last color used               |
|             | Highlight in a Color                 | `1` to `5`                       | Yellow, green, blue, pink, purple                       |
|             | Add Note                             | `N`                              |                                                         |
|             | Edit Note                            | `E`                              |                                                         |
|             | Look Up                              | `D`                              | The selected text                                       |
|             | Copy                                 | `Ctrl+C`                         | The selected text, or the passage of an annotation      |
|             | Copy Quote                           | `Ctrl+Shift+C`                   | With the author, the title and the link                 |
|             | Next Annotation                      | `]`                              |                                                         |
|             | Previous Annotation                  | `[`                              |                                                         |
|             | Open the Annotation                  | `Enter`                          | With a highlight in focus                               |
|             | Toggle Annotations                   | `Ctrl+Shift+A`                   |                                                         |
|             | Go to Passage                        | `Enter`                          | In the panel                                            |
|             | Delete Annotation                    | `Delete`                         | In the panel                                            |
| Note Editor | Add Text                             | `Ctrl+Shift+T`                   |                                                         |
|             | Add Image                            | `Ctrl+Shift+P`                   |                                                         |
|             | Add Sketch                           | `Ctrl+Shift+S`                   |                                                         |
|             | Add Mind Map                         | `Ctrl+Shift+M`                   |                                                         |
|             | Move Up                              | `Alt+Up`                         | The block in focus                                      |
|             | Move Down                            | `Alt+Down`                       | The block in focus                                      |
|             | Undo                                 | `Ctrl+Z`                         |                                                         |
|             | Redo                                 | `Ctrl+Shift+Z`                   |                                                         |
|             | Bold                                 | `Ctrl+B`                         | In text                                                 |
|             | Italic                               | `Ctrl+I`                         | In text                                                 |
|             | Link                                 | `Ctrl+K`                         | In text                                                 |
|             | Pen                                  | `P`                              | In a sketch                                             |
|             | Eraser                               | `E`                              | In a sketch                                             |
|             | Add Child                            | `Tab`                            | In a mind map                                           |
|             | Add Sibling                          | `Enter`                          | In a mind map                                           |
|             | Move Through the Map                 | `Left` / `Right` / `Up` / `Down` | In a mind map                                           |
|             | Edit Node                            | `F2`                             | In a mind map                                           |
|             | Delete Node                          | `Delete`                         | In a mind map                                           |
| Books       | Contents                             | `Ctrl+T`                         |                                                         |
|             | Add Bookmark                         | `Ctrl+D`                         |                                                         |

**The same key twice** is fine when the two can never answer at once. These are
all of them:

| Key                | Means                                              | What decides |
| ------------------ | -------------------------------------------------- | ------------ |
| `Ctrl+N`           | Save an Article…, Add a Subscription…              | the area |
| `Ctrl+F`           | Search, Find in Article                            | the focus: question 1 of [reader.md](reader.md#decided-with-the-owner) |
| `Ctrl+Z`           | Undo in To Read and in Discover, Undo in the note editor | the editor is a dialog over the rest |
| `Ctrl+C`           | Copy the selection, Copy Passage                   | what is selected or in focus |
| `F10`              | Main Menu, More Actions                            | fullscreen, where the main menu is not on screen |
| `Enter`            | the list, a highlight, the panel, a mind map       | the focus |
| `Delete`           | the article, an annotation, a node                 | the focus: the list or the page, a row of the panel, a node. With a highlight in focus or its popover open it does nothing (question 1 of [annotations.md](annotations.md#decided-with-the-owner)) |
| `Space`, the arrows, `Home`, `End` | the list, the tree, the page, the panel, a mind map | the focus |
| `E`, `P`           | Edit Note; Eraser and Pen                          | the canvas has the focus in the editor |

- When the single letters work is for each spec to say, since the focus decides:
  [To Read](shell.md#to-reads-keys),
  [Discover](discover.md#triage-and-the-keyboard),
  [the reader](reader.md#keyboard-shortcuts) and
  [the annotations](annotations.md#shortcuts). In no area do they act in a text
  field.
- `Ctrl+W` and `Ctrl+Q` are GNOME's and are not in the plan's list; the
  rest comes from the plan and the other specs.
- The names are those of the buttons and menus, ellipsis included. Tab, Shift+Tab
  and the keys of a text entry are GTK's own, and not listed.
- **Esc closes one layer at a time.** In the preferences: the popover or the
  alert, then the search, then the subpage, then the dialog. `Alt+Left` also
  leaves a subpage. So Close says "Close (Esc)" on the first page only. In the
  shortcuts dialog: the search's text, then the dialog.

## Breakpoints

All of them are libadwaita's own; nothing here needs a custom breakpoint.
They are in px, not sp, so a larger text size does not move them.

| Condition                     | Effect                                         |
| ----------------------------- | ---------------------------------------------- |
| window wider than 450 px and taller than 360 px | the dialogs float, centered, over a dimmed window |
| window at most 450 px wide or 360 px high | the dialogs are bottom sheets      |
| dialog at most 600 px wide    | the page switcher moves to a bar at the bottom, and the header reads "Preferences" |
| alert too narrow for its two responses | the responses stack, the first one at the bottom: Cancel goes below Remove and Connect |

## Accessibility

- Every icon-only button has a tooltip and an accessible name: Search,
  Close, Back, Sync Now, Show Password / Hide Password, Apply, More Save Options.
  Where there is one per row, the name is in it: "Remove Quire Serif".
- **One exception:** the minus and plus of a spin row. `AdwSpinRow` gives its
  buttons no tooltip and no way to set one; the row's title says what they
  change.
- Docling's status icon has its tooltip's text as accessible label, and a
  change is announced.
- Color never works alone: a refused token or password also shows a toast,
  and a bad address changes the description or takes Apply away.
- The alert opens with the focus on Cancel.

## Icons

Every icon of this screen, with its name, source, tooltip and shortcut, is in
[the list of symbolic icons](icons.md#preferences), and the mockup draws the same
ones. The pencil of an editable row, the two signs of a spin row, the eye of a
password and the person in the account's avatar come with their widgets.

## Decided with the owner

The owner approved the recommendation of each one on 2026-12-12 (DEC-061), and the
mockup follows it. The alternatives stay here as a record.

1. **What does turning sync on do with articles saved without it?** They were
   saved while there was no account, or with the switch off. Alternatives:
   (a) all of them stay local; (b) Lectern asks once, with the number of
   articles; (c) it sends them all. *Recommendation:* (b), leaving out what
   was saved with "Save Only in Lectern": that was a choice, and a switch
   should not undo it. The question would be an `AdwAlertDialog` with "Keep
   in Lectern" and "Send to Instapaper".
2. **Articles that hold rich notes, when another account connects.** Notes
   with images, sketches and mind maps exist only in Lectern, even when their
   article came from Instapaper. Alternatives: (a) those articles stay as
   local copies, outside the alert's count; (b) they leave with the others,
   and the alert counts the notes; (c) the notes stay without their article.
   *Recommendation:* (a): nothing the owner wrote is lost.
3. **The name of Ctrl+R.** The first drawings said "Sync Now" in To Read and
   "Refresh" in Discover, for one action. Alternatives: (a) "Sync Now"
   everywhere; (b) "Refresh" everywhere; (c) one name per area.
   *Recommendation:* (a), and every spec and mockup now has it: one action, one
   name, and "refresh" suggests reloading the article on screen.
4. **Local subscriptions when a feed service connects.** Alternatives:
   (a) ask: add the ones the server lacks, or keep only the server's list;
   (b) add them without asking; (c) the local ones stay apart, checked by
   Lectern itself. *Recommendation:* (a), with the number: the server is
   shared with other devices, and subscriptions added there show up on all of
   them. Disconnecting would mirror Instapaper's rule: the subscriptions
   stay, and Lectern checks each site itself again.
5. **Checking in the background,** after the window is closed. It is not in
   the plan, and the mockup has no row for it. Alternatives: (a) no: Lectern
   checks when it opens and while it is open; (b) a switch in General, off by
   default, through the background portal. *Recommendation:* (a) for now. (b)
   needs the system's permission, a process without a window and its own
   notifications, which is a task of its own.

What Ctrl+F searches, the list or the article, is question 1 of
[reader.md](reader.md#decided-with-the-owner).

## What the build keeps different (TAR-077)

- **In Stage 3 the dialog has the Accounts page alone**, so its header says
  "Preferences" where the drawing has the three tabs, the Feed Service row is
  not there, and the narrow dialog has no switcher at the bottom. They come with
  the Reading and General pages and the feed service.
- **The password dots of the token field** are the toolkit's, larger than the
  drawing's, the field has the focus ring while it is typed in, and its label is
  dimmed while it is empty.
- **The avatar of the account** takes its color from the name, as libadwaita
  does; the drawing's is a fixed green.
- **The shortcuts dialog has the sections that exist** (General, Navigation and
  Items), without the chips of the sections of the later areas.

## The mockup

Open `design/mockups/preferences.html`. The dialog is open; close it to
reach the window behind, whose "+", Main Menu and Reading Settings work. Main
Menu has a mockup-only toggle, Instapaper Connected. Connecting is a
timer, and the text typed, always invented, decides how it ends:

| Field          | Text                        | Plays                           |
| -------------- | --------------------------- | ------------------------------- |
| Personal Token | fewer than 8 characters     | a refused token                 |
|                | starting with `offline`     | no connection                   |
|                | starting with `down`        | Instapaper not answering        |
|                | starting with `other`, after Disconnect or with a token that stopped working | a different account |
| Server Address | with `down` in the host     | a server that does not answer   |
|                | with `blog` in the host     | no feed service there           |
| API Password   | fewer than 8 characters     | a refused password              |

Anything else connects.

URL parameters, besides the shell's `theme`, `accent`, `tooltip` and
`controls`:

| Parameter                     | Effect                                         |
| ----------------------------- | ---------------------------------------------- |
| `dialog=<name>`               | `preferences` (the default), `shortcuts`, `none` (the default when a popover is asked for) |
| `page=<page>`                 | `accounts`, `reading`, `general`               |
| `subpage=<name>`              | `feed-service`, `fonts`                        |
| `instapaper=<state>`          | `disconnected`, `kept` (with local copies), `connecting`, `refused`, `offline`, `connected`, `expired` (a token that stopped working) |
| `sync=off`                    | the sync switch off                            |
| `feeds=freshrss` / `miniflux` | a connected feed service                       |
| `feeds=<state>`               | with `subpage=feed-service`: `connecting`, `refused`, `unreachable`, `noservice`, `badaddress` |
| `alert=other-account`         | the question before another account connects    |
| `docling=on` / `missing`      | Docling on, running or not found               |
| `engine=custom`               | a custom search engine                         |
| `layout=paged` / `two`        | another layout                                 |
| `combo=<key>`                 | one combo row's popover open (`font`, `engine` …) |
| `search=<text>`               | a search in the open dialog                    |
| `scroll=<0..1>`               | scroll the open page                           |
| `popover=save-popover` / `main-menu` | a popover of the window behind; `savemenu=open` adds the split button's menu |
| `toast=disconnected`          | the Undo toast, which stays                    |

The screenshots in `design/screenshots/preferences/` come from
`design/mockups/screenshot.sh` (headless Firefox):

```sh
design/mockups/screenshot.sh design/mockups/preferences.html design/screenshots/preferences \
  "preferences-accounts-light 1400x900 theme=light" \
  "preferences-accounts-dark 1400x900 theme=dark" \
  "preferences-accounts-connected-light 1400x900 theme=light&instapaper=connected" \
  "preferences-accounts-connected-dark 1400x900 theme=dark&instapaper=connected&feeds=freshrss" \
  "preferences-accounts-refused-light 1400x900 theme=light&instapaper=refused" \
  "preferences-accounts-offline-dark 1400x900 theme=dark&instapaper=offline" \
  "preferences-accounts-expired-light 1400x900 theme=light&instapaper=expired" \
  "preferences-accounts-undo-dark 1400x900 theme=dark&instapaper=connected&toast=disconnected" \
  "preferences-other-account-light 1400x900 theme=light&alert=other-account" \
  "preferences-other-account-dark 1400x900 theme=dark&alert=other-account" \
  "preferences-feed-service-light 1400x900 theme=light&instapaper=connected&subpage=feed-service" \
  "preferences-feed-service-address-light 1400x900 theme=light&subpage=feed-service&feeds=badaddress" \
  "preferences-feed-service-refused-dark 1400x900 theme=dark&subpage=feed-service&feeds=refused" \
  "preferences-reading-light 1400x900 theme=light&page=reading" \
  "preferences-reading-dark 1400x900 theme=dark&page=reading&combo=font" \
  "preferences-reading-end-light 1400x900 theme=light&page=reading&engine=custom&docling=on&scroll=1" \
  "preferences-reading-end-dark 1400x900 theme=dark&page=reading&docling=missing&scroll=1" \
  "preferences-fonts-dark 1400x900 theme=dark&page=reading&subpage=fonts" \
  "preferences-general-light 1400x900 theme=light&page=general" \
  "preferences-general-dark 1400x900 theme=dark&page=general" \
  "preferences-search-light 1400x900 theme=light&search=font" \
  "preferences-shortcuts-light 1400x900 theme=light&dialog=shortcuts" \
  "preferences-shortcuts-dark 1400x900 theme=dark&dialog=shortcuts&scroll=1" \
  "preferences-save-menu-light 1400x900 theme=light&instapaper=connected&popover=save-popover&savemenu=open" \
  "preferences-save-menu-dark 1400x900 theme=dark&instapaper=connected&popover=save-popover&savemenu=open" \
  "preferences-save-plain-light 1400x900 theme=light&popover=save-popover" \
  "preferences-narrow-accounts-light 400x800 theme=light&instapaper=connected" \
  "preferences-narrow-accounts-dark 400x800 theme=dark" \
  "preferences-narrow-reading-dark 400x800 theme=dark&page=reading" \
  "preferences-narrow-shortcuts-light 400x800 theme=light&dialog=shortcuts" \
  "preferences-narrow-other-account-dark 400x800 theme=dark&alert=other-account" \
  "preferences-narrow-save-menu-light 400x800 theme=light&instapaper=connected&popover=save-popover&savemenu=open&controls=all"
```

All content in the mockup is made up: the accounts, servers, fonts and
articles are fictional, and no token or password is real.
