<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# HANDOFF

The living record of the project, updated by the manager at the end of each cycle. Last
update: 2026-12-20, 07:30. Whoever continues starts at the checkpoint below, then reads
[OPERACAO.md](OPERACAO.md) (how the work is run), [AGENTS.md](AGENTS.md) (the rules),
[DESIGN.md](DESIGN.md) (the quality bar) and the hub of the planning vault that `AGENTS.md`
names (the plan, in Portuguese).

## Checkpoint of 2026-12-20, 07:30

**The core is whole, the eleven screens are integrated, and the whole app was checked against
the approved design.** On the night of 2026-12-19 the owner asked for more fronts at once and
went to sleep: what the design does not say is decided by the manager, the way that is easiest
to undo, and told in the morning.

`stage-3` is green: 1809 tests in the core, 1584 in the interface, 6 doctests; `make build`
too. `main` is untouched (`ff095d9`), and nothing was pushed.

| Front | State | Branch |
| ----- | ----- | ------ |
| The core, TAR-060 and those before it; TAR-064 the contract of the screens | Integrated | |
| TAR-065 the window, 066 the sections, 067 the list, 068 the search | Integrated | |
| TAR-070 the tags, 071 the folders, 072 save an article | Integrated | |
| TAR-073 account, 074 state of the sync, 075 provisional reader | Integrated | |
| TAR-083 to 086, the four proofs of Stage 4 | Integrated, only reports and tools | |
| TAR-069 actions and Undo (critical) | Integrated, with the join that its reviewer rehearsed | |
| TAR-076 the article page | Integrated | |
| TAR-077 the app against the design, in three parts | Integrated; `plans/TAR-077.md` | |
| TAR-078 the pictures of the store page, and the README | Integrated | |

Each branch has its worktree in `~/amb_code/worktrees/lectern/` and its plan in
`plans/TAR-NNN.md`; what the manager decided for each is in the note of the task, in the
vault. If the session falls, the conversations of the agents are lost: a new executor goes on
from the last commit and the plan, and a new reviewer (Opus) reads the front whole.

**After each merge:** the strings of the plan ("Strings") into `po/`, with `POTFILES.in`;
`make lint test build`; the note closed.

**Waits for the owner**, and stops nothing:

- **The six old pictures** of `data/resources/screenshots/` (`main_view`, `dark_mode`,
  `filtered_view`, `add_bookmark`, `screenshot2`, `screenshot3`) are used by nothing now, and
  can go out by a commit: asked on 2026-12-20.
- **The files of the old interface** can go out by a commit, as the new window is in and
  `main.rs` opens it: `app.rs`, `date.rs`, `persistence/`, the old card at the top of
  `article/mod.rs` and `data/resources/article_view/native_style.css`. Checked on 2026-12-20:
  nothing else uses them. `modals/` stays, as the new window opens its About, and so does the
  rest of `article/`, the bridge of the reader. Asked on 2026-12-20.
- **Before any install of the new version:** sign out in the old Lectern Devel and in
  Cauldron. It deletes their `tokens.json`, which holds the token in clear text. Then revoke
  their access at Instapaper. Both belong to TAR-079.
- TAR-079, the owner's test: the script, in short parts, is in its note. TAR-080, Stage 3 to
  `main`, with the OK of that session. Measured on 2026-12-20: the whole history would bring
  107 MB, nearly all old images; one commit, 3.9 MB; one commit for each step (the first
  parents of `stage-3` after `7032f2e`, 87 of them, each with its own tree), 4.8 MB. The manager recommends
  the last.

## Overview

**The project.** Lectern is a personal reading app for GNOME: one place to find and read
articles, documents and books, with good typography, rich annotations and no distractions.
Rust, relm4, GTK 4, libadwaita, Flatpak. It is a fork of Cauldron, the Instapaper client.

**The current version, 0.1.0, is Stage 3 of the plan: the core and the screens of To Read.**
When it ends, the owner signs in to Instapaper with a personal token, and reads, saves,
tags, files and searches articles, online or not, in the approved design.

| Stage | Content | State |
| ----- | ------- | ----- |
| 1 | Foundation: identity, license, SDK, CI, lints | Done, on `main` |
| 2 | Design: mockups, specs, icons | Done and approved, on `main` as one commit |
| 3 | The core and the screens of To Read (47 tasks) | 45 done |
| 4 | The safe reader in WebKitGTK, typography, the dictionary (31 tasks) | The plan and the four proofs done; starts after TAR-080 |
| 5 to 9 | Discover, annotations, My Documents, Books, Qt | Arcs only, no tasks |

**The app opens the new window** since 2026-12-20. Nothing was installed yet.

## Next steps, in order

1. TAR-079, the owner's test, then TAR-080. Nothing else is open in Stage 3.
2. Stage 4, from `main`: wave 1 is TAR-087, 088 and 090; the order is in the hub.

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
- **The reader will be WebKitGTK with foliate-js** (DEC-012, 013, 069); until Stage 4, a
  bridge draws the article with GTK's own widgets (TAR-075).
- **The reader is closed by nine layers** (DEC-072, the owner's, from TAR-083): nothing of the
  article runs; if the network filter fails the article does not open; a link opens only in
  the browser and only with a click; a page that hangs for 3 s is stopped. Cost: some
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
- **Reader, until Stage 4.** A write of the progress that failed is tried again with another
  position or when the article opens again, not at the close of the app; if the process ends
  without closing the window, the scroll of the last second is lost.
- **Tests.** Broadway falls now and then in `sections::`; the runner repeats the test. Two
  tests failed once each on a loaded machine, with no cause found:
  `the_last_status_event_and_the_last_undo_event_are_the_last_state` and
  `save::tests::an_address_that_failed…` (120 repetitions passed). Two
  more, once each, in TAR-077: `an_article_that_passes_by_is_not_said`, and
  `the_letters_typed_in_preferences_do_not_reach_the_article`, where Archive answered a key
  typed in a dialog: watch it, as it would be a real defect. The day of use (`tour_tests`)
  waits by time in places, 300 and 800 ms. `make lint` and `make test` together on a
  fresh copy may quarrel over `config.rs`: run them again.
- **Stage 4**, from the proofs: the `reqwest` of the core has no `gzip`; the lines of
  `design/spec/reader.md` to change are listed in `plans/TAR-085.md`; blank pages after a
  table at the end, to see in TAR-097; in the first installed app, no line of the log may say
  `flatpak-spawn --sandbox is not usable`, and nothing may use port 53.

For the owner, at any time: report to the authors of `oo7` that 0.7.3 empties the keyring
file on a full disk (Lectern works around it); delete the merged worktrees; choose how Stage 3
reaches `main`.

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
