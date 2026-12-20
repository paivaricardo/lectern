// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The `style` command: one sheet for each section, in its `adoptedStyleSheets`
// before it is seen and changed in place; the attributes on the roots; the
// numbers of the paginator; what comes before the article is kept; a change of
// theme calls `setStyles('')`; the fonts that did not load are told. The article
// is a real frame, the view and its renderer are stand-ins that keep their calls.

import { test, assert, assertEqual } from './support.js';
import { start } from '../js/shell.js';
import { SHEETS, refusedSheet, watchSize, createStyler } from '../js/page-style.js';
import { createMemoryTransport } from '../js/transport-memory.js';
import { decodeCommand, encodeCommand, ProtocolError, LIMITS } from '../js/protocol.js';

const ARTICLE = 'lectern://reader/article/9';
const frames = [];

async function article(html = '<p>Every reading room I have loved had one piece of furniture in common: not the chair, nor the lamp, but the stand.</p>') {
    const iframe = document.createElement('iframe');
    iframe.style.cssText = 'width:480px;height:320px;border:0;display:block';
    const loaded = new Promise((resolve) => iframe.addEventListener('load', resolve, { once: true }));
    iframe.srcdoc = `<!doctype html><meta charset="utf-8"><body>${html}`;
    document.body.append(iframe);
    frames.push(iframe);
    await loaded;
    return iframe.contentDocument;
}

async function tidy(fn) {
    try {
        await fn();
    } finally {
        for (const iframe of frames.splice(0)) iframe.remove();
    }
}

/** A view that makes a renderer stand-in when it opens, and keeps every call to it. */
function fakeView(width = 1000) {
    const view = new EventTarget();
    view.clientWidth = width;
    view.throwOnce = null;
    view.events = [];
    view.gate = Promise.resolve();
    view.open = async () => {
        view.events.push('open');
        await view.gate;
        view.renderer = {
            attrs: {},
            order: [],
            styled: [],
            setAttribute(name, value) {
                if (view.throwOnce) {
                    const error = view.throwOnce;
                    view.throwOnce = null;
                    throw error;
                }
                this.attrs[name] = value;
                this.order.push(name);
            },
            setStyles(css) {
                this.styled.push(css);
            },
        };
    };
    view.close = () => {
        view.events.push('close');
        view.renderer = undefined;
    };
    view.init = async () => {
        view.events.push('init');
        view.dispatchEvent(new CustomEvent('load', { detail: { doc: null, index: 0 } }));
    };
    for (const name of ['style-will-change', 'style-changed']) {
        view.addEventListener(name, (event) => view.events.push(`${name}:${event.detail.reason}`));
    }
    return view;
}

async function boot(view = fakeView(), options = {}) {
    const transport = createMemoryTransport();
    const root = document.createElement('div');
    const shell = await start({
        transport,
        modules: [],
        sheets: [],
        createView: () => view,
        root: () => root,
        log() {},
        ...options,
    });
    return { transport, view, root, shell };
}

const ATTRS = { layout: 'paged', background: 'sepia', theme: 'light', indent: false, margin: 24, column_width: 65 };
const style = (css = 'p { color: rgb(1, 2, 3); }', attrs = {}) => ({ v: 1, type: 'style', css, attrs: { ...ATTRS, ...attrs } });
const open = () => ({ v: 1, type: 'open', visit: 1, address: ARTICLE, dir: 'ltr' });
const load = (view, doc) => view.dispatchEvent(new CustomEvent('load', { detail: { doc, index: 0 } }));
const colour = (doc) => doc.defaultView.getComputedStyle(doc.querySelector('p')).color;

test('the style command of the protocol is read and written, and refused when it breaks a rule', () => {
    const command = decodeCommand(JSON.stringify(style()));
    assertEqual(command, { type: 'style', css: 'p { color: rgb(1, 2, 3); }', attrs: ATTRS });
    assertEqual(JSON.parse(encodeCommand(command)), style());
    const refused = (change) => {
        try {
            decodeCommand(JSON.stringify(change));
        } catch (error) {
            assert(error instanceof ProtocolError);
            return;
        }
        throw new Error(`not refused: ${JSON.stringify(change).slice(0, 80)}`);
    };
    for (const attrs of [
        { layout: 'spread' },
        { background: 'green' },
        { theme: 'system' },
        { indent: 'yes' },
        { margin: -1 },
        { margin: LIMITS.margin + 1 },
        { margin: 1.5 },
        { column_width: 0 },
        { column_width: LIMITS.columnWidth + 1 },
    ]) refused(style('p {}', attrs));
    refused({ v: 1, type: 'style', css: 'p {}' });
    refused({ v: 1, type: 'style', attrs: ATTRS });
    refused(style('x'.repeat(LIMITS.cssChars + 1)));
    decodeCommand(JSON.stringify(style('x'.repeat(LIMITS.cssChars))));
    decodeCommand(JSON.stringify(style('', { margin: 0, column_width: 1 })));
});

test('a style that comes before the first article is kept, and the section has it before it is seen', async () =>
    tidy(async () => {
        const { transport, view, root } = await boot();
        await transport.deliver(style('p { color: rgb(1, 2, 3); }', { indent: true }));
        assertEqual(root.getAttribute('data-layout'), 'paged', 'the shell has its attributes at once');
        assertEqual(root.getAttribute('data-bg'), 'sepia');
        assertEqual(root.getAttribute('data-theme'), 'light');
        assertEqual(root.getAttribute('class'), 'indent');
        await transport.deliver(open());
        assertEqual(view.renderer.attrs.flow, 'paginated', 'the paginator is told before the section is laid out');
        assertEqual(view.events.slice(0, 3), ['style-will-change:style', 'style-changed:style', 'open']);
        const doc = await article();
        const seen = [];
        view.addEventListener('load', () => seen.push(doc.adoptedStyleSheets.length));
        load(view, doc);
        assertEqual(seen, [1], 'the sheet was in place when the other listeners of `load` came');
        assertEqual(colour(doc), 'rgb(1, 2, 3)');
        const html = doc.documentElement;
        assertEqual(
            ['data-layout', 'data-bg', 'data-theme'].map((name) => html.getAttribute(name)),
            ['paged', 'sepia', 'light'],
        );
        assert(html.classList.contains('indent'));
        assert(/^\d+px$/.test(html.style.getPropertyValue('--reader-measure')), 'the measure is in pixels');
    }));

test('a style that comes in the middle of an open is applied when the section loads', async () =>
    tidy(async () => {
        const { transport, view } = await boot();
        await transport.deliver(open());
        await transport.deliver(style('p { color: rgb(4, 5, 6); }'));
        const doc = await article();
        load(view, doc);
        assertEqual(colour(doc), 'rgb(4, 5, 6)');
    }));

test('a change of style is one sheet changed in place, and the root changes with it', async () =>
    tidy(async () => {
        const { transport, view } = await boot();
        await transport.deliver(open());
        await transport.deliver(style('p { color: rgb(1, 2, 3); }'));
        const doc = await article();
        load(view, doc);
        const sheet = doc.adoptedStyleSheets[0];
        await transport.deliver(style('p { color: rgb(7, 8, 9); }', { layout: 'scrolled', indent: true }));
        assertEqual(doc.adoptedStyleSheets.length, 1, 'not a second sheet');
        assert(doc.adoptedStyleSheets[0] === sheet, 'the same sheet');
        assertEqual(colour(doc), 'rgb(7, 8, 9)');
        assertEqual(doc.documentElement.getAttribute('data-layout'), 'scrolled');
        assert(doc.documentElement.classList.contains('indent'));
        await transport.deliver(style('p { color: rgb(7, 8, 9); }', { layout: 'scrolled', indent: false }));
        assert(!doc.documentElement.classList.contains('indent'), 'the class goes when the setting does');
        assertEqual(view.renderer.attrs.flow, 'scrolled');
    }));

test('every section that loads gets a sheet of its own, with the latest style', async () =>
    tidy(async () => {
        const { transport, view } = await boot();
        await transport.deliver(open());
        await transport.deliver(style('p { color: rgb(1, 2, 3); }'));
        const first = await article();
        load(view, first);
        await transport.deliver(style('p { color: rgb(9, 9, 9); }'));
        await transport.deliver(open());
        const second = await article();
        load(view, second);
        assertEqual(colour(second), 'rgb(9, 9, 9)');
        assertEqual(second.adoptedStyleSheets.length, 1);
        assert(second.adoptedStyleSheets[0] !== first.adoptedStyleSheets[0]);
        await transport.deliver(style('p { color: rgb(2, 2, 2); }'));
        assertEqual(colour(second), 'rgb(2, 2, 2)');
        assertEqual(colour(first), 'rgb(9, 9, 9)', 'the section that is gone is not touched');
    }));

test('a change of theme or background calls setStyles with nothing; any other change does not', async () =>
    tidy(async () => {
        const { transport, view } = await boot();
        await transport.deliver(open());
        await transport.deliver(style());
        load(view, await article());
        const { renderer } = view;
        assertEqual(renderer.styled, [], 'the first style of a section is no change of theme');
        await transport.deliver(style('p { color: rgb(1, 2, 3); }', { margin: 48 }));
        assertEqual(renderer.styled, []);
        await transport.deliver(style('p { color: rgb(1, 2, 3); }', { theme: 'dark', background: 'dark' }));
        assertEqual(renderer.styled, ['']);
        await transport.deliver(style('p { color: rgb(1, 2, 3); }', { theme: 'dark', background: 'black' }));
        assertEqual(renderer.styled, ['', '']);
        await transport.deliver(style('p { color: rgb(1, 2, 3); }', { theme: 'dark', background: 'black', margin: 12 }));
        assertEqual(renderer.styled, ['', '']);
    }));

test('the view is told before and after a change, so that the place can be kept and is no gesture', async () =>
    tidy(async () => {
        const { transport, view } = await boot();
        await transport.deliver(open());
        view.events.length = 0;
        await transport.deliver(style());
        assertEqual(view.events, ['style-will-change:style', 'style-changed:style']);
    }));

test('the paginator is told the flow, the margin, the gap, the columns and the width of a column', async () =>
    tidy(async () => {
        const { transport, view } = await boot(fakeView(1200));
        await transport.deliver(open());
        await transport.deliver(style('p {}', { layout: 'two', margin: 24, column_width: 65 }));
        const doc = await article();
        load(view, doc);
        const { attrs, order } = view.renderer;
        const measure = parseInt(doc.documentElement.style.getPropertyValue('--reader-measure'), 10);
        assert(measure > 300 && measure < 900, `65 characters are ${measure}px`);
        // two columns of `measure` and a gap of 56: the container, the share of the gap and the size that foliate-js is given
        const container = 2 * (measure + 56);
        const share = 56 / (container + 56);
        assertEqual(attrs['max-inline-size'], `${measure + 56}px`);
        assertEqual(attrs.flow, 'paginated');
        assertEqual(attrs.margin, '24px');
        assertEqual(attrs['max-column-count'], '2');
        assertEqual(attrs.gap, `${(100 * share).toFixed(3)}%`);
        assertEqual(order.at(-1), 'max-inline-size', 'the one that lays the section out again comes last');
    }));

test('two columns only when each holds fifty characters, and one column for the other layouts', async () =>
    tidy(async () => {
        const columns = async (width, layout) => {
            const { transport, view } = await boot(fakeView(width));
            await transport.deliver(open());
            await transport.deliver(style('p {}', { layout }));
            load(view, await article());
            return view.renderer.attrs['max-column-count'];
        };
        assertEqual(await columns(1600, 'two'), '2');
        assertEqual(await columns(600, 'two'), '1');
        assertEqual(await columns(1600, 'paged'), '1');
        assertEqual(await columns(1600, 'scrolled'), '1');
    }));

test('the columns are counted again when the style comes again with another width of view', async () =>
    tidy(async () => {
        const { transport, view } = await boot(fakeView(1600));
        await transport.deliver(open());
        await transport.deliver(style('p {}', { layout: 'two' }));
        load(view, await article());
        assertEqual(view.renderer.attrs['max-column-count'], '2');
        view.clientWidth = 500;
        await transport.deliver(style('p {}', { layout: 'two' }));
        assertEqual(view.renderer.attrs['max-column-count'], '1');
    }));

test('the width of a character is measured on the text of the article and nothing is left in it', async () =>
    tidy(async () => {
        const { transport, view } = await boot();
        await transport.deliver(open());
        await transport.deliver(style('p { font: 20px monospace; letter-spacing: 0; }'));
        const doc = await article('<p>Short.</p><p id="long">' + 'm'.repeat(80) + '</p>');
        const before = doc.body.innerHTML;
        load(view, doc);
        assertEqual(doc.body.innerHTML, before, 'the probe is gone');
        const measure = parseInt(doc.documentElement.style.getPropertyValue('--reader-measure'), 10);
        // the probe sits in the body, so it is the body's face that is measured
        assert(measure > 100, `${measure}px`);
        await transport.deliver(style('p { font: 20px monospace; }', { column_width: 130 }));
        const wider = parseInt(doc.documentElement.style.getPropertyValue('--reader-measure'), 10);
        assert(wider > measure * 1.9 && wider < measure * 2.1, `${measure}px for 65, ${wider}px for 130`);
    }));

test('the fonts that the sheet asked for and that did not load are told once', async () =>
    tidy(async () => {
        const { transport, view, shell } = await boot();
        await transport.deliver(open());
        const css =
            '@font-face { font-family: "Nowhere Serif"; src: url("lectern://reader/fonts/nowhere.woff2") format("woff2"); }' +
            'p { font-family: "Nowhere Serif", serif; }';
        await transport.deliver(style(css));
        load(view, await article());
        const told = await transport.when((message) => message.type === 'fonts-missing');
        assertEqual(told.families, ['Nowhere Serif']);
        await shell.styler.fontsChecked;
        await transport.deliver(style(css, { margin: 36 }));
        await shell.styler.fontsChecked;
        await transport.deliver(style(css, { margin: 48 }));
        await shell.styler.fontsChecked;
        assertEqual(transport.ofType('fonts-missing').length, 1, 'the same family is not told again');
    }));

test('a style with no article open keeps the page and says nothing', async () =>
    tidy(async () => {
        const { transport, root } = await boot();
        await transport.deliver(style());
        assertEqual(root.getAttribute('data-bg'), 'sepia');
        assertEqual(transport.ofType('error'), []);
    }));

// --- The sheets of the page ----------------------------------------------------------------------

const SHEET_TEXT = {
    typography: 'p { color: rgb(1, 1, 1); }',
    themes: 'p { color: rgb(2, 2, 2); }',
    content: 'p { color: rgb(3, 3, 3); }',
};
const reads = () => {
    const asked = [];
    return { asked, fetchSheet: async (name) => (asked.push(name), SHEET_TEXT[name]) };
};
const rules = (doc) => doc.adoptedStyleSheets.map((sheet) => sheet.cssRules[0].cssText.replace(/\s+/g, ' '));

test('the sheets of the page are read once, at the start, in their order', async () =>
    tidy(async () => {
        const { asked, fetchSheet } = reads();
        const { transport } = await boot(fakeView(), { sheets: [...SHEETS], fetchSheet });
        assertEqual([...SHEETS], ['typography', 'themes', 'content']);
        assertEqual(asked, ['typography', 'themes', 'content']);
        await transport.deliver(open());
        await transport.deliver(open());
        assertEqual(asked.length, 3, 'an open does not read them again');
        assertEqual(transport.ofType('error'), []);
    }));

test('each section gets the three sheets in order and then the sheet of the settings', async () =>
    tidy(async () => {
        const { fetchSheet } = reads();
        const { transport, view } = await boot(fakeView(), { sheets: [...SHEETS], fetchSheet });
        await transport.deliver(open());
        const first = await article();
        load(view, first);
        assertEqual(rules(first), ['p { color: rgb(1, 1, 1); }', 'p { color: rgb(2, 2, 2); }', 'p { color: rgb(3, 3, 3); }'], 'before any style');
        assertEqual(colour(first), 'rgb(3, 3, 3)');
        await transport.deliver(style('p { color: rgb(4, 4, 4); }'));
        assertEqual(rules(first).length, 4);
        assertEqual(rules(first).at(-1), 'p { color: rgb(4, 4, 4); }', 'the settings come last');
        assertEqual(colour(first), 'rgb(4, 4, 4)');
        await transport.deliver(open());
        const second = await article();
        load(view, second);
        assertEqual(rules(second).length, 4);
        assertEqual(rules(second).at(-1), 'p { color: rgb(4, 4, 4); }');
        await transport.deliver(style('p { color: rgb(5, 5, 5); }'));
        assertEqual(rules(second).slice(0, 3), rules(first).slice(0, 3));
        assertEqual(rules(second).at(-1), 'p { color: rgb(5, 5, 5); }');
        assertEqual(rules(second).length, 4, 'the sheets of the page are not added again');
    }));

test('the shell is not ready, and takes no open, before the sheets have been read', async () =>
    tidy(async () => {
        let release;
        const gate = new Promise((resolve) => (release = resolve));
        const transport = createMemoryTransport();
        const starting = start({
            transport,
            modules: [],
            sheets: ['typography'],
            fetchSheet: async () => (await gate, SHEET_TEXT.typography),
            createView: () => fakeView(),
            log() {},
        });
        await Promise.resolve();
        assertEqual(transport.messages, []);
        assertEqual(transport.listening, false);
        release();
        await starting;
        assertEqual(transport.messages, [{ v: 1, type: 'ready' }]);
    }));

test('a sheet that cannot be read is an error, and the page does not say ready: the style is essential', async () =>
    tidy(async () => {
        const fetchSheet = async (name) => {
            if (name === 'themes') throw new Error('the sheet themes.css could not be read (404)');
            return SHEET_TEXT[name];
        };
        const { transport, shell } = await boot(fakeView(), { sheets: [...SHEETS], fetchSheet });
        const [error] = transport.ofType('error');
        assertEqual([error.module, error.text], ['page-style', 'Error: the sheet themes.css could not be read (404)']);
        assertEqual(transport.ofType('ready'), [], 'no ready');
        assertEqual(transport.listening, false);
        assertEqual([shell.ready, shell.failed], [false, ['page-style']]);
    }));

test('a sheet with an @import or an address that is not absolute is refused, and none of them is put in a section', async () =>
    tidy(async () => {
        const bad = {
            typography: '@import url("lectern://reader/css/other.css");\np {}',
            themes: '@font-face { font-family: X; src: url(fonts/x.woff2); }',
            content: 'p { background: url("../img/a.png"); }',
        };
        const { transport, shell } = await boot(fakeView(), { sheets: [...SHEETS], fetchSheet: async (name) => bad[name] });
        const errors = transport.ofType('error');
        assertEqual(errors.length, 3);
        assertEqual(errors.map((error) => error.module), ['page-style', 'page-style', 'page-style']);
        assert(errors[0].text.includes('@import'));
        assert(errors[1].text.includes('not absolute'));
        assertEqual(shell.ready, false);
        const doc = await article();
        shell.styler.load(doc);
        assertEqual(doc.adoptedStyleSheets.length, 0);
    }));

test('what is refused in a sheet and what is not', () => {
    for (const css of [
        '@import "a.css";',
        '@IMPORT url(a.css);',
        'p { background: url(a.png) }',
        "p { background: url( 'a.png' ) }",
        'p { background: url("./a.png") }',
        'p { background: url(/a.png) }',
        'p { background: url(#a) }',
        'p { background: url() }',
        '@font-face { src: url(../fonts/a.woff2) }',
    ]) {
        assert(refusedSheet(css) !== null, css);
    }
    for (const css of [
        '',
        'p { color: red }',
        '/* @import "a.css"; url(a.png) */ p { color: red }',
        '@font-face { src: url("lectern://fonts/a.woff2") format("woff2") }',
        'p { background: url(data:image/png;base64,AAAA) }',
        'p { background: url( "https://example.org/a.png" ) }',
        "p { content: 'x' }",
    ]) {
        assertEqual(refusedSheet(css), null, css);
    }
});

test('the sheets of reader/css/ that exist have no @import and no address that is not absolute', async () => {
    for (const name of SHEETS) {
        const response = await fetch(new URL(`../css/${name}.css`, import.meta.url));
        if (!response.ok) continue; // TAR-097 writes them; this test reads them once they are there
        assertEqual(refusedSheet(await response.text()), null, `${name}.css`);
    }
});

// --- The size of the window ------------------------------------------------------------------------------

test('a window that gets narrower loses its two columns, and wider gets them back', async () =>
    tidy(async () => {
        const view = fakeView(1200);
        const { transport, shell } = await boot(view);
        await transport.deliver(open());
        await transport.deliver(style('p {}', { layout: 'two', margin: 24, column_width: 65 }));
        load(view, await article());
        assertEqual(view.renderer.attrs['max-column-count'], '2');
        const first = { ...view.renderer.attrs };
        view.events.length = 0;
        view.renderer.order.length = 0;

        view.clientWidth = 700;
        assertEqual(shell.styler.resized(), true);
        assertEqual(view.renderer.attrs['max-column-count'], '1');
        assertEqual(view.events, ['style-will-change:style', 'style-changed:style'], 'the place is kept by these two');
        assert(view.renderer.order.includes('max-column-count'));
        assert(view.renderer.order.at(-1) === 'max-inline-size', 'the one that lays the section out comes last');
        assertEqual(view.renderer.attrs['max-inline-size'], first['max-inline-size'], 'a column is as wide as it was');
        assert(view.renderer.attrs.gap !== first.gap, 'the share of the gap is the one of one column');

        view.clientWidth = 1200;
        view.events.length = 0;
        assertEqual(shell.styler.resized(), true);
        assertEqual(view.renderer.attrs['max-column-count'], '2');
        assertEqual(view.events, ['style-will-change:style', 'style-changed:style']);
    }));

test('a resize that changes nothing touches nothing and says nothing', async () =>
    tidy(async () => {
        const view = fakeView(1200);
        const { transport, shell } = await boot(view);
        await transport.deliver(open());
        await transport.deliver(style('p {}', { layout: 'paged', margin: 24, column_width: 65 }));
        load(view, await article());
        view.events.length = 0;
        view.renderer.order.length = 0;
        assertEqual(shell.styler.resized(), false, 'the same width');
        view.clientWidth = 1201; // a gap of the same pixel
        assertEqual(shell.styler.resized(), false);
        assertEqual(view.renderer.order, [], 'no attribute was set, so no section was laid out again');
        assertEqual(view.events, []);
    }));

test('only the attributes that differ are set, and the one that lays out comes last', async () =>
    tidy(async () => {
        const view = fakeView(1200);
        const { transport, shell } = await boot(view);
        await transport.deliver(open());
        await transport.deliver(style('p {}', { layout: 'two', margin: 24, column_width: 65 }));
        load(view, await article());
        view.renderer.order.length = 0;
        view.clientWidth = 700;
        shell.styler.resized();
        assertEqual(view.renderer.order.filter((name) => name === 'flow' || name === 'margin'), [], 'flow and margin stayed');
        assert(view.renderer.order.includes('max-column-count'));
        await transport.deliver(style('p {}', { layout: 'two', margin: 24, column_width: 65 }));
        view.renderer.order.length = 0;
        await transport.deliver(style('p {}', { layout: 'two', margin: 24, column_width: 65 }));
        assertEqual(view.renderer.order, [], 'the same style again sets nothing');
    }));

test('a resize before a style or before an article does nothing', async () =>
    tidy(async () => {
        const view = fakeView(1200);
        const { transport, shell } = await boot(view);
        assertEqual(shell.styler.resized(), false);
        await transport.deliver(open());
        assertEqual(shell.styler.resized(), false, 'no style yet');
        assertEqual(view.events.filter((event) => event.startsWith('style')), []);
    }));

test('watchSize calls back once for a burst of changes, in a frame, and not after it is stopped', () => {
    let notify;
    let disconnected = false;
    class Observer {
        constructor(fn) {
            notify = fn;
        }
        observe() {}
        disconnect() {
            disconnected = true;
        }
    }
    const frames = [];
    let calls = 0;
    const element = document.createElement('div');
    const stop = watchSize(element, () => calls++, { frame: (fn) => frames.push(fn), Observer });
    notify();
    notify();
    notify();
    assertEqual(frames.length, 1, 'one frame was asked for three changes');
    assertEqual(calls, 0, 'and nothing is done before it');
    frames.splice(0)[0]();
    assertEqual(calls, 1);
    notify();
    assertEqual(frames.length, 1, 'the next burst gets its own frame');
    stop();
    assert(disconnected);
    frames.splice(0)[0]();
    assertEqual(calls, 1, 'a frame that was already asked for does nothing after the stop');
});

test('watchSize does nothing for what is not an element', () => {
    const stop = watchSize({}, () => {});
    stop();
    watchSize(null, () => {})();
});

// --- Round two of the review ----------------------------------------------------------------------

const paintedAtLoad = (view, doc) => {
    const seen = [];
    // the shell's own listener of `load` is first, so this one hears what the section is when it is seen
    view.addEventListener('load', (event) => {
        if (event.detail.doc === doc) seen.push(doc.defaultView.getComputedStyle(doc.querySelector('p')).color);
    });
    return seen;
};

test('a style that comes right after the open is applied before the section is seen, with no wait for the open to end', async () =>
    tidy(async () => {
        const view = fakeView();
        let release;
        view.gate = new Promise((resolve) => (release = resolve));
        const { transport, shell } = await boot(view);
        const opening = transport.deliver(open());
        const styling = transport.deliver(style('p { color: rgb(9, 8, 7); }'));
        await styling;
        assertEqual(shell.styler.style.css, 'p { color: rgb(9, 8, 7); }', 'the style was taken while the open still waits');
        const doc = await article();
        const seen = paintedAtLoad(view, doc);
        release();
        await opening;
        load(view, doc);
        assertEqual(seen, ['rgb(9, 8, 7)']);
    }));

test('a margin alone, in the scrolled mode, makes the paginator lay the section out again', async () =>
    tidy(async () => {
        const view = fakeView(1000);
        const { transport } = await boot(view);
        await transport.deliver(open());
        await transport.deliver(style('p {}', { layout: 'scrolled', margin: 12 }));
        load(view, await article());
        view.renderer.order.length = 0;
        await transport.deliver(style('p {}', { layout: 'scrolled', margin: 72 }));
        assertEqual(view.renderer.attrs.margin, '72px');
        assertEqual(view.renderer.attrs.gap, `${((100 * 72) / (1000 + 72)).toFixed(3)}%`, 'a gap of the margin: G / (W + G) of the container');
        assertEqual(view.renderer.order.at(-1), 'max-inline-size', 'it is set again, last, though it is the same');
        assert(view.renderer.order.includes('margin'));
    }));

test('the paginator of a second article is told every attribute, not what the first one had', async () =>
    tidy(async () => {
        const view = fakeView(1000);
        const { transport } = await boot(view);
        await transport.deliver(open());
        await transport.deliver(style());
        load(view, await article());
        const names = Object.keys(view.renderer.attrs).sort();
        assertEqual(names, ['flow', 'gap', 'margin', 'max-column-count', 'max-inline-size']);
        await transport.deliver(open());
        load(view, await article());
        assertEqual(Object.keys(view.renderer.attrs).sort(), names, 'the new renderer has all of them');
    }));

test('the events of a style change are a pair, also when setting the paginator throws', async () =>
    tidy(async () => {
        const view = fakeView(1000);
        const { transport } = await boot(view);
        await transport.deliver(open());
        await transport.deliver(style());
        load(view, await article());
        view.events.length = 0;
        view.throwOnce = new Error('the paginator is gone');
        await transport.deliver(style('p {}', { margin: 90 }));
        assertEqual(view.events, ['style-will-change:style', 'style-changed:style']);
        assertEqual(transport.ofType('error').filter((one) => one.module === 'shell').length, 1, 'and it is an error of the shell');
    }));

test('a resize is announced in a pair too, also when setting the paginator throws', async () =>
    tidy(async () => {
        const view = fakeView(1200);
        const { transport, shell } = await boot(view);
        await transport.deliver(open());
        await transport.deliver(style('p {}', { layout: 'two', margin: 24, column_width: 65 }));
        load(view, await article());
        view.events.length = 0;
        view.clientWidth = 600;
        view.throwOnce = new Error('the paginator is gone');
        let thrown = false;
        try {
            shell.styler.resized();
        } catch {
            thrown = true;
        }
        assert(thrown);
        assertEqual(view.events, ['style-will-change:style', 'style-changed:style']);
    }));

test('a family that was dropped, because nothing was on show, is told the next time', async () =>
    tidy(async () => {
        let release;
        const view = fakeView();
        const { transport, shell } = await boot(view);
        const css =
            '@font-face { font-family: "Nowhere Two"; src: url("lectern://reader/fonts/nowhere.woff2") format("woff2"); }' +
            'p { font-family: "Nowhere Two", serif; }';
        await transport.deliver(open());
        await transport.deliver(style(css));
        const first = await article();
        load(view, first);
        view.gate = new Promise((resolve) => (release = resolve)); // the open is held inside the view: the old section is still `current`
        const holding = transport.deliver(open()); // read at once: nothing is on show now, and what the check says is dropped
        await shell.styler.fontsChecked;
        assertEqual(transport.ofType('fonts-missing'), []);
        release();
        await holding;
        const second = await article();
        view.gate = Promise.resolve();
        await transport.deliver(open());
        load(view, second);
        await shell.styler.fontsChecked;
        assertEqual(transport.ofType('fonts-missing').map((one) => one.families), [['Nowhere Two']]);
    }));

test('an open lets go of the old section: a style that comes after it does not touch the old document', async () =>
    tidy(async () => {
        const view = fakeView();
        const { transport } = await boot(view);
        await transport.deliver(open());
        await transport.deliver(style('p { color: rgb(1, 2, 3); }'));
        const old = await article();
        load(view, old);
        await transport.deliver(open());
        await transport.deliver(style('p { color: rgb(7, 7, 7); }'));
        assertEqual(colour(old), 'rgb(1, 2, 3)');
    }));

test('the styler is given the size watcher of the shell, and a size that changes lays the section out again', async () =>
    tidy(async () => {
        let call;
        const view = fakeView(1200);
        const { transport } = await boot(view, { watch: (target, callback) => ((call = callback), target === view) });
        await transport.deliver(open());
        await transport.deliver(style('p {}', { layout: 'two', margin: 24, column_width: 65 }));
        load(view, await article());
        assertEqual(view.renderer.attrs['max-column-count'], '2');
        view.clientWidth = 600;
        call();
        assertEqual(view.renderer.attrs['max-column-count'], '1');
    }));

test('the width of a character is measured when the section loads, and a probe left nothing in the text', async () =>
    tidy(async () => {
        const view = fakeView(1200);
        const { transport, shell } = await boot(view);
        await transport.deliver(open());
        await transport.deliver(style('body { font: 20px monospace; }'));
        const doc = await article('<p>' + 'm'.repeat(60) + '</p>');
        load(view, doc);
        const wide = shell.styler.charWidth;
        assert(wide > 10 && wide < 14, `a monospace of 20px is ${wide}px a character`);
        await transport.deliver(style('body { font: 10px monospace; }'));
        assert(shell.styler.charWidth < wide * 0.7, 'and it is measured again when the style changes');
        assertEqual(doc.body.querySelectorAll('div').length, 0);
    }));

test('what the article names after the properties of the document does not hide them from the style', async () =>
    tidy(async () => {
        const view = fakeView();
        const { transport, shell: shell_ } = await boot(view);
        await transport.deliver(open());
        await transport.deliver(
            style(
                'p { color: rgb(4, 4, 4); } @font-face { font-family: "Nowhere Three"; src: url("lectern://reader/fonts/nowhere.woff2") format("woff2"); } p { font-family: "Nowhere Three", serif; }',
                { indent: true },
            ),
        );
        const doc = await article(
            '<img name="documentElement"><img name="body"><img name="fonts"><img name="adoptedStyleSheets"><img name="addEventListener"><form name="createElement"></form><p>text</p>',
        );
        assertEqual(typeof doc.documentElement, 'object');
        assert(doc.documentElement.localName !== 'html', 'the article did hide it');
        load(view, doc);
        assertEqual(colour(doc), 'rgb(4, 4, 4)');
        assert(doc.querySelector('html').classList.contains('indent'), 'the real root has the class');
        assertEqual(doc.querySelector('html').getAttribute('data-bg'), 'sepia');
        await shell_.styler.fontsChecked;
        assertEqual(transport.ofType('fonts-missing').map((one) => one.families), [['Nowhere Three']], 'the faces are read by the prototype too');
    }));

test('the door is not open before the page is ready', async () => {
    let release;
    const gate = new Promise((resolve) => (release = resolve));
    const transport = createMemoryTransport();
    const starting = start({
        transport,
        modules: [],
        sheets: ['typography'],
        fetchSheet: async () => (await gate, 'p {}'),
        createView: () => fakeView(),
        log() {},
    });
    await Promise.resolve();
    let refused = false;
    await transport.deliver(open()).catch(() => (refused = true));
    assert(refused, 'a command before ready finds nobody listening');
    release();
    await starting;
    assert(transport.listening);
});

test('the width of a character is measured again when the fonts have come', async () =>
    tidy(async () => {
        const view = fakeView(1200);
        const { transport, shell } = await boot(view);
        await transport.deliver(open());
        const css =
            '@font-face { font-family: "Probe"; src: local("Liberation Mono"), local("DejaVu Sans Mono"), local("Courier New"), local("Cousine"), local("Adwaita Mono"); }' +
            'body { font: 20px "Probe", serif; }';
        await transport.deliver(style(css));
        const doc = await article('<p>' + 'm'.repeat(60) + '</p>');
        load(view, doc);
        const before = shell.styler.charWidth;
        await shell.styler.fontsChecked;
        const face = [...doc.fonts].find((one) => one.family.includes('Probe'));
        if (face?.status !== 'loaded') return; // no such font here: nothing came, and nothing changes
        const probe = doc.createElement('span');
        probe.style.cssText = 'font:20px "Probe", serif;position:absolute;visibility:hidden;white-space:nowrap';
        probe.textContent = 'm'.repeat(60);
        doc.body.append(probe);
        const real = probe.getBoundingClientRect().width / 60;
        probe.remove();
        assert(Math.abs(shell.styler.charWidth - real) < 0.5, `${shell.styler.charWidth} is not ${real} (it was ${before} before the fonts)`);
    }));

test('the paginator is as wide as the renderer says, and not the width that the view itself has', async () =>
    tidy(async () => {
        const view = fakeView(1600);
        const { transport } = await boot(view);
        await transport.deliver(open());
        view.renderer.getBoundingClientRect = () => ({ width: 500 });
        await transport.deliver(style('p {}', { layout: 'two', margin: 24, column_width: 65 }));
        load(view, await article());
        assertEqual(view.renderer.attrs['max-column-count'], '1', 'two columns do not fit in 500');
    }));

test('the width of a character is measured again when the faces have loaded, by the fonts that the styler is given', async () =>
    tidy(async () => {
        const view = fakeView(1200);
        const doc = await article('<p>' + 'm'.repeat(60) + '</p>');
        const face = {
            family: '"Late"',
            status: 'unloaded',
            load: async () => {
                face.status = 'loaded';
                doc.body.style.fontSize = '40px'; // what a face that has come does to the width of a character
            },
        };
        const faces = Object.assign([face], { ready: Promise.resolve() });
        const sent = [];
        const styler = createStyler({ view, root: document.createElement('div'), send: (message) => (sent.push(message), true), sheets: [], fonts: () => faces });
        await view.open();
        styler.opened();
        styler.set({ css: 'body { font: 10px monospace; }', attrs: { ...ATTRS, layout: 'paged' } });
        styler.load(doc);
        const before = styler.charWidth;
        await styler.fontsChecked;
        assert(styler.charWidth > before * 2, `${styler.charWidth} after the face, ${before} before`);
        assertEqual(view.renderer.attrs['max-inline-size'], `${Math.round(styler.charWidth * 65) + 56}px`, 'and the section is laid out again by it');
        assertEqual(sent, [], 'a face that loaded is not missing');
    }));
