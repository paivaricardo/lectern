#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
"""The test runner of `make test`: the tests of lectern-gtk in several processes.

Cargo calls it as `shard-tests.py TEST_BINARY ARGS...` (see the Makefile). The
tests of the interface open windows and wait for them, and the `#[gtk::test]`
tests of one process take turns on one thread, so a suite of hundreds of them is
slow in one process. Here the tests the arguments select are listed and dealt
out round-robin to a few shards, each on a headless display of its own
(`run-headless.sh`, with its own number).

**Each test runs in a process of its own**, one after the other on the display
of its shard. A process costs a tenth of a second; what it buys is that no test
meets what another left in the toolkit (Broadway's `append_node_ops` assertion
brought the display down for some sequences of windows in one process, always
the same ones), that a test that aborts, or leaves with status 0, is one failed
test and not a missing third of a shard, and that a test that never reported
cannot pass: what ran is compared with the list.

A shard whose display dies starts another display and goes on with the tests
that had not reported. The test that was running when it died gets a second
try; if it brings the display down again it is a failed test. One end of the
display is not held against the test so soon: the `append_node_ops` assertion
is a bug of gtk4-broadwayd, which a menu or a popover meets now and then on a
busy machine (some 20 of 100 runs), and the test gets a few tries more.

A test that does not end in TEST_LIMIT seconds is stopped, and fails with its
name: without it, one endless loop held the whole suite and said nothing.

The output of each shard is printed whole, one after the other, and a last line
sums them as libtest would. Every other test binary runs as it is.
LECTERN_TEST_PROCESSES sets the number of shards (default 4; 1 runs the binary
as it is), and LECTERN_TEST_LIMIT the seconds that a test may take (default 180).
"""

import os
import re
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
HEADLESS = os.environ.get("LECTERN_HEADLESS", os.path.join(HERE, "run-headless.sh"))
FIRST_DISPLAY = 20
# What the worker says when the display it runs on is gone.
DISPLAY_DIED = 75
# How many times a test may bring the display down before it is a failure.
TRIES_OF_A_TEST = 2
# How many displays a shard may lose before it gives up on the tests left.
DISPLAYS_OF_A_SHARD = 6
# What gtk4-broadwayd says when it stops on its own bug, whatever the test does,
# and how many times one test may meet it, and one shard, before it counts.
GTK_BUG = "append_node_ops: assertion failed: (!reused_node->consumed)"
TRIES_WITH_THE_BUG = 6
DISPLAYS_WITH_THE_BUG = 40
# How many seconds a test may take. The longest takes some ten on a free machine.
TEST_LIMIT = float(os.environ.get("LECTERN_TEST_LIMIT", "180"))
# A test that takes longer than this, in seconds, is named in the output.
SLOW_TEST = 5
# How much of the output of a failed test is shown.
SHOWN_LINES = 300

RESULT = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)\b", re.MULTILINE)
DIED_WHILE = re.compile(r"^shard-tests: the display died while running (\S+)$", re.MULTILINE)


def run_as_it_is(binary, args):
    os.execv(binary, [binary] + args)


def split_arguments(args):
    """The filters, the skips and `--exact` of a libtest command line, and the rest."""
    filters, skips, exact, rest = [], [], False, []
    i = 0
    while i < len(args):
        arg = args[i]
        if arg == "--skip" and i + 1 < len(args):
            skips.append(args[i + 1])
            i += 2
            continue
        if arg.startswith("--skip="):
            skips.append(arg.split("=", 1)[1])
        elif arg == "--exact":
            exact = True
        elif arg.startswith("-"):
            # `--test-threads` is for one process; the shards take turns by themselves.
            if not arg.startswith("--test-threads"):
                rest.append(arg)
        else:
            filters.append(arg)
        i += 1
    return filters, skips, exact, rest


def list_tests(binary, filters, skips, exact):
    command = [binary, "--list", "--format=terse"] + filters
    for skip in skips:
        command += ["--skip", skip]
    if exact:
        command.append("--exact")
    listing = subprocess.run(command, capture_output=True, text=True, check=False)
    names = []
    for line in listing.stdout.splitlines():
        if line.endswith(": test"):
            names.append(line[: -len(": test")])
    return names


def display_is_alive():
    """Whether the Broadway daemon of this shard still runs (a zombie does not)."""
    pid = os.environ.get("HEADLESS_BROADWAYD_PID")
    if not pid:
        return True
    try:
        with open("/proc/%s/stat" % pid) as handle:
            state = handle.read().rsplit(")", 1)[1].split()[0]
    except (OSError, IndexError):
        return False
    return state not in ("Z", "X")


def run_test(binary, name, rest):
    """One run of one test in a process of its own: what the process did, or the
    text it had printed when it did not end in TEST_LIMIT seconds."""
    try:
        return subprocess.run(
            [binary, "--exact", name] + rest,
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, errors="replace", check=False, timeout=TEST_LIMIT,
        )
    except subprocess.TimeoutExpired as stopped:
        return said(stopped.stdout)


def result_line(name, output):
    """The line that says how the test ended. A test that should panic is reported
    as `test NAME - should panic ... ok`; the line printed here is the plain one,
    which is what the shard reads."""
    return re.search(
        r"^test %s(?: - should panic)? \.\.\. (ok|FAILED|ignored)\b" % re.escape(name), output, re.MULTILINE
    )


def worker(binary, rest):
    """Runs on the display: the tests named on stdin, each in a process of its own."""
    names = [line for line in sys.stdin.read().splitlines() if line]
    show_all = "--nocapture" in rest or "--show-output" in rest
    for name in names:
        if not display_is_alive():
            print("shard-tests: the display died before %s" % name, flush=True)
            sys.exit(DISPLAY_DIED)
        started = time.time()
        stopped = run_test(binary, name, rest)
        if isinstance(stopped, str):
            fail(name, "it did not end in %g seconds" % TEST_LIMIT, stopped)
            continue
        done = stopped
        took = time.time() - started
        if took > SLOW_TEST:
            print("shard-tests: %s took %.0f s" % (name, took), flush=True)
        output = done.stdout
        reported = result_line(name, output)
        if done.returncode == 0 and not reported:
            # A process that ends with status 0 did not fail. Its line may be
            # lost, though: the toolkit writes to the same pipe, and a message
            # of Fontconfig in the middle of "test NAME ... ok" breaks it in two.
            # The test runs once more, alone, and its second run is its result.
            print("shard-tests: the line of %s was lost; it runs again" % name, flush=True)
            stopped = run_test(binary, name, rest)
            if isinstance(stopped, str):
                fail(name, "it did not end in %g seconds, the second time" % TEST_LIMIT, stopped)
                continue
            done = stopped
            output = done.stdout
            reported = result_line(name, output)
        if done.returncode == 0 and reported and reported.group(1) != "FAILED":
            print("test %s ... %s" % (name, reported.group(1)), flush=True)
            if show_all:
                print("\n".join("    " + line for line in output.splitlines()), flush=True)
            continue
        if not display_is_alive():
            print("shard-tests: the display died while running %s" % name, flush=True)
            sys.exit(DISPLAY_DIED)
        if done.returncode < 0:
            why = "the process was killed by signal %d" % -done.returncode
        elif done.returncode == 0:
            why = "the process left with status 0 before the test reported"
        else:
            why = "the process ended with status %d" % done.returncode
        fail(name, why, output)


def said(output):
    """The text of what a stopped test printed, which may come as bytes or not at all."""
    return output.decode(errors="replace") if isinstance(output, bytes) else output or ""


def fail(name, why, output):
    """Prints a failed test, its reason and the end of what it said."""
    print("test %s ... FAILED" % name, flush=True)
    print("---- %s: %s ----" % (name, why), flush=True)
    # Indented, so that no line of it reads as a result: a test that says ok
    # and then dies has its own "ok" in there.
    shown = output.splitlines()[-SHOWN_LINES:]
    print("\n".join("    " + line for line in shown), flush=True)
    print("----", flush=True)


def run_worker(index, binary, names, rest):
    environment = dict(os.environ, HEADLESS_DISPLAY=str(FIRST_DISPLAY + index))
    command = [
        HEADLESS, sys.executable, "-B", os.path.abspath(__file__), "--worker", binary,
    ] + rest
    done = subprocess.run(
        command, env=environment, input="\n".join(names) + "\n",
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        text=True, errors="replace", check=False,
    )
    return done.returncode, done.stdout


def run_shard(index, binary, names, rest):
    """Every result of a shard, by test name, and what it printed."""
    started = time.time()
    results, output = {}, ""
    todo = list(names)
    tries, tries_with_the_bug = {}, {}
    displays = displays_with_the_bug = 0
    while todo:
        code, text = run_worker(index, binary, todo, rest)
        output += text
        for name, status in RESULT.findall(text):
            if name in todo:
                results[name] = status
        todo = [name for name in todo if name not in results]
        if not todo:
            break
        if code != DISPLAY_DIED:
            for name in todo:
                results[name] = "FAILED"
            output += "\n".join(
                "test %s ... FAILED\n---- %s: the shard ended (status %d) before it ran ----" % (name, name, code)
                for name in todo
            ) + "\n"
            break
        the_bug = GTK_BUG in text
        if the_bug:
            displays_with_the_bug += 1
            output += "shard-tests: that was a bug of gtk4-broadwayd, and not of the test\n"
        else:
            displays += 1
        culprit = DIED_WHILE.findall(text)
        culprit = culprit[-1] if culprit else None
        if culprit in todo:
            counted, limit = (tries_with_the_bug, TRIES_WITH_THE_BUG) if the_bug else (tries, TRIES_OF_A_TEST)
            counted[culprit] = counted.get(culprit, 0) + 1
            if counted[culprit] >= limit:
                results[culprit] = "FAILED"
                output += "test %s ... FAILED\n---- %s: it brought the display down %d times ----\n" % (
                    culprit, culprit, counted[culprit])
                todo.remove(culprit)
        if displays >= DISPLAYS_OF_A_SHARD or displays_with_the_bug >= DISPLAYS_WITH_THE_BUG:
            for name in todo:
                results[name] = "FAILED"
                output += "test %s ... FAILED\n---- %s: the display kept dying, and it did not run ----\n" % (name, name)
            break
        if todo:
            output += "shard-tests: the display died; going on with the %d tests that had not reported, on a new one\n" % len(todo)
    return results, output, time.time() - started


def verdict(names, reported):
    """What ran against what was listed: a test that did not report did not pass."""
    missing = [name for name in names if name not in reported]
    passed = sum(1 for name in names if reported.get(name) == "ok")
    ignored = sum(1 for name in names if reported.get(name) == "ignored")
    failed = sum(1 for name in names if reported.get(name) == "FAILED") + len(missing)
    return passed, failed, ignored, missing


def main():
    if len(sys.argv) > 2 and sys.argv[1] == "--worker":
        worker(sys.argv[2], sys.argv[3:])
        return
    binary, args = sys.argv[1], sys.argv[2:]
    processes = int(os.environ.get("LECTERN_TEST_PROCESSES", "4"))
    if (
        os.environ.get("CARGO_PKG_NAME") != "lectern-gtk"
        or processes <= 1
        or "--list" in args
        or "--ignored" in args
        or "--include-ignored" in args
    ):
        run_as_it_is(binary, args)

    filters, skips, exact, rest = split_arguments(args)
    names = list_tests(binary, filters, skips, exact)
    if len(names) < 2:
        run_as_it_is(binary, args)
    shards = [names[i::processes] for i in range(min(processes, len(names)))]

    print("\nrunning %d tests in %d processes" % (len(names), len(shards)), flush=True)
    started = time.time()
    with ThreadPoolExecutor(max_workers=len(shards)) as pool:
        futures = [pool.submit(run_shard, i, binary, shard, rest) for i, shard in enumerate(shards)]
        shard_results = [future.result() for future in futures]
    reported = {}
    for index, (results, output, seconds) in enumerate(shard_results):
        print("\n--- process %d: %d tests, %.0f s" % (index + 1, len(shards[index]), seconds))
        print(output, end="")
        reported.update(results)
    passed, failed, ignored, missing = verdict(names, reported)
    for name in missing:
        print("test %s ... FAILED\n---- %s: it did not report ----" % (name, name))
    status = 0 if failed == 0 else 101
    print(
        "\ntest result: %s. %d passed; %d failed; %d ignored; 0 measured; 0 filtered out; finished in %.2fs\n"
        % ("ok" if status == 0 else "FAILED", passed, failed, ignored, time.time() - started),
        flush=True,
    )
    sys.exit(status)


if __name__ == "__main__":
    main()
