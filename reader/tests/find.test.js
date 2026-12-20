// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// Finding in the article: with and without accents, with another case, across
// elements, none found, the way round the end, a query that changes in the
// middle, the ceiling, the marks that leave the document as it was, and the
// time on a long article. The first half drives the functions with a plain
// document, the second the module with a real foliate-js view.

import { test, assert, assertEqual } from './support.js';
import {
    ALL, BATCH, CEILING, CURRENT, buildIndex, firstFrom, install, pointIndex, rangeOf, searchIndex, tick,
} from '../js/find.js';
import { install as installSelection } from '../js/selection.js';
import { encodeMessage } from '../js/protocol.js';
import { article, fakeCtx, longArticle, mount, until } from './selection-find-support.js';

// The scrolling box of foliate-js's paginator lives in a closed shadow root, so it is taken as the
// root is made, to scroll by hand as a person does with a wheel, a touch or the bar.
const roots = [];
const attachShadowOf = Element.prototype.attachShadow;
Element.prototype.attachShadow = function attachShadow(init) {
    const root = attachShadowOf.call(this, init);
    roots.push(root);
    return root;
};

// A document that is shown nowhere, with `html` for a body.
const docOf = (html, lang = 'en') => {
    const doc = document.implementation.createHTMLDocument('');
    doc.documentElement.setAttribute('lang', lang);
    doc.body.innerHTML = html;
    return doc;
};

// The texts of the matches of `query` in `html`, as the reader sees them.
async function found(html, query, lang) {
    const doc = docOf(html, lang);
    const index = await buildIndex(doc);
    const result = searchIndex(index, query);
    return {
        index,
        result,
        texts: result.starts.map((s) => rangeOf(index, s, result.length).toString()),
    };
}

// --- The matches, in a plain document ---------------------------------------

test('a query finds the same text with or without accents and in any case', async () => {
    const html = '<p>Ação, AÇÃO, acao and a\u00e7\u00e3o: four of them. A caça is not one.</p>';
    for (const query of ['acao', 'ação', 'AÇÃO', 'Acao', 'aCaO']) {
        const { texts } = await found(html, query, 'pt');
        assertEqual(texts, ['Ação', 'AÇÃO', 'acao', 'ação'], query);
    }
    assertEqual((await found('<p>Café, cafe, CAFÉ e café</p>', 'CAFE')).texts.length, 4);
    assertEqual((await found('<p>naïve Zoë Straße</p>', 'strasse')).texts, ['Straße']);
});

test('in the scripts where a mark is part of the word, a find does not skip it', async () => {
    assertEqual((await found('<p>a\u00f1o and a\u00f1os</p>', 'ano', 'es')).texts, ['a\u00f1o', 'a\u00f1o']);
    assertEqual((await found('<p>h\u00e4r och h\u00e4rifr\u00e5n</p>', 'har', 'sv')).texts, ['h\u00e4r', 'h\u00e4r']);
    assertEqual((await found('<p>\u0915\u093e and \u0915\u0940</p>', '\u0915\u0940', 'hi')).texts, ['\u0915\u0940']);
    assertEqual((await found('<p>\uac01 and \uac00</p>', '\uac00', 'ko')).texts, ['\uac00']);
    assertEqual((await found('<p>\u0e01\u0e31\u0e19 \u0e01\u0e34\u0e19</p>', '\u0e01\u0e34\u0e19', 'th')).texts, ['\u0e01\u0e34\u0e19']);
    assertEqual((await found('<p>\u05e9\u05c1\u05b8\u05dc\u05d5\u05b9\u05dd</p>', '\u05e9\u05dc\u05d5\u05dd', 'he')).texts.length, 1);
});

// The same word written in two ways or more. Each form finds each of the others, and the match is the
// whole word, to its last mark, whichever way the page is written and whichever way the query is.
const WRITTEN_TWICE = [
    ['Latin', 'en', ['r\u00e9sum\u00e9', 're\u0301sume\u0301', 'resume']],
    ['Vietnamese', 'vi', ['Vi\u1ec7t', 'Vie\u0323\u0302t', 'Vie\u0302\u0323t', 'viet']],
    ['Greek', 'el', ['\u03ac\u03bd\u03b8\u03c1\u03c9\u03c0\u03bf\u03c2', '\u03b1\u0301\u03bd\u03b8\u03c1\u03c9\u03c0\u03bf\u03c2', '\u03b1\u03bd\u03b8\u03c1\u03c9\u03c0\u03bf\u03c3']],
    ['Cyrillic', 'ru', ['\u0439\u043e\u0434', '\u0438\u0306\u043e\u0434', '\u0438\u043e\u0434']],
    ['Arabic, with vowels and without', 'ar', ['\u0643\u0650\u062a\u064e\u0627\u0628', '\u0643\u062a\u0627\u0628']],
    ['Arabic, alef with madda', 'ar', ['\u0622\u0645\u0646', '\u0627\u0653\u0645\u0646', '\u0627\u0645\u0646']],
    ['Hebrew, with points and without', 'he', ['\u05e9\u05c1\u05b8\u05dc\u05d5\u05b9\u05dd', '\u05e9\u05dc\u05d5\u05dd']],
    ['Devanagari', 'hi', ['\u092e\u0947\u0930\u093e']],
    ['Devanagari, a letter of the table of exclusions', 'hi', ['\u0958\u0932\u092e', '\u0915\u093c\u0932\u092e']],
    ['Devanagari, a letter with a nukta', 'hi', ['\u0929\u092e', '\u0928\u093c\u092e']],
    ['Hangul', 'ko', ['\ud55c\uad6d\uc5b4', '\u1112\u1161\u11ab\u1100\u116e\u11a8\u110b\u1165']],
    ['kana', 'ja', ['\u304c\u304e', '\u304b\u3099\u304d\u3099']],
    ['Bengali', 'bn', ['\u0995\u09cb\u09a8', '\u0995\u09c7\u09be\u09a8']],
    ['Tamil', 'ta', ['\u0b95\u0bca\u0b9f\u0bc1', '\u0b95\u0bc6\u0bbe\u0b9f\u0bc1']],
    ['Myanmar', 'my', ['\u1026\u1038', '\u1025\u102e\u1038']],
];

for (const [name, lang, forms] of WRITTEN_TWICE) {
    test(`${name}: every way of writing the word finds every other, and marks all of it`, async () => {
        for (const page of forms) {
            for (const query of forms) {
                const { texts } = await found(`<p>x ${page} y</p>`, query, lang);
                assertEqual(texts, [page], `${JSON.stringify(page)} found by ${JSON.stringify(query)}`);
            }
        }
    });
}

test('a match ends where the group it ends in does, and a syllable is not its first jamo', async () => {
    // "한" (three jamo) in "한국" (six): the match is the whole first syllable
    assertEqual((await found('<p>\u1112\u1161\u11ab\u1100\u116e\u11a8</p>', '\ud55c', 'ko')).texts, ['\u1112\u1161\u11ab']);
    assertEqual((await found('<p>\ud55c\uad6d\uc5b4</p>', '\u1112\u1161\u11ab\u1100\u116e\u11a8', 'ko')).texts, ['\ud55c\uad6d']);
    // "가" is in "가" and not in "각", written whole or in jamo
    assertEqual((await found('<p>\uac01 and \uac00</p>', '\u1100\u1161', 'ko')).texts, ['\uac00']);
    assertEqual((await found('<p>\u1100\u1161\u11a8 and \u1100\u1161</p>', '\uac00', 'ko')).texts, ['\u1100\u1161']);
    // and a mark is not a letter of its own: "が" is not in "か"
    assertEqual((await found('<p>\u304b and \u304c</p>', '\u304b\u3099', 'ja')).texts, ['\u304c']);
});

test('a letter written as two characters is found by the one that looks the same, and drawn whole', async () => {
    const { texts } = await found('<p>re\u0301sume\u0301 and r\u00e9sum\u00e9</p>', 'resume');
    assertEqual(texts, ['re\u0301sume\u0301', 'r\u00e9sum\u00e9']);
});

test('a match may begin or end in the middle of a word', async () => {
    assertEqual((await found('<p>The lecterns are here</p>', 'ctern')).texts, ['ctern']);
    assertEqual((await found('<p>ababab</p>', 'ba')).texts, ['ba', 'ba']);
});

test('a match crosses an inline element, and begins and ends inside others', async () => {
    const html = '<p>Foo<b>bar</b> baz and <i>le</i>c<em>tern</em>.</p>';
    assertEqual((await found(html, 'foobar')).texts, ['Foobar']);
    assertEqual((await found(html, 'obar b')).texts, ['obar b']);
    assertEqual((await found(html, 'lectern')).texts, ['lectern']);
    const { index, result } = await found(html, 'lectern');
    const range = rangeOf(index, result.starts[0], result.length);
    assertEqual(range.startContainer.parentNode.tagName, 'I');
    assertEqual(range.endContainer.parentNode.tagName, 'EM');
});

test('a block boundary, a line break and white space of any kind are a space', async () => {
    assertEqual((await found('<p>the end</p><p>the start</p>', 'end the')).texts.length, 1);
    assertEqual((await found('<p>one<br>two</p>', 'one two')).texts.length, 1);
    assertEqual((await found('<p>one \n\t two\u00a0 three</p>', 'one two three')).texts.length, 1);
    assertEqual((await found('<p>one two</p>', '  one \n two ')).texts.length, 1);
    assertEqual((await found('<ul><li>a</li><li>b</li></ul>', 'a b')).texts.length, 1);
});

test('a block that begins after some text begins after a space', async () => {
    const html = '<span>foo</span><div>bar</div><span>baz</span><p>qux</p>';
    assertEqual((await found(html, 'foo bar')).texts.length, 1);
    assertEqual((await found(html, 'foobar')).texts.length, 0);
    assertEqual((await found(html, 'bar baz qux')).texts.length, 1);
});

test('a soft hyphen or a zero width space in the text is not in the way', async () => {
    assertEqual((await found('<p>extra\u00adordinary and zero\u200bwidth</p>', 'extraordinary')).texts.length, 1);
    assertEqual((await found('<p>extra\u00adordinary and zero\u200bwidth</p>', 'zerowidth')).texts.length, 1);
});

test('nothing is found where there is nothing', async () => {
    const { result } = await found('<p>Nothing to see here</p>', 'lectern');
    assertEqual(result.starts, []);
    assertEqual(result.capped, false);
    assertEqual((await found('<p>text</p>', '')).result.starts, []);
    assertEqual((await found('<p>text</p>', '   ')).result.starts, []);
});

test('matches do not overlap', async () => {
    assertEqual((await found('<p>aaaaa</p>', 'aa')).result.starts.length, 2);
});

test('what the reader does not see is not searched', async () => {
    const html = '<p>shown</p><script>var hidden = 1;</script><style>.hidden{}</style><template>hidden</template>' +
        '<p hidden>hidden</p><svg><title>hidden</title><text>hidden</text></svg><noscript>hidden</noscript>';
    assertEqual((await found(html, 'hidden')).texts, []);
    assertEqual((await found(html, 'shown')).texts, ['shown']);
});

test('the text of a formula is searched, its annotation is not', async () => {
    const html = '<p>See <math><mi>pi</mi><mo>=</mo><mn>3</mn><semantics><annotation encoding="x">tex</annotation></semantics></math>.</p>';
    assertEqual((await found(html, 'pi')).texts, ['pi']);
    assertEqual((await found(html, 'tex')).texts, []);
});

test('the language of the article decides the case', async () => {
    // in Turkish the capital I is the dotless ı: "ISI" is not "isi"
    assertEqual((await found('<p>ısı and isi</p>', 'ISI', 'tr')).texts, ['ısı']);
    assertEqual((await found('<p>ISI and isi</p>', 'isi', 'en')).texts, ['ISI', 'isi']);
});

test('the ceiling stops the count at 10,000 and says so, and exactly 10,000 is not over it', async () => {
    const over = await found('<p>' + 'x '.repeat(CEILING + 5) + '</p>', 'x');
    assertEqual(over.result.starts.length, CEILING);
    assertEqual(over.result.capped, true);
    const exact = await found('<p>' + 'x '.repeat(CEILING) + '</p>', 'x');
    assertEqual(exact.result.starts.length, CEILING);
    assertEqual(exact.result.capped, false);
});

test('a long text is read in batches that give the page back, and is the same text', async () => {
    const html = Array.from({ length: 300 }, (_, i) => `<p>Paragraph ${i} ${'lectern text '.repeat(10)}</p>`).join('');
    const doc = docOf(html);
    let pauses = 0;
    const slices = await buildIndex(doc, { batch: 2000, pause: () => { pauses++; return tick(); } });
    const whole = await buildIndex(doc, { batch: 1e9 });
    assert(pauses > 10, `paused ${pauses} times`);
    assertEqual(slices.folded.text, whole.folded.text);
    assertEqual(searchIndex(slices, 'lectern').starts.length, 3000);
    assert(BATCH >= 10000);
});

test('the position of a point in the text, and the first match from it', async () => {
    const doc = docOf('<p id="a">one two</p><p id="b">three two one</p>');
    const index = await buildIndex(doc);
    const { starts } = searchIndex(index, 'two');
    assertEqual(starts, [4, 14]);
    const a = doc.getElementById('a').firstChild;
    const b = doc.getElementById('b').firstChild;
    assertEqual(pointIndex(index, a, 0), 0);
    assertEqual(pointIndex(index, a, 5), 5);
    assertEqual(pointIndex(index, b, 6), 14);
    assertEqual(pointIndex(index, doc.body, 1), 8);
    assertEqual(firstFrom(starts, 0), 0);
    assertEqual(firstFrom(starts, 4), 0);
    assertEqual(firstFrom(starts, 5), 1);
    assertEqual(firstFrom(starts, 15), 0, 'past the last one it wraps to the first');
});

// --- The module, in a real view ---------------------------------------------

const TEXT = article(
    '<h1 id="t">Reading Stands</h1>' +
        '<p id="p1">A lectern holds a book. The word <b>lec</b>tern comes first, and LECTERN again.</p>' +
        '<p id="p2">Caf\u00e9 au lait, cafe noir, and CAF\u00c9 once more: the caf\u00e9 is open. ' + 'filler '.repeat(30) + '</p>' +
        '<p id="p3">Nothing here, a\u00e7\u00e3o and acao and A\u00c7\u00c3O. ' + 'filler '.repeat(30) + '</p>',
);

let nextId = 1;
async function opened(html = TEXT, options = {}) {
    const m = await mount(html, options);
    const ctx = fakeCtx(m.view);
    install(ctx);
    const find = async (query, step = 'first') => {
        const id = nextId++;
        const done = ctx.command({ type: 'find', id, query, step });
        await done;
        return ctx.of('find-result').find((r) => r.id === id);
    };
    const marks = () => m.doc.defaultView.CSS.highlights;
    const matchOf = (name) => [...marks().get(name)].map((r) => r.toString());
    return { ...m, ctx, find, marks, matchOf };
}

test('the module handles find and find-clear', async () => {
    const m = await opened();
    try {
        assert(m.ctx.handles('find') && m.ctx.handles('find-clear'));
        assertEqual(m.ctx.handles('clear-selection'), false);
    } finally {
        m.close();
    }
});

test('the highlights of this WebKit are the way to mark the matches', () => {
    assert(globalThis.CSS?.highlights && globalThis.Highlight, 'CSS.highlights is not in this WebKit');
});

test('the first find marks every match, makes one current, and counts', async () => {
    const m = await opened();
    try {
        const result = await m.find('lectern');
        assertEqual(result, { type: 'find-result', id: result.id, index: 0, total: 3 });
        assertEqual(m.matchOf(ALL), ['lectern', 'lectern', 'LECTERN']);
        assertEqual(m.marks().get(ALL).size, 3);
        assertEqual(m.matchOf(CURRENT).length, 1);
        assertEqual(m.matchOf(CURRENT)[0].toLowerCase(), 'lectern');
        assertEqual(m.marks().get(CURRENT).priority > m.marks().get(ALL).priority, true);
    } finally {
        m.close();
    }
});

test('with and without accents, and in another case, the same matches', async () => {
    const m = await opened();
    try {
        for (const query of ['cafe', 'caf\u00e9', 'CAF\u00c9', 'Cafe']) {
            const result = await m.find(query);
            assertEqual(result.total, 4, query);
        }
        assertEqual((await m.find('acao')).total, 3);
        assertEqual((await m.find('A\u00c7\u00c3O')).total, 3);
        assertEqual(m.matchOf(ALL), ['a\u00e7\u00e3o', 'acao', 'A\u00c7\u00c3O']);
    } finally {
        m.close();
    }
});

test('a match across an element is one match, and is marked as one range', async () => {
    const m = await opened();
    try {
        const result = await m.find('lectern');
        assertEqual(result.total, 3);
        assertEqual(m.matchOf(ALL), ['lectern', 'lectern', 'LECTERN']);
        // the second is "lec" and "tern" with the <b> between them
        const ranges = [...m.marks().get(ALL)];
        assertEqual(ranges[1].startContainer.parentNode.tagName, 'B');
    } finally {
        m.close();
    }
});

test('no match: the total is 0, there is no index and no mark', async () => {
    const m = await opened();
    try {
        await m.find('lectern');
        const result = await m.find('zebra');
        assertEqual(result, { type: 'find-result', id: result.id, total: 0 });
        assertEqual(m.marks().has(ALL), false);
        assertEqual(m.marks().has(CURRENT), false);
    } finally {
        m.close();
    }
});

test('next and previous go round the end in both directions', async () => {
    const m = await opened();
    try {
        const seen = [(await m.find('cafe')).index];
        for (let i = 0; i < 4; i++) seen.push((await m.find('cafe', 'next')).index);
        assertEqual(seen, [0, 1, 2, 3, 0]);
        const back = [];
        for (let i = 0; i < 5; i++) back.push((await m.find('cafe', 'previous')).index);
        assertEqual(back, [3, 2, 1, 0, 3]);
        // the current mark follows
        assertEqual(m.matchOf(CURRENT).length, 1);
        assertEqual(m.marks().get(ALL).size, 4);
    } finally {
        m.close();
    }
});

test('the marks do not touch the document that the reader measures', async () => {
    const m = await opened(longArticle(10), { flow: 'paginated', columns: 1, height: 500 });
    try {
        const before = m.doc.documentElement.outerHTML;
        const box = m.doc.body.getBoundingClientRect().toJSON();
        const pages = m.renderer.pages;
        await m.find('fox');
        await m.find('fox', 'next');
        assertEqual(m.doc.documentElement.outerHTML, before);
        assertEqual(m.doc.body.getBoundingClientRect().height, box.height);
        assertEqual(m.renderer.pages, pages);
        assert(m.marks().get(ALL).size > 10);
    } finally {
        m.close();
    }
});

test('an empty query clears the marks and finds nothing', async () => {
    const m = await opened();
    try {
        await m.find('lectern');
        const result = await m.find('');
        assertEqual(result.total, 0);
        assertEqual(m.marks().has(ALL), false);
        await m.find('lectern');
        assertEqual((await m.find('   ')).total, 0);
        assertEqual(m.marks().has(CURRENT), false);
    } finally {
        m.close();
    }
});

test('find-clear takes the marks away, and a new find starts again', async () => {
    const m = await opened();
    try {
        await m.find('cafe');
        m.ctx.command({ type: 'find-clear' });
        assertEqual(m.marks().has(ALL) || m.marks().has(CURRENT), false);
        const again = await m.find('cafe', 'next');
        assertEqual([again.index, again.total], [0, 4]);
    } finally {
        m.close();
    }
});

test('a query that changes in the middle: only the last is answered', async () => {
    const m = await opened(longArticle(60));
    try {
        const first = m.ctx.command({ type: 'find', id: 101, query: 'fox', step: 'first' });
        const second = m.ctx.command({ type: 'find', id: 102, query: 'paragraph 5', step: 'first' });
        const third = m.ctx.command({ type: 'find', id: 103, query: 'wall', step: 'first' });
        await Promise.all([first, second, third]);
        assertEqual(m.ctx.of('find-result').map((r) => r.id), [103]);
        // and the marks are the last one's
        assert(m.matchOf(ALL).every((t) => t.toLowerCase() === 'wall'));
    } finally {
        m.close();
    }
});

test('the ceiling: 10,000 are counted and marked, no more', async () => {
    const m = await opened(article('<p>' + 'zz '.repeat(CEILING + 200) + '</p>'));
    try {
        const result = await m.find('zz');
        assertEqual(result.total, CEILING);
        assertEqual(m.marks().get(ALL).size, CEILING);
        const back = await m.find('zz', 'previous');
        assertEqual(back.index, CEILING - 1);
    } finally {
        m.close();
    }
});

test('typing a query letter by letter does not make the page climb: each one looks from where the first began', async () => {
    const m = await opened(longArticle(120), { flow: 'scrolled', height: 600 });
    try {
        await m.renderer.scrollToAnchor(0.5);
        const start = m.renderer.start;
        const query = 'the lazy d';
        for (let n = 1; n <= query.length; n++) {
            const result = await m.find(query.slice(0, n));
            assert(result.total > 0, `"${query.slice(0, n)}" is found`);
            const top = [...m.marks().get(CURRENT)][0].getClientRects()[0].top;
            assert(top >= start - 60, `"${query.slice(0, n)}" is at ${top}, above where the first began (${start})`);
        }
        // the page has not gone up by screens
        assert(m.renderer.start >= start - 600, `the page is at ${m.renderer.start}, it began at ${start}`);
        // after find-clear the next find begins where the page is then
        m.ctx.command({ type: 'find-clear' });
        await m.renderer.scrollToAnchor(0.9);
        const late = m.renderer.start;
        await m.find('the lazy d');
        const top = [...m.marks().get(CURRENT)][0].getClientRects()[0].top;
        assert(top >= late - 60, `a new round began at ${late} and found ${top}`);
    } finally {
        m.close();
    }
});

// The top of a mark on the screen, in the frame of the section.
const topOf = (m, name = CURRENT) => [...m.marks().get(name)][0].getClientRects()[0].top;

test('after many "next", one more letter looks from the match that is current, and not from where the round began', async () => {
    const m = await opened(longArticle(120), { flow: 'scrolled', height: 600 });
    try {
        assertEqual((await m.find('the')).index, 0);
        for (let i = 0; i < 61; i++) await m.find('the', 'next');
        const at = topOf(m);
        assert(at > 600, `the 62nd "the" is at ${at}, on the first screen`);
        // the query gains a letter, as when the person types
        const result = await m.find('the l');
        assert(result.total > 0);
        assert(topOf(m) >= at - 1, `a letter more went back, from ${at} to ${topOf(m)}`);
    } finally {
        m.close();
    }
});

test('"previous" takes the starting point back with it', async () => {
    const m = await opened(longArticle(120), { flow: 'scrolled', height: 600 });
    try {
        await m.find('the');
        for (let i = 0; i < 20; i++) await m.find('the', 'next');
        const far = topOf(m);
        for (let i = 0; i < 10; i++) await m.find('the', 'previous');
        const near = topOf(m);
        assert(near < far, `${near} before ${far}`);
        await m.find('the l');
        assert(topOf(m) >= near - 1 && topOf(m) < far, `a letter more is at ${topOf(m)}, the match was at ${near} and 10 matches after it at ${far}`);
    } finally {
        m.close();
    }
});

for (const flow of ['scrolled', 'paginated']) {
    test(`${flow}: after the reader goes on by hand, one more letter looks from where the reader is`, async () => {
        const m = await opened(longArticle(120), { flow, columns: 1, height: 600 });
        try {
            assertEqual((await m.find('the')).index, 0);
            // six screens, by the person's own movement
            for (let i = 0; i < 6; i++) await m.renderer.next();
            const before = flow === 'scrolled' ? m.renderer.start : m.renderer.page;
            assert(before > 3, `the reader is at ${before}`);
            const result = await m.find('the l');
            assert(result.total > 0);
            // the find brings the page to the match, so where the reader was is read before it
            if (flow === 'scrolled') assert(topOf(m) >= before - 60, `a match at ${topOf(m)}, the reader was at ${before}`);
            else assert(m.renderer.page >= before, `the match is on page ${m.renderer.page}, the reader was on ${before}`);
        } finally {
            m.close();
        }
    });
}

test('a scroll by hand right after a find that had nothing to move still tells where the reader is', async () => {
    const before = roots.length;
    const m = await opened(longArticle(120), { flow: 'scrolled', height: 600 });
    try {
        const container = roots.slice(before).map((root) => root.getElementById('container')).find(Boolean);
        assert(container, 'the scrolling box of the paginator');
        // Scrolls as a person does, and says whether the paginator told the new place. It tells it a
        // little after the scroll stops, so this waits for it, with a ceiling.
        const byHand = async (to) => {
            const told = m.relocates.length;
            container.scrollTop = to;
            for (let i = 0; i < 100 && m.relocates.length === told; i++) await new Promise((resolve) => setTimeout(resolve, 10));
            return m.relocates.length > told;
        };
        // The paginator swallows the first scroll after it has put the page at an anchor, as `goTo(0)`
        // did when the article opened. Scroll until one is told, so that what follows starts clean.
        let clean = false;
        for (let i = 0; i < 4 && !clean; i++) clean = await byHand(i % 2 === 0 ? 40 : 0);
        assert(clean, 'a scroll by hand is told');
        await byHand(0);
        // the first match is at the top of the page, where the reader already is
        assertEqual((await m.find('the')).index, 0);
        assertEqual(m.renderer.start, 0);
        assert(await byHand(6000), 'the paginator did not tell where the reader went, a find took it for its own');
        const reader = m.renderer.start;
        assert(reader > 3000, `the reader is at ${reader}`);
        await m.find('the l');
        assert(topOf(m) >= reader - 60, `a letter more went to ${topOf(m)}, the reader is at ${reader}`);
    } finally {
        m.close();
    }
});

test('what moves the page tells where the reader is: a movement of the person clears the starting point, the paginator settling a layout does not', async () => {
    const m = await opened(longArticle(120), { flow: 'scrolled', height: 600 });
    try {
        const far = m.doc.createRange();
        far.setStart(m.doc.getElementById('p100').firstChild, 0);
        far.collapse(true);
        const relocate = (reason) => m.renderer.dispatchEvent(new CustomEvent('relocate', { detail: { reason, range: far, index: 0, fraction: 0.8, size: 1 } }));
        assertEqual((await m.find('fo')).index, 0);
        // the page settles, with the reader's place far away: the round goes on from where it began
        relocate('anchor');
        assertEqual((await m.find('fox')).index, 0);
        // the person goes there
        relocate('scroll');
        const result = await m.find('fox');
        assert(result.index > 100, `the match is number ${result.index}`);
        assert(topOf(m) >= m.doc.getElementById('p100').getBoundingClientRect().top - 1, 'at or after paragraph 100');
        // and the round that begins there keeps its place for the next letters
        await m.find('fox ');
        assert(topOf(m) >= m.doc.getElementById('p100').getBoundingClientRect().top - 1, 'still there');
    } finally {
        m.close();
    }
});

test('an article that takes the view while a find runs: the old find says nothing and marks nothing in the new one', async () => {
    const m = await opened(longArticle(330));
    const other = await mount(article('<p>lectern lectern lectern</p>'));
    try {
        // the text of this one is read in several batches, and the other article comes in before the last
        const running = m.ctx.command({ type: 'find', id: 9, query: 'lazy', step: 'first' });
        m.view.dispatchEvent(new CustomEvent('load', { detail: { doc: other.doc, index: 0 } }));
        await running;
        assertEqual(m.ctx.of('find-result'), []);
        assertEqual(other.doc.defaultView.CSS.highlights.size, 0, 'the new article has no mark of the old one');
        assertEqual(m.ctx.of('error'), []);
        // and the next find is of the new article, whose marks are its own
        const result = await m.find('lectern');
        assertEqual([result.index, result.total], [0, 3]);
        const marked = [...other.doc.defaultView.CSS.highlights.get(ALL)];
        assertEqual(marked.length, 3);
        assert(marked.every((r) => r.startContainer.ownerDocument === other.doc), 'every mark is in the new article');
    } finally {
        m.close();
        other.close();
    }
});

test('find-clear while the search runs: the answer is not sent and no mark is left', async () => {
    const m = await opened(longArticle(330));
    try {
        const running = m.ctx.command({ type: 'find', id: 7, query: 'e', step: 'first' });
        m.ctx.command({ type: 'find-clear' });
        await running;
        assertEqual(m.ctx.of('find-result'), []);
        assertEqual(m.marks().size, 0);
        assertEqual(m.ctx.of('error'), []);
        // and what comes after is a new search
        const again = await m.find('lazy');
        assert(again.total > 0);
    } finally {
        m.close();
    }
});

test('another article in the view: the marks of the first are gone and the second is what is searched', async () => {
    const m = await opened(article('<p>one lectern</p>'));
    const other = await mount(article('<p>lectern lectern lectern</p>'));
    try {
        assertEqual((await m.find('lectern')).total, 1);
        assertEqual(m.marks().size, 2);
        m.view.dispatchEvent(new CustomEvent('load', { detail: { doc: other.doc, index: 0 } }));
        assertEqual(m.marks().size, 0, 'the first document has no mark');
        const result = await m.find('lectern');
        assertEqual([result.index, result.total], [0, 3]);
        assertEqual(other.doc.defaultView.CSS.highlights.get(ALL).size, 3);
        assertEqual(m.marks().size, 0);
    } finally {
        m.close();
        other.close();
    }
});

test('another article starts its own round: the point where the first began is not carried over', async () => {
    const m = await opened(longArticle(60), { flow: 'scrolled', height: 600 });
    const other = await mount(article('<p>lectern here, and ' + 'filler '.repeat(150) + 'lectern there</p>'));
    try {
        await m.renderer.scrollToAnchor(0.03);
        const first = await m.find('fox');
        assert(first.total > 0);
        m.view.dispatchEvent(new CustomEvent('load', { detail: { doc: other.doc, index: 0 } }));
        const result = await m.find('lectern');
        assertEqual([result.index, result.total], [0, 2]);
    } finally {
        m.close();
        other.close();
    }
});

test('a find from where the reader is starts at the match after the top of the page', async () => {
    const m = await opened(longArticle(60), { flow: 'paginated', columns: 1, height: 500 });
    try {
        // turn some pages: the first "paragraph 3" is behind, and so is the first "fox"
        for (let i = 0; i < 5; i++) await m.renderer.next();
        const result = await m.find('fox');
        assert(result.index > 5, `index ${result.index}`);
        const current = [...m.marks().get(CURRENT)][0];
        const frame = m.frame.getBoundingClientRect();
        const rect = current.getClientRects()[0];
        const area = m.renderer.getBoundingClientRect();
        assert(rect.left + frame.left >= area.left - 1 && rect.right + frame.left <= area.right + 1, 'the match is on the page that shows');
    } finally {
        m.close();
    }
});

test('paged: the current match brings its page, next and previous follow it', async () => {
    const m = await opened(longArticle(60), { flow: 'paginated', columns: 1, height: 500 });
    try {
        await m.find('paragraph 40.');
        const onShow = () => {
            const rect = [...m.marks().get(CURRENT)][0].getClientRects()[0];
            const frame = m.frame.getBoundingClientRect();
            const area = m.renderer.getBoundingClientRect();
            return rect.left + frame.left >= area.left - 1 && rect.right + frame.left <= area.right + 1;
        };
        assert(onShow(), 'the page of "paragraph 40"');
        assert(m.renderer.page > 5, `page ${m.renderer.page}`);
        await m.find('fox', 'first');
        await m.find('fox', 'previous');
        assert(onShow(), 'the last match, after the wrap');
    } finally {
        m.close();
    }
});

test('scrolled: the current match comes to the middle of the screen', async () => {
    const m = await opened(longArticle(80), { flow: 'scrolled', height: 600 });
    try {
        const result = await m.find('paragraph 60.');
        assertEqual(result.total, 1);
        const rect = [...m.marks().get(CURRENT)][0].getClientRects()[0];
        const frame = m.frame.getBoundingClientRect();
        const area = m.renderer.getBoundingClientRect();
        const middle = area.top + area.height / 2;
        const at = rect.top + frame.top + rect.height / 2;
        assert(Math.abs(at - middle) < 40, `the match is at ${at}, the middle is ${middle}`);
        // a match that is already near the middle does not move the page
        const before = m.renderer.start;
        await m.find('paragraph 60.', 'next');
        assertEqual(m.renderer.start, before);
    } finally {
        m.close();
    }
});

test('finding is not a selection of the person: the app is not told one', async () => {
    const m = await opened(longArticle(40), { flow: 'scrolled', height: 600 });
    try {
        const ctx = fakeCtx(m.view);
        const selection = installSelection(ctx);
        // after each find, the page's own selection events, and the delay of the module, run
        const ran = async () => {
            const before = selection.ticks();
            m.doc.dispatchEvent(new Event('selectionchange'));
            await until(() => selection.ticks() > before, 'the delay to run');
        };
        await m.find('paragraph 30.');
        await ran();
        await m.find('paragraph 5.', 'first');
        await ran();
        assertEqual(ctx.of('selection'), []);
    } finally {
        m.close();
    }
});

test('what the module sends is of the protocol', async () => {
    const m = await opened();
    try {
        await m.find('cafe');
        await m.find('zebra');
        await m.find('');
        assertEqual(m.ctx.sent.length, 3);
        // the shell puts the number of the opening on what a module sends
        for (const message of m.ctx.sent) encodeMessage({ ...message, visit: 1 });
    } finally {
        m.close();
    }
});

test('a find of 200,000 characters: the time to the first answer, and then to the next', async () => {
    const html = longArticle(330);
    const m = await opened(html, { flow: 'scrolled', height: 600 });
    try {
        assert(m.doc.body.textContent.length > 150000, `${m.doc.body.textContent.length} characters`);
        const t0 = performance.now();
        const first = await m.find('fox');
        const t1 = performance.now();
        const again = await m.find('lazy dog', 'first');
        const t2 = performance.now();
        const next = await m.find('lazy dog', 'next');
        const t3 = performance.now();
        console.log(`find in ${m.doc.body.textContent.length} characters: first ${Math.round(t1 - t0)} ms (reads the text and marks ${first.total}), a new query ${Math.round(t2 - t1)} ms (${again.total}), next ${Math.round(t3 - t2)} ms`);
        const t4 = performance.now();
        const capped = await m.find('e');
        const t5 = performance.now();
        console.log(`the ceiling: "e" marks ${capped.total} matches in ${Math.round(t5 - t4)} ms`);
        assertEqual(capped.total, CEILING);
        assertEqual(first.total, 990);
        assertEqual(again.total, 990);
        assertEqual(next.index, 1);
    } finally {
        m.close();
    }
});
