<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# HANDOFF

The living record of the project, updated by the manager at the end of each cycle. Last
update: 2026-12-20, 17:30. Whoever continues starts at the checkpoint below, then reads
[OPERACAO.md](OPERACAO.md) (how the work is run), [AGENTS.md](AGENTS.md) (the rules),
[DESIGN.md](DESIGN.md) (the quality bar) and the hub of the planning vault that `AGENTS.md`
names (the plan, in Portuguese).

## Checkpoint of 2026-12-20, 17:30: an orderly pause until next week

**The owner asked for a pause** at the end of 2026-12-20, to save the credits of the Claude
plan; the work goes on the week after. Nothing runs: every agent was stopped, every worktree is
clean, and what each one left is below and in its plan ("Where this stopped").

**The new reader is in the app.** The article is drawn by the page of `reader/` in WebKitGTK,
closed by the nine layers of DEC-072, with its comforts: seven fonts that travel with the app
(Literata, Newsreader, Source Serif, Charis, Inter, Atkinson Hyperlegible Next, Lexend), fonts
of the system and imported ones, size, spacing, margins, width, alignment, hyphenation,
backgrounds, and three layouts (Scrolled, Paged, Two Columns), in the popover of the header (R)
and in Preferences.

**Installed on 2026-12-20, 17:25**, for the owner's week of use: Lectern Devel, Flatpak commit
`166d8b7c`, built from `stage-4` at `21cc77f`, with the translations of the same minute. To go
back to the version of the morning (the end of Stage 3), with the app closed:

```sh
flatpak update --user --commit=c41fcfb4a092b2b47f90994250f3f7b68d0047e2dbc5809fe310b57bdbcde411 io.github.paivaricardo.Lectern.Devel
```

If the local repository no longer has that commit, `make install` from a checkout of `main` at
`8295be0` does the same. The library is the same in both: the schema of the database did not
change, so going back and forth loses nothing.

| Front | State | Branch |
| ----- | ----- | ------ |
| TAR-088, 089, 091, 092 contract, protocol, scheme, page of the article | Merged | `stage-4` |
| TAR-093, 094 settings, fonts and progress in the core | Merged | `stage-4` |
| TAR-096 to 101 the page, the view, the reader in the window | Merged | `stage-4` |
| TAR-105, 106 the popover, the fonts and Preferences | Merged | `stage-4` |
| TAR-080 the tests that counted on a fast machine | Approved and merged; on `main` with the push of 2026-12-20 | `tar-080-slow-tests` |
| TAR-095 the look-up in the core | Paused | `tar-095-look-up` (ceb030f) |
| TAR-103 the bar of the selection; the look-up popover | Paused | `tar-103-selection-bar` (c580058), `tar-103-look-up-popover` (84a3b3f) |
| TAR-104 the find bar and the page buttons | Paused | `tar-104-find-bar` (95ca8ba) |
| TAR-107 progress in the list | Paused; its part 2 waited for TAR-101, and can start | `tar-107-list-progress` (05c41c1) |
| TAR-108 fullscreen and Zen | Paused; good at 889967f, the commit after it is not proved | `tar-108-fullscreen-zen` (af7721e) |
| TAR-102, 109 to 113 | Not started: the hostile page, and the close of the stage | |

**To start again**, in this order:

1. Read this checkpoint, then run `lectern.py situacao` and `lectern.py conferir`.
2. Ask the owner how the week with the reader went. What they tell comes before the rest.
3. Bring the paused branches up to `stage-4` (`git merge stage-4`): they were cut before the
   reader entered the window. Then 103 and 104 (the bar of the selection, the balloon of the
   notes, the find bar), 095, 107 and 108, each with its review.
4. The list "For next week" below, which came from the reviews of today.
5. TAR-102, then 109 to 113, one at a time.

Durable material of the agents (programs of the reviewers, probes, patches) is in
`_build/pause-2026-12-20/` of the main checkout, which git ignores.

### For next week, from the reviews

None of these stops the use; each was seen by a reviewer and left out on purpose.

- **The page of the article** (TAR-092). A note inside a note loses text (`body.rs`, `note` has
  to be a `Vec<String>`); the limit of the images can be gone around (`sizes.rs`,
  `content/images.rs`); `<!-->` in `markup.rs`; three rules with no test; a limit in
  `write_mathml`, and the false alarm of `\\def`.
- **Fonts** (TAR-093, 105). `fonts::sweep` stays off: with a new library beside an old folder it
  would erase every imported font. A new version of a font that is missing; five rules with no
  test in the core and three in the screens; signal 11 of GTK in the dialog of Custom Fonts, seen
  in the tests and never in 360 openings, cause open; the name of a second weight shown in the
  letter of the interface.
- **Progress** (TAR-094). `failed()` over a newer place; `flush` at the close of the app; a read
  after a failure; news of the phone within a second.
- **The place and the keys** (TAR-098). The swipe with a finger; a turn during the restoring;
  resizing on a screen that is all picture; four rules with no test. A wide box (a table, a
  formula) is not scrolled by the arrows, which turn the page.
- **The sheets** (TAR-097). A formula in the middle of a sentence that is too wide; `.math-block`
  with no `tabindex`; the margin in a narrow window; the focus ring (2.28 and 2.18) and the rule
  (2.65 and 2.42) below the contrast of 3; `prefers-contrast`; Chinese and Japanese.
- **The shell** (TAR-096). Six rules with no test; a loose `TypeError` of foliate at the close.
- **The view** (TAR-100). The long wait of the first opening should count only when the `open` was
  written.
- **The window** (TAR-101). A link inside the article that jumps to its end counts as reading, and
  finishes the article in 5 s; the mark of a footnote opens nothing, as its balloon is of TAR-103
  (the message already brings the text); the tests of the old drawing with no live pair are listed
  in `plans/TAR-101.md`; the folder of the filter is not cleaned when the app closes; closing
  the window right after a scroll loses up to a second of the place (`flush` in
  `connect_close_request`); if the filter of the page cannot be made, Try Again does nothing
  until the app starts again (`webview/view.rs`, `Input::Retry`); in a window that is not drawn,
  an article with a saved place can wait about 10 s (`session.js`, `frame()` with no limit).
- **Preferences** (TAR-106). Values cut at 200 % in 360 to 400 px; the decimal separator of the
  language.
- **Tests.** `the_text_and_the_title_of_the_article_that_is_open_follow_the_sync…` fell once
  under load, cause open; `popover::pictures` drew nothing once under load. From the second
  review of TAR-080: no test sees `settle_at_most` go back to its old rule, the test of the 200
  folders does not see a window stopped by a wait (only by work), and `shard-tests.py` gives a
  test that ends with status 0 and no result a second chance.

### What the manager decided today

- The first opening of an article after the start of the app waits up to 10 s for the page, and
  not the 3 s of DEC-072, because WebKit starts its processes then. The others keep 3 s. Told to
  the owner, who may veto it.
- The policy of the shell gained `lectern://reader/css/`, and nothing else: told to the owner.
- A missing font is told once a session. Lexend is the seventh font, after Atkinson.
- An article opened from the list does not take the keyboard from it; Enter does.
- `main` received the finished work of the day as one commit, with the owner's OK, as Stages 2
  and 3 did (DEC-062, 073): the detail of the 540 commits stays on `stage-4`, which is never
  rebased. When the stage closes, `main` gets the rest the same way.
- The spec was followed where the code had left it: R, Ctrl+=, Ctrl+- and Ctrl+0 work in the
  article and in the list, and the keyboard goes back to the article when the popover closes.

## Overview

**The project.** Lectern is a personal reading app for GNOME: one place to find and read
articles, documents and books, with good typography, rich annotations and no distractions.
Rust, relm4, GTK 4, libadwaita, Flatpak. It is a fork of Cauldron, the Instapaper client.

**The current version, 0.1.0, is Stage 3 of the plan: the core and the screens of To Read.**
The owner signs in to Instapaper with a personal token, and reads, saves, tags, files and
searches articles, online or not, in the approved design.

| Stage | Content | State |
| ----- | ------- | ----- |
| 1 | Foundation: identity, license, SDK, CI, lints | Done, on `main` |
| 2 | Design: mockups, specs, icons | Done and approved, on `main` as one commit |
| 3 | The core and the screens of To Read (47 tasks) | Done, on `main` |
| 4 | The safe reader in WebKitGTK, typography, the dictionary (31 tasks) | 20 done, 5 paused, 6 to start: see the checkpoint |
| 5 to 9 | Discover, annotations, My Documents, Books, Qt | Arcs only, no tasks |

**The app installed on 2026-12-20, 17:25, has the new reader**; how to go back to the one of
the morning is in the checkpoint.

## Next steps, in order

1. Ask the owner how the week with the reader went; what they tell comes first.
2. Stage 4, on `stage-4`: the paused fronts, then TAR-102 and 109 to 113 (the checkpoint says how).
3. The list "For next week" of the checkpoint.

## Decisions, and why

The full list, with the alternatives, is in the vault (`Lectern - Decisões.md`, DEC-001 to
DEC-072). Those that shape the code:

- **The core knows no interface** (DEC-007, 008): a Qt interface comes in 2028, and a core
  without screens is tested in seconds.
- **The library is local and Instapaper is optional** (DEC-020, 021): the app is whole
  without an account. SQLite, one thread, Markdown as the stored text.
- **API v2 with a personal token** in the keyring (DEC-018, 019, 022): no password, no
  consumer keys.
- **The server wins, but reading progress never goes back**, and a change made here waits in
  a queue with sync off or disconnected (DEC-056). Nothing is lost in silence.
- **An article is in one place only**: Inbox, Archive or a folder (DEC-058, 060). Moving it
  is one action, with one undo.
- **Instapaper's folders cannot be renamed**, as its API has no such call; local ones can
  (DEC-052).
- **Downloaded for offline** (DEC-055): everything that is not archived, and the Favorites.
  The rest of the Archive downloads when opened.
- **Formulas stay as TeX** (DEC-057); reading time at 238 words a minute (DEC-059).
- **The reader is WebKitGTK with foliate-js** (DEC-012, 013, 069), since TAR-101: the bridge of
  Stage 3, which drew the article with GTK's own widgets (TAR-075), is gone.
- **The reader is closed by nine layers** (DEC-072, the owner's, from TAR-083): nothing of the
  article runs; if the network filter fails the article does not open; a link opens only in
  the browser and only with a click; a page that hangs for 3 s is stopped (10 s for the first
  opening after the start, decided by the manager on 2026-12-20, told to the owner). Cost: some
  formulas lose colors and spacing.
- **The dictionary and the colors of the code** (DEC-070, 071): Wiktionary, with no
  pronunciation or origin for English words; Lectern's own pack of languages for `syntect`.
- **The design is approved** (DEC-061): the lectern icon, search from Inbox covers the whole
  library, Literata. Undo instead of confirmations.
- **What the screens of Stage 3 leave for later** (DEC-063, by the manager, the owner may
  veto it): sending `.md` files waits for Stage 7; Discover, My Documents and Books open a
  page that says they come in a future version.
- **Stage 2 reached `main` as one commit** (DEC-062), to keep 100 MB of old screenshots out
  of the public history.

Decided between the manager and the agents, and written only in the plans of the branches:
how a cut pull is told from a whole one, the states of an outbox row and its undo, and the
ranking of the search. The owner accepted the six changes of TAR-058 to its design
(DEC-065). The manager accepted that a search made only of very common words takes 0.25 to
0.34 s over 20,000 articles, above the 0.2 s of the plan.

## Known bugs and pending items

Accepted limits and work for later, none of which loses data:

- **Core.** A library of 20,000 articles whose list of tags comes empty by mistake holds it
  for about 13 s. Two rows of the outbox that always fail hold the others for up to 512
  minutes. Connecting the same account again clears the pause, and the rows stay postponed. An
  upload with a 429, deleted and undone, comes back only in Lectern. A tag that came back with
  another id makes an undo say `ChangedSince`. Raw SQL in `facade/undoing.rs` (`rows_naming`,
  `forget_unused_tag`) belongs in `queue.rs`. The toy pull of `outbox/behavior.rs` could be
  the real one.
- **Rare shapes of HTML**, in `plans/TAR-040-review.md`: a heading followed by a footnote is
  lost, and others.
- **Names.** The core ignores the case of ASCII letters only, so "Ação" and "AÇÃO" are two
  folders, or two tags.
- **Screens.** Undo with no article to show, with another search open, leaves that search
  open. A, or another section, before the core answered the action before it; Ctrl+Z together
  with the first action: limits 10 and 11 of `plans/TAR-069.md`. `Application::quit()` called
  directly, or the end of the session, loses the last second of reading. Two moves of a folder
  in the same instant go one step. A folder was dragged to only by simulated signals, never
  with a real pointer. Not seen by anyone yet: a real screen reader, a screen with a fractional
  scale, and the swipe that goes back.
- **The list.** A sync that brings 200 articles with all the 20,000 rows held stops the window
  for 109 ms in a debug build; the cause and the correction are in `plans/TAR-077-b.md`. The
  row shows the address of the site and not its name: Instapaper does not send it, and the
  library does not keep the one that the local extraction reads.
- **Reader.** A write of the progress that failed is tried again with another position or when
  the article opens again, not at the close of the app, and closing the window right after a
  scroll loses up to a second of the place (no `flush` in `connect_close_request`). The rest is
  in the checkpoint, "For next week".
- **Tests.** Broadway falls now and then in `sections::`; the runner repeats the test. Two
  tests failed once each on a loaded machine, with no cause found:
  `the_last_status_event_and_the_last_undo_event_are_the_last_state` and
  `save::tests::an_address_that_failed…` (120 repetitions passed). Two
  more, once each, in TAR-077: `an_article_that_passes_by_is_not_said`, and
  `the_letters_typed_in_preferences_do_not_reach_the_article`, where Archive answered a key
  typed in a dialog: watch it, as it would be a real defect. The day of use (`tour_tests`)
  waits by time in places, 300 and 800 ms. `make lint` and `make test` together on a
  fresh copy quarrel over `config.rs` unless Meson is configured first, as the manager's proof
  script does.
- **Stage 4**, from the proofs: the `reqwest` of the core has no `gzip`; the lines of
  `design/spec/reader.md` to change are listed in `plans/TAR-085.md`; blank pages after a
  table at the end, to see in TAR-097; in the first installed app, no line of the log may say
  `flatpak-spawn --sandbox is not usable`, and nothing may use port 53.

For the owner, at any time: report to the authors of `oo7` that 0.7.3 empties the keyring
file on a full disk (Lectern works around it); delete the merged worktrees.

## What NOT to do

**Never, without the owner's OK in that session and for that action:** push, tag, merge into
`main`, publish, install on the machine, change the system, delete anything.

**Never push `stage-3`, `stage-2` or a branch cut from them.** They carry about 100 MB of old
screenshots, and the repository is public. See TAR-080.

**Never print** `build-aux/*.Devel.json` (Cauldron's keys left it in TAR-063, and stay in `main` and in the history) nor a log
line with "consumer". No test touches the real Instapaper account, library or keyring.

Traps of this repository:

- Do not delete the `target/` or the `_build/` of the open worktrees. `_build/review/` and
  `_build/scratch/` have the reviewers' programs, the lists of rules and real pages that are
  not in git.
- Do not run Cargo on the host or `flatpak run` the SDK by hand: use `make` (LIC-003).
- Do not read a write with `RETURNING` through `query_row`, and never use `REPLACE`: the
  first hides a failed write, the second erases columns (LIC-008).
- Do not write a file with tokio and no `flush` (LIC-009).
- Do not trust a green test that was never seen failing (LIC-006). Run `build-aux/mutate.py`
  on a committed tree, and do not pipe it when its exit code matters.
- Do not capture logs in a test without a second subscriber (LIC-007).
- Do not call `settle()` in a test with a spinner or a short timer on: the loop is never quiet
  (LIC-011). Use `wait_until`, `run_for` or `settle_at_most`.
- After `make install`, look at the date of the translations, `flatpak info
  io.github.paivaricardo.Lectern.Devel.Locale`: they come from the remote of their first install,
  and stay old if the app moved to another. `flatpak install --user --reinstall` with the remote
  of the app corrects it; done on 2026-12-20. The app without Devel still has the old one.
- Do not upgrade `rusqlite` to 0.44 before `rusqlite_migration` accepts it.

Tried, and it did not work:

- **Search:** an index of three-letter beginnings (97 MB more on 20,000 articles); letting
  SQLite choose the plan (5.1 s instead of 12 ms after `ANALYZE`); a second search for whole
  words (363 ms).
- **Extraction:** `article_scraper` for the article and `dom_smoothie` for the metadata (the
  second does both, and is what the first is built on); a 4 MiB limit on the page as it came (refuses short articles full of scripts).
- **Outbox:** delaying the delete in the facade; a new save overtaking an older delete (it
  gets the old tags); always keeping the item that the pull brought (loses the article's id).
- **Language:** deciding by letters instead of words; only lowering the share that leaves a
  doubt.
- **Screenshots** committed at each draft: that is where the 100 MB came from.
