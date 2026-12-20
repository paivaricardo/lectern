<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# OPERACAO: how the work on Lectern is run

The rules that the owner, Ricardo, gave on 2026-12-12 for managing this project (DEC-064 in
the planning vault). They say who does what; [AGENTS.md](AGENTS.md) has the rules of the
repository, [DESIGN.md](DESIGN.md) the quality bar, and [HANDOFF.md](HANDOFF.md) where each
front stopped. Where this file and `AGENTS.md` differ on the number of agents or on who
decides, this file wins.

The manager speaks Portuguese with the owner, and the vault is in Portuguese. Everything in
the repository is in English.

## The manager

The main session is the manager. It plans, divides, delegates, follows and integrates. It
does not implement, except for small adjustments of integration. Before anything else it
reads `HANDOFF.md`, `DESIGN.md`, `CLAUDE.md` and this file.

## The team

The manager states the model and the effort of every subagent it creates.

| Role | Model | Effort |
| ---- | ----- | ------ |
| Executor | Sonnet 5.5 | High. Medium for mechanical work: tests, renames, docs. Very high only for a complex front, such as an elaborate screen or a hard algorithm, saying why |
| Reviewer | Opus 5.5 | High. Very high for a critical front |
| Explorer, to search and read the code | Haiku 5.5 | Low or medium |

## 1. The board

- From `HANDOFF.md`, list the fronts and what each depends on.
- Classify each one: **mechanical**, **common** or **critical**. Critical is what touches
  architecture, data, security or the visual identity.
- Run in parallel only fronts that are really independent and change different files. As
  many executors at once as the machine holds (the owner, 2026-12-20; it was 10), and fewer
  when the independence is not clear. Measure before adding more: `/proc/pressure/memory`
  and `/proc/pressure/cpu`. Every
  command that compiles waits in a queue with counted places and a floor of free memory, and
  nobody builds in `/tmp`, which is memory (LIC-014).
- One branch or worktree per front.
- Show the owner the board (front, class, model and effort of each executor, dependencies)
  and **wait for the OK** before delegating.

## 2. What an executor receives

- The goal of the front.
- Only the files that matter, never the whole repository.
- The rules of `DESIGN.md` that apply.
- The acceptance criteria and the tests to run.
- The limits: no refactoring out of scope, no new dependency.
- The form of the final report: summary, files changed, result of the tests, doubts.

In this repository the brief also says: the worktree and the branch; commands only through
`make`; nothing left running; no push and no merge into `stage-N`; the vault is written by
the manager alone; and, where keys may show up, how not to print them.

## 3. The review

- **Mechanical:** the build and the tests pass, and the manager takes a quick look. No
  reviewer.
- **Common:** a reviewer, Opus 5.5, high effort.
- **Critical:** a reviewer, Opus 5.5, very high effort.
- The reviewer took no part in the work and only reads: they edit no file. They may run the
  tests, and try things in a copy in a temporary folder. They name the rules to break; the
  executor breaks them.
- They receive the diff of the front, the files it directly affects, `DESIGN.md` and the
  acceptance criteria.
- They check: `DESIGN.md`, the acceptance criteria, regressions, tests, legibility and
  coherence with the architecture.
- They answer with a short verdict: **APROVADO**, or **AJUSTES** with an objective list of
  what to correct.
- AJUSTES go back to the same executor, and the fix to the same reviewer. Two rounds at
  most; at the third, raise the executor's effort or take the front over.
- The manager reads the verdict, not the whole diff, unless there is a disagreement.

## 4. The integration

A front is integrated only with the verdict APROVADO (or, if mechanical, with the manager's
check) and with the build and the tests passing. Here that is `git merge --no-ff` into the
local `stage-N`, then `make lint test` green on the result. After it, the manager updates the
task note in the vault and deletes the worktree's `target/`, as the owner allowed; `_build/`
stays.

## 5. Economy

- Keep the manager's context lean: no file read again without need, and short reports.
- Compact the context when the session gets long.
- No reviewer for mechanical fronts.

## 6. Stop and ask the owner before

- a change of architecture;
- a new dependency;
- deleting files;
- any visual decision that changes the identity of the project.

And, as always in this repository: push, tag, merge into `main`, publish, install on the
machine or change the system. An OK is valid for that action alone.

## 7. Cycles

At the end of each cycle, run `make package`: `make build` and `make test` compile without the
full optimization, and only the release package shows what it does (LIC-012). Then update `HANDOFF.md`, the living record of the project, and send the
owner a summary: what was integrated, what is in progress, the verdicts of the reviewers, and
what needs the owner.

## Orderly stop

When the owner asks for a stop (to restart the computer, for example):

1. Delegate nothing new.
2. Each executor finishes only the atomic step it is in, or stops at a safe point, and
   reports. No file stays half written. What is stable goes in a normal commit of its own
   branch; what is not, in a commit `WIP: <front>`. Nothing is discarded.
3. A reviewer near the end finishes the verdict; otherwise the front is marked "review
   pending".
4. Nothing is integrated in a hurry: only what is APROVADO, with the build and the tests
   passing.
5. End every process that the manager or the subagents started. `mutate.py` puts the file
   back on SIGINT, but ignores it when it was started in the background: then SIGTERM, and
   `git restore` of the file it was changing. Check `git diff`: no broken rule may stay.
6. Check this file, and add to `HANDOFF.md` a section "Checkpoint de <date and time>" with the
   board (state, branch, last commit, model and effort, what is left, exact next step), the
   verdicts and decisions that are pending, and the state of the main branch.
7. Confirm that no subagent and no process is running, and tell the owner in at most 10
   lines.
