<!--
SPDX-FileCopyrightText: 2019 Bilal Elmoussaoui
SPDX-FileCopyrightText: 2024-2026 Alessio Biancalana <alessio@dottorblaster.it>
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: X11 AND Apache-2.0 AND GPL-3.0-or-later
-->

# Lectern

Lectern is a reading app for GNOME, written in Rust with GTK 4 and libadwaita. It keeps your saved articles in one library on your computer as clean Markdown, so that you can read them offline and without distractions.

![Lectern with the library and an article open](data/resources/screenshots/inbox.png)

Lectern is based on [Cauldron](https://github.com/dottorblaster/cauldron) by Alessio Biancalana.

## Features

- **A library that is whole without an account**: save articles and keep them on your computer.
- **Instapaper, if you want it**: connect with a personal token and your articles sync both ways. The sync can be turned off, and the library stays yours.
- **Read offline**: the text and the images of an article are kept, so it opens with no network.
- **Folders, tags, favorites and search**: find an article again, or move it to the archive when you are done.
- **Undo**: take back what you did by mistake.
- **The keyboard**: every action can be done from the keyboard.
- **Light and dark, wide and narrow**: it follows your system style and adapts from a large window to a phone-sized one.
- **English and Brazilian Portuguese**.

Not there yet: Discover, My Documents, Books, annotations and the new reader with its typography.

## Installation

Lectern is not on Flathub yet. Build and install it as a Flatpak from this repository, as described in [Building the project](#building-the-project).

## Getting Started

1. Build and install the Lectern Flatpak, and launch it from your GNOME application menu.
2. Without an account: press the plus button (Save an Article, Ctrl+N) to save an article from its address. It appears in the Inbox and opens in the reader.
3. With Instapaper: open the main menu, then Preferences, then Accounts, and paste your personal token. The row Get a Token opens Instapaper’s page for it; the token is shown only once, so copy it right away. Your articles are fetched into the library, and the sync can be turned off there at any time.
4. Use the sidebar to move between Inbox, Favorites, Archive, folders and tags, and the search button to look for an article.

## Building the project

Lectern builds inside the GNOME 51 Flatpak SDK, with the Rust and LLVM extensions of the freedesktop 26.08 base, so the host only needs `flatpak`, `make`, `git` and `python3`. Install the SDK, the runtime, the extensions and the Flatpak builder once:

```shell
flatpak install --user flathub org.gnome.Sdk//51 org.gnome.Platform//51 org.freedesktop.Sdk.Extension.rust-stable//26.08 org.freedesktop.Sdk.Extension.llvm23//26.08 org.flatpak.Builder
```

Then, from the repository root (`make help` lists every target):

```shell
make build     # compile (debug)
make test      # run the tests
make install   # build and install the development app, io.github.paivaricardo.Lectern.Devel
make install MANIFEST=build-aux/io.github.paivaricardo.Lectern.json   # the release app, io.github.paivaricardo.Lectern
```

Both apps install alongside Cauldron from Flathub, under their own IDs.

## Running the project

```shell
make run       # install, then launch the development app
flatpak run io.github.paivaricardo.Lectern.Devel
```

## Release Process

When preparing a new release, follow this checklist to ensure all version references are updated:

1. **Update `Cargo.toml`**: Bump the version number in the `[workspace.package]` section of the root `Cargo.toml`
2. **Update `Cargo.lock`**: Run `cargo build` or `cargo update --workspace` to update the lock file with the new version
3. **Update `meson.build`**: Bump the version number in the `project()` function
4. **Update `data/io.github.paivaricardo.Lectern.metainfo.xml.in.in`**: Add a new `<release>` entry at the top of the releases section with:
   - Version number
   - Release date
   - Changelog describing new features, improvements, and bug fixes

After updating these files, commit the changes and create a new git tag matching the version number.

## Community

Join the GNOME and gtk-rs community!

- [Matrix chat](https://matrix.to/#/#rust:gnome.org): chat with other developers using gtk-rs
- [Discourse forum](https://discourse.gnome.org/tag/rust): topics tagged with `rust` on the GNOME forum.
- [GNOME circle](https://circle.gnome.org/): take inspiration from applications and libraries already extending the GNOME ecosystem.

## Credits

- [Cauldron](https://github.com/dottorblaster/cauldron) by Alessio Biancalana, the app Lectern is based on
- [Podcasts](https://gitlab.gnome.org/World/podcasts)
- [Shortwave](https://gitlab.gnome.org/World/Shortwave)

## License

Lectern is free software: you can redistribute it and/or modify it under the terms of the [GNU General Public License](COPYING) as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version (`GPL-3.0-or-later`).

Lectern is based on [Cauldron](https://github.com/dottorblaster/cauldron) by Alessio Biancalana, released under the [Apache License 2.0](LICENSES/Apache-2.0.txt). The files that come from Cauldron keep Alessio Biancalana's copyright notices and are distributed under both licenses (`Apache-2.0 AND GPL-3.0-or-later`). Lectern has modified many of them, the ones that also carry Ricardo Paiva's copyright line, and the git history records every change. The files written for Lectern are `GPL-3.0-or-later`, and the AppStream metadata is `CC0-1.0`.

Cauldron itself started from the [GTK Rust template](https://gitlab.gnome.org/World/Rust/gtk-rust-template) by Bilal Elmoussaoui, through its [Relm4 fork](https://github.com/Relm4/relm4-template), which is under the [X11 license](LICENSES/X11.txt). The files that still contain parts of the template carry its notice and add X11 to their licenses, and the few build files that are unchanged copies of it are under X11 alone. The pre-commit hook in `hooks/` comes from [Fractal](https://gitlab.gnome.org/World/fractal) and is `GPL-3.0-or-later`.

The project follows the [REUSE specification](https://reuse.software/spec/): each file states its copyright and license in a header or, when it cannot hold one or a tool rewrites it (images, translations, the lock file, the Flatpak manifest), in [`REUSE.toml`](REUSE.toml). The full license texts are in [`LICENSES/`](LICENSES/), and `reuse lint` checks that every file is covered.
