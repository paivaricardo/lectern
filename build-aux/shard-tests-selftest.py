#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the test runner (`shard-tests.py`), on a fake test binary.

The runner decides whether `make test` is green, so it is tested: a test that
aborts, one that leaves with status 0 in the middle of its shard, one that
brings the display down once or every time, a binary that lists a test and never
reports it. No display and no toolkit: the fake binary says what libtest says,
and a fake `run-headless.sh` starts a process that stands for the display.

Run it as `python3 -B build-aux/shard-tests-selftest.py`. SHARD_TESTS names the
runner to test (the mutations of the runner are tried that way).
"""

import importlib.util
import os
import stat
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
RUNNER = os.environ.get("SHARD_TESTS", os.path.join(HERE, "shard-tests.py"))

FAKE_BINARY = """#!{python}
import os, signal, sys, time
names = {names!r}
args = sys.argv[1:]
if "--list" in args:
    skips = [args[i + 1] for i, arg in enumerate(args) if arg == "--skip"]
    filters = [arg for i, arg in enumerate(args) if not arg.startswith("-") and (i == 0 or args[i - 1] != "--skip")]
    for name in names:
        if any(skip in name for skip in skips) or (filters and not any(f in name for f in filters)):
            continue
        print(name + ": test")
    sys.exit(0)
name = args[args.index("--exact") + 1]
state = os.environ["FAKE_STATE"]
marker = os.path.join(state, name.replace("::", "_"))

def report(word, code):
    print("running 1 test")
    if name.startswith("panics"):
        print("test %s - should panic ... %s" % (name, word))
    else:
        print("test %s ... %s" % (name, word))
    print("test result: %s. 1 passed; 0 failed" % word)
    sys.exit(code)

if name.startswith("fails"):
    print("thread 'main' panicked: on purpose")
    report("FAILED", 101)
if name.startswith("leaves"):
    sys.exit(0)
if name.startswith("aborts"):
    os.abort()
if name.startswith("unlisted"):
    sys.exit(0)
if name.startswith("slowly"):
    time.sleep(0.3)
if name.startswith("hangs"):
    print("in an endless loop", flush=True)
    time.sleep(100)
if name.startswith("kills_once") or name.startswith("kills_always"):
    first = not os.path.exists(marker)
    open(marker, "w").close()
    if first or name.startswith("kills_always"):
        os.kill(int(os.environ["HEADLESS_BROADWAYD_PID"]), signal.SIGKILL)
        time.sleep(0.2)
        print("Unable to read from broadway server: eof")
        sys.exit(1)
report("ok", 0)
"""

# The display of the fake is a child that nobody waits for: killed, it stays a
# zombie until the shell reaps it, and with FAKE_REAPS the shell does it at once
# and the process is gone, the two ways the real display can be found dead.
FAKE_HEADLESS = """#!{python}
import os, subprocess, sys, threading, time
display = subprocess.Popen(["sleep", "1000"])
if os.environ.get("FAKE_REAPS"):
    def reap():
        while True:
            display.poll()
            time.sleep(0.01)
    threading.Thread(target=reap, daemon=True).start()
environment = dict(os.environ, HEADLESS_BROADWAYD_PID=str(display.pid))
status = subprocess.run(sys.argv[1:], env=environment, check=False).returncode
display.kill()
sys.exit(status)
"""


def load_runner():
    spec = importlib.util.spec_from_file_location("shard_tests", RUNNER)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def write_executable(path, text):
    with open(path, "w") as handle:
        handle.write(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


class Runner(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.headless = os.path.join(self.folder.name, "headless.sh")
        write_executable(self.headless, FAKE_HEADLESS.format(python=sys.executable))

    def run_runner(self, names, shards=2, extra=(), reaps=False):
        binary = os.path.join(self.folder.name, "binary")
        write_executable(binary, FAKE_BINARY.format(python=sys.executable, names=names))
        environment = dict(
            os.environ,
            CARGO_PKG_NAME="lectern-gtk",
            LECTERN_TEST_PROCESSES=str(shards),
            LECTERN_HEADLESS=self.headless,
            FAKE_STATE=self.folder.name,
            LECTERN_TEST_LIMIT="1",
            **({"FAKE_REAPS": "1"} if reaps else {}),
        )
        done = subprocess.run(
            [sys.executable, "-B", RUNNER, binary, *extra],
            env=environment, capture_output=True, text=True, timeout=120, check=False,
        )
        return done.returncode, done.stdout + done.stderr

    def summary(self, output):
        line = [l for l in output.splitlines() if l.startswith("test result:")][-1]
        return line

    def test_a_suite_that_passes_is_green_and_counts_every_test(self):
        code, output = self.run_runner(["a::one", "a::two", "b::three", "b::four", "c::five"])
        self.assertEqual(code, 0, output)
        self.assertIn("5 passed; 0 failed", self.summary(output))

    def test_a_test_that_should_panic_is_reported_with_its_own_line_and_counts(self):
        code, output = self.run_runner(["a::one", "panics::two", "b::three"], shards=2)
        self.assertEqual(code, 0, output)
        self.assertIn("test panics::two ... ok", output)
        self.assertIn("3 passed; 0 failed", self.summary(output))

    def test_a_failed_test_fails_the_run_and_shows_why_and_the_others_still_run(self):
        code, output = self.run_runner(["a::one", "fails::two", "b::three", "b::four"])
        self.assertNotEqual(code, 0)
        self.assertIn("test fails::two ... FAILED", output)
        self.assertIn("panicked: on purpose", output)
        self.assertIn("3 passed; 1 failed", self.summary(output))

    def test_a_test_that_leaves_with_status_zero_is_a_failure_and_the_shard_goes_on(self):
        # Three tests in one shard, and the middle one leaves: green with two
        # of three was the fault.
        code, output = self.run_runner(["a::one", "b::x", "leaves::two", "b::y", "a::three"], shards=2)
        self.assertNotEqual(code, 0, output)
        self.assertIn("test leaves::two ... FAILED", output)
        self.assertIn("left with status 0", output)
        self.assertIn("test a::three ... ok", output)
        self.assertIn("4 passed; 1 failed", self.summary(output))

    def test_a_test_that_aborts_is_one_failed_test_and_the_others_run(self):
        code, output = self.run_runner(["a::one", "b::x", "aborts::two", "b::y", "a::three"], shards=2)
        self.assertNotEqual(code, 0, output)
        self.assertIn("test aborts::two ... FAILED", output)
        self.assertIn("killed by signal", output)
        self.assertIn("4 passed; 1 failed", self.summary(output))

    def test_a_test_that_never_ends_is_stopped_and_fails_and_the_others_run(self):
        code, output = self.run_runner(["a::one", "hangs::two", "b::three", "c::four"], shards=2)
        self.assertNotEqual(code, 0, output)
        self.assertIn("test hangs::two ... FAILED", output)
        self.assertIn("did not end in 1 seconds", output)
        self.assertIn("in an endless loop", output)
        self.assertIn("3 passed; 1 failed", self.summary(output))

    def test_a_test_that_the_binary_lists_and_never_reports_does_not_pass(self):
        # Listed by the binary, but the run of it prints nothing and exits 0:
        # what ran is compared with the list.
        code, output = self.run_runner(["a::one", "unlisted::two"], shards=2)
        self.assertNotEqual(code, 0, output)
        self.assertIn("test unlisted::two ... FAILED", output)

    def test_a_display_that_dies_once_is_replaced_and_the_test_runs_again(self):
        code, output = self.run_runner(["a::one", "b::x", "kills_once::two", "b::y", "a::three", "b::z", "a::four"], shards=2)
        self.assertEqual(code, 0, output)
        self.assertIn("the display died", output)
        self.assertIn("7 passed; 0 failed", self.summary(output))

    def test_a_display_that_is_gone_and_reaped_is_replaced_too(self):
        code, output = self.run_runner(
            ["a::one", "b::x", "kills_once::two", "b::y", "a::three"], shards=2, reaps=True
        )
        self.assertEqual(code, 0, output)
        self.assertIn("the display died", output)
        self.assertIn("5 passed; 0 failed", self.summary(output))

    def test_a_test_that_brings_the_display_down_every_time_fails_and_the_rest_runs(self):
        code, output = self.run_runner(["a::one", "b::x", "kills_always::two", "b::y", "a::three", "b::z", "a::four"], shards=2)
        self.assertNotEqual(code, 0, output)
        self.assertIn("test kills_always::two ... FAILED", output)
        self.assertIn("brought the display down", output)
        self.assertIn("6 passed; 1 failed", self.summary(output))

    def test_the_tests_that_the_arguments_do_not_select_do_not_run(self):
        code, output = self.run_runner(["a::one", "a::two", "b::three"], extra=["--skip", "b::"])
        self.assertEqual(code, 0, output)
        self.assertIn("2 passed", self.summary(output))
        self.assertNotIn("b::three", output)
        code, output = self.run_runner(["a::one", "a::two", "b::three"], extra=["a::"])
        self.assertIn("2 passed", self.summary(output))

    def test_a_shard_that_is_slow_does_not_hold_the_others_back(self):
        code, output = self.run_runner(["slowly::one", "a::two", "a::three", "a::four"], shards=2)
        self.assertEqual(code, 0, output)
        self.assertIn("4 passed", self.summary(output))


class Verdict(unittest.TestCase):
    def test_a_test_that_is_on_the_list_and_did_not_report_is_a_failure(self):
        runner = load_runner()
        passed, failed, ignored, missing = runner.verdict(
            ["a", "b", "c", "d"], {"a": "ok", "c": "ok", "d": "ignored"}
        )
        self.assertEqual((passed, failed, ignored, missing), (2, 1, 1, ["b"]))

    def test_a_test_that_reported_and_was_not_listed_is_not_counted(self):
        runner = load_runner()
        passed, failed, ignored, missing = runner.verdict(["a"], {"a": "ok", "z": "ok"})
        self.assertEqual((passed, failed, ignored, missing), (1, 0, 0, []))

    def test_a_failed_report_is_a_failure(self):
        runner = load_runner()
        self.assertEqual(runner.verdict(["a", "b"], {"a": "FAILED", "b": "ok"})[:3], (1, 1, 0))


if __name__ == "__main__":
    unittest.main(verbosity=1)
