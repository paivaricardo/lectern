#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
"""Break one rule of a Rust file at a time, and name the tests that notice.

    python3 -B build-aux/mutate.py FILE.rs FILTER RULES.toml [FIRST]

Run it from the worktree's root, with the changes of FILE.rs committed. FILTER
is the test filter (`library::content`), in the crate of the file. RULES.toml holds one `[[rule]]` per
change, each with a `name`, the `old` text, found exactly once before the tests
of the file, and the `new` one; keep it out of the repository. With FIRST, the
run begins at that rule, counted from 1.

The tests run once before any change, and must pass. FILE.rs is put back after
each rule, also on Ctrl+C and on a SIGTERM. A run longer than LIMIT is stopped,
and is a hang: the tests noticed, but one of them should fail instead. Exit 1
when a rule is broken and no test fails, or the tests hang, or the rule does not
compile.
"""
import os
import re
import signal
import subprocess
import sys
import tomllib

LIMIT = 180  # seconds, with the compilation
TESTS = '#[cfg(test)]\nmod tests {'


def tests_of(path, test_filter):
    """What `make test` runs for a file: the tests of its crate that match."""
    crate = '-p lectern-gtk' if 'lectern-gtk' in path else '-p lectern-core --lib'
    return f'TEST_ARGS={crate} {test_filter}'


def run_tests(test_args):
    """The exit status and the output of the tests, or None when they hang."""
    run = subprocess.Popen(
        ['make', 'test', test_args],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True)
    try:
        output = run.communicate(timeout=LIMIT)[0]
        return run.returncode, output
    except subprocess.TimeoutExpired:
        return None
    finally:
        if run.poll() is None:
            os.killpg(run.pid, signal.SIGTERM)
            run.communicate()


def verdict(result):
    """Whether a test failed, as it should, and what to say."""
    if result is None:
        return False, 'the tests hang'
    status, output = result
    failed = sorted(set(re.findall(r'^test (?:\S+::)?(\S+) \.\.\. FAILED', output, re.M)))
    if failed:
        return True, ', '.join(failed)
    if status == 0:
        return False, 'no test fails'
    errors = [line for line in output.splitlines() if line.startswith('error')]
    return False, f'does not compile or run: {errors[0] if errors else "see make test"}'


def main(path, test_filter, rules_path, first='1'):
    # A shell starts a background job with SIGINT ignored, and a SIGTERM ends
    # Python without its `finally`: both would leave the broken rule in FILE.rs.
    for stop in (signal.SIGINT, signal.SIGTERM):
        signal.signal(stop, signal.default_int_handler)

    with open(path, encoding='utf-8') as file:
        original = file.read()
    with open(rules_path, 'rb') as file:
        rules = tomllib.load(file)['rule'][int(first) - 1:]
    code, mark, tests = original.partition(TESTS)

    test_args = tests_of(path, test_filter)
    result = run_tests(test_args)
    if result is None or result[0] != 0 or not re.search(r'^test .* \.\.\. ok$', result[1], re.M):
        print('the tests do not pass, or the filter finds none: nothing was changed')
        return 2

    unnoticed = 0
    for rule in rules:
        found = code.count(rule['old'])
        if found != 1:
            noticed, said = False, f'the old text is there {found} times'
        else:
            try:
                with open(path, 'w', encoding='utf-8') as file:
                    file.write(code.replace(rule['old'], rule['new']) + mark + tests)
                result = run_tests(test_args)
            finally:
                with open(path, 'w', encoding='utf-8') as file:
                    file.write(original)
            noticed, said = verdict(result)
        unnoticed += not noticed
        print(f"{'ok' if noticed else '!!'}  {rule['name']}: {said}", flush=True)
    print(f'{len(rules)} rules, {unnoticed} without a failing test')
    return 1 if unnoticed else 0


if __name__ == '__main__':
    if len(sys.argv) not in (4, 5):
        sys.exit(__doc__)
    sys.exit(main(*sys.argv[1:]))
