#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
"""Puts the module `lectern-fonts` into the Flatpak manifests, from the catalog.

    python3 -B build-aux/fonts-manifest.py [--check]

The module downloads each file of crates/lectern-core/src/reader/fonts/catalog.json
with its SHA-256 and installs the faces in /app/share/lectern/fonts/ (which the
app reads as PKGDATADIR/fonts) and the texts of the licenses in
/app/share/licenses/<app id>/fonts/. It goes before the module of the app.

It prints only the names of the files it writes: the Devel manifest is never
shown. With --check it writes nothing and exits 1 if a manifest is not what the
catalog asks for.
"""
import glob
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CATALOG = os.path.join(ROOT, "crates/lectern-core/src/reader/fonts/catalog.json")
NAME = "lectern-fonts"
FONTS = "/app/share/lectern/fonts"


def module(app_id):
    files = [entry for font in json.load(open(CATALOG, encoding="utf-8"))["fonts"] for entry in font["files"]]
    sources, commands, folders = [], [], {}
    for entry in files:
        archive = entry.get("archive")
        if archive:
            # One source for each archive, taken out in a folder of its own.
            folder = "archive-" + archive["sha256"][:12]
            if folder not in folders:
                folders[folder] = True
                sources.append({"type": "archive", "url": entry["url"], "sha256": archive["sha256"],
                                "dest": folder, "strip-components": 0})
            path = folder + "/" + archive["member"]
        else:
            sources.append({"type": "file", "url": entry["url"], "sha256": entry["sha256"],
                            "dest-filename": entry["file"]})
            path = entry["file"]
        target = FONTS if entry["role"] == "font" else f"/app/share/licenses/{app_id}/fonts"
        commands.append(f"install -Dm644 {path} {target}/{entry['file']}")
    return {"name": NAME, "buildsystem": "simple", "build-commands": commands, "sources": sources}


def updated(manifest):
    """The manifest with the module in place of the one it had, or before the app's."""
    modules = [m for m in manifest["modules"] if not (isinstance(m, dict) and m.get("name") == NAME)]
    manifest = dict(manifest)
    manifest["modules"] = [module(manifest["id"]), *modules]
    return manifest


def main(check):
    stale = False
    for path in sorted(glob.glob(os.path.join(ROOT, "build-aux/io.github.paivaricardo.Lectern*.json"))):
        raw = open(path, encoding="utf-8").read()
        new = json.dumps(updated(json.loads(raw)), indent=4, ensure_ascii=False) + "\n"
        if new == raw:
            continue
        if check:
            print("not what the catalog asks for:", os.path.basename(path))
            stale = True
            continue
        # The whole file at once, never half of it.
        partial = path + ".partial"
        with open(partial, "w", encoding="utf-8") as out:
            out.write(new)
        os.replace(partial, path)
        print("written:", os.path.basename(path))
    return 1 if stale else 0


if __name__ == "__main__":
    sys.exit(main("--check" in sys.argv[1:]))
