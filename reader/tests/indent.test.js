// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// Paragraph spacing 0 puts the class `indent` on the root (the first line of a paragraph is
// indented, and the paragraphs close up). That must reach the paragraphs of the text and nothing
// else: not an image alone in its paragraph, not the head of the article, not a list inside a list.

import { test, assert, assertEqual } from './support.js';
import { openPage } from './fixture.js';

const px = (value) => Number.parseFloat(value);
const IMAGE = '<img width="200" height="100" alt="A picture" src="data:image/svg+xml;utf8,%3Csvg xmlns=\'http://www.w3.org/2000/svg\' width=\'200\' height=\'100\'%3E%3Crect width=\'200\' height=\'100\'/%3E%3C/svg%3E">';
// The head as the generator writes it (`page/document.rs`): the site is a paragraph.
const HEAD = '<header class="reader-head"><p class="reader-source" dir="auto"><span class="reader-tile tile-3" aria-hidden="true">F</span>Field Notes</p>'
    + '<h1 class="reader-title" dir="auto">The title of the article</h1>'
    + '<p class="reader-dek" dir="auto">The subtitle, which goes on.</p>'
    + '<div class="reader-byline"><span class="author">Ines</span><span class="dim">Today</span></div></header>';

const open = (options) => openPage({ settings: { 'paragraph-spacing': '0' }, indent: true, ...options });
const plain = (options) => openPage(options);

test('with the indent, an image alone in its paragraph starts at the edge of the column', async () => {
    const p = await open({ body: '<p>Some text before it.</p><p>More text, so that the image is not the first.</p><p>' + IMAGE + '</p><p>And text after it.</p>' });
    const column = p.doc.body.getBoundingClientRect().left;
    assertEqual(Math.round(p.doc.querySelector('img').getBoundingClientRect().left), Math.round(column), 'the image is at the edge');
    assertEqual(p.win.getComputedStyle(p.doc.querySelector('p:has(img)')).textIndent, '0px');
    assertEqual(p.win.getComputedStyle(p.doc.querySelectorAll('p')[1]).textIndent, '27px', 'a paragraph of text is still indented');
    p.close();
});

test('with the indent, the head of the article keeps its own space', async () => {
    const gaps = async (make) => {
        const p = await make({ head: HEAD, body: '<p>First.</p><p>Second.</p>' });
        const top = (selector) => p.doc.querySelector(selector).getBoundingClientRect();
        const list = ['.reader-source', '.reader-title', '.reader-dek', '.reader-byline', '.reader-body'].map(top);
        assert(list.every((box) => box.height > 0), 'every part of the head is there');
        const found = list.slice(1).map((box, i) => Math.round(box.top - list[i].bottom));
        p.close();
        return found;
    };
    assertEqual(await gaps(open), await gaps(plain));
});

test('with the indent, a list inside a list has no space above or below, as without it', async () => {
    const body = '<p>Before.</p><ul><li>one<ul><li>inner one</li><li>inner two</li></ul></li><li>two</li></ul><p>After.</p>';
    const inner = async (make) => {
        const p = await make({ body });
        const css = p.win.getComputedStyle(p.doc.querySelector('ul ul'));
        const found = [css.marginTop, css.marginBottom].map(px);
        p.close();
        return found;
    };
    const indented = await inner(open);
    assertEqual(indented, [0, 0], `inside a list: ${indented}`);
    // The list of the text itself keeps its room around it.
    const p = await open({ body });
    assert(px(p.win.getComputedStyle(p.doc.querySelector('ul')).marginTop) > 0);
    p.close();
});
