// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The bench proves itself: a test that passes, a wait, and the three ways a
// test fails (a false assert, a throw, a test that never ends), seen by the
// runner of `support.js` as failures. The Rust side proves the other half, that
// a failure of a file fails `make test` (`reader_js.rs`, `a_failing_file_...`).

import { test, assert, assertEqual, deepEqual, runTests } from './support.js';

test('a test that passes', () => {
    assert(true);
    assertEqual(6 * 7, 42);
});

test('the page is the one of the reader and runs in WebKit', () => {
    assertEqual(location.origin, 'lectern://reader');
    assert(typeof globalThis.webkit?.messageHandlers?.bench?.postMessage === 'function');
});

test('an async test waits for what it awaits', async () => {
    let value = 0;
    await new Promise((resolve) => setTimeout(() => { value = 1; resolve(); }, 20));
    assertEqual(value, 1);
});

test('a test with a parameter ends when it calls done', (done) => {
    setTimeout(() => {
        assert(true);
        done();
    }, 10);
});

test('a module of the reader can be imported', async () => {
    const module = await import('./support.js');
    assertEqual(typeof module.runTests, 'function');
});

test('assertEqual compares the parts of arrays and objects, not the objects', () => {
    assertEqual({ a: [1, { b: 2 }], c: 'x' }, { c: 'x', a: [1, { b: 2 }] });
    assert(!deepEqual({ a: 1 }, { a: 1, b: undefined }));
    assert(!deepEqual([1, 2], [1, 2, 3]));
    assert(!deepEqual([], {}));
    assert(!deepEqual(null, {}));
    assert(deepEqual(NaN, NaN));
});

test('a false assert is a failure that names this file and its line', async () => {
    const [result] = await runTests([{ name: 'x', fn: () => assert(false, 'on purpose') }]);
    assertEqual(result.ok, false);
    assert(result.message.includes('on purpose'), result.message);
    assert(/^harness\.test\.js:\d+$/.test(result.where), `where: ${result.where}`);
});

test('assertEqual says what it expected and what it got', async () => {
    const [result] = await runTests([{ name: 'x', fn: () => assertEqual([1], [2]) }]);
    assertEqual(result.ok, false);
    assert(result.message.includes('expected [2], got [1]'), result.message);
});

test('a throw, a rejection and done with an error are failures', async () => {
    const results = await runTests([
        { name: 'throws', fn: () => { throw new TypeError('nope'); } },
        { name: 'rejects', fn: async () => { throw new RangeError('later'); } },
        { name: 'done with an error', fn: (done) => done(new Error('told')) },
    ]);
    assertEqual(results.map((r) => r.ok), [false, false, false]);
    assert(results[0].message.includes('TypeError: nope'));
    assert(results[1].message.includes('RangeError: later'));
    assert(results[2].message.includes('told'));
});

test('a test that does not end fails, and the next one still runs', async () => {
    const results = await runTests([
        { name: 'never', fn: () => new Promise(() => {}) },
        { name: 'never with a callback', fn: (done) => { void done; } },
        { name: 'after', fn: () => {} },
    ], { timeoutMs: 50 });
    assertEqual(results.map((r) => r.ok), [false, false, true]);
    assert(results[0].message.includes('did not end in 50 ms'), results[0].message);
});

test('the limit of a test that does not end is ten seconds', async () => {
    const source = await (await fetch(new URL('./support.js', import.meta.url))).text();
    assert(source.includes('DEFAULT_TIMEOUT_MS = 10_000'));
});

test('the page has the size of a window, as in the app', async () => {
    // The window is 800 by 600; the title bar takes some of the height.
    assertEqual(innerWidth, 800);
    assert(innerHeight > 400 && innerHeight <= 600, `innerHeight ${innerHeight}`);
    const frame = await new Promise((resolve) => requestAnimationFrame(resolve));
    assert(typeof frame === 'number');
    const box = document.createElement('div');
    box.style.cssText = 'width:100px;height:50px';
    document.body.append(box);
    const seen = await new Promise((resolve) => {
        const watch = new ResizeObserver((entries) => {
            watch.disconnect();
            resolve(entries[0].contentRect.width);
        });
        watch.observe(box);
    });
    box.remove();
    assertEqual(seen, 100);
});

test('an article is served as the app serves it, with its policy', async () => {
    const answer = await fetch('lectern://reader/article/1');
    assertEqual(answer.status, 200);
    const policy = answer.headers.get('content-security-policy');
    assert(policy.includes("default-src 'none'"), policy);
    assert(!policy.includes('sandbox'), policy);
    assertEqual(answer.headers.get('x-content-type-options'), 'nosniff');
    assertEqual((await fetch('lectern://reader/article/999')).status, 404);
    assertEqual((await fetch('lectern://reader/article/')).status, 404);
    assertEqual((await fetch('lectern://reader/article/1.html')).status, 404);
});

test('a done that comes late or twice is told, and ends no other test', async () => {
    const told = [];
    let later;
    const results = await runTests([
        { name: 'twice', fn: (done) => { done(); done(); } },
        { name: 'keeps its own done', fn: (done) => { later = done; done(); } },
        { name: 'running', fn: (done) => { later(); setTimeout(done, 30); } },
    ], { problems: told });
    assertEqual(results.map((r) => r.ok), [true, true, true]);
    assertEqual(told.length, 2);
    assert(told[0].includes('"twice"') && told[0].includes('a second time'), told[0]);
    assert(told[1].includes('"keeps its own done"') && told[1].includes('after the test had ended'), told[1]);
});

test('a throw after done is told, and the test that threw has still passed on its done', async () => {
    const told = [];
    const results = await runTests([
        { name: 'throws after done', fn: (done) => { done(); throw new Error('too late'); } },
        { name: 'rejects after done', fn: async (done) => { done(); throw new Error('later still'); } },
        { name: 'throws before done', fn: (done) => { throw new Error('in time'); } },
    ], { problems: told });
    assertEqual(results.map((r) => r.ok), [true, true, false]);
    await new Promise((resolve) => setTimeout(resolve, 10));
    assertEqual(told.length, 2);
    assert(told[0].includes('"throws after done"') && told[0].includes('too late'), told[0]);
    assert(told[1].includes('"rejects after done"') && told[1].includes('later still'), told[1]);
});
