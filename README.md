<!--
SPDX-FileCopyrightText: 2019 Bilal Elmoussaoui
SPDX-FileCopyrightText: 2024-2026 Alessio Biancalana <alessio@dottorblaster.it>
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: X11 AND Apache-2.0 AND GPL-3.0-or-later
-->

# Lectern

Lectern is a reading app for GNOME, written in Rust with GTK 4 and libadwaita. For now it is a native client for [Instapaper](https://www.instapaper.com/): it lets you read the articles saved in your Instapaper account.

Lectern is based on [Cauldron](https://github.com/dottorblaster/cauldron) by Alessio Biancalana.


<div align="center">

![Main window](data/resources/screenshots/main_view.png "Main window")
</div>

## Features

- **Instapaper Integration**: Lectern seamlessly integrates with your Instapaper account, allowing you to access and read the articles you have saved.
- **Native Article View**: Read your saved content directly in the app with a clean, distraction-free reading experience.
- **Add Bookmarks**: Save new articles to your Instapaper account directly from Lectern without leaving the app.
- **Article Filtering**: Quickly find specific articles with built-in search and filtering capabilities.
- **Article Metadata**: View useful information like author, word count, and estimated reading time for each article.
- **Persistent Storage**: Your articles are cached locally and persist across app restarts for quick access.
- **GNOME-Friendly UI**: The application's user interface is designed to blend in with the GNOME desktop environment, providing a native and intuitive experience.
- **Responsive Design**: Lectern's layout adapts to different screen sizes and resolutions, ensuring a great experience on a variety of devices.
- **Dark Mode**: Full support for both light and dark themes that adapt to your system preferences.

## Installation

Lectern is not on Flathub yet. Build and install it as a Flatpak from this repository, as described in [Building the project](#building-the-project).

## Getting Started

- Build and install the Lectern Flatpak.
- Launch the application from your GNOME application menu.
- Sign in to your Instapaper account when prompted.
- Start reading your saved articles!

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

Both apps install alongside Cauldron from Flathub, under their own IDs. The release manifest does not carry Instapaper API keys yet, so for now only the development app can sign in.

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
