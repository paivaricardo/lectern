// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The bench of the page's tests: what every `reader/tests/*.test.js` imports.
//
//     import { test, assert, assertEqual } from './support.js';
//
//     test('a place is a fraction', () => {
//         assertEqual(1 / 4, 0.25);
//     });
//
//     test('waits for something', async () => {
//         await somethingThatHappens();
//     });
//
//     test('with a callback', (done) => {
//         something.then(() => { assert(true); done(); });
//     });
//
// Each test gets its own `done`. Calling it twice, or after the test has ended
// (it timed out, or it returned), fails the whole file: a `done` that is late
// must never end the test that runs now.
//
// The test binary `crates/lectern-gtk/tests/reader_js.rs` loads each file in a
// WebView with no screen (the engine the app uses), through the page
// `lectern://reader/_bench/run.html?file=NAME.test.js`, which calls `runFile`
// below. The tests of a file run one after the other; the result of each goes
// to the host, which prints one line for each file and fails with the file and
// the line of the first `assert` that failed. A test that does not end in 10
// seconds fails (`test(name, fn, {timeoutMs})` changes it for one test).
//
// What a test starts and does not wait for is not lost. A throw after `done()`
// fails the file. At the end of the file the bench waits (up to two seconds)
// for the timers, the frames and the requests that are left, then two frames,
// so that an `assert` that fails in one of them fails the file; what is still
// there after that (a `setInterval`, a timer that goes on) fails the file too.
// A `test()` called after the file has loaded would never run: it fails the
// file. Nothing is needed from Node, npm or the network.

const DEFAULT_TIMEOUT_MS = 10_000;
const SETTLE_MS = 2_000;

// The page's own timers: a test file may replace `setTimeout`, the bench may not.
const realSetTimeout = globalThis.setTimeout.bind(globalThis);
const realFrame = globalThis.requestAnimationFrame.bind(globalThis);

const registry = [];
/** What went wrong outside a test: a `done` out of its time, a throw after it. Posted at the end. */
const problems = [];
/** True once the file has loaded and its tests run: a `test()` after that never runs. */
let sealed = false;

/** Registers a test. `fn` may be async; with one parameter it gets `done`. */
export function test(name, fn, { timeoutMs } = {}) {
    if (typeof name !== 'string' || typeof fn !== 'function') {
        throw new TypeError('test(name, fn): a name and a function');
    }
    if (sealed) {
        problems.push(`test("${name}") was called after the file had loaded: it never runs`);
        return;
    }
    registry.push({ name, fn, timeoutMs });
}

/** The file and line of the first frame of the stack that is not this file. */
function whereFrom(error) {
    const lines = String(error && error.stack || '').split('\n');
    for (const line of lines) {
        if (line.includes('support.js')) continue;
        const match = /([^\s(@]+\.js):(\d+)(?::\d+)?/.exec(line);
        if (match) return `${match[1].replace(/^.*\/tests\//, '')}:${match[2]}`;
    }
    return '';
}

export class AssertionError extends Error {
    constructor(message) {
        super(message);
        this.name = 'AssertionError';
        this.where = whereFrom(this);
    }
}

/** Fails the test unless `condition` is truthy. */
export function assert(condition, message = 'assertion failed') {
    if (!condition) throw new AssertionError(message);
}

function show(value) {
    try {
        return JSON.stringify(value) ?? String(value);
    } catch {
        return String(value);
    }
}

/** Whether two values are the same: by `Object.is`, and arrays and plain objects by their parts. */
export function deepEqual(a, b) {
    if (Object.is(a, b)) return true;
    if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return false;
    if (Array.isArray(a) !== Array.isArray(b)) return false;
    const keys = Object.keys(a);
    if (keys.length !== Object.keys(b).length) return false;
    return keys.every((key) => Object.hasOwn(b, key) && deepEqual(a[key], b[key]));
}

/** Fails the test unless `actual` is `expected` (see `deepEqual`). */
export function assertEqual(actual, expected, message) {
    if (!deepEqual(actual, expected)) {
        const said = `expected ${show(expected)}, got ${show(actual)}`;
        throw new AssertionError(message ? `${message}: ${said}` : said);
    }
}

class TimeoutError extends Error {
    constructor(ms) {
        super(`the test did not end in ${ms} ms`);
        this.name = 'TimeoutError';
    }
}

function describe(error) {
    if (error instanceof Error) {
        return { message: `${error.name}: ${error.message}`, where: error.where || whereFrom(error) };
    }
    return { message: String(error), where: '' };
}

/** Runs one test: its result is `{name, ok, message, where}`. */
async function runOne({ name, fn, timeoutMs: own }, defaultMs, problems) {
    const timeoutMs = own ?? defaultMs;
    let timer;
    const life = { settled: false, ended: false };
    // What happens after the test has ended, or after its `done`, is a problem of the file.
    const late = (error, what) => {
        const { message, where } = describe(error);
        problems.push(`the test "${name}" ${what}: ${message}${where ? ` (${where})` : ''}`);
    };
    const outcome = new Promise((resolve, reject) => {
        // The `done` of this test and of no other.
        const done = (error) => {
            if (life.ended || life.settled) {
                const when = life.ended ? 'after the test had ended' : 'a second time';
                problems.push(`done() of the test "${name}" was called ${when}`);
                return;
            }
            life.settled = true;
            if (error === undefined) resolve();
            else reject(error instanceof Error ? error : new Error(String(error)));
        };
        const fail = (error) => {
            if (life.ended || life.settled) late(error, life.ended ? 'failed after it ended' : 'failed after its done()');
            else reject(error);
        };
        timer = realSetTimeout(() => reject(new TimeoutError(timeoutMs)), timeoutMs);
        try {
            const returned = fn(done);
            // A test that asked for `done` ends when it is called; any other ends with what it returns.
            if (fn.length === 0) Promise.resolve(returned).then(resolve, reject);
            else Promise.resolve(returned).catch(fail);
        } catch (error) {
            fail(error);
        }
    });
    try {
        await outcome;
        return { name, ok: true, message: '', where: '' };
    } catch (error) {
        return { name, ok: false, ...describe(error) };
    } finally {
        clearTimeout(timer);
        life.ended = true;
    }
}

/**
 * Lets the page's own handlers run once, for what a test left behind (a promise
 * nobody caught). A message, not a timer: a page with no window throttles its
 * timers to a second.
 */
function nextTask() {
    return new Promise((resolve) => {
        const { port1, port2 } = new MessageChannel();
        port1.onmessage = () => {
            port1.close();
            resolve();
        };
        port2.postMessage(0);
    });
}

/**
 * Runs a list of `{name, fn}`, one after the other, and gives the results. A
 * test that does not end in `timeoutMs` fails; the next one runs anyway. A
 * `done` out of its time is added to `problems` (the file's, unless a test of
 * the bench itself gives its own).
 */
export async function runTests(tests, { timeoutMs = DEFAULT_TIMEOUT_MS, problems: told = problems } = {}) {
    const results = [];
    for (const one of tests) {
        results.push(await runOne(one, timeoutMs, told));
        await nextTask();
    }
    return results;
}

// --- The host ---------------------------------------------------------------

function post(fields) {
    const text = new URLSearchParams(fields).toString();
    const handler = globalThis.webkit?.messageHandlers?.bench;
    if (handler) handler.postMessage(text);
}

function forwardConsole() {
    for (const level of ['log', 'info', 'warn', 'error']) {
        const original = console[level].bind(console);
        console[level] = (...parts) => {
            original(...parts);
            post({ kind: 'log', text: `${level}: ${parts.map((p) => (typeof p === 'string' ? p : show(p))).join(' ')}` });
        };
    }
}

/**
 * Wraps what a test can leave running (`setTimeout`, `setInterval`,
 * `requestAnimationFrame`, `fetch`) to know what is still to happen. The
 * wrappers are put in by `runFile`, never by a test, and a test file may
 * replace them; `realSetTimeout` is the bench's own.
 */
function watchWork() {
    const left = new Map();
    let next = 0;
    const take = (what) => {
        next += 1;
        left.set(next, what);
        return next;
    };
    const timeout = globalThis.setTimeout;
    const clearTimer = globalThis.clearTimeout;
    const interval = globalThis.setInterval;
    const clearTick = globalThis.clearInterval;
    const frame = globalThis.requestAnimationFrame;
    const clearFrame = globalThis.cancelAnimationFrame;
    const request = globalThis.fetch;
    const own = new Map(); // the id of a timer or an interval of the page -> ours
    const ownFrame = new Map(); // the id of a frame (its own numbers: they repeat the timers')
    globalThis.setTimeout = (callback, delay = 0, ...args) => {
        const mine = take(`a timer of ${delay} ms`);
        const id = timeout(
            (...rest) => {
                left.delete(mine);
                return typeof callback === 'function' ? callback(...rest) : undefined;
            },
            delay,
            ...args,
        );
        own.set(id, mine);
        return id;
    };
    globalThis.clearTimeout = (id) => {
        left.delete(own.get(id));
        clearTimer(id);
    };
    globalThis.setInterval = (callback, delay = 0, ...args) => {
        const id = interval(callback, delay, ...args);
        own.set(id, take(`an interval of ${delay} ms`));
        return id;
    };
    globalThis.clearInterval = (id) => {
        left.delete(own.get(id));
        clearTick(id);
    };
    globalThis.requestAnimationFrame = (callback) => {
        const mine = take('an animation frame');
        const id = frame((time) => {
            left.delete(mine);
            return callback(time);
        });
        ownFrame.set(id, mine);
        return id;
    };
    globalThis.cancelAnimationFrame = (id) => {
        left.delete(ownFrame.get(id));
        clearFrame(id);
    };
    globalThis.fetch = (...args) => {
        const mine = take('a request');
        return request.apply(globalThis, args).finally(() => left.delete(mine));
    };
    return left;
}

/**
 * At the end of the file: waits (two seconds at most) for what the tests left
 * running, then for two frames and the page's handlers, so that a failure in
 * any of it is seen. Gives what is still there after that.
 */
async function settle(left) {
    const deadline = Date.now() + SETTLE_MS;
    while (left.size > 0 && Date.now() < deadline) {
        await new Promise((resolve) => realSetTimeout(resolve, 10));
    }
    for (let frames = 0; frames < 2; frames += 1) {
        await new Promise((resolve) => realFrame(resolve));
    }
    await nextTask();
    await nextTask();
    return [...left.values()];
}

/** Loads a test file, runs its tests and tells the host. Called by the page of the bench. */
export async function runFile(file, { timeoutMs = DEFAULT_TIMEOUT_MS } = {}) {
    forwardConsole();
    const fatal = (message, where = '') => post({ kind: 'fatal', file, message, where });
    const finish = (count) => post({ kind: 'finished', file, count });
    window.addEventListener('error', (event) => {
        // The stack of a throw in a timer may hold nothing but the `assert` (a call in
        // the last place of an arrow function leaves no frame): then there is no line to give.
        const file = String(event.filename).replace(/^.*\/tests\//, '');
        const at = file === 'support.js' ? '' : `${file}:${event.lineno}`;
        fatal(`${event.message}`, (event.error && (event.error.where || whereFrom(event.error))) || at);
    });
    window.addEventListener('unhandledrejection', (event) => {
        const { message, where } = describe(event.reason);
        fatal(`unhandled rejection: ${message}`, where);
    });
    const left = watchWork();
    try {
        await import(`./${file}`);
    } catch (error) {
        const { message, where } = describe(error);
        fatal(`could not load: ${message}`, where);
        finish(0);
        return;
    }
    if (registry.length === 0) {
        fatal('the file registered no test');
        finish(0);
        return;
    }
    sealed = true;
    const results = await runTests(registry, { timeoutMs });
    const still = await settle(left);
    if (still.length > 0) {
        problems.push(`the file ended with ${still.join(', ')} still to happen: wait for it in the test`);
    }
    for (const result of results) post({ kind: 'result', file, ...result, ok: result.ok ? '1' : '0' });
    for (const problem of problems) fatal(problem);
    finish(results.length);
}
