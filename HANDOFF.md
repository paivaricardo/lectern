<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# HANDOFF

Written on 2026-12-12, at an orderly pause that the owner, Ricardo, asked for in order to
change how the work is done. Nothing is running. Whoever continues starts here, then reads
[AGENTS.md](AGENTS.md) (the rules), [DESIGN.md](DESIGN.md) (the quality bar) and the hub of
the planning vault that `AGENTS.md` names (the plan, in Portuguese).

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
| 3 | The core (25 tasks) and the screens (21 tasks) | In progress: 17 and 2 done |
| 4+ | The reader in WebKitGTK, Discover, annotations, My Documents, Books | Only planned |

**The app you can run today is still Cauldron's window**, under the new name and icon, with
the old v1 API. The new core is in the repository, tested, and no screen uses it yet.

## State of the repository

| | |
| - | - |
| Working branch | `stage-3`, only on this machine. The main folder stays on it |
| Last code commit | `c48552f`, the merge of the app icon; after it, only this file, `DESIGN.md` and two lines of `AGENTS.md` |
| Build and tests | `make lint test` green on `stage-3`: 531 tests in the core, 168 in the interface and 5 doctests, on 2026-12-12 |
| `main` | `ff095d9`, the same on GitHub, with the CI green. It has Stages 1 and 2 |
| Pushed | Only `main` and `stage-1`. No branch of Stage 3 is on GitHub |
| Worktrees | `~/amb_code/worktrees/lectern/<branch>`, all clean. The seven open ones are below; the others are merged |

Each branch below also has its step plan in `plans/`, which is longer and more exact than
this page. The task notes of the vault are up to date and say `pausado`.

## Fronts

All in `crates/lectern-core/src/`. "Accepted" means, for every front: its own tests pass,
its rules were broken once and noticed, `make lint test` is green after the merge into
`stage-3`, a reviewer who did not write it approves, and the task note is closed.

| Front | Goal | Status | Branch and files | What is left | Also accepted when | Depends on | Risks |
| ----- | ---- | ------ | ---------------- | ------------ | ------------------ | ---------- | ----- |
| Library follow-ups (TAR-050) | One place for each article; what is left to download, with waits | Stable: `make lint test` green at the pause. Review stopped halfway, nothing blocking | `library-follow-ups` `044525a`: `library/`, `types.rs` | M1 and M2 of `plans/library-follow-ups-review.md`, then merge | A deleted image cache comes back; a clock once ahead delays nothing | Nothing | M1 and M2 lose images or texts in silence |
| HTML to Markdown (TAR-040) | The page of an article as clean Markdown | Stable: `make lint test` green at the pause. Second review: **two findings block** | `tar-040-html-to-markdown` `a511019`: `content/markdown/` | `plans/TAR-040-review.md`: code with only numbers, the 4 MiB measure, images in buttons; `RAW_TEXT` open to `content/` | A short article with 6 MB of embedded images is read | Nothing. Conflict with `stage-3` in the core's `Cargo.toml` (the cargo-machete list): take both removals | The rest of the review (hostile sizes, mutations, real pages) may find more |
| Local extraction (TAR-041) | Download a page and take the article out of it | Download done (`577cf0d`, stable). Extraction: **WIP, does not compile alone** | `tar-041-local-extraction` `0155d35`: `content/{download,fetch,extract}.rs` | The limits against hostile pages, the tests of `extract.rs`, the review | No page overflows the stack; `make test TEST_ARGS='-p lectern-core content::'` | TAR-040 in `stage-3`. Conflict in the dependencies of the core's `Cargo.toml` | At the stable commit, 260 KB of nested `<span>` aborts the app. Nothing calls it yet |
| Text metrics (TAR-043) | Words, reading time, language, direction | Stable: `make lint test` green at the pause. Second review: small changes | `tar-043-text-metrics` `e969d7d`: `content/metrics.rs` | `plans/TAR-043-review.md`: three findings, 25 rules, then the options shared with TAR-040 | Texts in Portuguese, English, Japanese and with code; no sure answer that is wrong in the common shapes | Its last step, on TAR-040 | A wrong language also gives wrong hyphenation |
| Search (TAR-055) | FTS5 over titles, texts and tags | Stable, 34 tests of its own. Every point of the review fixed | `tar-055-library-search` `deff51b`: `library/search.rs`, the schema | 28 rules and those of the schema; the patch of `plans/TAR-055.md` after the follow-ups; the second review | 20,000 articles: under 0.2 s | Library follow-ups | Renaming a tag on 5,000 articles takes 19 s |
| Pull (TAR-057) | Bring the account's changes | Works: 40 tests, 82 rules broken. `missing` in a **WIP** commit, which is green | `tar-057-sync-pull` `cd4113f`: `sync/pull.rs`, `sync/account.rs`, the schema | Split the WIP, the log tests, the rules of `missing`, batches of 50 or 100, the new `Action`, the review | Stopping at any point and going on ends the same | Library follow-ups; TAR-058 for `Action` | A clock more than 5 minutes ahead can lose a change |
| Outbox (TAR-058) | Act at once, send later, undo | **WIP, does not compile alone.** With the follow-ups, 49 tests pass | `tar-058-outbox` `1cc17c8`; as it was tested, `wip-tar-058-on-follow-ups` `9cb618a`: `sync/outbox/`, `items.rs`, `folders.rs` | Tests of failures and undo, the 10,000 random histories (2 failed, 1 not explained), mutations, docs, lint, the review | With sync off, no call at all reaches the API | Library follow-ups | The largest and least proven piece. A wrong undo loses an article |

Not started, in the order of their dependencies:

| Task | Goal | Waits for |
| ---- | ---- | --------- |
| TAR-063 | Remove the v1 API, its keys and the old login | TAR-041 |
| TAR-059 | Prefetch texts and images (what is downloaded: DEC-055) | TAR-040, 041, 043, follow-ups |
| TAR-060 | The facade: the one door to the core. First commit renames `View::ToRead` to `View::Inbox` | All the core |
| TAR-064 | The contract of the screens: the empty shell, the component messages | TAR-060, 063 |
| TAR-065 to 076 | Window, sections, list, search, actions, tags, folders, save, account, sync status, article page | TAR-064 |
| TAR-077, 078 | Check every screen against the design; new screenshots | The screens |
| TAR-079, 080 | The owner's test; Stage 3 to `main` | **The owner** |

## Decisions, and why

The full list, with the alternatives, is in the vault (`Lectern - Decisões.md`, DEC-001 to
DEC-063). Those that shape the code:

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
- **The reader will be WebKitGTK with foliate-js** (DEC-012, 013); until Stage 4, a small
  bridge with comrak (TAR-075).
- **The design is approved** (DEC-061): the lectern icon, search from Inbox covers the whole
  library, Literata. Undo instead of confirmations.
- **What the screens of Stage 3 leave for later** (DEC-063, by the manager, the owner may
  veto it): sending `.md` files waits for Stage 7; Discover, My Documents and Books open a
  page that says they come in a future version.
- **Stage 2 reached `main` as one commit** (DEC-062), to keep 100 MB of old screenshots out
  of the public history.

Decided between the manager and the agents, and written only in the plans of the branches:
how a cut pull is told from a whole one, the states of an outbox row and its undo, and the
ranking of the search. Two changes of TAR-058 still wait for a yes: a save waits for any
older delete of the same address, and `Action::deletes_folder`. Both look right to the
manager, who has not read that code.

## Known bugs and pending items

In `stage-3`:

1. The screens are the old ones, with the v1 API. They are replaced, not fixed.
2. `sync::account` tests: three runs of 2026-12-12 stayed stuck for three hours in the
   worktree of TAR-056, and were stopped at the pause. The cause was not looked into. It may
   have been a rule broken on purpose. Every full run since then ended.

In the open branches: the findings of the three review files named above.

For the owner, when he wants: report to the authors of `oo7` that 0.7.3 empties the keyring
file on a full disk (Lectern works around it); delete the merged worktrees of Stage 2; choose
how Stage 3 reaches `main`.

## Next steps, in order

1. **Library follow-ups**: fix M1 and M2, merge. It frees three fronts.
2. **TAR-040**: fix the two blocking findings and the image in a button, finish the review,
   merge. It frees TAR-041 and the last step of TAR-043.
3. **TAR-055**: merge `stage-3`, apply the patch, finish the rules, review, merge.
4. **TAR-058, then TAR-057**: the outbox sets the shape of `Action`. The one merged second
   adds the `after_pull` call at the end of a whole pull.
5. **TAR-041 and TAR-043**, then TAR-063.
6. **TAR-059, TAR-060, TAR-064**, one after the other.
7. The screens, in parallel, with `DESIGN.md` and the approved screenshots at hand.
8. The check against the design, and the owner's test.

Steps 1 and 2 are independent of each other. With one person instead of eight agents, take
them in this order and close one front before opening the next.

## What NOT to do

**Never, without the owner's OK in that session and for that action:** push, tag, merge into
`main`, publish, install on the machine, change the system, delete anything.

**Never push `stage-3`, `stage-2` or a branch cut from them.** They carry about 100 MB of old
screenshots, and the repository is public. See TAR-080.

**Never print** `build-aux/*.Devel.json` (it holds Cauldron's keys until TAR-063) nor a log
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
- Do not upgrade `rusqlite` to 0.44 before `rusqlite_migration` accepts it.
- Do not take the window in `crates/lectern-gtk` as the design.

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
