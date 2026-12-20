// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The links of the article: a click on somebody else's link is always cancelled,
// an address with a scheme goes to the app and never to the page, a fragment
// scrolls the article, a note mark brings the text of its note, and everything
// else does nothing. The articles are real frames, so that the clicks, the
// selection and the rectangles are the browser's; the page is a stand-in view
// that keeps what it was asked to go to.

import { test, assert, assertEqual } from './support.js';
import { install, noteSpans, NOTE_CHARS } from '../js/links.js';
import { classify } from '../js/href.js';
import { start } from '../js/shell.js';
import { makeBook } from '../js/book.js';
import { byId } from '../js/dom.js';
import { createMemoryTransport } from '../js/transport-memory.js';

const frames = [];

/** An article in a frame of this page, loaded. `opened` counts what asked for a window. */
async function article(html) {
    const iframe = document.createElement('iframe');
    iframe.style.cssText = 'width:480px;height:320px;border:0;display:block';
    const loaded = new Promise((resolve) => iframe.addEventListener('load', resolve, { once: true }));
    iframe.srcdoc = `<!doctype html><meta charset="utf-8"><body>${html}`;
    document.body.append(iframe);
    frames.push(iframe);
    await loaded;
    const opened = [];
    iframe.contentWindow.open = (...args) => {
        opened.push(args);
        return null;
    };
    return { doc: iframe.contentDocument, win: iframe.contentWindow, iframe, opened };
}

/** The links module on a stand-in view, with the document `doc` loaded into it. */
function reader(doc) {
    const view = new EventTarget();
    view.goes = [];
    view.goTo = async (target) => {
        view.goes.push(target);
    };
    const sent = [];
    install({ view, send: (message) => (sent.push(message), true), on() {}, log() {} });
    if (doc) load(view, doc);
    return { view, sent };
}

const load = (view, doc) => view.dispatchEvent(new CustomEvent('load', { detail: { doc, index: 0 } }));

/** A mouse event on `target`; the event comes back, to see whether it was cancelled. */
function press(target, type = 'click', init = {}) {
    const event = new MouseEvent(type, { bubbles: true, cancelable: true, composed: true, button: 0, ...init });
    target.dispatchEvent(event);
    return event;
}

/** A link in `doc` with the address `href` as the text wrote it (tabs and all). */
function link(doc, href, attributes = {}, text = 'a link') {
    const a = doc.createElement('a');
    a.setAttribute('href', href);
    for (const [name, value] of Object.entries(attributes)) a.setAttribute(name, value);
    a.textContent = text;
    doc.body.append(a);
    return a;
}

async function tidy(fn) {
    try {
        await fn();
        assertEqual(globalThis.pwned, undefined, 'nothing of the article ran');
    } finally {
        for (const iframe of frames.splice(0)) iframe.remove();
    }
}

const external = (href) => ({ kind: 'external', href });

// The addresses that the article can write to reach the page or the machine. Each one names a
// place, so each one goes to the app (which decides) and none of them is followed by the page.
const WITH_A_SCHEME = [
    ['https://example.org/a b?q=1#f', 'https://example.org/a%20b?q=1#f'],
    ['HTTP://EXAMPLE.ORG', 'http://example.org/'],
    ['javascript:top.pwned=1', 'javascript:top.pwned=1'],
    ['JavaScript:top.pwned=1', 'javascript:top.pwned=1'],
    ['  javascript:top.pwned=1', 'javascript:top.pwned=1'],
    ['javascript:top.pwned=1   ', 'javascript:top.pwned=1'],
    ['\tjavascript:top.pwned=1', 'javascript:top.pwned=1'],
    ['java\tscript:top.pwned=1', 'javascript:top.pwned=1'],
    ['java\nscript:top.pwned=1', 'javascript:top.pwned=1'],
    ['java\r\nscript:top.pwned=1', 'javascript:top.pwned=1'],
    ['\u0001javascript:top.pwned=1', 'javascript:top.pwned=1'],
    ['data:text/html,<script>top.pwned=1</script>', 'data:text/html,<script>top.pwned=1</script>'],
    ['DATA:text/html;base64,PHNjcmlwdD50b3AucHduZWQ9MTwvc2NyaXB0Pg==', 'data:text/html;base64,PHNjcmlwdD50b3AucHduZWQ9MTwvc2NyaXB0Pg=='],
    ['  data:text/html,x', 'data:text/html,x'],
    ['da\tta:text/html,x', 'data:text/html,x'],
    ['lectern://reader/article/1', 'lectern://reader/article/1'],
    ['LECTERN://reader/index.html', 'lectern://reader/index.html'],
    [' lectern://reader/js/main.js', 'lectern://reader/js/main.js'],
    ['lec\ttern://reader/js/main.js', 'lectern://reader/js/main.js'],
    ['file:///etc/passwd', 'file:///etc/passwd'],
    ['FILE:///etc/passwd', 'file:///etc/passwd'],
    ['\tfile:///etc/passwd', 'file:///etc/passwd'],
    ['about:blank', 'about:blank'],
    ['  ABOUT:blank', 'about:blank'],
    ['about:srcdoc', 'about:srcdoc'],
    ['blob:lectern://reader/6f0c', 'blob:lectern://reader/6f0c'],
    ['vbscript:msgbox(1)', 'vbscript:msgbox(1)'],
    ['view-source:https://example.org/', 'view-source:https://example.org/'],
    ['mailto:someone@example.org', 'mailto:someone@example.org'],
    ['//evil.example/path', 'https://evil.example/path'],
    ['\\\\evil.example/path', 'https://evil.example/path'],
    ['/\\evil.example/path', 'https://evil.example/path'],
    ['\\/evil.example/path', 'https://evil.example/path'],
    ['  //evil.example/path', 'https://evil.example/path'],
];

// What names no place: relative to the shell or to the article, empty, or not an address.
const NAMES_NO_PLACE = [
    '/index.html',
    '/js/main.js',
    '../index.html',
    '../../js/main.js',
    './shell.html',
    'index.html',
    'js/main.js',
    'article/1',
    '?x=1',
    '',
    '   ',
    '\t\n',
    'http://[bad',
    'https://',
    'javascript',
    '\u00a0javascript:top.pwned=1',
    ':top.pwned=1',
    '1javascript:top.pwned=1',
];

test('a link with an address that names a place goes to the app and the page never goes there', async () =>
    tidy(async () => {
        const { doc, win, opened } = await article('');
        const { view, sent } = reader(doc);
        for (const [written, expected] of WITH_A_SCHEME) {
            const a = link(doc, written);
            const event = press(a);
            assert(event.defaultPrevented, `cancelled: ${JSON.stringify(written)}`);
            if (/^(https?|mailto):/.test(expected)) {
                assertEqual(sent.length, 1, `one message: ${JSON.stringify(written)}`);
                assertEqual(sent[0].type, 'link');
                assertEqual(sent[0].target, external(expected), JSON.stringify(written));
            } else {
                // the protocol carries http, https and mailto: of the rest the app hears nothing
                assertEqual(sent, [], `nothing is sent: ${JSON.stringify(written)}`);
            }
            sent.length = 0;
            a.remove();
        }
        assertEqual(view.goes, [], 'the page went nowhere');
        assertEqual(opened, [], 'no window was asked for');
        assertEqual(win.location.href, 'about:srcdoc', 'and the frame stayed');
    }));

test('a note with many small nodes still fits a popover, and one with too many does not', async () =>
    tidy(async () => {
        const { doc } = await article(NOTES(`${'<b></b>'.repeat(3900)}the text`));
        const { sent } = reader(doc);
        press(doc.getElementById('ref1'));
        assertEqual(sent[0].target.kind, 'footnote');
    }));

test('a form, a drop and a drag over the article do not take the page away', async () =>
    tidy(async () => {
        const { doc } = await article('<form id="f" action="https://example.org/post"><input name="q"><button>go</button></form>');
        reader(doc);
        const submit = new Event('submit', { bubbles: true, cancelable: true });
        doc.getElementById('f').dispatchEvent(submit);
        assert(submit.defaultPrevented, 'submit');
        for (const type of ['dragover', 'drop']) {
            const event = new Event(type, { bubbles: true, cancelable: true });
            doc.body.dispatchEvent(event);
            assert(event.defaultPrevented, type);
        }
    }));

test('a link in an SVG with an xlink:href is a link, and one with an href is the same', async () =>
    tidy(async () => {
        const { doc } = await article(
            '<svg width="120" height="40" xmlns:xlink="http://www.w3.org/1999/xlink">' +
                '<a id="x" xlink:href="https://example.org/xlink"><text x="2" y="14">x</text></a>' +
                '<a id="h" href="https://example.org/href"><text x="2" y="34">h</text></a></svg>',
        );
        const { sent } = reader(doc);
        assert(press(doc.getElementById('x').firstElementChild).defaultPrevented);
        assert(press(doc.getElementById('h').firstElementChild).defaultPrevented);
        assertEqual(sent.map((message) => message.target.href), ['https://example.org/xlink', 'https://example.org/href']);
    }));

test('what the article names addEventListener on its document does not keep the page from hearing a click', async () =>
    tidy(async () => {
        const { doc } = await article('<img name="addEventListener"><img name="getElementById">');
        assertEqual(typeof doc.addEventListener, 'object', 'the article did hide it');
        const { sent } = reader(doc);
        press(link(doc, 'https://example.org/still'));
        assertEqual(sent.length, 1);
    }));

test('a link with a scheme and nothing after it is cancelled and not sent', async () =>
    tidy(async () => {
        const { doc } = await article('');
        const { sent } = reader(doc);
        for (const written of ['mailto:', 'MAILTO:', ' mailto: ', 'http:', 'https:']) {
            const a = link(doc, written);
            assert(press(a).defaultPrevented, JSON.stringify(written));
            a.remove();
        }
        assertEqual(sent, []);
    }));

test('a link that names no place does nothing, and is still cancelled', async () =>
    tidy(async () => {
        const { doc, opened } = await article('');
        const { view, sent } = reader(doc);
        for (const written of NAMES_NO_PLACE) {
            const a = link(doc, written);
            assert(press(a).defaultPrevented, `cancelled: ${JSON.stringify(written)}`);
            a.remove();
        }
        assertEqual(sent, []);
        assertEqual(view.goes, []);
        assertEqual(opened, []);
    }));

test('the hostile addresses read the same through the classifier that the context menu will use', () => {
    for (const [written, expected] of WITH_A_SCHEME) assertEqual(classify(written), { kind: 'external', href: expected });
    for (const written of NAMES_NO_PLACE) assertEqual(classify(written), { kind: 'dead' }, JSON.stringify(written));
    assertEqual(classify(' \t#a'), { kind: 'internal', fragment: 'a' });
    assertEqual(classify(undefined), { kind: 'dead' });
    assertEqual(classify({ toString: () => 'javascript:1' }), { kind: 'dead' });
});

test('a click on an external link tells the app where it is, in the viewport of the shell', async () =>
    tidy(async () => {
        const { doc, iframe } = await article('<p>Some text before it.</p>');
        const { sent } = reader(doc);
        const a = link(doc, 'https://example.org/reading-stand', {}, 'the stand');
        press(a);
        const [message] = sent;
        assertEqual(message.target, external('https://example.org/reading-stand'));
        const inside = a.getBoundingClientRect();
        const frame = iframe.getBoundingClientRect();
        assert(message.rect.width > 0 && message.rect.height > 0, 'it has a size');
        assertEqual(Math.round(message.rect.x), Math.round(inside.left + frame.left));
        assertEqual(Math.round(message.rect.y), Math.round(inside.top + frame.top));
    }));

test('the click of the middle button on an external link goes to the app once, and is cancelled', async () =>
    tidy(async () => {
        const { doc, opened } = await article('<h2 id="there">There</h2>');
        const { sent, view } = reader(doc);
        const a = link(doc, 'https://example.org/x');
        const event = press(a, 'auxclick', { button: 1 });
        assert(event.defaultPrevented);
        assertEqual(sent.map((message) => message.target), [external('https://example.org/x')]);
        // the other buttons are cancelled and say nothing
        assert(press(a, 'auxclick', { button: 2 }).defaultPrevented);
        assert(press(a, 'auxclick', { button: 3 }).defaultPrevented);
        assertEqual(sent.length, 1);
        // a middle click on a fragment is not "another window": it does nothing
        const inside = link(doc, '#there');
        assert(press(inside, 'auxclick', { button: 1 }).defaultPrevented);
        assertEqual(sent.length, 1);
        assertEqual(view.goes, []);
        assertEqual(opened, []);
    }));

test('target, download and ping do nothing: the click is cancelled and the address goes to the app', async () =>
    tidy(async () => {
        const { doc, opened } = await article('');
        const { sent, view } = reader(doc);
        const a = link(doc, 'https://example.org/file.pdf', {
            target: '_blank',
            download: 'file.pdf',
            ping: 'https://tracker.example/ping',
            rel: 'opener',
        });
        assert(press(a).defaultPrevented);
        assertEqual(sent.map((message) => message.target), [external('https://example.org/file.pdf')]);
        const top = link(doc, 'https://example.org/top', { target: '_top' });
        assert(press(top).defaultPrevented);
        const blank = link(doc, '#nowhere', { target: '_blank' });
        assert(press(blank).defaultPrevented);
        assertEqual(opened, []);
        assertEqual(view.goes, []);
        const dragged = new DragEvent('dragstart', { bubbles: true, cancelable: true, composed: true });
        a.dispatchEvent(dragged);
        assert(dragged.defaultPrevented, 'a link is not dragged');
        const dropped = new DragEvent('drop', { bubbles: true, cancelable: true, composed: true });
        doc.body.dispatchEvent(dropped);
        assert(dropped.defaultPrevented, 'nothing is dropped on the article');
    }));

test('a link in a form, an image map or an svg is a link too', async () =>
    tidy(async () => {
        const { doc } = await article(
            '<form id="f"><input name="closest"><input name="getAttribute"><input name="parentNode">' +
                '<a id="inform" href="https://example.org/form">in a form</a></form>' +
                '<svg width="80" height="20"><a id="insvg" href="https://example.org/svg"><text x="2" y="14">svg</text></a></svg>' +
                '<img src="data:," usemap="#m" width="50" height="50" name="getElementById">' +
                '<map name="m"><area id="area" shape="rect" coords="0,0,50,50" href="https://example.org/area"></map>' +
                '<a id="nested" href="https://example.org/nested"><b><i id="deep">deep</i></b></a>',
        );
        const { sent } = reader(doc);
        for (const [click, href] of [
            [byId(doc, 'inform'), 'https://example.org/form'],
            [doc.querySelector('#insvg text'), 'https://example.org/svg'],
            [byId(doc, 'area'), 'https://example.org/area'],
            [byId(doc, 'deep'), 'https://example.org/nested'],
        ]) {
            sent.length = 0;
            assert(press(click).defaultPrevented, href);
            assertEqual(sent.map((message) => message.target), [external(href)], href);
        }
    }));

test('a link that is not a link, and a click that is not on one, are left alone', async () =>
    tidy(async () => {
        const { doc } = await article('<p id="p">text</p><a id="bare" name="x">an anchor, not a link</a>');
        const { sent, view } = reader(doc);
        assert(!press(doc.getElementById('p')).defaultPrevented);
        assert(!press(doc.getElementById('bare')).defaultPrevented);
        assertEqual(sent, []);
        assertEqual(view.goes, []);
    }));

test('a fragment of the article scrolls the article, and the app is told', async () =>
    tidy(async () => {
        const { doc } = await article('<h2 id="section-2">Two</h2><h2 id="caf&#xe9;">Caf\u00e9</h2>');
        const { sent, view } = reader(doc);
        assert(press(link(doc, '#section-2')).defaultPrevented);
        assertEqual(view.goes, ['#section-2']);
        assertEqual(sent.map((message) => message.target), [{ kind: 'internal', href: '#section-2' }]);
        press(link(doc, '  \t#caf%C3%A9 '));
        assertEqual(view.goes.at(-1), '#caf%C3%A9');
        press(link(doc, '#'));
        assertEqual(view.goes.at(-1), '#', 'the top');
        assertEqual(sent.length, 3);
    }));

test('a fragment that is not there does nothing, instead of taking the reader to the top', async () =>
    tidy(async () => {
        const { doc } = await article('<h2 id="here">here</h2>');
        const { sent, view } = reader(doc);
        for (const written of ['#missing', '#p[id]', '#here ', '#%E0%A4%A']) {
            assert(press(link(doc, written)).defaultPrevented);
        }
        assertEqual(view.goes, ['#here']);
        assertEqual(sent.length, 1);
    }));

const NOTES = (note) =>
    '<p>Text<a id="ref1" role="doc-noteref" href="#fn1">1</a> goes on.</p>' +
    `<section role="doc-endnotes"><ol><li id="fn1">${note}</li></ol></section>`;

test('a note mark brings the text of its note with the marks of the design and does not scroll', async () =>
    tidy(async () => {
        const { doc } = await article(
            NOTES(
                '<p>See <strong>Ines Carvalho</strong>, <em>In Praise of the Reading Stand</em> (2019), and <code>lectern()</code> in its ' +
                    '<strong><em>appendix</em></strong>: <a href="https://example.org/appendix">the page</a> or <a href="#fn2">another note</a>.' +
                    ' <a role="doc-backlink" href="#ref1">\u21a9</a></p>',
            ),
        );
        const { sent, view } = reader(doc);
        const mark = doc.getElementById('ref1');
        assert(press(mark).defaultPrevented);
        assertEqual(view.goes, [], 'the page stays where it is');
        assertEqual(sent.length, 1);
        const { target, rect } = sent[0];
        assert(rect.width > 0, 'it says where the mark is');
        assertEqual(target.kind, 'footnote');
        assertEqual(target.href, '#fn1');
        assertEqual(target.note, [
            { text: 'See ' },
            { text: 'Ines Carvalho', bold: true },
            { text: ', ' },
            { text: 'In Praise of the Reading Stand', italic: true },
            { text: ' (2019), and ' },
            { text: 'lectern()', code: true },
            { text: ' in its ' },
            { text: 'appendix', bold: true, italic: true },
            { text: ': ' },
            { text: 'the page', href: 'https://example.org/appendix' },
            { text: ' or another note.' },
        ]);
    }));

test('the arrow after a note goes back to its mark', async () =>
    tidy(async () => {
        const { doc } = await article(
            NOTES('Text of the note. <a role="doc-backlink" href="#ref1">\u21a9\ufe0e</a>'),
        );
        const { sent, view } = reader(doc);
        assert(press(doc.querySelector('[role="doc-backlink"]')).defaultPrevented);
        assertEqual(view.goes, ['#ref1']);
        assertEqual(sent.map((message) => message.target), [{ kind: 'internal', href: '#ref1' }]);
    }));

test('a note with more than a popover can hold is reached by scrolling to it', async () =>
    tidy(async () => {
        const heavy = {
            list: '<p>Items:</p><ul><li>one</li><li>two</li></ul>',
            table: '<table><tr><td>cell</td></tr></table>',
            code: '<pre>let x = 1;</pre>',
            picture: 'A picture <img src="data:," alt="x">',
            quote: '<blockquote>quoted</blockquote>',
            long: 'a'.repeat(NOTE_CHARS + 1),
            empty: '<a role="doc-backlink" href="#ref1">\u21a9</a>',
            nodes: `${'<b></b>'.repeat(4100)}text`,
        };
        for (const [name, note] of Object.entries(heavy)) {
            const { doc } = await article(NOTES(note));
            const { sent, view } = reader(doc);
            assert(press(doc.getElementById('ref1')).defaultPrevented, name);
            assertEqual(view.goes, ['#fn1'], name);
            assertEqual(sent.map((message) => message.target), [{ kind: 'internal', href: '#fn1' }], name);
        }
    }));

test('a note of exactly the most that the popover holds still opens', async () =>
    tidy(async () => {
        const { doc } = await article(NOTES('a'.repeat(NOTE_CHARS)));
        const { sent } = reader(doc);
        press(doc.getElementById('ref1'));
        assertEqual(sent[0].target.kind, 'footnote');
        assertEqual(sent[0].target.note[0].text.length, NOTE_CHARS);
    }));

test('a note mark that points at something that is not a note scrolls to it like any fragment', async () =>
    tidy(async () => {
        const { doc } = await article(
            '<p>Text<a id="ref1" role="doc-noteref" href="#target">1</a></p><p id="target">Not in the notes.</p><a id="loose" role="doc-noteref" href="#nothing">2</a>',
        );
        const { sent, view } = reader(doc);
        press(doc.getElementById('ref1'));
        assertEqual(view.goes, ['#target']);
        assertEqual(sent[0].target.kind, 'internal');
        press(doc.getElementById('loose'));
        assertEqual(view.goes, ['#target'], 'a note that is not there is not gone to');
    }));

test('the markup of a note is only ever text: no HTML, no script, no address that is not external', async () =>
    tidy(async () => {
        const { doc } = await article(
            NOTES(
                '&lt;b&gt;not bold&lt;/b&gt; <script>var inert = 1</script><style>p{}</style> <a href="javascript:top.pwned=1">js</a> ' +
                    '<a href="/relative">rel</a> <a href="//evil.example/x">slashes</a> <span onclick="top.pwned=1">span</span>',
            ),
        );
        const { sent } = reader(doc);
        press(doc.getElementById('ref1'));
        assertEqual(sent[0].target.note, [
            { text: '<b>not bold</b> js rel ' },
            { text: 'slashes', href: 'https://evil.example/x' },
            { text: ' span' },
        ]);
    }));

test('a note with a NUL, a lone surrogate or an address that is too long is cut to what the app takes', async () =>
    tidy(async () => {
        const { doc } = await article(NOTES('start end'));
        const note = doc.getElementById('fn1');
        note.textContent = 'a\u0000b\ud800c';
        assertEqual(noteSpans(note), [{ text: 'a\ufffdb\ufffdc' }]);
        const long = `https://example.org/${'x'.repeat(2100)}`;
        note.innerHTML = '';
        note.append(link(doc, long, {}, 'long'));
        assertEqual(noteSpans(note), [{ text: 'long' }], 'a link over the limit is text');
    }));

test('the spaces of a note collapse, a break and a paragraph make a line, and the ends are trimmed', async () =>
    tidy(async () => {
        const { doc } = await article(NOTES('x'));
        const note = doc.getElementById('fn1');
        note.innerHTML = '\n  <p>  First \n  line,<br> second   line </p>\n<p>Next <b> bold </b> word </p> ';
        assertEqual(noteSpans(note), [
            { text: 'First line,\nsecond line\nNext ' },
            { text: 'bold ', bold: true },
            { text: 'word' },
        ]);
        note.innerHTML = '   ';
        assertEqual(noteSpans(note), null);
    }));

test('a note with more than 128 spans, or that nests too deep, is not a popover', async () =>
    tidy(async () => {
        const { doc } = await article(NOTES('x'));
        const note = doc.getElementById('fn1');
        note.innerHTML = Array.from({ length: 130 }, (_, n) => `<b>a</b><i>${n}</i>`).join('');
        assertEqual(noteSpans(note), null);
        note.innerHTML = '<span>'.repeat(40) + 'deep' + '</span>'.repeat(40);
        assertEqual(noteSpans(note), null);
    }));

test('a selection that a drag left is not a click on the link', async () =>
    tidy(async () => {
        const { doc, win } = await article('<p id="p">Select this text</p>');
        const { sent, view } = reader(doc);
        const a = link(doc, 'https://example.org/x', {}, 'the link');
        const range = doc.createRange();
        range.selectNodeContents(doc.getElementById('p'));
        win.getSelection().removeAllRanges();
        win.getSelection().addRange(range);
        assert(press(a, 'click', { detail: 1 }).defaultPrevented, 'cancelled all the same');
        assertEqual(sent, []);
        // Enter on the link (a click with no `detail`) is a click with the text selected somewhere
        assert(press(a, 'click', { detail: 0 }).defaultPrevented);
        assertEqual(sent.length, 1, 'the keyboard follows the link with a selection on');
        sent.length = 0;
        win.getSelection().removeAllRanges();
        press(a, 'click', { detail: 1 });
        assertEqual(sent.length, 1);
        assertEqual(view.goes, []);
    }));

test('an href on an element of MathML is a link too: cancelled and sent, and a div with an href is not one', async () =>
    tidy(async () => {
        const { doc } = await article(
            '<math><mrow id="m" href="https://example.org/math"><mi>x</mi></mrow></math>' +
                '<div id="d" href="https://example.org/div">not a link</div>',
        );
        const { sent } = reader(doc);
        assert(press(doc.getElementById('m').firstElementChild ?? doc.getElementById('m')).defaultPrevented);
        assertEqual(sent.map((message) => message.target), [external('https://example.org/math')]);
        sent.length = 0;
        assertEqual(press(doc.getElementById('d')).defaultPrevented, false);
        assertEqual(sent, []);
    }));

test('Enter on a link that has the focus is a click: the browser makes it, and it is the same door', async () =>
    tidy(async () => {
        const { doc } = await article('');
        const { sent } = reader(doc);
        const a = link(doc, 'https://example.org/by-key');
        a.focus();
        a.click();
        assertEqual(sent.map((message) => message.target), [external('https://example.org/by-key')]);
    }));

test('a document that loads twice has one door, and one that is new has its own', async () =>
    tidy(async () => {
        const first = await article('');
        const { sent, view } = reader(first.doc);
        load(view, first.doc);
        press(link(first.doc, 'https://example.org/once'));
        assertEqual(sent.length, 1);
        const second = await article('');
        load(view, second.doc);
        press(link(second.doc, 'https://example.org/twice'));
        assertEqual(sent.length, 2);
    }));

test('foliate-js is never told of a click on a link, and what it asks for is refused', async () =>
    tidy(async () => {
        const { doc } = await article('');
        const { view } = reader(doc);
        // a listener of the kind foliate-js puts on the document, in the bubble phase
        let reached = 0;
        doc.addEventListener('click', () => (reached += 1));
        press(link(doc, 'https://example.org/x'));
        press(link(doc, '#x'));
        press(link(doc, 'javascript:1'));
        assertEqual(reached, 0);
        const opens = new CustomEvent('external-link', { cancelable: true, detail: { href_: 'https://example.org' } });
        view.dispatchEvent(opens);
        assert(opens.defaultPrevented, 'the window.open of foliate-js is cancelled');
        const goes = new CustomEvent('link', { cancelable: true, detail: { href: '#x' } });
        view.dispatchEvent(goes);
        assert(goes.defaultPrevented);
    }));

test('the module loads by name in the shell, and what it sends is checked by the shell', async () =>
    tidy(async () => {
        const { doc } = await article('');
        const view = new EventTarget();
        view.goTo = async () => {};
        view.open = async () => {};
        view.close = () => {};
        view.init = async () => {};
        const transport = createMemoryTransport();
        const shell = await start({ transport, modules: ['links'], sheets: [], createView: () => view, log() {} });
        assertEqual(shell.installed, ['links']);
        assertEqual(transport.ofType('error'), []);
        await transport.deliver({ v: 1, type: 'open', address: 'lectern://reader/article/1', dir: 'ltr', visit: 1 });
        load(view, doc);
        press(link(doc, 'https://example.org/a'));
        press(link(doc, `https://example.org/${'x'.repeat(2100)}`));
        press(link(doc, 'https://example.org/with\u0000nul'));
        const links = transport.ofType('link');
        assertEqual(links.length, 2, 'the one over the limit was not sent');
        assertEqual(links[0].target, external('https://example.org/a'));
        assertEqual(links[1].target, external('https://example.org/with%00nul'));
        assertEqual(links.map((message) => message.visit), [1, 1], 'and the shell stamped them');
        assertEqual(shell.bridge.dropped, 0);
    }));

test('with the real foliate-js: its handler is not reached, nothing opens, a fragment goes by the book', async () =>
    tidy(async () => {
        await import('../vendor/foliate-js/view.js');
        const view = document.createElement('foliate-view');
        view.style.cssText = 'display:block;width:480px;height:320px';
        document.body.append(view);
        const html =
            '<!doctype html><meta charset="utf-8"><body><p>Before.</p>' +
            '<a id="ext" href="https://example.org/real" target="_blank">external</a> ' +
            '<a id="js" href="javascript:top.pwned=1">js</a> <a id="in" href="#there">inside</a>' +
            '<p style="margin-top:900px" id="there">There.</p>';
        const address = URL.createObjectURL(new Blob([html], { type: 'text/html' }));
        const sent = [];
        install({ view, send: (message) => (sent.push(message), true), on() {}, log() {} });
        const loaded = new Promise((resolve) => view.addEventListener('load', (event) => resolve(event.detail), { once: true }));
        const opened = [];
        const originalOpen = globalThis.open;
        globalThis.open = (...args) => (opened.push(args), null);
        try {
            await view.open(makeBook({ address, dir: 'ltr' }));
            await view.init({ lastLocation: null, showTextStart: false });
            const { doc } = await loaded;
            const innerOpen = doc.defaultView.open;
            doc.defaultView.open = (...args) => (opened.push(args), null);
            assert(press(doc.getElementById('ext')).defaultPrevented);
            assert(press(doc.getElementById('js')).defaultPrevented);
            assertEqual(sent.map((message) => message.target.href), ['https://example.org/real'], 'javascript: is not sent');
            assertEqual(opened, [], 'foliate-js did not call window.open');
            sent.length = 0;
            const moved = new Promise((resolve) => view.history.addEventListener('index-change', resolve, { once: true }));
            assert(press(doc.getElementById('in')).defaultPrevented);
            assertEqual(sent.map((message) => message.target), [{ kind: 'internal', href: '#there' }]);
            await moved;
            assert(view.history.canGoBack, 'the view went to the fragment through its own history');
            doc.defaultView.open = innerOpen;
        } finally {
            globalThis.open = originalOpen;
            // the view stays: foliate-js asks for frames when a section loads and reads its view in
            // them, and a view closed before they come is an error of its own (and the frames of a
            // window that nobody sees may never come)
            URL.revokeObjectURL(address);
        }
    }));
