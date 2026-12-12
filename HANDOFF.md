<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# HANDOFF

The living record of the project, updated by the manager at the end of each cycle. Last
update: 2026-12-12, 19:15, after cycle 1. Whoever continues starts here, then reads
[AGENTS.md](AGENTS.md) (the rules), [DESIGN.md](DESIGN.md) (the quality bar) and the hub of
the planning vault that `AGENTS.md` names (the plan, in Portuguese).

**How the work is done now** (DEC-064, by the owner). The main session is the manager: it
plans, delegates, follows and integrates, and does not implement. Executors write the code,
each in its own worktree; reviewers only read, and say APPROVED or CHANGES. Fronts are
mechanical (no reviewer), common or critical. The owner approves the board of fronts before
anything is delegated, and is asked before a change of architecture, a new dependency, a
deletion or a visual decision. Cycles 1 to 3, which close the core, are approved.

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
| 3 | The core (25 tasks) and the screens (21 tasks) | In progress: 20 and 2 done |
| 4+ | The reader in WebKitGTK, Discover, annotations, My Documents, Books | Only planned |

**The app you can run today is still Cauldron's window**, under the new name and icon, with
the old v1 API. The new core is in the repository, tested, and no screen uses it yet.

## State of the repository

| | |
| - | - |
| Working branch | `stage-3`, only on this machine. The main folder stays on it |
| Last code commit | `b2fc48c`, the last step of TAR-043 |
| Build and tests | `make lint test` green on `stage-3`: 815 tests in the core, 168 in the interface and 6 doctests, on 2026-12-12 |
| `main` | `ff095d9`, the same on GitHub, with the CI green. It has Stages 1 and 2 |
| Pushed | Only `main` and `stage-1`. No branch of Stage 3 is on GitHub |
| Worktrees | `~/amb_code/worktrees/lectern/<branch>`. The five open ones are below; the others are merged |

Each branch below also has its step plan in `plans/`, which is longer and more exact than
this page. The task notes of the vault are up to date.

## Fronts

"Accepted" means, for every front: its own tests pass, its rules were broken once and
noticed, `make lint test` is green after the merge into `stage-3`, a reviewer who did not
write it approves, and the task note is closed.

Integrated on 2026-12-12, all approved in the second round of review:

| Front | Merge | What the review caught |
| ----- | ----- | ---------------------- |
| Library follow-ups (TAR-050) | `7a388d0` | Docs that would have cancelled the attempts on every cycle |
| Text metrics (TAR-043) | `eeeda70`, `b2fc48c` | A Japanese article with formulas read as English |
| Search (TAR-055) | `78e83d8` | A log test that failed 7 times in 300 |
| HTML to Markdown (TAR-040) | `020651f` | A hostile page of 32 MiB that took 35 s, now 3.6 s |

Open:

| Front | Goal | Status | Branch | What is left | Depends on |
| ----- | ---- | ------ | ------ | ------------ | ---------- |
| Local extraction (TAR-041) | Download a page and take the article out of it, with `dom_smoothie` (DEC-066) | Delivered, in review | `tar-041-local-extraction` `673499f` | The review, the merge | Nothing |
| Outbox (TAR-058) | Act at once, send later, undo | Being finished: the code is split into commits, and the rules are being broken | `tar-058-outbox` | The cause of each failure of the 10,000 random histories, the review, the merge | Nothing |
| Pull (TAR-057) | Bring the account's changes | Part 1, what does not need the outbox, being done | `tar-057-sync-pull` | Part 2: the new `Action`, `deletes_folder`, `after_pull`; the review | TAR-058 |
| Prefetch (TAR-059) | Texts and images on the disk, for offline (DEC-055) | Being written, on top of the branch of TAR-041 | `tar-059-prefetch` | The review; merged after TAR-041 | TAR-041 |
| Remove the v1 API (TAR-063) | No v1, no keys, no old login | Being done | `tar-063-remove-api-v1` | The review; merged after TAR-041 | TAR-041, for the order of the merge alone |

Not started, in the order of their dependencies:

| Task | Goal | Waits for |
| ---- | ---- | --------- |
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
ranking of the search. The owner accepted the six changes of TAR-058 to its design
(DEC-065). The manager accepted that a search made only of very common words takes 0.25 to
0.34 s over 20,000 articles, above the 0.2 s of the plan.

## Known bugs and pending items

In `stage-3`:

1. The screens are the old ones, with the v1 API. They are replaced, not fixed.
2. `sync::account` tests: three runs of 2026-12-12 stayed stuck for three hours in the
   worktree of TAR-056, and were stopped at the pause. The cause was not looked into. It may
   have been a rule broken on purpose. Every full run since then ended.

Known and left for later, in `plans/TAR-040-review.md`: a heading followed by a footnote
is lost, and other rare shapes of HTML.

For the owner, when he wants: report to the authors of `oo7` that 0.7.3 empties the keyring
file on a full disk (Lectern works around it); delete the merged worktrees of Stage 2; choose
how Stage 3 reaches `main`.

## Next steps, in order

1. **TAR-041**: the review, then the merge. TAR-059 and TAR-063 are merged after it.
2. **TAR-058**: the review, then the merge. Then part 2 of **TAR-057**.
3. A new board for the owner's approval: **TAR-060** and **TAR-064**, one after the other,
   which are architecture, and the screens.
4. The screens, in parallel, with `DESIGN.md` and the approved screenshots at hand.
5. The check against the design, and the owner's test.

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
