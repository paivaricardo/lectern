<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Lectern: instructions for coding agents

This file is for every coding agent that works on this repository (Claude Code, Codex and others). The plan lives in a planning vault, not here; this file says where to find it and which rules apply.

## What Lectern is

Lectern is a personal reading app: one place to discover and read articles, documents and books without hopping between websites, all converted to Markdown and read with good typography, rich annotations and no distractions. It is written in Rust with relm4, GTK 4 and libadwaita, built with Meson and shipped as a Flatpak. It is a fork of [Cauldron](https://github.com/dottorblaster/cauldron), the Instapaper client by Alessio Biancalana, and keeps its credits. Its owner is Ricardo Paiva.

## Start with the hub

After a pause, read [HANDOFF.md](HANDOFF.md) first: where each front stopped and what comes next. [OPERACAO.md](OPERACAO.md) says how the work is run: the manager, the executors, the reviewers and when to ask Ricardo. [DESIGN.md](DESIGN.md) is the quality bar, for screens, words and code.

1. The plan is the hub, `~/Documents/ric-vault/projects/lectern/Lectern.md`, in Portuguese like every vault note. Read it whole; its "Para agentes" section is the protocol for picking, taking, pausing and closing a task.
2. From the vault root, `~/Documents/ric-vault`, run `python3 -B projects/lectern/ferramentas/lectern.py situacao` for the live state. The tool only reads. Its other subcommands: `proxima` (tasks ready to start; `proxima TAR-NNN` checks one), `pronto TAR-NNN` (do the outputs exist and do the notes pass the lint), `dependentes TAR-NNN` (the tasks to hand off to) and `conferir` (must report zero errors after any change to arcs or tasks).
3. Read your task note, `projects/lectern/tarefas/TAR-NNN - <name>.md`, and only the vault notes it lists; of the decisions (DEC) and lessons (LIC), only those it cites. Its sections: "O que é" (what), "Entradas" (inputs), "Escopo e limites" (scope), "Saídas" (outputs), "Pronto quando" (done when), "Andamento" (progress log), "Recados" (messages).
4. The manager, the main Claude Code session, hands the ready tasks of a stage to as many agents as the machine holds (DEC-064, and Ricardo on 2026-12-20), each in its own worktree. Agents do not talk to each other; everything goes through the manager.
5. Never guess: write the open question in the progress log and pause the task.

## Rules that never break

The hub's list, translated; if the two ever differ, the hub wins.

1. Nothing is deleted. In the vault, anything to remove moves to a `_to_delete/` folder in the file's own folder, and only Ricardo deletes it; in the repository, removals go through a commit, and git keeps the history.
2. No OK is needed to commit on your task's branch or, for the manager, to merge into the local `stage-N`, both with `make lint test` green. Ricardo's OK, valid only for that session and that action, is needed to push, tag, merge into `main`, publish, install anything on the machine, change the system or delete, and for anything outside your worktree, your task note, its outputs, the inputs of the tasks that depend on it (the handoff) and temporary folders.
3. Secrets never go into the repository, the vault, logs or your replies. The Instapaper token and service passwords live in the keyring, and tests use fake values. Never print or copy Cauldron's Instapaper keys. They left the tree in TAR-063, but `main` and the history still hold them in the Devel manifest, so a `git diff`, `git show` or `git log -p` that reaches it prints them: exclude it with the pathspec `':(top,exclude)build-aux/*.Devel.json'`, which works from any folder. Old versions of `src/app.rs` and `src/network/pocket.rs` may hold another key: do not print them either.
4. Tests never touch the real Instapaper account or the library in daily use: fake server, in-memory database, temporary folders. The real account appears only in Ricardo's own end-of-stage test.
5. In the vault, open only the notes that the hub and your task note point to. Its private folders open only when Ricardo asks, and no project note links to them. The daily note is never an input.
6. Ricardo's job stays out: no text, source or material from it goes into the notes or the repository.
7. No checkboxes or due dates in the project's vault notes: status is a property. Checkboxes belong in `plans/TAR-NNN.md`.
8. The core (`lectern-core`) does not depend on GTK, GLib, GIO, relm4 or WebKit, and none of their types appears in its API.
9. Run Python as `python3 -B`. Every write saves the whole file at once, never half of it.
10. Every vault note passes the vault lint with 0 problems, run from a folder outside the vault (do not install another linter): `~/.local/share/ric-athanor/lint/node_modules/.bin/markdownlint-cli2 --config ~/Documents/ric-vault/.markdownlint.jsonc "NOTE.md"`. Align its tables from the vault root with `python3 -B projects/code/ric-athanor/ferramentas/alinhar_tabelas.py NOTE.md`.
11. Project memory lives in the notes (DEC, LIC, the hub, this file and the progress logs), never only in a tool's private memory.

## Layout

A Cargo workspace; the root `Cargo.toml` only declares it.

- `crates/lectern-core/`: the core library, with no GTK, GLib, GIO, relm4 or WebKit; typed errors and values, no user-facing strings.
- `crates/lectern-gtk/`: package `lectern-gtk`, binary `lectern`; the relm4 UI and the gettext strings; its `src/meson.build` generates `config.rs`.
- `reader/` (from Stage 4): the portable reader, WebKitGTK with foliate-js, shared by every UI.
- `data/`: desktop file, metainfo, D-Bus service, GSettings schema, icons and resources.
- `po/`: the translation template and the translations (es, it, pt_BR).
- `build-aux/`: the Flatpak manifests, `sdk-exec.sh`, `run-headless.sh`, `dist-vendor.sh` and `mutate.py`.
- `plans/`: one step plan per task, `plans/TAR-NNN.md`.
- `LICENSES/` and `REUSE.toml`: license texts and annotations.
- `hooks/`: the git pre-commit hook.
- `.github/`: the CI workflow and Dependabot.

The UI talks to the core through commands, queries and an event stream, with no business logic in the screens. Settings live in the core's SQLite and only window state in GSettings; system services sit behind traits; the core returns typed errors, and the UI owns every sentence the user reads.

Everything in the repository is in English (DEC-045): code, comments, UI strings, docs, plans, commits and branches. New UI strings are translatable, and pt_BR is kept up to date.

## Commands

Run `make` from the worktree root; `make help` lists the targets. Cargo and Meson run inside the GNOME 51 Flatpak SDK (`org.gnome.Sdk//51` with the rust-stable and llvm23 extensions), with a shared sccache and three build jobs per agent; the host has no Rust toolchain.

```text
make build                      compile (debug)
make test [TEST_ARGS=filter]    run the tests, headless (Broadway), offline and with no session bus
make lint                       rustfmt, clippy, cargo deny, cargo machete and reuse lint
make fmt                        format the code
make cargo ARGS='tree'          run any cargo command inside the SDK
make po                         regenerate po/lectern.pot and merge the translations
make package                    build the release Flatpak with its tests, under a memory cap; installs nothing
make install [MANIFEST=file]    build and install the Flatpak (needs Ricardo's OK)
make run [MANIFEST=file]        install, then launch the app (needs Ricardo's OK)
```

- Work test-first, with a fake server (mockito), in-memory SQLite and temporary folders. `make lint test` is green before every commit.
- Prove the tests of the core by breaking each rule once: `python3 -B build-aux/mutate.py FILE.rs FILTER RULES.toml` does it from a list and names the tests that notice. A rule that no test notices needs one.
- Code that writes a file is tested with a write that fails: the test binary runs itself as a child under `trap '' XFSZ; ulimit -f 0`, which acts like a full disk (LIC-009).
- Never `flatpak run` the SDK by hand with fixed names in `/tmp`: SDK sandboxes share `/tmp` and `XDG_RUNTIME_DIR` (LIC-003).
- Tools live in `~/.local/share/lectern-dev/bin`: sccache, cargo-deny, cargo-machete and reuse. `make lint` runs the checks; reuse runs on the host, outside the SDK.

## Git

- `main` is the main branch. Each stage has a `stage-N` branch cut from `main`; during the stage the main checkout, `~/amb_code/git/lectern`, stays on it.
- Stage 2 is on `main` as one commit (DEC-062), and Stage 3 as one commit for each step (DEC-073). The local `stage-2` and `stage-3` keep the detailed history, with about 100 MB of superseded screenshots: never push them, nor a branch cut from them. `stage-4` is cut from `main` and does not carry it.
- Commit a screenshot only in its final version, since git keeps every one; working images go to `_build/`, which is ignored.
- `main` receives only a whole stage, with Ricardo's end-of-stage test and his OK.
- One worktree per task, in `~/amb_code/worktrees/lectern/`, on a branch `tar-NNN-<english-slug>` (such as `tar-012-manifests`) cut from `stage-N`. Change the repository only there; never two sessions on one branch.
- Small commits, one subject each, in English Conventional Commits with the task ID: `build: add the Makefile (TAR-011)`.
- Keep the task's step plan, with checkboxes, in `plans/TAR-NNN.md` on its branch, and note that path in the task note's progress log.
- The manager merges a reviewed task into its stage with `git merge --no-ff`, then deletes the worktree's `target/`: the disk is nearly full.
- Shared files (the stage's contracts, `Cargo.toml`, `Cargo.lock`, `Makefile`) have one owner at a time; the stage's dependencies arrive in the manager's contracts commit on `stage-N`.
- A code task is done when its "Pronto quando" proof passes, a reviewer who did not write the code approves it, and it is merged into `stage-N` with `make lint test` green; the review result goes into the task note's progress log.

## License

Lectern is GPL-3.0-or-later and follows the [REUSE specification](https://reuse.software/spec/); `reuse lint` stays clean.

- Every new file carries an SPDX header at the top (after the shebang in scripts), with the current year, in its own comment syntax (Markdown takes an HTML comment, as at the top of this file):

  <!-- REUSE-IgnoreStart -->
  ```rust
  // SPDX-FileCopyrightText: 2026 Ricardo Paiva
  // SPDX-License-Identifier: GPL-3.0-or-later
  ```
  <!-- REUSE-IgnoreEnd -->

- A file that cannot hold a header, or whose header a tool rewrites, gets an annotation in `REUSE.toml` instead; so does a new translation.
- Inherited files keep their notices and license expressions. Most of Cauldron's keep Alessio Biancalana's and are `Apache-2.0 AND GPL-3.0-or-later`; those that still hold lines of the GTK Rust template also keep Bilal Elmoussaoui's and add `X11`; the template's unchanged copies are `X11` alone, the metainfo is `CC0-1.0`, and the pre-commit hook keeps Fractal's notice. When you change an inherited file, add Ricardo Paiva's line if it lacks one; an `X11`-only file you change becomes `X11 AND GPL-3.0-or-later`. `git mv` keeps a file's header.
- The REUSE tool reads copyright notices (<!-- REUSE-IgnoreStart -->`©` or `Copyright`<!-- REUSE-IgnoreEnd --> followed by text) and SPDX tags anywhere in a file. In code, keep such strings between `REUSE-IgnoreStart` and `REUSE-IgnoreEnd` comments, as the About dialog does (`crates/lectern-gtk/src/modals/about.rs`).
- A new dependency passes `cargo deny` (part of `make lint`), with a license compatible with the GPLv3.
