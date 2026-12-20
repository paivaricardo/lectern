// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The selection: what text it gives, its rectangles in the two modes, the cut at
// the limits of the protocol, what the app is told and what it is not, and the
// context menu. The first half drives the functions with a plain document, the
// second the module with a real foliate-js view.

import { test, assert, assertEqual } from './support.js';
import {
    cleanText, cutText, externalLinkAt, install, joinFormulas, limitLines, mergeLines, readSelection,
    selectionRects, wordAt, MAX_RECTS, MAX_TEXT,
} from '../js/selection.js';
import { encodeMessage } from '../js/protocol.js';
import { article, fakeCtx, longArticle, mount, paragraph, plain, until } from './selection-find-support.js';

const sel = () => document.getSelection();
const range = (a, ao, b, bo) => {
    sel().setBaseAndExtent(a, ao, b, bo);
    return sel().getRangeAt(0);
};
const text = (element) => element.firstChild;

// --- The text ---------------------------------------------------------------

test('a text over the limit is cut at the characters, not at the units, and says so', () => {
    assertEqual(cutText('abc', 3), { text: 'abc', truncated: false });
    assertEqual(cutText('abcd', 3), { text: 'abc', truncated: true });
    // four astral characters are four characters, eight units
    const astral = '\u{1f600}'.repeat(4);
    assertEqual(cutText(astral, 4), { text: astral, truncated: false });
    assertEqual(cutText(astral, 3), { text: '\u{1f600}'.repeat(3), truncated: true });
    // an emoji at the cut is whole or it is not there: never half of a pair
    const edge = cutText('x'.repeat(MAX_TEXT - 1) + '\u{1f600}\u{1f600}');
    assertEqual([edge.text.endsWith('x\u{1f600}'), edge.truncated], [true, true]);
    assert(!/[\ud800-\udbff]$/.test(edge.text) && !/^[\udc00-\udfff]/.test(edge.text), 'no lone surrogate');
    const big = cutText('x'.repeat(MAX_TEXT + 1));
    assertEqual([big.text.length, big.truncated], [MAX_TEXT, true]);
    assertEqual(cutText('x'.repeat(MAX_TEXT)).truncated, false);
});

test('the text has no NUL, no control character, no lone surrogate, and new lines are \\n', () => {
    assertEqual(cleanText('a\u0000b\u0007c\r\nd\re\u00a0f'), 'abc\nd\ne f');
    assertEqual(cleanText('x\ud800y\udc00z'), 'xyz');
    assertEqual(cleanText('keep\ttab \u{1f600}'), 'keep\ttab \u{1f600}');
});

test('a selection across two paragraphs gives both, with a blank line between', () => {
    const box = plain('<p id="a">The first paragraph.</p><p id="b">The second paragraph.</p>');
    try {
        range(text(box.querySelector('#a')), 4, text(box.querySelector('#b')), 10);
        const read = readSelection(document);
        assertEqual(read.text, 'first paragraph.\n\nThe second');
        assertEqual(read.truncated, false);
    } finally {
        box.remove();
    }
});

test('a selection across a note keeps the mark of the note and the text of the note', () => {
    const box = plain(
        '<p id="a">A claim<sup><a href="#n1">1</a></sup> in the text.</p>' +
            '<aside id="n1"><p>1. The note says more.</p></aside>',
    );
    try {
        range(text(box.querySelector('#a')), 2, text(box.querySelector('aside p')), 8);
        assertEqual(readSelection(document).text, 'claim1 in the text.\n\n1. The n');
    } finally {
        box.remove();
    }
});

test('code keeps its lines and its indentation', () => {
    const box = plain('<pre id="c" style="font:14px/18px monospace"><code>fn main() {\n    let x = 1;\n}</code></pre>');
    try {
        const pre = box.querySelector('pre');
        range(pre, 0, pre, 1);
        assertEqual(readSelection(document).text, 'fn main() {\n    let x = 1;\n}');
    } finally {
        box.remove();
    }
});

test('a formula in a sentence stays in the sentence, its tokens apart', () => {
    const box = plain(
        '<p id="a">Take <math><mi>x</mi><mo>=</mo><mfrac><mn>1</mn><mn>2</mn></mfrac></math> and stop.</p>',
    );
    try {
        const p = box.querySelector('p');
        range(text(p), 2, p.lastChild, 6);
        assertEqual(readSelection(document).text, 'ke x = 1 2 and s');
    } finally {
        box.remove();
    }
});

test('a formula of its own is a line of its own', () => {
    const box = plain(
        '<p id="a">So:</p><p id="m"><math display="block"><mi>E</mi><mo>=</mo><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup></math></p><p id="z">Done.</p>',
    );
    try {
        range(text(box.querySelector('#a')), 0, text(box.querySelector('#z')), 5);
        const out = readSelection(document).text;
        assert(out.startsWith('So:'), out);
        assert(out.includes('E = m c 2'), out);
        assert(out.endsWith('Done.'), out);
    } finally {
        box.remove();
    }
});

test('a formula is found by where it is: one equal to a line of the code before it', () => {
    const box = plain('<pre id="c">a\nb\nc</pre><p>Then <math><mi>b</mi></math> is it.</p>');
    try {
        range(text(box.querySelector('pre')), 0, box.querySelector('p').lastChild, 6);
        const out = readSelection(document).text;
        assert(out.startsWith('a\nb\nc\n'), JSON.stringify(out));
        assert(out.includes('Then b is it'), JSON.stringify(out));
    } finally {
        box.remove();
    }
});

test('a formula of one symbol, and one equal to the word before it, stay in their sentence', () => {
    const box = plain('<p id="a">The x <math><mi>x</mi></math> and the n <math><mi>n</mi></math> end</p>');
    try {
        const p = box.querySelector('p');
        range(text(p), 0, p.lastChild, 4);
        assertEqual(readSelection(document).text, 'The x x and the n n end');
    } finally {
        box.remove();
    }
});

test('two formulas in a line, and a formula at the start of a paragraph', () => {
    const box = plain('<p id="a">Let <math><mi>x</mi></math> and <math><mi>y</mi><mo>+</mo><mn>1</mn></math> be.</p><p id="b"><math><mi>z</mi></math> is last.</p>');
    try {
        range(text(box.querySelector('#a')), 0, box.querySelector('#b').lastChild, 9);
        const out = readSelection(document).text;
        assert(out.startsWith('Let x and y + 1 be.'), JSON.stringify(out));
        assert(out.includes('\n\n'), 'the paragraphs are still two');
        assert(out.endsWith('z is last.'), JSON.stringify(out));
    } finally {
        box.remove();
    }
});

test('joinFormulas leaves a text alone when it cannot find the formula in it', () => {
    const box = plain('<p>Take <math><mi>x</mi><mo>+</mo><mi>y</mi></math>.</p>');
    try {
        const p = box.querySelector('p');
        const r = range(text(p), 0, p.lastChild, 1);
        assertEqual(joinFormulas('nothing like it', r), 'nothing like it');
    } finally {
        box.remove();
    }
});

// --- A formula is the words it reads as, where it stands --------------------

// WebKit gives one `\n` both for a formula and for a change of block, so the text
// of a selection with a formula is proved against the text of the same page with
// the words that the formula reads as: a formula `x = 1/2` and the words `x = 1 2`
// must give the same text in an item of a list, in a cell, beside a `<br>`...
const FORMULAS = {
    x: ['<math><mi>x</mi></math>', 'x'],
    sum: ['<math><mi>x</mi><mo>=</mo><mfrac><mn>1</mn><mn>2</mn></mfrac></math>', 'x = 1 2'],
    block: ['<math display="block"><mi>x</mi><mo>=</mo><mn>1</mn></math>', 'x = 1'],
};

// Where a formula stands: the page, with `f` for the formula (or its words), and the
// text that it must give for the formula `x` (or what it is when the formula is a block).
const PLACES = {
    'an item of a list': [(f) => `<ul><li>one</li><li>${f}</li><li>two</li></ul>`, 'one\nx\ntwo'],
    'an item that has a list': [(f) => `<ul><li>a<ul><li>${f}</li></ul></li><li>c</li></ul>`, 'a\nx\nc'],
    'after a line break': [(f) => `<p>one<br>${f} two</p>`, 'one\nx two'],
    'a term': [(f) => `<dl><dt>${f}</dt><dd>def</dd></dl>`, 'x\ndef'],
    'the cells of a table': [(f) => `<table><tr><td>a</td><td>${f}</td></tr><tr><td>${f}</td><td>d</td></tr></table>`, 'a\tx\nx\td'],
    'a div': [(f) => `<div>one</div><div>${f}</div><div>two</div>`, 'one\nx\ntwo'],
    'a quote': [(f) => `<blockquote>one</blockquote><blockquote>${f}</blockquote><blockquote>two</blockquote>`, 'one\nx\ntwo'],
    'a quote of paragraphs': [(f) => `<blockquote><p>one</p><p>${f}</p></blockquote>`, 'one\n\nx'],
    'a heading': [(f) => `<h2>Title ${f}</h2><p>two</p>`, 'Title x\n\ntwo'],
    'a paragraph of its own': [(f) => `<p>one</p><p>${f}</p><p>two</p>`, 'one\n\nx\n\ntwo'],
    'paragraphs with no margin': [(f) => `<p style="margin:0">one</p><p style="margin:0">${f}</p><p style="margin:0">two</p>`, 'one\nx\ntwo'],
    'the middle of a sentence': [(f) => `<p>Take ${f} and stop.</p>`, 'Take x and stop.'],
    'the start and the end of a paragraph': [(f) => `<p>${f} is first</p><p>last is ${f}</p>`, 'x is first\n\nlast is x'],
    'glued to the letters': [(f) => `<p>H${f}O</p>`, 'HxO'],
    'two in a line': [(f) => `<p>Let ${f} and ${f} be.</p>`, 'Let x and x be.'],
    'three in a line': [(f) => `<p>${f}, ${f} and ${f}.</p>`, 'x, x and x.'],
    'two with a space between': [(f) => `<p>${f} ${f}</p>`, 'x x'],
    'two with nothing between': [(f) => `<p>${f}${f}</p>`, 'xx'],
    'one equal to the word before it': [(f) => `<p>The x ${f} and the n ${f} end</p>`, 'The x x and the n x end'],
    'after a block of code': [(f) => `<pre>a\nx\nc</pre><p>Then ${f} is it.</p>`, 'a\nx\nc\nThen x is it.'],
    'before a block of code': [(f) => `<p>See ${f}:</p><pre>a\nx</pre>`, null],
    'between two blocks of code': [(f) => `<pre>a\nx</pre><p>${f}</p><pre>x\nc</pre>`, null],
    'a note': [(f) => `<p>A claim<sup><a href="#n1">1</a></sup> has ${f}.</p><aside id="n1"><p>1. See ${f}.</p></aside>`, null],
};

// The text of everything in a page, as the app gets it.
const textOfPage = (html) => {
    const box = plain(html);
    try {
        sel().selectAllChildren(box);
        return readSelection(document)?.text;
    } finally {
        box.remove();
    }
};

for (const [place, [page, expected]] of Object.entries(PLACES)) {
    test(`a formula in ${place} is where its words would be`, () => {
        for (const [name, [math, words]] of Object.entries(FORMULAS)) {
            if (name === 'block') continue;
            const wanted = textOfPage(page(words));
            assertEqual(textOfPage(page(math)), wanted, `the formula "${words}"`);
            if (name === 'x' && expected !== null) assertEqual(wanted, expected, 'the words');
        }
    });
}

test('a formula that is a block is a block of its own, as its words would be', () => {
    const [math, words] = FORMULAS.block;
    const page = (f) => `<p>So:</p><p>${f}</p><p>Done.</p>`;
    assertEqual(textOfPage(page(math)), textOfPage(page(words)));
    assertEqual(textOfPage(page(math)), 'So:\n\nx = 1\n\nDone.');
    // and a formula that is a block, inside the line of a paragraph, is a line of its own
    const lone = (f) => `<p>one ${f} two</p>`;
    assert(textOfPage(lone(math)).includes('\n'), JSON.stringify(textOfPage(lone(math))));
});

test('a selection that begins or ends inside a formula has no line of the formula at its edge', () => {
    const box = plain('<p>Take <math><mi>x</mi><mo>=</mo><mn>12</mn></math> and stop.</p>');
    try {
        const p = box.querySelector('p');
        const math = p.querySelector('math');
        const [, mo, mn] = [...math.querySelectorAll('mi, mo, mn')].map((e) => e.firstChild);
        // from inside the formula to the text after it
        range(mo, 0, p.lastChild, 6);
        assertEqual(readSelection(document).text, '= 12 and s');
        // from the text before to inside it
        range(text(p), 2, mn, 1);
        assertEqual(readSelection(document).text, 'ke x = 1');
        // inside it only
        range(mo, 0, mn, 2);
        assertEqual(readSelection(document).text, '= 12');
        // and inside one token
        range(mn, 1, mn, 2);
        assertEqual(readSelection(document).text, '2');
        // the whole formula, from the element that holds it
        range(p, 1, p, 2);
        assertEqual(readSelection(document).text, 'x = 12');
    } finally {
        box.remove();
    }
});

test('a text with no formula in it is the text of WebKit, untouched', () => {
    const pages = [
        ...Object.values(PLACES).map(([page]) => page(FORMULAS.sum[1])),
        '<p id="a">The first paragraph.</p><p id="b">The second paragraph.</p>',
        '<pre>fn main() {\n    let x = 1;\n}</pre>',
        '<p>one   two\n three</p><p hidden>hidden</p><p>four<br>five</p>',
        '<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>',
    ];
    for (const html of pages) {
        const box = plain(html);
        try {
            sel().selectAllChildren(box);
            const own = sel().toString();
            assertEqual(joinFormulas(own, sel().getRangeAt(0)), own, html);
            assertEqual(readSelection(document)?.text, cleanText(own), html);
        } finally {
            box.remove();
        }
    }
});

test('an article of 160,000 characters with formulas in it: the text of the same one with words, with the time in the log', () => {
    const page = (f) => Array.from({ length: 330 }, (_, i) =>
        `<p>${paragraph(i + 1)}${i % 10 === 0 ? ` Then ${f} holds.` : ''}</p>`).join('');
    const [math, words] = FORMULAS.sum;
    // (one page at a time: what follows the selection changes the end of its text)
    const twin = plain(page(words));
    let wanted;
    let t4;
    let t5;
    try {
        sel().selectAllChildren(twin);
        wanted = cleanText(sel().toString());
        t4 = performance.now();
        readSelection(document);
        t5 = performance.now();
    } finally {
        twin.remove();
    }
    const box = plain(page(math));
    try {
        assert(box.textContent.length > 150000, `${box.textContent.length} characters`);
        sel().selectAllChildren(box);
        const t0 = performance.now();
        const own = sel().toString();
        const t1 = performance.now();
        const joined = cleanText(joinFormulas(own, sel().getRangeAt(0)));
        const t2 = performance.now();
        const told = readSelection(document);
        const t3 = performance.now();
        // (a long text: where the two part is what the failure says)
        let at = 0;
        while (at < wanted.length && joined[at] === wanted[at]) at++;
        assert(joined === wanted, `the texts part at ${at}: ${JSON.stringify(joined.slice(at - 30, at + 30))} and ${JSON.stringify(wanted.slice(at - 30, at + 30))}`);
        assert(told.text === cutText(wanted).text, 'the text that is told is the first 50,000 characters');
        console.log(`selecting ${box.textContent.length} characters with 33 formulas: the text of WebKit ${Math.round(t1 - t0)} ms, ` +
            `the formulas ${Math.round(t2 - t1)} ms, the whole report (text, formulas, rectangles) ${Math.round(t3 - t2)} ms; ` +
            `the same with no formula: ${Math.round(t5 - t4)} ms`);
    } finally {
        box.remove();
    }
});

test('a selection of white space only is no selection', () => {
    const box = plain('<p id="a">one</p><p id="b">two</p>');
    try {
        range(box.querySelector('#a'), 1, box.querySelector('#b'), 0);
        assertEqual(readSelection(document), null);
        sel().removeAllRanges();
        assertEqual(readSelection(document), null);
    } finally {
        box.remove();
    }
});

// --- The rectangles ---------------------------------------------------------

test('there is one rectangle for each line, none for the boxes of the blocks', () => {
    const box = plain(
        '<p id="a" style="margin:0 0 10px">' + 'word '.repeat(60) + '</p><p id="b" style="margin:0">' + 'more '.repeat(20) + '</p>',
    );
    try {
        const a = box.querySelector('#a');
        const b = box.querySelector('#b');
        const r = range(text(a), 0, text(b), text(b).length);
        const rects = selectionRects(r);
        const lines = Math.round(a.getBoundingClientRect().height / 20) + Math.round(b.getBoundingClientRect().height / 20);
        assertEqual(rects.length, lines);
        // every rectangle is inside the box of its own paragraph, and one line high
        for (const rect of rects) assert(rect.height > 15 && rect.height < 26, JSON.stringify(rect));
        const first = rects[0];
        const boxA = a.getBoundingClientRect();
        assert(Math.abs(first.x - boxA.left) < 1 && Math.abs(first.y - boxA.top) < 6, JSON.stringify([first, boxA]));
    } finally {
        box.remove();
    }
});

test('inline elements in a line make one rectangle, not one for each', () => {
    const box = plain('<p id="a">one <b>two</b> <i>three</i> <code>four</code> five</p>');
    try {
        const p = box.querySelector('p');
        const r = range(text(p), 0, p.lastChild, 5);
        const rects = selectionRects(r);
        assertEqual(rects.length, 1);
        const line = p.getBoundingClientRect();
        assert(rects[0].width > 100 && rects[0].width <= line.width + 1, JSON.stringify(rects));
    } finally {
        box.remove();
    }
});

test('the origin moves every rectangle by the corner of the frame', () => {
    const box = plain('<p id="a">a short line</p>');
    try {
        const p = box.querySelector('p');
        const r = range(text(p), 0, text(p), 7);
        const at0 = selectionRects(r)[0];
        const at = selectionRects(r, { origin: { x: 100, y: 50 } })[0];
        assertEqual([at.x - at0.x, at.y - at0.y, at.width, at.height], [100, 50, at0.width, at0.height]);
    } finally {
        box.remove();
    }
});

test('two columns stay two rectangles on a line, and the lines of both are there', () => {
    const box = plain(
        '<div id="cols" style="column-count:2;column-gap:60px;width:600px">' +
            Array.from({ length: 8 }, (_, i) => `<p style="margin:0 0 20px">Paragraph ${i} ${'text '.repeat(30)}</p>`).join('') +
            '</div>',
        'width:600px',
    );
    try {
        const cols = box.querySelector('#cols');
        const ps = cols.querySelectorAll('p');
        const r = range(text(ps[0]), 0, text(ps[7]), 10);
        const rects = selectionRects(r);
        const xs = [...new Set(rects.map((x) => Math.round(x.x)))].sort((a, b) => a - b);
        assertEqual(xs.length, 2, JSON.stringify(xs));
        // the gap between the columns is not bridged
        for (const rect of rects) assert(rect.width < 300, JSON.stringify(rect));
        // some line of the right column is at the same height as one of the left
        const left = rects.filter((x) => Math.round(x.x) === xs[0]);
        const right = rects.filter((x) => Math.round(x.x) === xs[1]);
        assert(left.some((l) => right.some((rr) => Math.abs(l.y - rr.y) < 2)));
    } finally {
        box.remove();
    }
});

test('a selection of many lines keeps the first ones and the last ones, 64 in all', () => {
    const lines = Array.from({ length: 200 }, (_, i) => ({ left: 0, right: 100, top: i * 20, bottom: i * 20 + 18 }));
    const kept = limitLines(lines);
    assertEqual(kept.length, MAX_RECTS);
    assertEqual(kept.slice(0, 32), lines.slice(0, 32));
    assertEqual(kept.slice(32), lines.slice(200 - 32));
    assertEqual(limitLines(lines.slice(0, 64)).length, 64);
});

test('only the lines in view are told, cut to the view, and 64 at most', () => {
    const lines = Array.from({ length: 200 }, (_, i) => ({ left: 0, right: 100, top: i * 20, bottom: i * 20 + 18 }));
    const view = { left: 10, top: 1000, right: 60, bottom: 1400 };
    const kept = limitLines(lines, 64, view);
    assertEqual(kept.length, 20);
    assert(kept.every((l) => l.bottom > 1000 && l.top < 1400 && l.left === 10 && l.right === 60));
    // a line that begins above the view is cut where the view begins
    assertEqual(limitLines([{ left: 0, right: 5000, top: 990, bottom: 1010 }], 64, view), [{ left: 10, right: 60, top: 1000, bottom: 1010 }]);
    // none in view: none
    assertEqual(limitLines(lines, 64, { left: 0, top: 9000, right: 50, bottom: 9100 }), []);
    // and when even those are too many, the first and the last of them
    const wide = limitLines(lines, 64, { left: 0, top: 0, right: 500, bottom: 5000 });
    assertEqual(wide.length, 64);
    assertEqual(wide.slice(0, 32).map((l) => l.top), lines.slice(0, 32).map((l) => l.top));
});

test('a real selection of 100 lines is told in 64 rectangles', () => {
    const box = plain('<p id="a">' + 'line of text '.repeat(1000) + '</p>');
    try {
        const p = box.querySelector('p');
        const r = range(text(p), 0, text(p), text(p).length);
        const rects = selectionRects(r);
        assertEqual(rects.length, MAX_RECTS);
        assert(rects[0].y < rects[63].y);
    } finally {
        box.remove();
    }
});

test('boxes of one line merge, boxes of two lines and of two columns do not', () => {
    const b = (left, right, top) => ({ left, right, top, bottom: top + 20 });
    assertEqual(mergeLines([b(0, 50, 0), b(52, 100, 0)]).length, 1);
    assertEqual(mergeLines([b(0, 50, 0), b(0, 50, 20)]).length, 2);
    assertEqual(mergeLines([b(0, 50, 0), b(120, 170, 0)]).length, 2);
    assertEqual(mergeLines([b(0, 50, 0), b(40, 100, 2)]).length, 1);
});

// --- The context menu -------------------------------------------------------

test('only an address of http, https or mailto is an external link', () => {
    const box = plain(
        '<a id="1" href="https://example.org/a?b=c">x</a><a id="2" href="mailto:a@b.c">x</a>' +
            '<a id="3" href="#note">x</a><a id="4" href="javascript:alert(1)">x</a><a id="5" href="chapter.html">x</a>' +
            '<a id="6" href=" data:text/html,hi">x</a><a id="7"><b>no href</b></a><a id="8" href="http://e.org/' + 'a'.repeat(2100) + '">x</a>',
    );
    try {
        const at = (n) => externalLinkAt(box.querySelector(`[id="${n}"]`));
        assertEqual(at(1), 'https://example.org/a?b=c');
        assertEqual(at(2), 'mailto:a@b.c');
        for (const n of [3, 4, 5, 6, 7, 8]) assertEqual(at(n), null, `link ${n}`);
        // what the browser reads out of an address is what the app is told: no C1 control
        // character (the protocol refuses it), and `//host` has its scheme
        box.insertAdjacentHTML('beforeend', '<a id="9" href="https://example.org/a\u0085b">x</a><a id="10" href="//example.org/x">x</a>');
        assertEqual(at(9), 'https://example.org/a%C2%85b');
        assertEqual(at(10), 'https://example.org/x');
        // the text inside a link is a node of the link
        assertEqual(externalLinkAt(text(box.querySelector('[id="1"]'))), 'https://example.org/a?b=c');
        assertEqual(externalLinkAt(null), null);
        // the protocol takes http, https and mailto: any other address is left out
        box.insertAdjacentHTML('beforeend', '<a id="11" href="ftp://example.org/x">x</a><a id="12" href="tel:+5511">x</a><a id="13" href="file:///etc/passwd">x</a><a id="14" href="HTTPS://EXAMPLE.org">x</a>');
        for (const n of [11, 12, 13]) assertEqual(at(n), null, `link ${n}`);
        assertEqual(at(14), 'https://example.org/');
    } finally {
        box.remove();
    }
});

const wordRange = (element, word) => {
    const node = element.firstChild;
    const at = node.data.indexOf(word);
    const r = document.createRange();
    r.setStart(node, at);
    r.setEnd(node, at + word.length);
    return r;
};

test('the word under the point is the word, and none where there is no text', () => {
    const box = plain('<p id="a" style="margin:0">A lectern holds a book</p><p style="margin:0 0 40px">x</p>');
    try {
        const r = wordRange(box.querySelector('#a'), 'lectern').getBoundingClientRect();
        assertEqual(wordAt(document, r.left + r.width / 2, r.top + r.height / 2), 'lectern');
        assertEqual(wordAt(document, r.left + 1, r.top + 5), 'lectern');
        assertEqual(wordAt(document, r.right - 1, r.top + 5), 'lectern');
        // beyond the end of the line, where the caret would snap to the last word
        assertEqual(wordAt(document, r.left + 5, r.bottom + 300), null);
        assertEqual(wordAt(document, r.right + 250, r.top + 5), null);
    } finally {
        box.remove();
    }
});

test('a word of more than 128 characters is not a word', () => {
    // small type, so that 200 letters are on the screen of 800 pixels
    const box = plain('<p id="a" style="margin:0;word-break:keep-all">ab ' + 'x'.repeat(200) + '</p>', 'font-size:4px;width:700px');
    try {
        const p = box.querySelector('#a');
        const short = wordRange(p, 'ab').getBoundingClientRect();
        assertEqual(wordAt(document, short.left + 1, short.top + short.height / 2), 'ab', 'a short word is found there');
        const long = wordRange(p, 'x'.repeat(200)).getBoundingClientRect();
        assertEqual(wordAt(document, long.left + 10, long.top + long.height / 2), null);
    } finally {
        box.remove();
    }
});

// --- The module, in a real view ---------------------------------------------

const SECTION = article(
    '<p id="a">' + 'First paragraph with <a id="l" href="https://example.org/x">a link</a> in it. ' + 'filler '.repeat(40) + '</p>' +
        '<p id="b">' + 'Second paragraph. ' + 'filler '.repeat(40) + '</p>' +
        '<p id="c">' + 'Third paragraph, with the word lectern in it. ' + 'filler '.repeat(40) + '</p>',
);

async function opened(html = SECTION, options = {}) {
    const m = await mount(html, options);
    const ctx = fakeCtx(m.view);
    const api = install(ctx);
    // the module hears the document that is already there through the view's own list
    return { ...m, ctx, api, $: (id) => m.doc.getElementById(id) };
}

// Waits for the delay of the module to run (the timer, with nothing to call it).
const settle = async (m) => {
    const before = m.api.ticks();
    await until(() => m.api.ticks() > before, 'the delay to run');
};

const key = (target, type, name) => target.dispatchEvent(new KeyboardEvent(type, { key: name, bubbles: true }));
const pointer = (target, type) => target.dispatchEvent(new Event(type, { bubbles: true }));

const origin = (m) => {
    const box = m.frame.getBoundingClientRect();
    return { x: box.left, y: box.top };
};

test('the module handles clear-selection and no other command', async () => {
    const m = await opened();
    try {
        assert(m.ctx.handles('clear-selection'));
        assertEqual(m.ctx.handles('find'), false);
    } finally {
        m.close();
    }
});

test('a selection across two paragraphs is told with its text and its lines', async () => {
    const m = await opened();
    try {
        const a = m.$('a');
        const b = m.$('b');
        m.doc.getSelection().setBaseAndExtent(a.lastChild, 4, b.firstChild, 9);
        await settle(m);
        const [told] = m.ctx.of('selection');
        assertEqual(told.collapsed, false);
        assert(told.text.startsWith(a.lastChild.data.slice(4, 24)), told.text);
        assert(told.text.endsWith('Second pa'), told.text);
        assert(told.text.includes('\n\n'), 'two paragraphs');
        // the rectangles are in the coordinates of the shell: the frame's corner is added
        const box = origin(m);
        const own = selectionRects(m.doc.getSelection().getRangeAt(0), { origin: box });
        assertEqual(told.rects, own);
        assert(told.rects.length >= 4);
        assert(told.rects.every((r) => r.y >= box.y));
        assertEqual('truncated' in told, false);
    } finally {
        m.close();
    }
});

test('the same selection is not told twice, a different one is', async () => {
    const m = await opened();
    try {
        const a = m.$('a');
        m.doc.getSelection().setBaseAndExtent(a.lastChild, 1, a.lastChild, 8);
        await settle(m);
        // the same selection again, in the page's own words: it is not new
        m.doc.dispatchEvent(new Event('selectionchange'));
        await settle(m);
        assertEqual(m.ctx.of('selection').length, 1);
        m.doc.getSelection().setBaseAndExtent(a.lastChild, 1, a.lastChild, 12);
        await settle(m);
        assertEqual(m.ctx.of('selection').length, 2);
    } finally {
        m.close();
    }
});

test('a click that collapses the selection tells it gone, once', async () => {
    const m = await opened();
    try {
        const a = m.$('a');
        m.doc.getSelection().setBaseAndExtent(a.lastChild, 1, a.lastChild, 8);
        await settle(m);
        m.doc.getSelection().collapse(a.lastChild, 3);
        await settle(m);
        m.doc.dispatchEvent(new Event('selectionchange'));
        await settle(m);
        const told = m.ctx.of('selection');
        assertEqual(told.length, 2);
        assertEqual(told[1], { type: 'selection', text: '', rects: [], collapsed: true });
    } finally {
        m.close();
    }
});

test('nothing is told while there was no selection and there is none', async () => {
    const m = await opened();
    try {
        m.doc.getSelection().collapse(m.$('a').lastChild, 3);
        await settle(m);
        assertEqual(m.ctx.of('selection').length, 0);
    } finally {
        m.close();
    }
});

test('the app can clear the selection, and is told that it is gone', async () => {
    const m = await opened();
    try {
        const a = m.$('a');
        m.doc.getSelection().setBaseAndExtent(a.lastChild, 1, a.lastChild, 8);
        await settle(m);
        m.ctx.command({ type: 'clear-selection' });
        await settle(m);
        assertEqual(m.doc.getSelection().rangeCount, 0);
        assertEqual(m.ctx.of('selection').map((x) => x.collapsed), [false, true]);
        // and a clear with nothing selected tells nothing, and is not an error
        m.ctx.command({ type: 'clear-selection' });
        assertEqual(m.ctx.sent.map((x) => x.type), ['selection', 'selection']);
    } finally {
        m.close();
    }
});

test('a selection that a script makes is not told', async () => {
    const m = await opened();
    try {
        // `select: true` is what foliate-js does to show a place: the paginator selects it
        const range = m.doc.createRange();
        range.selectNodeContents(m.$('c'));
        const relocated = new Promise((resolve) => m.renderer.addEventListener('relocate', resolve, { once: true }));
        m.renderer.scrollToAnchor(range, true);
        await relocated;
        await settle(m);
        assertEqual(m.doc.getSelection().isCollapsed, false, 'the paginator selected it');
        assertEqual(m.ctx.of('selection').length, 0);
        // the person's own selection after it is told as usual
        m.doc.getSelection().setBaseAndExtent(m.$('b').firstChild, 0, m.$('b').firstChild, 6);
        await settle(m);
        assertEqual(m.ctx.of('selection').map((x) => x.text), ['Second']);
    } finally {
        m.close();
    }
});

test('when a script takes the selection away, the one the person made is told gone', async () => {
    const m = await opened();
    try {
        const b = m.$('b');
        m.doc.getSelection().setBaseAndExtent(b.firstChild, 0, b.firstChild, 6);
        await settle(m);
        assertEqual(m.ctx.of('selection').length, 1);
        // going to an anchor puts the caret there: the selection of the person is gone
        const relocated = new Promise((resolve) => m.renderer.addEventListener('relocate', resolve, { once: true }));
        m.renderer.scrollToAnchor(m.$('c'), false);
        await relocated;
        await settle(m);
        assertEqual(m.ctx.of('selection').map((x) => x.collapsed), [false, true]);
    } finally {
        m.close();
    }
});

test('a selection longer than the limit is cut and says so', async () => {
    const big = article('<p id="a">' + 'abcdefghij '.repeat(6000) + '</p>');
    const m = await opened(big);
    try {
        const a = m.$('a');
        m.doc.getSelection().setBaseAndExtent(a.firstChild, 0, a.firstChild, a.firstChild.length);
        await settle(m);
        const [told] = m.ctx.of('selection');
        assertEqual(told.text.length, MAX_TEXT);
        assertEqual(told.truncated, true);
        assert(told.rects.length <= MAX_RECTS && told.rects.length > 0);
    } finally {
        m.close();
    }
});

test('the selection goes across the pages, and the rectangles are the lines in view', async () => {
    const m = await opened(longArticle(30), { flow: 'paginated', columns: 1, height: 500 });
    try {
        const first = m.$('p1');
        const last = m.$('p20');
        m.doc.getSelection().setBaseAndExtent(first.firstChild, 3, last.firstChild, 30);
        await settle(m);
        const [told] = m.ctx.of('selection');
        assert(told.text.startsWith('agraph 1.'), told.text.slice(0, 20));
        assert(told.text.endsWith(last.firstChild.data.slice(0, 30)), told.text.slice(-40));
        // far more than 64 lines are selected, and the ones in view are what the app is told
        const area = m.renderer.getBoundingClientRect();
        assert(told.rects.length > 5 && told.rects.length <= MAX_RECTS, `${told.rects.length}`);
        assert(told.rects.every((r) => r.y + r.height > area.top && r.y < area.bottom), 'every line is in view');
    } finally {
        m.close();
    }
});

test('a selection across the two columns of a page is told in two columns of rectangles', async () => {
    const m = await opened(longArticle(30), { flow: 'paginated', columns: 2, width: 1100, height: 500 });
    try {
        const first = m.$('p1');
        const next = m.$('p8');
        m.doc.getSelection().setBaseAndExtent(first.firstChild, 0, next.firstChild, 30);
        await settle(m);
        const [told] = m.ctx.of('selection');
        const xs = new Set(told.rects.map((r) => Math.round(r.x / 50)));
        assert(xs.size >= 2, `columns: ${JSON.stringify(told.rects.slice(0, 3))}`);
        assert(told.rects.every((r) => r.width < 600), 'no rectangle bridges the gap');
    } finally {
        m.close();
    }
});

test('the selection survives a turn of the page, and the app hears where it went', async () => {
    const m = await opened(longArticle(30), { flow: 'paginated', columns: 1, height: 500 });
    try {
        pick(m, 'p1', 3, 40);
        // where the lines are before the turn (the delay has not run: it is the page's own reading)
        const before = selectionRects(m.doc.getSelection().getRangeAt(0), { origin: origin(m) });
        const text = m.doc.getSelection().toString();
        const turned = new Promise((resolve) => m.renderer.addEventListener('relocate', resolve, { once: true }));
        await m.renderer.next();
        await turned;
        const after = await m.ctx.next('selection');
        assertEqual(m.doc.getSelection().toString(), text, 'the text is still selected');
        assertEqual(after.text, text);
        assertEqual(after.collapsed, false);
        assert(after.rects[0].x !== before[0].x, 'the rectangle moved with the page');
    } finally {
        m.close();
    }
});

test('the selection survives a change of layout: the text is the same, the rectangles are new', async () => {
    const m = await opened(longArticle(30), { flow: 'paginated', columns: 1, width: 900, height: 500 });
    try {
        const p = m.$('p1');
        m.doc.getSelection().setBaseAndExtent(p.firstChild, 3, p.firstChild, 200);
        await settle(m);
        const before = m.ctx.of('selection')[0];
        const relocated = new Promise((resolve) => m.renderer.addEventListener('relocate', resolve, { once: true }));
        m.renderer.setAttribute('max-inline-size', '300px');
        await relocated;
        await until(() => {
            const all = m.ctx.of('selection');
            return all.length > 1 && all[all.length - 1].rects.length !== before.rects.length;
        }, 'a new rectangle list');
        const after = m.ctx.of('selection').pop();
        assertEqual(after.text, before.text);
        assertEqual(after.collapsed, false);
    } finally {
        m.close();
    }
});

test('a context menu on the selection says so, and takes no word', async () => {
    const m = await opened();
    try {
        const b = m.$('b');
        m.doc.getSelection().setBaseAndExtent(b.firstChild, 0, b.firstChild, 10);
        const [first] = selectionRects(m.doc.getSelection().getRangeAt(0));
        const x = first.x + 5;
        const y = first.y + first.height / 2;
        const event = new MouseEvent('contextmenu', { clientX: x, clientY: y, bubbles: true, cancelable: true });
        b.dispatchEvent(event);
        assertEqual(event.defaultPrevented, true);
        const [menu] = m.ctx.of('context-menu');
        assertEqual(menu.on_selection, true);
        assertEqual(menu.word, undefined);
        assertEqual(menu.link, undefined);
        const box = origin(m);
        // (the event rounds its point to whole pixels)
        assert(Math.abs(menu.x - (event.clientX + box.x)) < 0.01 && Math.abs(menu.y - (event.clientY + box.y)) < 0.01, JSON.stringify(menu));
    } finally {
        m.close();
    }
});

test('a context menu on a link gives its address, and on a word gives the word', async () => {
    const m = await opened();
    try {
        const link = m.$('l');
        const box = link.getBoundingClientRect();
        link.dispatchEvent(new MouseEvent('contextmenu', { clientX: box.left + 3, clientY: box.top + 5, bubbles: true, cancelable: true }));
        const [onLink] = m.ctx.of('context-menu');
        assertEqual(onLink.link, 'https://example.org/x');
        assertEqual(onLink.on_selection, false);
        assertEqual(onLink.word, 'a');

        const c = m.$('c');
        const at = c.firstChild.data.indexOf('lectern');
        const r = m.doc.createRange();
        r.setStart(c.firstChild, at);
        r.setEnd(c.firstChild, at + 7);
        const w = r.getBoundingClientRect();
        c.dispatchEvent(new MouseEvent('contextmenu', { clientX: w.left + 10, clientY: w.top + 8, bubbles: true, cancelable: true }));
        const onWord = m.ctx.of('context-menu')[1];
        assertEqual(onWord.word, 'lectern');
        assertEqual(onWord.link, undefined);
        assertEqual(onWord.on_selection, false);
    } finally {
        m.close();
    }
});

test('a menu away from the selection is not on it, and takes the word under the pointer', async () => {
    const m = await opened();
    try {
        const b = m.$('b');
        m.doc.getSelection().setBaseAndExtent(b.firstChild, 0, b.firstChild, 6);
        const c = m.$('c');
        const at = c.firstChild.data.indexOf('lectern');
        const r = m.doc.createRange();
        r.setStart(c.firstChild, at);
        r.setEnd(c.firstChild, at + 7);
        const w = r.getBoundingClientRect();
        c.dispatchEvent(new MouseEvent('contextmenu', { clientX: w.left + 10, clientY: w.top + 8, bubbles: true, cancelable: true }));
        const [menu] = m.ctx.of('context-menu');
        assertEqual(menu.on_selection, false);
        assertEqual(menu.word, 'lectern');
    } finally {
        m.close();
    }
});

test('another article in the view takes the selection of the first one, and the app is told it is gone', async () => {
    const m = await opened();
    const other = await mount(article('<p id="z">Another article.</p>'));
    try {
        const b = m.$('b');
        m.doc.getSelection().setBaseAndExtent(b.firstChild, 0, b.firstChild, 6);
        await settle(m);
        assertEqual(m.ctx.of('selection').length, 1);
        m.view.dispatchEvent(new CustomEvent('load', { detail: { doc: other.doc, index: 0 } }));
        assertEqual(m.ctx.of('selection').map((x) => x.collapsed), [false, true]);
    } finally {
        m.close();
        other.close();
    }
});

test('a menu of the keyboard, with no point, points at the end of the selection', async () => {
    const m = await opened();
    try {
        const b = m.$('b');
        m.doc.getSelection().setBaseAndExtent(b.firstChild, 0, b.firstChild, 10);
        const [first] = selectionRects(m.doc.getSelection().getRangeAt(0), { origin: origin(m) });
        b.dispatchEvent(new MouseEvent('contextmenu', { clientX: 0, clientY: 0, bubbles: true, cancelable: true }));
        const [menu] = m.ctx.of('context-menu');
        assertEqual(menu.on_selection, true);
        assert(Math.abs(menu.y - (first.y + first.height)) < 1, JSON.stringify([menu, first]));
    } finally {
        m.close();
    }
});

test('the messages of the module are all of the protocol', async () => {
    const m = await opened();
    try {
        const a = m.$('a');
        m.doc.getSelection().setBaseAndExtent(a.lastChild, 1, a.lastChild, 8);
        await settle(m);
        a.dispatchEvent(new MouseEvent('contextmenu', { clientX: 50, clientY: 50, bubbles: true, cancelable: true }));
        m.doc.getSelection().removeAllRanges();
        await settle(m);
        // the shell puts the number of the opening on what a module sends
        for (const message of m.ctx.sent) encodeMessage({ ...message, visit: 1 });
        assertEqual(m.ctx.sent.map((x) => x.type), ['selection', 'context-menu', 'selection']);
    } finally {
        m.close();
    }
});

// --- What is the person's: each rule is proved by its events, with nothing to call the report ---

const pick = (m, id = 'b', from = 0, to = 6) => {
    const node = m.$(id).firstChild;
    m.doc.getSelection().setBaseAndExtent(node, from, node, to);
};

test('the delay: a burst of changes is one telling, with the last of them', async () => {
    const m = await opened();
    try {
        pick(m, 'b', 0, 3);
        pick(m, 'b', 0, 5);
        pick(m, 'b', 0, 6);
        assertEqual(m.ctx.of('selection').length, 0, 'nothing at once');
        const told = await m.ctx.next('selection');
        assertEqual(told.text, 'Second');
        assertEqual(m.ctx.of('selection').length, 1);
        assertEqual(m.api.ticks(), 1, 'one run of the delay, not three');
    } finally {
        m.close();
    }
});

test('the pointer: nothing is told while it is down, the selection is told when it comes up', async () => {
    const m = await opened();
    try {
        pointer(m.doc, 'pointerdown');
        pick(m);
        await settle(m);
        assertEqual(m.ctx.of('selection').length, 0, 'held while the pointer is down');
        pointer(m.doc, 'pointerup');
        assertEqual((await m.ctx.next('selection')).text, 'Second');
    } finally {
        m.close();
    }
});

test('a pointer that is cancelled lets go too', async () => {
    const m = await opened();
    try {
        pointer(m.doc, 'pointerdown');
        pick(m);
        await settle(m);
        assertEqual(m.ctx.of('selection').length, 0);
        pointer(m.doc, 'pointercancel');
        assertEqual((await m.ctx.next('selection')).text, 'Second');
    } finally {
        m.close();
    }
});

test('Shift: nothing is told while it is held, the selection is told when it is let go', async () => {
    const m = await opened();
    try {
        key(m.$('b'), 'keydown', 'Shift');
        pick(m);
        await settle(m);
        assertEqual(m.ctx.of('selection').length, 0, 'held while Shift is down');
        // another key does not let it go
        key(m.$('b'), 'keyup', 'a');
        pick(m, 'b', 0, 7);
        await settle(m);
        assertEqual(m.ctx.of('selection').length, 0);
        key(m.$('b'), 'keyup', 'Shift');
        assertEqual((await m.ctx.next('selection')).text, 'Second ');
    } finally {
        m.close();
    }
});

test('the window loses focus with the pointer down: what was held is told', async () => {
    const m = await opened();
    try {
        pointer(m.doc, 'pointerdown');
        key(m.$('b'), 'keydown', 'Shift');
        pick(m);
        await settle(m);
        assertEqual(m.ctx.of('selection').length, 0);
        m.doc.defaultView.dispatchEvent(new Event('blur'));
        assertEqual((await m.ctx.next('selection')).text, 'Second');
        // and both are let go: the next selection is not held
        pick(m, 'b', 0, 9);
        assertEqual((await m.ctx.next('selection')).text, 'Second pa');
    } finally {
        m.close();
    }
});

test('a selection that the paginator takes is told gone', async () => {
    const m = await opened(longArticle(30), { flow: 'paginated', columns: 1, height: 500 });
    try {
        pick(m, 'p1', 3, 40);
        const before = await m.ctx.next('selection');
        assertEqual(before.collapsed, false);
        // a script puts the caret elsewhere, as a link to a note does
        const relocated = new Promise((resolve) => m.renderer.addEventListener('relocate', resolve, { once: true }));
        m.renderer.scrollToAnchor(m.$('p2'), false);
        await relocated;
        assertEqual((await m.ctx.next('selection')).collapsed, true);
    } finally {
        m.close();
    }
});

test('a selection that a script makes is not told, and what the person makes next is', async () => {
    const m = await opened();
    try {
        const range = m.doc.createRange();
        range.selectNodeContents(m.$('c'));
        const relocated = new Promise((resolve) => m.renderer.addEventListener('relocate', resolve, { once: true }));
        m.renderer.scrollToAnchor(range, true);
        await relocated;
        await settle(m);
        assertEqual(m.doc.getSelection().isCollapsed, false, 'the paginator selected it');
        assertEqual(m.ctx.of('selection').length, 0);
        pick(m);
        assertEqual((await m.ctx.next('selection')).text, 'Second');
    } finally {
        m.close();
    }
});

test('another article takes the view: what the first one told is told gone, with no wait', async () => {
    const m = await opened();
    const other = await mount(article('<p>Another article.</p>'));
    try {
        pick(m);
        await m.ctx.next('selection');
        m.view.dispatchEvent(new CustomEvent('load', { detail: { doc: other.doc, index: 0 } }));
        assertEqual(m.ctx.of('selection').map((x) => x.collapsed), [false, true]);
        // a change in the first one, which is no longer in the view, is not told
        pick(m, 'b', 0, 9);
        const ticks = m.api.ticks();
        await until(() => m.api.ticks() > ticks, 'a run of the delay');
        assertEqual(m.ctx.of('selection').length, 2);
    } finally {
        m.close();
        other.close();
    }
});

test('an article that is closed with a telling on the way undoes the selection, with no error', async () => {
    const m = await opened();
    // a frame of our own, which the test can take away (taking the view's own makes foliate-js throw)
    const frame = document.createElement('iframe');
    frame.style.cssText = 'position:fixed;left:0;top:0;width:500px;height:300px';
    document.body.append(frame);
    const doc = frame.contentDocument;
    doc.open();
    doc.write(article('<p id="z">Closed article with some text in it.</p>'));
    doc.close();
    try {
        m.view.dispatchEvent(new CustomEvent('load', { detail: { doc, index: 0 } }));
        const text = doc.getElementById('z').firstChild;
        doc.getSelection().setBaseAndExtent(text, 0, text, 6);
        assertEqual((await m.ctx.next('selection')).text, 'Closed');
        doc.getSelection().setBaseAndExtent(text, 0, text, 9);
        doc.dispatchEvent(new Event('selectionchange'));
        // the frame goes before the delay runs: the document has no window, and no selection
        frame.remove();
        assertEqual(doc.getSelection(), null);
        assertEqual((await m.ctx.next('selection')).collapsed, true);
        assertEqual(m.ctx.of('error'), []);
        // a late clear-selection finds nothing, and says nothing
        m.ctx.command({ type: 'clear-selection' });
        assertEqual(m.ctx.of('error'), []);
        assertEqual(m.ctx.of('selection').length, 2);
    } finally {
        frame.remove();
        m.close();
    }
});

test('a clear-selection that comes after the article closed and before the delay is not an error, and undoes it', async () => {
    const m = await opened();
    const frame = document.createElement('iframe');
    frame.style.cssText = 'position:fixed;left:0;top:0;width:500px;height:300px';
    document.body.append(frame);
    const doc = frame.contentDocument;
    doc.open();
    doc.write(article('<p id="z">Closed article with some text in it.</p>'));
    doc.close();
    try {
        m.view.dispatchEvent(new CustomEvent('load', { detail: { doc, index: 0 } }));
        const text = doc.getElementById('z').firstChild;
        doc.getSelection().setBaseAndExtent(text, 0, text, 6);
        await m.ctx.next('selection');
        frame.remove();
        m.ctx.command({ type: 'clear-selection' });
        assertEqual(m.ctx.of('error'), []);
        assertEqual((await m.ctx.next('selection')).collapsed, true);
        assertEqual(m.ctx.of('error'), []);
    } finally {
        frame.remove();
        m.close();
    }
});
