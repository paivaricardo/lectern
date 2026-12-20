<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# TAR-077, part C: the keyboard, the names, Portuguese

The whole app used with the keyboard alone at 1400, 1024 and 400 sp; every
control with a name a screen reader can read; the app in Portuguese, looked at.
Branch `tar-077-c-keyboard`, cut from `b90778a`, with `stage-3` merged in
(`07e4563`) when TAR-076 arrived.

## How it is proved

All of it runs in `make test`, in the real window, on the headless display:

| Proof | File | What it does |
| --- | --- | --- |
| The names walk | `window/names_tests.rs` | Walks the widget tree of every screen, popover and dialog, in every state that can be reached (nine articles, online and offline, eight states of the sync, the dialogs of Preferences and of the folders, a toast), at three widths. Fails for an icon-only button with no accessible name or no tooltip, a field with no label, a tooltip that names a key different from `catalog.rs`, or a key with no action. A last test makes each fault on purpose and checks that the walk notices. |
| The keys | `window/keyboard_tests.rs` | Real key presses on the display: Tab reaches every control on screen, the arrows walk the areas, Esc gives the keyboard back, A/Delete/L/Undo/Move on the article leave it on a row, what is said by itself is said once. |
| The stage | `window/stage_tests.rs` | The whole window at one of the three widths, with the real core behind a scripted door. |
| Pictures in Portuguese | `window/portuguese_tests.rs` | Every screen at 400 sp and the main window at 1400 sp, in `_build/pictures-077/`. They do nothing unless asked (see "Portuguese"). |

## The table

How to read it. "Reached" is how the keyboard gets there; "Used" what is done
there; "Left" how it is left; "Keyboard after" where the keyboard is when it is
left. The first column marks the width where the row differs: W is 1400, M is
1024, N is 400. A row with no mark is the same at the three widths.

Rule that every row is checked against: the keyboard is never nowhere, never on
something that is not on screen, and after a popover or a dialog closes it is
back where the person was.

### The window

| Thing | Reached | Used | Left | Keyboard after | Proof |
| --- | --- | --- | --- | --- | --- |
| Area switcher (Discover, To Read, My Documents, Books) | Tab (one stop for the four) or Ctrl+1 to Ctrl+4 | Left and Right move among the areas, Space or Enter picks | Tab | next control | `the_arrows_walk_the_areas_when_the_keyboard_is_on_their_switcher`, `tab_reaches_every_control...` |
| W, M: sections pane | Tab, or F9 (M: opens it over the list) | Up and Down, Enter | Tab, Esc (M: closes the overlay) | the list (M) | `tab_reaches...` |
| N: Sections page | Alt+Left from the list, or Back | same as the pane | Enter on a row goes to the list | the first row of the list | `window::tests` |
| Sidebar rows (Inbox, Favorites, Archive, folders, tags) | Tab, then arrows | Enter | Tab | next row or list | `tab_reaches...` |
| "+" beside Folders | Ctrl+Shift+N (not a Tab stop on purpose) | opens New Folder | | see New Folder | `esc_gives_the_keyboard_back...` |
| Show All Tags / Show Fewer Tags | Tab | Enter | Tab | the button (it stays) | `tab_reaches...` |
| Sync button and its status line (bottom of the pane) | Tab, Ctrl+R | Enter | Tab | the button | `tab_reaches...` |
| W, M: Toggle Sidebar button | Tab, F9 | Enter | Tab | the button | `tab_reaches...` |
| N: Back buttons | Tab, Alt+Left | Enter | | the list's rows, not Back (fixed, `cbfb250`, `12f8a5b`) | `esc_in_the_article_of_the_narrow_window_goes_back_to_a_row_after_each_key` |
| Window buttons (close) | pointer only | | | | left to the toolkit |

### The list

| Thing | Reached | Used | Left | Keyboard after | Proof |
| --- | --- | --- | --- | --- | --- |
| Rows | Tab, J and K, arrows | Enter opens the article, A, L, T, Delete, Ctrl+O, Ctrl+L, Ctrl+Z | Tab | the row | `after_each_key_on_the_article...` |
| Search button and bar | Ctrl+F, or Tab | type; Down goes to the results | Esc | the row that had it (or the search button) | `esc_gives_the_keyboard_back_to_where_each_popover_and_dialog_took_it_from` |
| Search entry | Ctrl+F | type | Esc closes the search | where the person was | same |
| Save an Article button, and its arrow | Tab, Ctrl+N | Enter; the arrow opens "Save Only in Lectern" | Esc | where the person was | same, `the_arrow_of_save_has_a_name...` |
| Main Menu button and popover | Tab, F10 | Up/Down, Enter | Esc | where the person was (fixed, `6d5c360`) | same |
| Empty and "coming later" pages | Tab reaches nothing (no control) | | | the pane | `tab_reaches...` |
| Result count and "No results" | not a control | said once, Low priority | | | `the_results_of_a_search_are_counted_aloud_once...` |

### The article

| Thing | Reached | Used | Left | Keyboard after | Proof |
| --- | --- | --- | --- | --- | --- |
| Text | Enter on a row, or J and K | arrows, Page Up and Down, Space | Alt+Left or Esc (N) | the row (fixed) | `esc_in_the_article...` |
| Archive, Favorite, Edit Tags buttons (W, M: header; N: bar at the bottom) | Tab, A, L, T | Enter | Tab | the button, or the row after A and Delete | `after_each_key_on_the_article...` |
| More Actions button and menu | Tab then Enter (no key on purpose) | Open in Browser, Copy Link, Move to Folder, Delete | Esc | the button | `esc_gives_the_keyboard_back...` |
| Edit Tags popover | T | type, Enter adds, Tab to the recent ones | Esc | the article | same |
| Move to Folder popover | More Actions, Move to Folder | arrows, Enter | Esc | the More Actions button | `after_each_key...` (Move) |
| Pages with no text, not downloaded, damaged, could not open | the page's own button ("Open in Browser", "Download Again") by Tab | Enter | | the button | `names_tests` (every article) |
| "You read further" band: Go There and Close | Tab | Enter | Close button | the article | `the_band_of_another_device...` |

### Dialogs, banners, toasts

| Thing | Reached | Used | Left | Keyboard after | Proof |
| --- | --- | --- | --- | --- | --- |
| Preferences | Ctrl+, or the Main Menu | Tab, arrows, Enter | Esc | where the person was | `esc_gives_the_keyboard_back...` |
| Connect Instapaper, token field, Disconnect, the question about the saved articles, Connect a Different Account | Tab in Preferences | Enter | Esc, Cancel | the control in Preferences | `names_tests` (names), `esc_on_each_question...` |
| Keyboard Shortcuts | Ctrl+? (typed with Shift on a real keyboard) | search field first, arrows | Esc | where the person was | `esc_gives_the_keyboard_back...` (by the action; the key itself cannot be typed on Broadway) |
| About | Main Menu | Tab | Esc | where the person was | `names_tests` |
| New Folder | Ctrl+Shift+N | type, Enter creates | Esc, Cancel | where the person was | `esc_gives_the_keyboard_back...` |
| Rename Folder, Rename Tag | the menu of the row (see the fault below) | type, Enter | Esc, Cancel | the row | `esc_on_the_dialog_of_a_folder_or_a_tag_gives_the_keyboard_back_to_its_row` |
| Menu of a folder or a tag (Rename, Move Up, Move Down, Delete) | Menu or Shift+F10 on the row | arrows, Enter | Esc | the row | `the_menu_of_a_row_opens...`, `the_lines_of_the_menu...` |
| Offline banner | not a control, said once when it appears | | | | `names_tests` (names), see "Announcements" |
| Banner "Instapaper needs a new token" in the status line | not a control, said once | | | | `names_tests` |
| Toast with Undo | Ctrl+Z (also Tab to the button for the 5 s it lasts) | Enter | closes by itself | where it was | `window::undo_tests` |
| Toast with Show or Try Again | Tab | Enter | closes by itself | where it was | `names_tests` |
| Toast: announced | the toolkit says the title; the app says a long one, which has a label in its place | | | | `a_toast_is_an_alert...`, `a_long_toast_is_said_once_by_the_app...` |
| Long toast, N | | read in full in as many lines as it takes (fixed, `f832d46`) | | | `a_long_toast_is_read_in_full_in_the_narrow_window` |

## Faults found

Fixed, one commit each, the test first:

1. The search entry had a placeholder and no accessible label: a screen reader
   said "edit text". `ca2edda`, `list/search.rs`.
2. The arrow of the Save button had a tooltip and no accessible name (the name
   of a split button does not reach its inner menu button). `c23b4ad`,
   `save/mod.rs`.
3. N: A (or Delete, Move, Undo) inside the article and then Esc left the keyboard on
   the Back button of the list, not on a row; Enter then opened the sections.
   `cbfb250` and `12f8a5b`, `window/mod.rs`. Proved at 400 and 1024 and 1400
   for Archive, Favorite, Delete, Archive and Undo, Move to Folder.
4. F10 and then Esc left the keyboard on the Main Menu button, not where it was.
   `6d5c360`, `window/main_menu.rs` and `list/mod.rs`.
5. The date in the head of an article was always in English and in the American
   order ("January 07, 2025"), whatever the language. `cc0affc`,
   `reader/head.rs`. It needs one new line in `po/` (see below).
6. N: the toast of a sync notice (two sentences) was cut with an ellipsis, so the
   reason was never read ("O Instapaper não aceitou uma exclusão. ..."). A toast
   longer than 28 letters is now a label that wraps. `f832d46`, `window/mod.rs`.
   Short toasts are as they were.

Corrected by the review, each with a test that fails without it:

- The menu of a sidebar row does open with Menu and Shift+F10 (the toolkit opens it
  for the row that is selected, wide, and for the row in focus, narrow). But its first
  line can turn insensitive as it opens (Move Up, on the first folder), and then the
  window gave the keyboard to the list behind the menu.
- N: Esc on that menu left the keyboard on the first row and not on its own.
- Esc on the main menu selected what was typed in the search; a dialog opened from it
  left the keyboard on the menu button.
- Closing a toast with its button, or the "You read further" band, left the keyboard on
  the first button of the window, or on a label of the text.
- N: the toast covered the bar of the article's buttons.
- A toast longer than 28 letters was silent for a screen reader, which heard only "A
  toast appeared".
- The header of the list kept the name and the count of the last section on Discover, My
  Documents and Books.
- W: "Documentos" was cut in the area switcher: the pane now grows to the longest name.

Not corrected, for the manager or for the other parts:

- N: the list page has two Back buttons side by side in the header (the list's own and
  the one of the navigation view), and the article page has Back in the header and
  in the bar at the bottom. Part A (look).
- libadwaita's own buttons (the back button of the navigation view, the controls of
  the sheet, the eye of the password row, the toggle of the search in Preferences) have a
  name or a tooltip from the toolkit but not the key's name; the walk accepts them.
- The Preferences title and the About and Shortcuts texts come from libadwaita's
  catalog, which the pictures do not load (they were in English in the pictures
  only).

## Not proved

- Ctrl+? opens Keyboard Shortcuts: Broadway has no shifted key. The action is
  proved; the key's name in the tooltip is proved against the catalog.
- The toasts with Show and Try Again: they are reachable by Tab, but no test presses
  Enter on them.
- What a real screen reader says: only that the names, the roles and the
  announcements exist, not how Orca reads them.

## Announcements

What appears by itself is said once, and `status::announce::said()` reads it:
the number of results of a search ("2 results", Low priority), the title of the
article that comes (Medium, 700 ms after the notice, decided), the offline banner
and the token that stopped (once, when they appear), "Enter a web address". A toast
is announced by the toolkit with its title, so the app says nothing on top of it; a
long one has a label and no title, and the app says its sentence.
Proved by `keyboard_tests::the_results_of_a_search_are_counted_aloud_once...` and
`a_toast_is_an_alert...` and `a_long_toast_is_said_once_by_the_app...`.

## Portuguese

The catalog compiles with 329 messages and nothing untranslated or fuzzy, plurals
included (`msgfmt --statistics`). To see the pictures:

```text
mkdir -p _build/locale/en_GB/LC_MESSAGES
build-aux/sdk-exec.sh msgfmt -o _build/locale/en_GB/LC_MESSAGES/lectern.mo po/pt_BR.po
make test TEST_ARGS="-p lectern-gtk window::portuguese_tests --config 'env.LC_ALL=\"en_GB.utf8\"'"
```

(the SDK has no `pt_BR` locale, so the catalog of `pt_BR` is installed as `en_GB`
for the run; what comes from the toolkit stays in English, and the month in a date
too.) Pictures: `_build/pictures-077/pt-narrow-<screen>-<state>.png` (state is
`account`, `none`, `offline` or `token`), `pt-narrow-article-<title>-<online|offline>.png`,
`pt-narrow-notice-*`, `pt-wide-inbox.png`, `pt-wide-article.png`.

Looked at, and fine: the three pages of the narrow window, the sections with and
without account, the main menu, Save, Preferences in its four states, New
Folder, the lists, the empty and the "coming later" pages, the nine articles, the
Undo toast. Nothing is in English that the app owns (the Instapaper button name
"Generate access token" is theirs). Nothing else is cut.

### What to change in `po/pt_BR.po`

Each is the exact `msgid` and the new `msgstr`. In order of what the person feels.

1. `Search Results`: cut in the header at 400 sp ("Resultados da ...").
   `Resultados`
2. `Documents` (the label in the area switcher): stays `Documentos`, now that the
   pane grows to it.
3. `Instapaper does not accept it.`: said after a sentence about an article, a
   favorite, a move, so "a" is the wrong gender half the time, and "O Instapaper"
   twice in a row. `Isso não é aceito pelo Instapaper.`
4. `It is no longer on Instapaper.`: `Isso não está mais no Instapaper.`
5. `It failed ten times, while the rest went through.`:
   `Falhou dez vezes, enquanto o resto foi aceito.`
6. `Link copied`: the action is "Copiar endereço". `Endereço copiado`
7. `A popover, a search, a panel, Zen mode, then fullscreen`: "popover" is not
   Portuguese. `Um menu suspenso, uma busca, um painel, o modo Zen e, por fim, a tela cheia`
8. `Close One Thing at a Time`: `Fechar uma coisa de cada vez`
9. `You’re offline. Changes sync when you reconnect.`:
   `Você está sem conexão. As alterações serão sincronizadas quando você se reconectar.`
10. `On Instapaper’s site, create an app, open it and choose Generate access token. It is shown only once, so copy it right away.`:
    `No site do Instapaper, crie um aplicativo, abra-o e escolha “Generate access token”. Ele aparece uma só vez, então copie-o logo.`
11. `Add the tag to an article with Edit Tags, or press T, and the article appears here.`:
    `Adicione a etiqueta a um artigo com Editar etiquetas ou pressionando T, e ele aparece aqui.`
12. `Lectern downloads an archived article when you open it. Open this one again when you are back online.`:
    `O Lectern baixa um artigo arquivado quando você o abre. Abra este de novo quando estiver online.`
13. `Lectern Could Not Start`: `O Lectern não conseguiu iniciar`

To add (new in the code, `reader/head.rs`, `cc0affc`): the date in the head of an
article.

```text
msgctxt "the date of an article, in its head"
msgid "%B %-d, %Y"
msgstr "%-d de %B de %Y"
```

(`make po` will find it and put the reference.)

One line, not a translation: `translator-credits` is "john peter sa", inherited from Cauldron.
