<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# How to write a test of the page

Every `reader/tests/NAME.test.js` runs in a WebKitGTK `WebView` with no screen,
the engine of the app, inside `make test`. No Node, no npm, no network. This
folder is not installed: nothing the page needs at run time may live here.

```sh
make test TEST_ARGS='-p lectern-gtk --test reader_js'
```

One file is one ES module. It imports the bench and registers tests:

```js
import { test, assert, assertEqual } from './support.js';
import { something } from '../js/something.js';

test('what it proves, in a sentence', () => {
    assertEqual(something(2), 4);
});

test('a wait', async () => {
    await somethingThatHappens();
    assert(document.querySelector('p'));
});
```

- `test(name, fn)`: `fn` may be `async`. With one parameter it gets `done` and
  ends when `done()` is called (`done(error)` fails it).
- `assert(condition, message)` and `assertEqual(actual, expected, message)`; the
  second compares arrays and plain objects by their parts.
- Each test has its own `done`. A `done` that is called twice, or after its test
  ended, fails the file: it would otherwise end the test that runs now.
- A test that does not end in 10 seconds fails (`test(name, fn, {timeoutMs})`
  changes it for one test; the whole file has 120 seconds, for a slow machine);
  the next one still runs.
- A file that fails to load, throws outside a test, or registers no test fails.
- What a test starts and does not wait for is not lost. A throw after `done()`
  fails the file. At the end of the file the bench waits up to two seconds for
  the timers, the frames and the requests that are left (`setTimeout`,
  `requestAnimationFrame`, `fetch`), then two frames: an `assert` that fails in
  one of them fails the file, also in the last test. What is still there after
  that (a `setInterval`, a chain of timers that goes on) fails the file too.
  Better still, `await` it. A `test()` called after the file has loaded would
  never run, and fails the file. The line of such a failure may be missing: a
  throw in a timer leaves no frame of the test.
- The view is in a window of 800 by 600, as in the app: `innerWidth`,
  `requestAnimationFrame` and `ResizeObserver` work. The title bar takes some of
  the height.
- `lectern://reader/article/<id>` serves `reader/tests/articles/<id>.html` with
  the policy of an article (no script runs in it, no image or font from outside).
  An article of the tests carries the SPDX header too, as an HTML comment after
  the doctype (`reuse lint` stops on a file without one).
- The page is `lectern://reader/_bench/run.html?file=NAME.test.js`, so the
  files of `reader/` load with a relative or an absolute `lectern://reader/...`
  address, and `webkit.messageHandlers.bench` is the bench's own: do not use it.
  A page that is not this one (a shell, an article) is built by the test.
- The examples of the protocol are served too: `fetch('../protocol/golden/index.json')`
  from a file in this folder, `new URL('../protocol/golden/', import.meta.url)`.
- `console.log` goes to the host and is printed only when its file fails.
- Wait for a state, never for a time: `await` the event, not a `setTimeout`.
  The CI is slow and shared.

`harness.test.js` proves the bench itself; `support.js` has the details.
