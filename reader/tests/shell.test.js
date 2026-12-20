// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The shell: it loads the modules by name, gives each its `ctx`, hands the
// commands of the app to the handlers and says `ready`. The app is the test
// (the transport of memory), the view is a stand-in that keeps its calls, and
// the modules are written here.

import { test, assert, assertEqual } from './support.js';
import { start, MODULES, ESSENTIAL } from '../js/shell.js';
import { makeBook, anchorOf } from '../js/book.js';
import { createMemoryTransport } from '../js/transport-memory.js';
import { createWebkitTransport } from '../js/transport-webkit.js';
import { createBridge } from '../js/bridge.js';

const ARTICLE = 'lectern://reader/article/42';
const quiet = () => {};

/** A view that keeps what it was asked and lets the test hold `open` back. */
function fakeView() {
    const view = new EventTarget();
    view.calls = [];
    view.gate = Promise.resolve();
    view.open = async (book) => {
        view.calls.push('open');
        view.book = book;
        await view.gate;
        view.calls.push('opened');
    };
    view.close = () => view.calls.push('close');
    view.init = async (options) => {
        view.calls.push('init');
        view.initOptions = options;
        // a section that loads, as foliate-js's does inside `init`
        view.dispatchEvent(new CustomEvent('load', { detail: { doc: null, index: 0 } }));
    };
    return view;
}

/** Starts a shell with the modules in `table` (`name -> module or an error to throw`). */
async function boot(table, options = {}) {
    const transport = createMemoryTransport();
    const view = fakeView();
    const shell = await start({
        transport,
        modules: Object.keys(table),
        loadModule: async (name) => {
            const module = table[name];
            if (module instanceof Error) throw module;
            return module;
        },
        createView: () => view,
        sheets: [],
        log: quiet,
        ...options,
    });
    return { transport, view, shell };
}

const command = (extra) => JSON.stringify({ v: 1, ...extra });
const open = (extra = {}) => command({ type: 'open', visit: 1, address: ARTICLE, dir: 'ltr', ...extra });
const errors = (transport) => transport.ofType('error');
const open_ = (visit, extra = {}) => command({ type: 'open', visit, address: ARTICLE, dir: 'ltr', ...extra });

test('the shell loads each module by name, gives it a ctx and says ready last', async () => {
    const seen = [];
    const install = (name) => (ctx) => {
        seen.push([name, Object.keys(ctx).sort(), ctx.view]);
    };
    const { transport, view, shell } = await boot({ one: { install: install('one') }, two: { install: install('two') } });
    assertEqual(seen.map(([name]) => name), ['one', 'two']);
    assertEqual(seen[0][1], ['log', 'on', 'send', 'view']);
    assert(seen[0][2] === view && seen[1][2] === view, 'the view is the same for all');
    assertEqual(shell.installed, ['one', 'two']);
    assertEqual(transport.messages, [{ v: 1, type: 'ready' }]);
    assert(transport.listening, 'it takes commands once it is ready');
});

test('the essential parts are named in one place, and every one of them that fails keeps the page from saying ready', async () => {
    assertEqual([...ESSENTIAL], ['position', 'page-style', 'view']);
    assert(MODULES.includes('position'));
    // position fails: an error from it, no ready, no door for the commands
    const { transport, shell } = await boot({
        position: new Error('no place'),
        links: { install() {} },
    });
    assertEqual(errors(transport).map((message) => message.module), ['position']);
    assertEqual(transport.ofType('ready'), []);
    assertEqual([transport.listening, shell.ready, shell.failed], [false, false, ['position']]);
    // a module that is not essential fails alone: the error, and the page is ready
    for (const name of MODULES.filter((one) => !ESSENTIAL.includes(one))) {
        const alone = await boot({ position: { install() {} }, [name]: new Error('boom') });
        assertEqual(errors(alone.transport).map((message) => message.module), [name]);
        assertEqual(alone.transport.ofType('ready').length, 1, name);
        assertEqual(alone.shell.ready, true);
    }
    // the view that cannot be made: an error from `view`, and nothing else
    const transport2 = createMemoryTransport();
    const none = await start({
        transport: transport2,
        modules: ['position'],
        loadModule: async () => ({ install() {} }),
        createView: async () => {
            throw new Error('no foliate');
        },
        sheets: [],
        log: quiet,
    });
    assertEqual(errors(transport2).map((message) => message.module), ['view']);
    assertEqual([none.ready, transport2.ofType('ready')], [false, []]);
});

test('the modules of the protocol are the ones of the table', () => {
    assertEqual([...MODULES], ['position', 'modes', 'keys', 'selection', 'find', 'links']);
});

test('the default loader imports reader/js/<name>.js: a file that is not there is an error', async () => {
    const transport = createMemoryTransport();
    const shell = await start({
        transport,
        modules: ['this-module-does-not-exist'],
        sheets: [],
        createView: () => fakeView(),
        log: quiet,
    });
    assertEqual(shell.failed, ['this-module-does-not-exist']);
    const [error] = errors(transport);
    assertEqual(error.module, 'this-module-does-not-exist');
    assert(error.text.length > 0);
    assertEqual(transport.messages.at(-1), { v: 1, type: 'ready' });
});

test('a module that is missing, has no install or throws is an error, and the others still load', async () => {
    const loaded = [];
    const { transport, shell } = await boot({
        missing: new Error('404'),
        bare: {},
        sync: {
            install() {
                throw new TypeError('sync boom');
            },
        },
        later: {
            async install() {
                throw new RangeError('async boom');
            },
        },
        fine: { install: () => loaded.push('fine') },
        last: { install: () => loaded.push('last') },
    });
    assertEqual(loaded, ['fine', 'last']);
    assertEqual(shell.installed, ['fine', 'last']);
    assertEqual(shell.failed, ['missing', 'bare', 'sync', 'later']);
    const byModule = Object.fromEntries(errors(transport).map((error) => [error.module, error.text]));
    assertEqual(byModule.missing, 'Error: 404');
    assertEqual(byModule.bare, 'TypeError: the module has no install(ctx)');
    assertEqual(byModule.sync, 'TypeError: sync boom');
    assertEqual(byModule.later, 'RangeError: async boom');
    assertEqual(transport.messages.at(-1), { v: 1, type: 'ready' });
});

test('ctx.send writes the message with its version, and drops what the app would refuse', async () => {
    let ctx;
    const { transport, view } = await boot({ talker: { install: (given) => (ctx = given) } });
    await transport.deliver({ v: 1, type: 'open', address: ARTICLE, dir: 'ltr', visit: 1 });
    view.dispatchEvent(new CustomEvent('load', { detail: { doc: null, index: 0 } }));
    assertEqual(ctx.send({ type: 'key', key: 'a', ctrl: true }), true);
    assertEqual(transport.messages.at(-1), { v: 1, type: 'key', key: 'a', ctrl: true, visit: 1 });
    const before = transport.sent.length;
    assertEqual(ctx.send({ type: 'key', key: 'k'.repeat(33) }), false);
    assertEqual(ctx.send({ type: 'link', target: { kind: 'external', href: 'a\nb' } }), false);
    assertEqual(ctx.send({ type: 'selection', text: 'x'.repeat(50001), rects: [], collapsed: false }), false);
    assertEqual(ctx.send({ type: 'mystery' }), false);
    assertEqual(ctx.send('not an object'), false);
    assertEqual(transport.sent.length, before, 'none of them crossed');
});

test('a command reaches the handler of the module that asked for it, with no version', async () => {
    const got = [];
    const { transport } = await boot({
        finder: { install: (ctx) => ctx.on('find', (command) => got.push(command)) },
    });
    await transport.deliver(command({ type: 'find', id: 4, query: 'cat', step: 'first', extra: true }));
    assertEqual(got, [{ type: 'find', id: 4, query: 'cat', step: 'first' }]);
});

test('a second handler for a type is an error and the first stays', async () => {
    const got = [];
    const { transport } = await boot({
        first: { install: (ctx) => ctx.on('caret', () => got.push('first')) },
        second: { install: (ctx) => ctx.on('caret', () => got.push('second')) },
    });
    const [error] = errors(transport);
    assertEqual(error.module, 'second');
    assert(error.text.includes('caret'));
    await transport.deliver(command({ type: 'caret', on: true }));
    assertEqual(got, ['first']);
});

test('a handler that throws is an error of its module, and the page goes on', async () => {
    const got = [];
    const { transport } = await boot({
        flaky: {
            install(ctx) {
                ctx.on('caret', () => {
                    throw new TypeError('caret boom');
                });
                ctx.on('find-clear', async () => {
                    throw new RangeError('async boom');
                });
                ctx.on('clear-selection', () => got.push('cleared'));
            },
        },
    });
    await transport.deliver(command({ type: 'caret', on: true }));
    await transport.deliver(command({ type: 'find-clear' }));
    await transport.deliver(command({ type: 'clear-selection' }));
    assertEqual(errors(transport).map((error) => [error.module, error.text]), [
        ['flaky', 'TypeError: caret boom'],
        ['flaky', 'RangeError: async boom'],
    ]);
    assertEqual(got, ['cleared']);
});

test('what the app should not send is refused, and an unknown type is only dropped', async () => {
    const got = [];
    const { transport } = await boot({ m: { install: (ctx) => ctx.on('caret', () => got.push(1)) } });
    const before = errors(transport).length;
    await transport.deliver(command({ type: 'no-such-command' }));
    assertEqual(errors(transport).length, before, 'an unknown type is logged, not an error');
    await transport.deliver('{"v":2,"type":"caret","on":true}');
    await transport.deliver('{"type":"caret","on":true}');
    await transport.deliver('not json');
    await transport.deliver(command({ type: 'caret', on: 'yes' }));
    await transport.deliver(command({ type: 'find', id: 1, query: 'q'.repeat(257), step: 'first' }));
    await transport.deliver('x'.repeat(2 * 1024 * 1024));
    await transport.deliver(command({ type: 'goto', to: 'next' })); // nobody handles it
    assertEqual(got, []);
    const refused = errors(transport).slice(before);
    assertEqual(refused.length, 6);
    for (const error of refused) assertEqual(error.module, 'shell');
    assert(!refused.some((error) => error.text.includes('xxxx')), 'the text of the command is not repeated');
});

test('open builds the book of one section and opens it, in its language and direction', async () => {
    const { transport, view } = await boot({});
    await transport.deliver(open({ language: 'ar', dir: 'rtl' }));
    assertEqual(view.calls, ['open', 'opened', 'init']);
    assertEqual(view.initOptions, { lastLocation: null, showTextStart: false });
    const { book } = view;
    assertEqual(book.dir, 'rtl');
    assertEqual(book.metadata, { language: 'ar' });
    assertEqual(book.sections.length, 1);
    assertEqual(await book.sections[0].load(), ARTICLE);
    await transport.deliver(open({ address: 'lectern://reader/article/7' }));
    assertEqual(view.calls.slice(3), ['close', 'open', 'opened', 'init'], 'the first article is closed');
    assertEqual(view.book.metadata, {});
});

test('open goes to the place that came with it, through the handler of goto', async () => {
    const places = [];
    const { transport, view } = await boot({ position: { install: (ctx) => ctx.on('goto', ({ to }) => places.push(to)) } });
    await transport.deliver(open({ place: 0.37 }));
    assertEqual(places, [{ place: 0.37 }]);
    assertEqual(view.calls, ['open', 'opened', 'init']);
    await transport.deliver(open());
    assertEqual(places.length, 1, 'no place, no goto');
});

test('open with a place and nobody to take it still opens', async () => {
    const { transport, view } = await boot({});
    await transport.deliver(open({ place: 0.5 }));
    assertEqual(view.calls, ['open', 'opened', 'init']);
    assertEqual(errors(transport), []);
});

test('a command that came after an open waits for it to finish', async () => {
    const order = [];
    const { transport, view } = await boot({ position: { install: (ctx) => ctx.on('goto', () => order.push('goto')) } });
    let release;
    view.gate = new Promise((resolve) => (release = resolve));
    const opening = transport.deliver(open());
    const going = transport.deliver(command({ type: 'goto', to: 'next' }));
    await Promise.resolve();
    await Promise.resolve();
    assertEqual(order, [], 'the goto is held while the article opens');
    release();
    await Promise.all([opening, going]);
    assertEqual(order, ['goto']);
    assertEqual(view.calls, ['open', 'opened', 'init']);
});

test('an open that fails is an error of the shell, and the next command still runs', async () => {
    const got = [];
    const { transport, view } = await boot({ m: { install: (ctx) => ctx.on('caret', () => got.push('caret')) } });
    view.open = async () => {
        throw new Error('no such article');
    };
    await transport.deliver(open());
    await transport.deliver(command({ type: 'caret', on: true }));
    assertEqual(errors(transport).map((error) => [error.module, error.text]), [['shell', 'Error: no such article']]);
    assertEqual(got, ['caret']);
});

test('the book answers a fragment of the article and nothing else', () => {
    const book = makeBook({ address: ARTICLE, dir: 'ltr' });
    assertEqual(book.resolveHref('#note-1').index, 0);
    assertEqual(book.resolveHref(' \t#note-1').index, 0);
    for (const hostile of ['https://example.org/', 'javascript:alert(1)', '/index.html', '../x', '', 'lectern://reader/index.html', 5, null]) {
        assertEqual(book.resolveHref(hostile), undefined, String(hostile));
        assertEqual(book.isExternal(hostile), true, `${hostile} is not followed as an internal address`);
    }
    assertEqual(book.isExternal('#a'), false);
});

test('a fragment finds the element by its id, with no selector, and the top when there is none', () => {
    const doc = new DOMParser().parseFromString(
        '<p id="a b">x</p><p id="caf&#xe9;">y</p><form><input name="getElementById"></form><img name="getElementById">',
        'text/html',
    );
    assertEqual(anchorOf('a b')(doc).id, 'a b');
    assertEqual(anchorOf('caf%C3%A9')(doc).id, 'caf\u00e9');
    assertEqual(anchorOf('missing')(doc), 0);
    assertEqual(anchorOf('')(doc), 0);
    assertEqual(anchorOf('%E0%A4%A')(doc), 0, 'a bad percent-escape is looked up as written');
    assertEqual(anchorOf('p[id]')(doc), 0, 'a fragment is not a selector');
    // the article has an element called getElementById: the lookup still works (DOM clobbering)
    assert(typeof doc.getElementById !== 'function', 'the article did hide it');
    assertEqual(anchorOf('a b')(doc).id, 'a b');
});

test('the book hands the document that is on show to a search of the section', async () => {
    const view = fakeView();
    let doc = null;
    const shell = await start({
        transport: createMemoryTransport(),
        modules: [],
        sheets: [],
        createView: () => view,
        log: quiet,
    });
    assertEqual(shell.view, view);
    await shell.bridge.invoke({ type: 'open', visit: 1, address: ARTICLE, dir: 'ltr' });
    let failed = null;
    try {
        await view.book.sections[0].createDocument();
    } catch (error) {
        failed = error;
    }
    assert(failed, 'there is no document before a section loads');
    doc = document.implementation.createHTMLDocument('x');
    view.dispatchEvent(new CustomEvent('load', { detail: { doc, index: 0 } }));
    assert((await view.book.sections[0].createDocument()) === doc);
});

test('the transport of WebKit writes to the handler of the app and takes the door window.lectern', () => {
    const posted = [];
    const win = { webkit: { messageHandlers: { lectern: { postMessage: (text) => posted.push(text) } } } };
    const transport = createWebkitTransport(win);
    transport.send('{"v":1,"type":"ready"}');
    assertEqual(posted, ['{"v":1,"type":"ready"}']);
    const got = [];
    transport.setReceiver(async (text) => {
        got.push(text);
        throw new Error('the handler failed');
    });
    assertEqual(win.lectern.receive('text'), undefined, 'the app gets no answer');
    assertEqual(got, ['text']);
    assertEqual(Reflect.set(win, 'lectern', 'taken'), false);
    assertEqual(Reflect.set(win.lectern, 'receive', null), false);
    assertEqual(typeof win.lectern.receive, 'function', 'the door cannot be replaced');
    assertEqual(Object.keys(win), ['webkit'], 'and it is not listed');
    let failed = false;
    try {
        createWebkitTransport({}).send('x');
    } catch {
        failed = true;
    }
    assert(failed, 'with no handler it says so');
});

test('the page of the shell has no script and no inline style', async () => {
    const html = await (await fetch(new URL('../index.html', import.meta.url))).text();
    const page = new DOMParser().parseFromString(html, 'text/html');
    assertEqual(page.querySelectorAll('script').length, 0);
    assertEqual(page.querySelectorAll('style').length, 0);
    assertEqual(page.querySelectorAll('[style]').length, 0);
    for (const element of page.querySelectorAll('*')) {
        for (const name of element.getAttributeNames()) assert(!name.startsWith('on'), `${name} on <${element.localName}>`);
    }
    assert(page.querySelector('link[rel="stylesheet"][href="css/shell.css"]'), 'the sheet is a file');
});

test('the bridge numbers what it drops and leaves nothing of the article on the page', async () => {
    const transport = createMemoryTransport();
    const bridge = createBridge(transport, { log: quiet });
    assertEqual(bridge.send({ type: 'nope' }), false);
    assertEqual(bridge.dropped, 1);
    assertEqual(bridge.send({ type: 'ready' }), true);
    assertEqual(bridge.dropped, 1);
    assertEqual(Object.keys(globalThis).filter((key) => key === 'lectern' || key === 'bridge'), []);
});

test('an open that fails leaves nothing to close, and the next one still opens', async () => {
    const { transport, view } = await boot({});
    let open = false;
    let failNext = false;
    const opening = view.open;
    view.open = async (book) => {
        if (failNext) {
            failNext = false;
            throw new Error('could not open');
        }
        await opening(book);
        open = true;
    };
    view.close = () => {
        if (!open) throw new Error('closed what is not open');
        open = false;
        view.calls.push('close');
    };
    await transport.deliver(open_(1));
    failNext = true;
    await transport.deliver(open_(2)); // closes the first, then fails
    assert(errors(transport).some((one) => one.module === 'shell' && one.text.includes('could not open')));
    await transport.deliver(open_(3));
    assertEqual(open, true, 'the third opened');
    assertEqual(view.calls.filter((call) => call === 'close').length, 1, 'there was one thing to close, once');
});

test('an open that never loads does not hold the next one: a newer open ends the wait', async () => {
    const { transport, view } = await boot({});
    let never = true;
    view.init = async () => {
        view.calls.push('init');
        if (never) return new Promise(() => {});
        view.dispatchEvent(new CustomEvent('load', { detail: { doc: null, index: 0 } }));
    };
    transport.deliver(open_(1)); // does not end
    await new Promise((resolve) => setTimeout(resolve, 20));
    never = false;
    await transport.deliver(open_(2));
    assertEqual(view.calls.filter((call) => call === 'init').length, 2);
    assertEqual(errors(transport), []);
});

test('init that ends with no load is an error of the shell', async () => {
    const { transport, view } = await boot({});
    view.init = async () => view.calls.push('init');
    await transport.deliver(open_(1));
    assertEqual(errors(transport).map((one) => one.module), ['shell']);
});

test('the view is hidden while a saved place is restored, and shown again, and never for long', async () => {
    const seen = [];
    let release;
    const gate = new Promise((resolve) => (release = resolve));
    const { transport, view } = await boot({
        position: { install: (ctx) => ctx.on('goto', async () => (seen.push(view.style.visibility), await gate)) },
    });
    view.style = { visibility: '' };
    const opening = transport.deliver(open_(1, { place: 0.4 }));
    await new Promise((resolve) => setTimeout(resolve, 20));
    assertEqual(view.style.visibility, 'hidden', 'hidden until the place is set');
    release();
    await opening;
    assertEqual(seen, ['hidden']);
    assertEqual(view.style.visibility, '', 'and shown again');
    await transport.deliver(open_(2));
    assertEqual(view.style.visibility, '', 'an open with no place is never hidden');
});

test('a view that is hidden is shown again if the place fails', async () => {
    const { transport, view } = await boot({
        position: {
            install: (ctx) =>
                ctx.on('goto', () => {
                    throw new Error('no place');
                }),
        },
    });
    view.style = { visibility: '' };
    await transport.deliver(open_(1, { place: 0.4 }));
    assertEqual(view.style.visibility, '');
});

test('a view that is hidden for a place is shown again after the limit, though the place never comes', async () => {
    const { transport, view } = await boot(
        { position: { install: (ctx) => ctx.on('goto', () => new Promise(() => {})) } },
        { hiddenAtMost: 30 },
    );
    view.style = { visibility: '' };
    transport.deliver(open_(1, { place: 0.4 })); // never ends
    await new Promise((resolve) => setTimeout(resolve, 5));
    assertEqual(view.style.visibility, 'hidden');
    for (let i = 0; i < 200 && view.style.visibility === 'hidden'; i++) await new Promise((resolve) => setTimeout(resolve, 10));
    assertEqual(view.style.visibility, '', 'it came back by itself');
});
