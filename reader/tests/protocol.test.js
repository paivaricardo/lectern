// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The rules of `js/protocol.js`, which are the rules of PROTOCOL.md and of the
// core's decoder: the examples of the protocol go through and come back equal,
// and every limit is tried at the limit and one past it.

import { test, assert, assertEqual } from './support.js';
import {
    ARTICLE_PREFIX,
    COMMAND_TYPES,
    LIMITS,
    MESSAGE_TYPES,
    ProtocolError,
    decodeCommand,
    decodeMessage,
    encodeCommand,
    encodeMessage,
} from '../js/protocol.js';

const golden = new URL('../protocol/golden/', import.meta.url);

async function examples() {
    const names = await (await fetch(new URL('index.json', golden))).json();
    return Promise.all(
        names.map(async (name) => ({
            name,
            isMessage: name.startsWith('message-'),
            text: await (await fetch(new URL(name, golden))).text(),
        })),
    );
}

/** The object with its keys in order, so that two of them compare as JSON text. */
function sorted(value) {
    if (Array.isArray(value)) return value.map(sorted);
    if (value && typeof value === 'object') {
        return Object.fromEntries(Object.keys(value).sort().map((key) => [key, sorted(value[key])]));
    }
    return value;
}

/** Runs `fn` and gives the `ProtocolError` it throws (a test fails if it throws another, or none). */
function refusal(fn) {
    try {
        fn();
    } catch (error) {
        assert(error instanceof ProtocolError, `a ProtocolError, not ${error}`);
        return error;
    }
    throw new Error('it was not refused');
}

const VISITED = ['relocate', 'selection', 'context-menu', 'key', 'link', 'find-result', 'fonts-missing'];
/** What a test leaves out for the rule that it tries: the visit, and the columns of a relocate, which every message has. */
function complete(extra) {
    if (!extra || typeof extra !== 'object') return extra;
    const out = { ...extra };
    if (VISITED.includes(out.type) && !('visit' in out)) out.visit = 1;
    if (out.type === 'relocate' && !('columns' in out)) out.columns = 1;
    return out;
}
const encodeComplete = (extra) => encodeMessage(complete(extra));
const message = (extra) => JSON.stringify({ v: 1, ...complete(extra) });
const field = (fn, name, problem) => {
    const error = refusal(fn);
    assertEqual([error.rule, error.field, error.problem], ['field', name, problem]);
};
const decoded = (extra) => decodeMessage(message(extra));
const asCommand = (extra) => decodeCommand(message(extra));

/** Tries `make(n)` at `limit` (taken) and at `limit + 1` (refused as `too-long` or `too-many`). */
function atTheLimit(limit, name, problem, make, run = decoded) {
    run(make(limit));
    field(() => run(make(limit + 1)), name, problem);
}

const rect = { x: 1, y: 2, width: 3, height: 4 };
const selection = (over = {}) => ({ type: 'selection', text: 'a', rects: [rect], collapsed: false, ...over });
const link = (target, over = {}) => ({ type: 'link', target, ...over });
const note = (spans) => link({ kind: 'footnote', href: '#n', note: spans });
const open = (over = {}) => ({ type: 'open', visit: 1, address: `${ARTICLE_PREFIX}1`, dir: 'ltr', ...over });

test('every example of the protocol decodes and goes back equal', async () => {
    const all = await examples();
    assert(all.length >= 25, 'the index lists the examples');
    for (const { name, isMessage, text } of all) {
        const decode = isMessage ? decodeMessage : decodeCommand;
        const encode = isMessage ? encodeMessage : encodeCommand;
        const object = decode(text);
        assert(!('v' in object), `${name}: the object has no v`);
        assertEqual(sorted(JSON.parse(encode(object))), sorted(JSON.parse(text)), name);
    }
});

test('the examples cover every type of both directions', async () => {
    const all = await examples();
    const seen = (isMessage) =>
        new Set(all.filter((one) => one.isMessage === isMessage).map((one) => JSON.parse(one.text).type));
    assertEqual([...seen(true)].sort(), [...MESSAGE_TYPES].sort());
    assertEqual([...seen(false)].sort(), [...COMMAND_TYPES].sort());
});

test('a message goes out with its version and what the page left false is left out', () => {
    const text = encodeComplete({ type: 'key', key: 'a', ctrl: false, shift: true });
    assertEqual(JSON.parse(text), { v: 1, type: 'key', key: 'a', shift: true, visit: 1 });
});

test('a message is not a command and a command is not a message', () => {
    refusal(() => decodeMessage(message({ type: 'goto', to: 'next' })));
    refusal(() => decodeCommand(message({ type: 'ready' })));
    assertEqual(refusal(() => encodeComplete({ type: 'open' })).rule, 'unknown-type');
});

test('a message past the size, or deeper than the limit, is refused', () => {
    const big = (n) => message({ type: 'error', text: 'x'.repeat(n) });
    const pad = JSON.stringify({ v: 1, type: 'error', text: 'x' }).length - 1;
    // exactly at the size is read as far as the size goes (the text field then says too long)
    assertEqual(refusal(() => decodeMessage(big(LIMITS.messageBytes - pad + 1))).rule, 'too-big');
    assertEqual(refusal(() => decodeMessage(big(LIMITS.messageBytes - pad - 20))).rule, 'field');
    // the size is bytes: a text of 3-byte characters under the length in units but over in bytes
    const wide = message({ type: 'error', text: '\u20ac'.repeat(LIMITS.messageBytes / 3) });
    assertEqual(refusal(() => decodeMessage(wide)).rule, 'too-big');
    // the brackets: the object is 1, the limit is 6
    const nest = (levels) => `{"v":1,"type":"error","text":"x","x":${'['.repeat(levels)}${']'.repeat(levels)}}`;
    decodeMessage(nest(LIMITS.depth - 1));
    assertEqual(refusal(() => decodeMessage(nest(LIMITS.depth))).rule, 'too-deep');
    // brackets in a string do not count
    decodeMessage(`{"v":1,"type":"error","text":"${'['.repeat(50)}"}`);
});

test('what is not a JSON object is malformed, and never throws another error', () => {
    for (const text of ['', 'x', '[]', '1', 'null', '"a"', '{', '{"v":1', '{"v":1,"type":}', 'true']) {
        assertEqual(refusal(() => decodeMessage(text)).rule, 'malformed', text);
        assertEqual(refusal(() => decodeCommand(text)).rule, 'malformed', text);
    }
    for (const bad of [undefined, null, 5, {}, []]) {
        assertEqual(refusal(() => decodeMessage(bad)).rule, 'malformed');
    }
});

test('the version is checked before the type, and it must be a number', () => {
    assertEqual(refusal(() => decodeMessage('{"v":2,"type":"nope"}')).rule, 'version');
    assertEqual(refusal(() => decodeMessage('{"v":1.5,"type":"ready"}')).rule, 'version');
    assertEqual(refusal(() => decodeMessage('{"type":"ready"}')).rule, 'malformed');
    assertEqual(refusal(() => decodeMessage('{"v":"1","type":"ready"}')).rule, 'malformed');
    assertEqual(refusal(() => decodeMessage('{"v":null,"type":"ready"}')).rule, 'malformed');
    assertEqual(decodeMessage('{"v":1.0,"type":"ready"}'), { type: 'ready' });
});

test('an unknown type is told apart from a missing one', () => {
    assertEqual(refusal(() => decodeMessage(message({ type: 'nope' }))).rule, 'unknown-type');
    assertEqual(refusal(() => decodeMessage(message({ type: '__proto__' }))).rule, 'unknown-type');
    assertEqual(refusal(() => decodeMessage(message({ type: 'constructor' }))).rule, 'unknown-type');
    assertEqual(refusal(() => decodeMessage(message({}))).rule, 'malformed');
    assertEqual(refusal(() => decodeMessage(message({ type: 3 }))).rule, 'malformed');
});

test('a field that is missing or of the wrong type is malformed', () => {
    for (const extra of [
        { type: 'relocate', seen: 0.5, end_in_view: false },
        { type: 'relocate', place: '0.1', seen: 0.5, end_in_view: false },
        { type: 'relocate', place: 0.1, seen: 0.5, end_in_view: 0 },
        { type: 'selection', text: 5, rects: [], collapsed: false },
        { type: 'selection', text: '', rects: {}, collapsed: true },
        { type: 'key', key: 7 },
        { type: 'key', key: 'a', ctrl: 1 },
        { type: 'link', target: 'https://example.org' },
        { type: 'link', target: { kind: 'external' } },
        { type: 'link', target: { kind: 'mystery', href: 'x' } },
        { type: 'find-result', id: 1.5, total: 2 },
        { type: 'find-result', id: -1, total: 2 },
        { type: 'fonts-missing', families: 'Literata' },
    ]) {
        assertEqual(refusal(() => decoded(extra)).rule, 'malformed', JSON.stringify(extra));
    }
});

test('an unknown field is ignored, in a message and in a command, and a null optional is absent', () => {
    assertEqual(decoded({ type: 'ready', extra: { a: 1 } }), { type: 'ready' });
    assertEqual(decoded({ type: 'key', key: 'a', future: true }), { type: 'key', key: 'a', visit: 1 });
    assertEqual(decoded({ type: 'error', text: 'x', module: null }), { type: 'error', text: 'x' });
    assertEqual(asCommand({ type: 'find-clear', other: 1 }), { type: 'find-clear' });
    const target = decoded(link({ kind: 'external', href: 'https://a.example/', more: 1 }, { rect: null })).target;
    assertEqual(target, { kind: 'external', href: 'https://a.example/' });
});

test('a duplicate key takes the last value and still obeys the rules', () => {
    assertEqual(decodeMessage('{"v":1,"type":"key","visit":1,"key":"a","key":"b"}'), { type: 'key', visit: 1, key: 'b' });
    refusal(() => decodeMessage(`{"v":1,"type":"key","visit":1,"key":"a","key":"${'b'.repeat(33)}"}`));
});

test('a number that is not finite, or out of its range, is refused', () => {
    field(() => decodeMessage('{"v":1,"type":"relocate","place":1e999,"seen":1,"end_in_view":false}'), 'place', 'not-finite');
    field(() => decodeMessage('{"v":1,"type":"relocate","place":-1e999,"seen":1,"end_in_view":false}'), 'place', 'not-finite');
    field(() => decoded({ type: 'relocate', place: -0.01, seen: 0.5, end_in_view: false }), 'place', 'out-of-range');
    field(() => decoded({ type: 'relocate', place: 0.5, seen: 1.01, end_in_view: false }), 'seen', 'out-of-range');
    decoded({ type: 'relocate', place: 0, seen: 1, end_in_view: true });
    for (const bad of [NaN, Infinity, -Infinity]) {
        field(() => encodeComplete({ type: 'relocate', place: bad, seen: 1, end_in_view: false }), 'place', 'not-finite');
    }
});

test('a place is a fraction and what was seen is not behind it', () => {
    field(() => decoded({ type: 'relocate', place: 0.6, seen: 0.5, end_in_view: false }), 'seen', 'out-of-range');
    decoded({ type: 'relocate', place: 0.5, seen: 0.5, end_in_view: false });
});

test('the page of a paged layout is inside the article', () => {
    const relocate = (page) => ({ type: 'relocate', place: 0, seen: 0, end_in_view: false, page });
    decoded(relocate({ page: 1, pages: 1 }));
    decoded(relocate({ page: LIMITS.pages, pages: LIMITS.pages }));
    field(() => decoded(relocate({ page: 0, pages: 3 })), 'page', 'out-of-range');
    field(() => decoded(relocate({ page: 4, pages: 3 })), 'page', 'out-of-range');
    field(() => decoded(relocate({ page: 1, pages: 0 })), 'pages', 'out-of-range');
    field(() => decoded(relocate({ page: 1, pages: LIMITS.pages + 1 })), 'pages', 'out-of-range');
});

test('a point and a rectangle stay inside the coordinates', () => {
    const at = (x) => ({ type: 'context-menu', x, y: 0, on_selection: false });
    decoded(at(LIMITS.coordinate));
    decoded(at(-LIMITS.coordinate));
    field(() => decoded(at(LIMITS.coordinate + 1)), 'x', 'out-of-range');
    field(() => decoded(at(-LIMITS.coordinate - 1)), 'x', 'out-of-range');
    field(() => decoded(selection({ rects: [{ ...rect, width: -1 }] })), 'rects', 'out-of-range');
    field(() => decoded(selection({ rects: [{ ...rect, height: LIMITS.coordinate + 1 }] })), 'rects', 'out-of-range');
    refusal(() => decoded(selection({ rects: [{ x: 1, y: 2, width: 3 }] })));
});

test('a find result has an index inside its total, and a total inside the limit', () => {
    decoded({ type: 'find-result', id: 7, total: 0 });
    decoded({ type: 'find-result', id: 7, index: 0, total: 1 });
    decoded({ type: 'find-result', id: 7, index: 0, total: LIMITS.matches });
    field(() => decoded({ type: 'find-result', id: 7, index: 1, total: 1 }), 'index', 'out-of-range');
    field(() => decoded({ type: 'find-result', id: 7, index: 0, total: 0 }), 'index', 'out-of-range');
    field(() => decoded({ type: 'find-result', id: 7, total: LIMITS.matches + 1 }), 'total', 'out-of-range');
});

test('a selection has a limit of characters, not of bytes, and one of rectangles', () => {
    atTheLimit(LIMITS.selectionChars, 'text', 'too-long', (n) => selection({ text: 'a'.repeat(n) }));
    // 50,000 characters of 4 bytes each (a surrogate pair each) are at the limit
    decoded(selection({ text: '\u{1F4D6}'.repeat(LIMITS.selectionChars) }));
    field(() => decoded(selection({ text: '\u{1F4D6}'.repeat(LIMITS.selectionChars + 1) })), 'text', 'too-long');
    atTheLimit(LIMITS.rects, 'rects', 'too-many', (n) => selection({ rects: Array.from({ length: n }, () => rect) }));
});

test('a collapsed selection holds nothing', () => {
    decoded({ type: 'selection', text: '', rects: [], collapsed: true });
    field(() => decoded({ type: 'selection', text: 'a', rects: [], collapsed: true }), 'collapsed', 'invalid');
    field(() => decoded({ type: 'selection', text: '', rects: [rect], collapsed: true }), 'collapsed', 'invalid');
});

test('a NUL is refused in any text, and a lone surrogate too', () => {
    field(() => decoded(selection({ text: 'a\0b' })), 'text', 'invalid');
    field(() => decoded({ type: 'error', text: 'a\0b' }), 'text', 'invalid');
    field(() => decoded({ type: 'context-menu', x: 0, y: 0, on_selection: false, word: 'a\0' }), 'word', 'invalid');
    field(() => decodeMessage('{"v":1,"type":"error","text":"a\\ud800b"}'), 'text', 'invalid');
    field(() => encodeComplete({ type: 'error', text: 'a\uDC00' }), 'text', 'invalid');
    decoded({ type: 'error', text: 'a\u{1F4D6}b' });
});

test('the word under the pointer has a limit and is not empty', () => {
    const menu = (word) => ({ type: 'context-menu', x: 0, y: 0, on_selection: false, word });
    atTheLimit(LIMITS.wordChars, 'word', 'too-long', (n) => menu('w'.repeat(n)));
    field(() => decoded(menu('')), 'word', 'invalid');
});

test('the address of a link has a limit and no control character', () => {
    const href = (value) => link({ kind: 'external', href: value });
    atTheLimit(LIMITS.hrefChars, 'href', 'too-long', (n) => href(`https://a.example/${'a'.repeat(n - 18)}`));
    for (const bad of ['a\tb', 'a\nb', 'a\0b', 'a\u007fb', 'a\u0085b', '']) {
        field(() => decoded(href(bad)), 'href', 'invalid');
    }
    field(() => decoded({ type: 'context-menu', x: 0, y: 0, on_selection: false, link: 'a\tb' }), 'link', 'invalid');
    decoded(href('https://a.example/p?q=\u00e9'));
});

test('a key has a limit, is not empty and is no control character', () => {
    atTheLimit(LIMITS.keyChars, 'key', 'too-long', (n) => ({ type: 'key', key: 'k'.repeat(n) }));
    for (const bad of ['', '\n', 'a\tb']) field(() => decoded({ type: 'key', key: bad }), 'key', 'invalid');
    decoded({ type: 'key', key: ' ' });
    decoded({ type: 'key', key: 'ArrowLeft' });
});

test('a note has a limit of spans and of characters', () => {
    const spans = (n, text = 'a') => Array.from({ length: n }, () => ({ text }));
    atTheLimit(LIMITS.noteSpans, 'note', 'too-many', (n) => note(spans(n)));
    atTheLimit(LIMITS.spanChars, 'note', 'too-long', (n) => note([{ text: 'a'.repeat(n) }]));
    // 4 spans of 4,000 are at the limit of the whole note; one more character is past it
    decoded(note(spans(4, 'a'.repeat(4000))));
    field(() => decoded(note([...spans(4, 'a'.repeat(4000)), { text: 'a' }])), 'note', 'too-long');
    field(() => decoded(note([])), 'note', 'invalid');
    field(() => decoded(note([{ text: 'a', href: 'x\ty' }])), 'note', 'invalid');
    assertEqual(decoded(note([{ text: 'a', bold: false, code: true }])).target.note, [{ text: 'a', code: true }]);
});

test('the families of the missing fonts have a limit and a length', () => {
    const fonts = (families) => ({ type: 'fonts-missing', families });
    atTheLimit(LIMITS.families, 'families', 'too-many', (n) => fonts(Array.from({ length: n }, () => 'F')));
    atTheLimit(LIMITS.familyChars, 'families', 'too-long', (n) => fonts(['f'.repeat(n)]));
    field(() => decoded(fonts([])), 'families', 'invalid');
    field(() => decoded(fonts([''])), 'families', 'invalid');
});

test('an error has a limit in its text and in its module', () => {
    atTheLimit(LIMITS.errorChars, 'text', 'too-long', (n) => ({ type: 'error', text: 'e'.repeat(n) }));
    atTheLimit(LIMITS.moduleChars, 'module', 'too-long', (n) => ({ type: 'error', module: 'm'.repeat(n), text: 'e' }));
    field(() => decoded({ type: 'error', text: '' }), 'text', 'invalid');
    field(() => decoded({ type: 'error', module: '', text: 'e' }), 'module', 'invalid');
});

test('an article is opened by the address of its route', () => {
    asCommand(open());
    asCommand(open({ address: `${ARTICLE_PREFIX}${'9'.repeat(LIMITS.idDigits)}` }));
    field(() => asCommand(open({ address: `${ARTICLE_PREFIX}${'9'.repeat(LIMITS.idDigits + 1)}` })), 'address', 'too-long');
    for (const bad of [
        '',
        ARTICLE_PREFIX,
        `${ARTICLE_PREFIX}abc`,
        `${ARTICLE_PREFIX}12/34`,
        `${ARTICLE_PREFIX}-1`,
        `${ARTICLE_PREFIX}1 `,
        'lectern://reader/index.html',
        'lectern://evil/article/1',
        'https://example.org/article/1',
        'javascript:1',
    ]) {
        field(() => asCommand(open({ address: bad })), 'address', 'invalid');
    }
});

test('the language of an article is a tag, and its direction is ltr or rtl', () => {
    asCommand(open({ language: 'pt-BR' }));
    atTheLimit(LIMITS.languageChars, 'language', 'too-long', (n) => open({ language: 'a'.repeat(n) }), asCommand);
    for (const bad of ['', 'pt_BR', 'pt BR', 'pt-\u00e9', '<b>']) {
        field(() => asCommand(open({ language: bad })), 'language', 'invalid');
    }
    refusal(() => asCommand(open({ dir: 'auto' })));
    refusal(() => asCommand(open({ dir: undefined })));
    assertEqual(asCommand(open({ dir: 'rtl' })).dir, 'rtl');
});

test('the place of an open and of a goto is a fraction', () => {
    asCommand(open({ place: 0 }));
    asCommand(open({ place: 1 }));
    field(() => asCommand(open({ place: 1.1 })), 'place', 'out-of-range');
    asCommand({ type: 'goto', to: { place: 0.25 } });
    field(() => asCommand({ type: 'goto', to: { place: 2 } }), 'to', 'out-of-range');
    for (const to of ['next', 'previous', 'start', 'end']) assertEqual(asCommand({ type: 'goto', to }).to, to);
    for (const bad of ['middle', '', 7, null, {}, { fraction: 0.5 }]) refusal(() => asCommand({ type: 'goto', to: bad }));
});

test('what is searched for has a limit and is not empty, and the step is one of three', () => {
    const find = (query, step = 'first') => ({ type: 'find', id: 3, query, step });
    atTheLimit(LIMITS.queryChars, 'query', 'too-long', (n) => find('q'.repeat(n)), asCommand);
    field(() => asCommand(find('')), 'query', 'invalid');
    for (const step of ['first', 'next', 'previous']) asCommand(find('a', step));
    refusal(() => asCommand(find('a', 'last')));
    refusal(() => asCommand({ type: 'caret', on: 'yes' }));
    assertEqual(asCommand({ type: 'caret', on: false }), { type: 'caret', on: false });
});

test('a command is written with its version and within the size', () => {
    const text = encodeCommand({ type: 'open', visit: 2, address: `${ARTICLE_PREFIX}42`, dir: 'ltr' });
    assertEqual(JSON.parse(text), { v: 1, type: 'open', visit: 2, address: `${ARTICLE_PREFIX}42`, dir: 'ltr' });
    // a message that is over the size is not written: 64 rectangles are far under it, a note is too
    const spans = Array.from({ length: LIMITS.noteSpans }, () => ({ text: 'a'.repeat(LIMITS.spanChars) }));
    field(() => encodeComplete(note(spans)), 'note', 'too-long');
});

test('the encoder refuses what the decoder refuses, and leaves behind what it does not know', () => {
    for (const bad of [
        { type: 'key', key: '' },
        { type: 'relocate', place: 2, seen: 2, end_in_view: false },
        { type: 'link', target: { kind: 'external', href: 'a b\n' } },
        { type: 'nope' },
        { type: 5 },
        null,
        'ready',
    ]) {
        refusal(() => encodeComplete(bad));
    }
    const text = encodeComplete({ type: 'ready', secret: 'x', __proto__: { type: 'error' } });
    assertEqual(JSON.parse(text), { v: 1, type: 'ready' });
});

test('nothing the page sends throws anything but a ProtocolError', () => {
    const base = message({ type: 'link', target: { kind: 'footnote', href: '#a', note: [{ text: 'a', href: 'x' }] }, rect });
    for (let cut = 0; cut <= base.length; cut++) {
        try {
            decodeMessage(base.slice(0, cut));
        } catch (error) {
            assert(error instanceof ProtocolError, `cut at ${cut}: ${error}`);
        }
    }
});

test('a refusal says the rule and the field, never the text that broke it', () => {
    const error = refusal(() => decoded(selection({ text: 'SECRET-TEXT\0' })));
    assert(!error.message.includes('SECRET'), error.message);
    const big = refusal(() => decoded(selection({ text: 'SECRET'.repeat(20000) })));
    assert(!big.message.includes('SECRET'), big.message);
    const key = refusal(() => decoded({ type: 'key', key: 'SECRET\t' }));
    assert(!key.message.includes('SECRET'), key.message);
});
