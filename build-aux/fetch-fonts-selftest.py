#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
"""Proves build-aux/fetch-fonts.sh without the network: a catalog of its own whose
addresses are files, read with LECTERN_FETCH_PROTO, one font straight and one
inside a zip.

    python3 -B build-aux/fetch-fonts-selftest.py
"""
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "fetch-fonts.sh")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def run(folder, catalog, *args):
    env = dict(os.environ, LECTERN_FONT_CATALOG=catalog, LECTERN_FETCH_PROTO="=file")
    done = subprocess.run(["sh", SCRIPT, *args, folder], env=env, capture_output=True, text=True)
    return done.returncode, done.stdout


def check(condition, what):
    if not condition:
        sys.exit("FAILED: " + what)
    print("ok:", what)


def main():
    with tempfile.TemporaryDirectory() as tmp:
        source = os.path.join(tmp, "source")
        os.mkdir(source)
        straight = b"a font, straight\n" * 10
        member = b"a font, in a zip\n" * 10
        text = b"a license\n"
        with open(os.path.join(source, "Plain-VF.ttf"), "wb") as out:
            out.write(straight)
        with open(os.path.join(source, "Plain-OFL.txt"), "wb") as out:
            out.write(text)
        archive = os.path.join(source, "Zipped.zip")
        with zipfile.ZipFile(archive, "w") as zipped:
            zipped.writestr("Zipped-1.0/Zipped-Regular.ttf", member)
        zip_sum = sha(open(archive, "rb").read())

        def entry(file, role, url, data, **more):
            return dict(file=file, role=role, url="file://" + url, sha256=sha(data), **more)

        def catalog(path, wrong=False):
            fonts = [
                {"id": "plain", "files": [
                    entry("Plain-VF.ttf", "font", os.path.join(source, "Plain-VF.ttf"), straight),
                    entry("Plain-OFL.txt", "license", os.path.join(source, "Plain-OFL.txt"), text)]},
                {"id": "zipped", "files": [
                    entry("Zipped-Regular.ttf", "font", archive, member,
                          archive={"sha256": "0" * 64 if wrong else zip_sum,
                                   "member": "Zipped-1.0/Zipped-Regular.ttf"})]},
            ]
            with open(path, "w") as out:
                json.dump({"fonts": fonts}, out)
            return path

        good = catalog(os.path.join(tmp, "good.json"))
        folder = os.path.join(tmp, "fonts")

        status, out = run(folder, good, "--check")
        check(status == 1 and "FAIL Plain-VF.ttf missing" in out and "OK" not in out,
              "--check on an empty folder fails and downloads nothing")
        check(not os.path.exists(os.path.join(folder, "Plain-VF.ttf")), "--check leaves the folder as it was")

        status, out = run(folder, good)
        check(status == 0 and out == "OK plain\nOK zipped\n", "the download says OK for each font")
        check(open(os.path.join(folder, "Zipped-Regular.ttf"), "rb").read() == member,
              "a member of an archive is taken out whole")
        check(sorted(os.listdir(folder)) == ["Plain-OFL.txt", "Plain-VF.ttf", "Zipped-Regular.ttf"],
              "nothing else is left in the folder")

        status, out = run(folder, good, "--check")
        check(status == 0 and out == "OK plain\nOK zipped\n", "--check says OK for a whole folder")

        path = os.path.join(folder, "Plain-VF.ttf")
        flipped = bytearray(straight)
        flipped[3] ^= 1
        with open(path, "wb") as out:
            out.write(flipped)
        status, out = run(folder, good, "--check")
        check(status == 1 and "FAIL Plain-VF.ttf wrong sum" in out and "OK zipped" in out,
              "--check fails when one byte of a file changes")
        check(open(path, "rb").read() == bytes(flipped), "--check changes nothing")

        status, out = run(folder, good)
        check(status == 0 and open(path, "rb").read() == straight, "the download mends a changed file")

        bad = catalog(os.path.join(tmp, "bad.json"), wrong=True)
        os.remove(os.path.join(folder, "Zipped-Regular.ttf"))
        status, out = run(folder, bad)
        check(status == 1 and "FAIL Zipped-Regular.ttf" in out and "OK plain" in out,
              "an archive whose sum does not match fails the font and not the others")
        check(not os.path.exists(os.path.join(folder, "Zipped-Regular.ttf")), "and leaves no file of it")

        # A file with a wrong sum that was there is deleted.
        with open(os.path.join(folder, "Zipped-Regular.ttf"), "wb") as out:
            out.write(b"not what the catalog says")
        status, out = run(folder, bad)
        check(status == 1 and not os.path.exists(os.path.join(folder, "Zipped-Regular.ttf")),
              "a file whose sum does not match is deleted from the folder")
        check(not any(name.endswith(".partial") for name in os.listdir(folder)), "no partial file is left")

        plain = os.path.join(tmp, "plain.json")
        files = json.load(open(good))
        files["fonts"][0]["files"][0]["file"] = "../escape.ttf"
        json.dump(files, open(plain, "w"))
        status, out = run(folder, plain)
        check(status != 0 and not os.path.exists(os.path.join(tmp, "escape.ttf")),
              "a name that is not plain is refused")

        # Without the test's setting, only https is taken.
        env = dict(os.environ, LECTERN_FONT_CATALOG=good)
        env.pop("LECTERN_FETCH_PROTO", None)
        other = os.path.join(tmp, "other")
        done = subprocess.run(["sh", SCRIPT, other], env=env, capture_output=True, text=True)
        check(done.returncode == 1 and not os.listdir(other), "a file:// address is not taken by default")


main()
