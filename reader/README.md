<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# The reader

The portable reader: a page of HTML, CSS and JavaScript that WebKitGTK shows
with foliate-js, shared by every interface of Lectern. Everything in this folder
is installed as it is under `share/lectern/reader/` (the `PKGDATADIR` of
`config.rs`) by `install_subdir` in the root `meson.build`, so a new file here
needs no change to any build file. The one exception is `tests/`, which stays out
of the package.

- `vendor/foliate-js/`: foliate-js, copied byte for byte from a pinned commit.
  Never edit a file there; `UPSTREAM.md` says where it comes from and how to
  update it (`build-aux/update-foliate-js.sh`).

The page is served to WebKit through the `lectern://reader/` scheme, and only
the JavaScript of this folder ever runs (DEC-069); the code of an article never
does.
