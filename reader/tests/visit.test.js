// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The opening of an article (`visit`): the app raises it at each `open` and drops what is not
// from the current one; the shell stamps it on what the modules send. A module never sees
// it, cannot choose it, and from a new `open` until the `load` of its section nothing it
// sends reaches the app (but an `error`), so that nothing of the old article carries the new number.

import { test, assert, assertEqual } from './support.js';
import { start } from '../js/shell.js';
import { createMemoryTransport } from '../js/transport-memory.js';
import { decodeCommand, decodeMessage, encodeCommand, ProtocolError, LIMITS } from '../js/protocol.js';

const ARTICLE = 'lectern://reader/article/7';
const open = (visit, extra = {}) => ({ v: 1, type: 'open', address: ARTICLE, dir: 'ltr', visit, ...extra });
const load = (view) => view.dispatchEvent(new CustomEvent('load', { detail: { doc: null, index: 0 } }));

function fakeView() {
    const view = new EventTarget();
    view.gate = Promise.resolve();
    view.calls = [];
    view.open = async () => {
        view.calls.push('open');
        await view.gate;
    };
    view.close = () => view.calls.push('close');
    view.init = async () => view.calls.push('init');
    return view;
}

async function boot() {
    const transport = createMemoryTransport();
    const view = fakeView();
    const seen = {};
    const shell = await start({
        transport,
        modules: ['probe'],
        loadModule: async () => ({ install: (ctx) => Object.assign(seen, { ctx }) }),
        createView: () => view,
        sheets: [],
        log() {},
    });
    return { transport, view, shell, ctx: seen.ctx };
}

const relocate = { type: 'relocate', place: 0.1, seen: 0.2, end_in_view: false, columns: 1 };

test('what a module sends is stamped with the visit of the open that is on show', async () => {
    const { transport, view, ctx } = await boot();
    await transport.deliver(open(5));
    load(view);
    ctx.send(relocate);
    ctx.send({ type: 'key', key: 'j' });
    ctx.send({ type: 'find-result', id: 1, total: 0 });
    ctx.send({ type: 'fonts-missing', families: ['X'] });
    ctx.send({ type: 'selection', text: '', rects: [], collapsed: true });
    ctx.send({ type: 'context-menu', x: 1, y: 2, on_selection: false });
    ctx.send({ type: 'link', target: { kind: 'internal', href: '#a' } });
    assertEqual(
        transport.messages.slice(1).filter((m) => m.type !== 'error').map((m) => [m.type, m.visit]),
        ['relocate', 'key', 'find-result', 'fonts-missing', 'selection', 'context-menu', 'link'].map((type) => [type, 5]),
    );
});

test('a module cannot choose the number: the one that it offers is the shell\'s to replace', async () => {
    const { transport, view, ctx } = await boot();
    await transport.deliver(open(3));
    load(view);
    ctx.send({ ...relocate, visit: 99 });
    ctx.send({ type: 'key', key: 'j', visit: 'not a number' });
    assertEqual(transport.ofType('relocate')[0].visit, 3);
    assertEqual(transport.ofType('key')[0].visit, 3);
    assertEqual(Object.keys(ctx).sort(), ['log', 'on', 'send', 'view'], 'and the ctx has no way to read it');
});

test('ready has no visit, and an error has the one that there is', async () => {
    const { transport, view, ctx } = await boot();
    assertEqual(transport.messages, [{ v: 1, type: 'ready' }]);
    ctx.send({ type: 'error', text: 'before any open' });
    assertEqual(transport.ofType('error').at(-1).visit, undefined);
    await transport.deliver(open(4));
    ctx.send({ type: 'error', module: 'probe', text: 'while it opens' });
    assertEqual(transport.ofType('error').at(-1).visit, 4, 'an error is not held back, and is from the new visit');
    load(view);
    ctx.send({ type: 'error', module: 'probe', text: 'on show' });
    assertEqual(transport.ofType('error').at(-1).visit, 4);
});

test('an error that the shell makes itself says the visit that it is in', async () => {
    const transport = createMemoryTransport();
    const view = fakeView();
    await start({
        transport,
        modules: ['probe'],
        loadModule: async () => ({
            install: (ctx) =>
                ctx.on('find-clear', () => {
                    throw new Error('boom');
                }),
        }),
        createView: () => view,
        sheets: [],
        log() {},
    });
    await transport.deliver(open(6));
    await transport.deliver({ v: 1, type: 'find-clear' });
    const error = transport.ofType('error').find((one) => one.module === 'probe');
    assertEqual([error.module, error.visit], ['probe', 6]);
});

test('from a new open until the load of its section, what a module sends is dropped, but an error', async () => {
    const { transport, view, ctx } = await boot();
    await transport.deliver(open(1));
    load(view);
    ctx.send(relocate);
    assertEqual(transport.ofType('relocate').map((m) => m.visit), [1]);

    view.gate = new Promise(() => {}); // the second open does not finish
    transport.deliver(open(2));
    await Promise.resolve();
    ctx.send(relocate);
    ctx.send({ type: 'selection', text: 'old', rects: [], collapsed: false });
    ctx.send({ type: 'error', text: 'still told' });
    assertEqual(transport.ofType('relocate').map((m) => m.visit), [1], 'nothing of the old article says 2');
    assertEqual(transport.ofType('selection'), []);
    assertEqual(transport.ofType('error').at(-1).visit, 2);
});

test('the load of the section lets the modules through again, with the new number', async () => {
    const { transport, view, ctx } = await boot();
    await transport.deliver(open(1));
    load(view);
    await transport.deliver(open(2));
    ctx.send(relocate);
    assertEqual(transport.ofType('relocate'), [], 'the section of the second open has not loaded');
    load(view);
    ctx.send(relocate);
    assertEqual(transport.ofType('relocate').map((m) => m.visit), [2]);
});

test('the same article opened again is a new visit', async () => {
    const { transport, view, ctx } = await boot();
    await transport.deliver(open(8));
    load(view);
    await transport.deliver(open(9));
    load(view);
    ctx.send(relocate);
    assertEqual(transport.ofType('relocate').map((m) => m.visit), [9]);
});

test('nothing is sent before an article is on show', async () => {
    const { transport, ctx } = await boot();
    assertEqual(ctx.send(relocate), false);
    assertEqual(transport.ofType('relocate'), []);
});

test('the opens that a newer one took the place of are skipped, and the number is the newer one', async () => {
    const { transport, view, ctx } = await boot();
    view.gate = new Promise((resolve) => (view.release = resolve));
    const first = transport.deliver(open(1));
    await Promise.resolve();
    const second = transport.deliver(open(2));
    const third = transport.deliver(open(3));
    view.release();
    await Promise.all([first, second, third]);
    assertEqual(view.calls.filter((call) => call === 'open').length, 1, 'only the last of the three was opened');
    load(view);
    ctx.send(relocate);
    assertEqual(transport.ofType('relocate').map((m) => m.visit), [3]);
});

test('a load of the old section that comes after a newer open does not open the gate for it', async () => {
    const { transport, view, ctx } = await boot();
    await transport.deliver(open(1));
    view.gate = new Promise(() => {});
    transport.deliver(open(2)); // opening, never finishes
    await new Promise((resolve) => setTimeout(resolve, 0));
    assertEqual(view.calls.filter((call) => call === 'open').length, 2);
    transport.deliver(open(3)); // read at once, waits its turn behind the second
    load(view); // a section of the open of 2 loads: the shell is waiting for the one of 3
    ctx.send(relocate);
    assertEqual(transport.ofType('relocate'), []);
});

// --- The protocol -------------------------------------------------------------------------------

test('the visit of a command and of a message is a whole number from 1', () => {
    const good = (object, decode = decodeCommand) => decode(JSON.stringify({ v: 1, ...object }));
    assertEqual(good(open(1)).visit, 1);
    assertEqual(good(open(Number.MAX_SAFE_INTEGER)).visit, Number.MAX_SAFE_INTEGER);
    for (const visit of [0, -1, 1.5, Number.MAX_SAFE_INTEGER + 2, '1', true]) {
        let refused = false;
        try {
            good(open(visit));
        } catch (error) {
            refused = error instanceof ProtocolError;
        }
        assert(refused, `visit ${String(visit)} is refused`);
    }
    assertEqual(LIMITS.visit, Number.MAX_SAFE_INTEGER);
    assertEqual(good({ ...relocate, visit: 7 }, decodeMessage).visit, 7);
    assertEqual(good({ type: 'ready' }, decodeMessage), { type: 'ready' });
    assertEqual(good({ type: 'error', text: 'x', visit: 2 }, decodeMessage).visit, 2);
    assertEqual(good({ type: 'error', text: 'x' }, decodeMessage), { type: 'error', text: 'x' }, 'an error may come before any open');
});

test('the visit is required in the open and in the seven messages of the modules, and not in an error or a ready', () => {
    const complete = {
        relocate,
        selection: { type: 'selection', text: '', rects: [], collapsed: true },
        'context-menu': { type: 'context-menu', x: 1, y: 2, on_selection: false },
        key: { type: 'key', key: 'j' },
        link: { type: 'link', target: { kind: 'internal', href: '#a' } },
        'find-result': { type: 'find-result', id: 1, total: 0 },
        'fonts-missing': { type: 'fonts-missing', families: ['X'] },
    };
    for (const [type, message] of Object.entries(complete)) {
        decodeMessage(JSON.stringify({ v: 1, ...message, visit: 1 }));
        let refused = false;
        try {
            decodeMessage(JSON.stringify({ v: 1, ...message }));
        } catch (error) {
            refused = error instanceof ProtocolError;
        }
        assert(refused, `${type} with no visit`);
    }
    assertEqual(Object.keys(complete).length, 7);
    let refused = false;
    try {
        decodeCommand(JSON.stringify({ v: 1, type: 'open', address: ARTICLE, dir: 'ltr' }));
    } catch (error) {
        refused = error instanceof ProtocolError;
    }
    assert(refused, 'an open with no visit');
    refused = false;
    try {
        decodeMessage(JSON.stringify({ v: 1, ...relocate, visit: 1, columns: undefined }));
    } catch (error) {
        refused = error instanceof ProtocolError;
    }
    assert(refused, 'a relocate with no columns');
});

test('the module of an error has no control character', () => {
    const error = (module) => JSON.stringify({ v: 1, type: 'error', module, text: 'x' });
    assertEqual(decodeMessage(error('position')).module, 'position');
    for (const module of ['a\nb', 'a\u0000b', 'a\u001bb', '', 'x'.repeat(LIMITS.moduleChars + 1)]) {
        let refused = false;
        try {
            decodeMessage(error(module));
        } catch (problem) {
            refused = problem instanceof ProtocolError;
        }
        assert(refused, JSON.stringify(module));
    }
});

test('relocate says who moved and how many columns are in use', () => {
    const decode = (extra) => decodeMessage(JSON.stringify({ v: 1, ...relocate, visit: 1, ...extra }));
    assertEqual(decode({}).moved, undefined, 'it is false when it is missing, and is left out');
    assertEqual(decode({ moved: true, columns: 2 }), { ...relocate, visit: 1, moved: true, columns: 2 });
    assertEqual(decode({ moved: false }).moved, undefined);
    assertEqual(decode({ columns: 1 }).columns, 1);
    for (const extra of [{ columns: 0 }, { columns: 3 }, { columns: 1.5 }, { columns: '1' }, { moved: 1 }]) {
        let refused = false;
        try {
            decode(extra);
        } catch (error) {
            refused = error instanceof ProtocolError;
        }
        assert(refused, JSON.stringify(extra));
    }
});

test('the command wheel is four numbers in pixels', () => {
    const wheel = { type: 'wheel', x: 10, y: 20.5, dx: 0, dy: -120, notch: true };
    assertEqual(decodeCommand(JSON.stringify({ v: 1, ...wheel })), wheel);
    assertEqual(JSON.parse(encodeCommand(wheel)), { v: 1, ...wheel });
    for (const bad of [
        { ...wheel, dy: 'a' },
        { ...wheel, x: 2e9 },
        { type: 'wheel', x: 1, y: 1, dx: 0, notch: false },
        { ...wheel, notch: undefined },
        { ...wheel, notch: null },
        { ...wheel, notch: 1 },
        { ...wheel, notch: 'true' },
    ]) {
        let refused = false;
        try {
            decodeCommand(JSON.stringify({ v: 1, ...bad }));
        } catch (error) {
            refused = error instanceof ProtocolError;
        }
        assert(refused, JSON.stringify(bad));
    }
});

test('the addresses that leave the page are of the web or of a mail, and no other scheme', () => {
    const link = (href) => ({ type: 'link', visit: 1, target: { kind: 'external', href } });
    for (const href of ['http://example.org/', 'https://example.org/a?b#c', 'mailto:someone@example.org', 'HTTP://example.org/', 'MailTo:x@example.org', 'Https://example.org/']) {
        assertEqual(decodeMessage(JSON.stringify({ v: 1, ...link(href) })).target.href, href);
        decodeMessage(JSON.stringify({ v: 1, type: 'context-menu', visit: 1, x: 0, y: 0, on_selection: false, link: href }));
        decodeMessage(
            JSON.stringify({
                v: 1,
                ...{ type: 'link', visit: 1, target: { kind: 'footnote', href: '#n1', note: [{ text: 'a', href }] } },
            }),
        );
    }
    for (const href of [
        'javascript:alert(1)',
        'data:text/html,x',
        'lectern://reader/article/1',
        'file:///etc/passwd',
        'about:blank',
        'ftp://example.org/',
        'http:',
        'mailto:',
        'MAILTO:',
        '//example.org/',
        'example.org',
        '#a',
    ]) {
        for (const message of [
            link(href),
            { type: 'context-menu', visit: 1, x: 0, y: 0, on_selection: false, link: href },
            { type: 'link', visit: 1, target: { kind: 'footnote', href: '#n1', note: [{ text: 'a', href }] } },
        ]) {
            let refused = false;
            try {
                decodeMessage(JSON.stringify({ v: 1, ...message }));
            } catch (error) {
                refused = error instanceof ProtocolError;
            }
            assert(refused, `${href} in ${message.type}`);
        }
    }
});

test('a search stops counting at 10,000', () => {
    const result = (total) => decodeMessage(JSON.stringify({ v: 1, type: 'find-result', visit: 1, id: 1, total }));
    assertEqual(result(10_000).total, 10_000);
    let refused = false;
    try {
        result(10_001);
    } catch (error) {
        refused = error instanceof ProtocolError;
    }
    assert(refused);
    assertEqual(LIMITS.matches, 10_000);
});
