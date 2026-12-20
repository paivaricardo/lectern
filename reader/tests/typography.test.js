// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The sheets of the text (`css/typography.css`, `css/themes.css`) in the engine
// of the app: the computed style of a page against the table of
// `design/spec/reader.md` ("Typography", "Backgrounds" and "Reading settings"),
// on the five backgrounds, and the contrast of every colour that the sheets
// paint, measured on what the engine drew and not on what the sheet says.

import { test, assert, assertEqual } from './support.js';
import { openPage, parseColor, over, contrast } from './fixture.js';

const px = (value) => (value === 'normal' ? 0 : Number.parseFloat(value));
const within = (actual, expected, tolerance, message) =>
    assert(Math.abs(actual - expected) <= tolerance, `${message}: expected ${expected} (+-${tolerance}), got ${actual}`);

const HEAD = '<div class="reader-source">Field Notes</div><h1 class="reader-title">The title of the article</h1>'
    + '<p class="reader-dek">The subtitle, which goes on.</p>'
    + '<div class="reader-byline"><span class="author">Ines</span><span class="dim">Today</span></div>';
const BODY = '<p>First paragraph of the text, with 1,204 and 87 in it.</p><p>Second paragraph.</p>'
    + '<h2>A heading</h2><p>After the heading.</p><p>Another one.</p>';

async function page(options = {}) {
    return openPage({ head: HEAD, body: BODY, ...options });
}
const TEXT = '.reader-body p';
const of = (p, selector) => p.win.getComputedStyle(p.doc.querySelector(selector));

// The table of "Backgrounds": page, text, secondary and the link, with the
// ratios of text, secondary and link that the design promises.
const BACKGROUNDS = [
    { name: 'light', bg: 'light', theme: 'light', page: '#ffffff', fg: '#29292e', dim: '#69696d', link: '#0461be', ratios: [14.5, 5.5, 6.1] },
    { name: 'sepia', bg: 'sepia', theme: 'light', page: '#f5edda', fg: '#3f3122', dim: '#726656', link: '#0461be', ratios: [10.8, 4.8, 5.2] },
    { name: 'dark', bg: 'dark', theme: 'dark', page: '#1d1d20', fg: '#e4e4e4', dim: '#a8a8a9', link: '#81d0ff', ratios: [13.2, 7.1, 9.9] },
    { name: 'black', bg: 'black', theme: 'dark', page: '#000000', fg: '#cccccc', dim: '#8f8f8f', link: '#81d0ff', ratios: [13.1, 6.5, 12.4] },
    { name: 'system, light style', bg: 'system', theme: 'light', page: '#ffffff', fg: '#29292e', dim: '#69696d', link: '#0461be', ratios: [14.5, 5.5, 6.1] },
    { name: 'system, dark style', bg: 'system', theme: 'dark', page: '#1d1d20', fg: '#e4e4e4', dim: '#a8a8a9', link: '#81d0ff', ratios: [13.2, 7.1, 9.9] },
];

const hex = (text) => [1, 3, 5].map((i) => Number.parseInt(text.slice(i, i + 2), 16));

for (const spec of BACKGROUNDS) {
    test(`the ${spec.name} background paints the page, the text, the secondary text and the link of the design`, async () => {
        const p = await openPage({
            bg: spec.bg, theme: spec.theme, head: HEAD,
            body: '<p>Text with <a href="https://example.org/">a link</a>.</p><h6>A sixth level</h6>',
        });
        const rootStyle = p.win.getComputedStyle(p.root);
        const colors = {
            page: parseColor(rootStyle.backgroundColor),
            fg: parseColor(of(p, TEXT).color),
            dim: parseColor(of(p, '.reader-dek').color),
            dim6: parseColor(of(p, 'h6').color),
            link: parseColor(of(p, 'a').color),
        };
        assertEqual(colors.page.slice(0, 3).map(Math.round), hex(spec.page), 'the page');
        assertEqual(colors.fg.slice(0, 3).map(Math.round), hex(spec.fg), 'the text');
        assertEqual(colors.dim.slice(0, 3).map(Math.round), hex(spec.dim), 'the secondary text');
        assertEqual(colors.dim6.slice(0, 3).map(Math.round), hex(spec.dim), 'the sixth level');
        assertEqual(colors.link.slice(0, 3).map(Math.round), hex(spec.link), 'the link');
        const [text, secondary, link] = spec.ratios;
        const measured = {
            text: contrast(colors.fg, colors.page),
            secondary: contrast(colors.dim, colors.page),
            link: contrast(colors.link, colors.page),
        };
        assert(measured.text >= text - 0.05 && measured.text >= 7, `the text ${measured.text} against ${text}`);
        assert(measured.secondary >= secondary - 0.05 && measured.secondary >= 4.5, `the secondary text ${measured.secondary} against ${secondary}`);
        assert(measured.link >= link - 0.05 && measured.link >= 4.5, `the link ${measured.link} against ${link}`);
        assertEqual(rootStyle.colorScheme, spec.theme, 'color-scheme');
        p.close();
    });
}

test('a background that was chosen wins over the theme, and a page with no attribute is Light', async () => {
    const chosen = await openPage({ bg: 'sepia', theme: 'dark', body: '<p>x</p>' });
    assertEqual(parseColor(chosen.win.getComputedStyle(chosen.root).backgroundColor).slice(0, 3).map(Math.round), hex('#f5edda'));
    chosen.close();
    const bare = await openPage({ body: '<p>x</p>' });
    bare.root.removeAttribute('data-bg');
    bare.root.removeAttribute('data-theme');
    assertEqual(parseColor(bare.win.getComputedStyle(bare.root).backgroundColor).slice(0, 3).map(Math.round), hex('#ffffff'));
    bare.close();
});

// The classes that `highlight` writes (`reader/highlight.rs`, `CLASSES`).
const CODE_CLASSES = ['comment', 'string', 'number', 'constant', 'keyword', 'operator', 'function', 'type', 'tag',
    'attribute', 'property', 'variable', 'punctuation', 'inserted', 'deleted'];

for (const spec of BACKGROUNDS.slice(0, 4)) {
    test(`every colour of the code reaches 4.5:1 on the tint of the block, on ${spec.name}`, async () => {
        const spans = CODE_CLASSES.map((name) => `<span class="hl-${name}">${name}</span>`).join(' ');
        const p = await openPage({ bg: spec.bg, theme: spec.theme, body: `<pre><code>${spans}</code></pre><p>x <code>y</code></p>` });
        const page = parseColor(p.win.getComputedStyle(p.root).backgroundColor);
        const tint = over(parseColor(of(p, 'pre').backgroundColor), page);
        const inline = over(parseColor(of(p, 'p code').backgroundColor), page);
        assertEqual(tint.map(Math.round), inline.map(Math.round), 'the block and the code in the text share the tint');
        const colors = {};
        for (const name of CODE_CLASSES) {
            const color = parseColor(of(p, `.hl-${name}`).color);
            colors[name] = contrast(color, tint);
            assert(colors[name] >= 4.5, `hl-${name} on ${spec.name}: ${colors[name].toFixed(2)}`);
        }
        assert(contrast(parseColor(of(p, 'pre').color), tint) >= 7, 'the plain code is the body text');
        // The lowest of the palette is the one the design names, 4.9:1 on Sepia.
        const lowest = Math.min(...Object.values(colors));
        assert(lowest >= 4.5, `the lowest is ${lowest.toFixed(2)}`);
        p.close();
    });
}

test('the body takes the size, the line height and the figures of the settings', async () => {
    const p = await page();
    const body = p.win.getComputedStyle(p.doc.body);
    assertEqual(body.fontSize, '18px');
    within(px(body.lineHeight), 28.8, 0.01, 'line height 1.6');
    assertEqual(body.fontSizeAdjust, '0.5');
    assertEqual(body.fontWeight, '400');
    assertEqual(body.fontKerning, 'normal');
    assertEqual(body.fontVariantLigatures, 'common-ligatures');
    assertEqual(body.fontVariantNumeric, 'oldstyle-nums proportional-nums');
    assertEqual(body.hyphens, 'auto');
    assertEqual(body.textAlign, 'start');
    assertEqual(of(p, TEXT).textAlign, 'start');
    assertEqual(body.hangingPunctuation, 'first allow-end last');
    assertEqual(body.textSizeAdjust === undefined ? 'none' : body.textSizeAdjust, 'none');
    p.close();
});

test('each setting changes its own property and nothing else', async () => {
    const p = await page({
        settings: {
            'font-size': '21.6px', 'line-height': '1.8', 'word-spacing': '0.025em', 'letter-spacing': '0.02em',
            'text-align': 'justify', 'hyphens': 'manual', 'wrap': 'pretty', 'paragraph-spacing': '0.5',
        },
    });
    const body = p.win.getComputedStyle(p.doc.body);
    assertEqual(body.fontSize, '21.6px');
    within(px(body.lineHeight), 38.88, 0.01, 'line height 1.8');
    within(px(body.wordSpacing), 0.54, 0.01, 'word spacing');
    within(px(body.letterSpacing), 0.432, 0.01, 'letter spacing');
    assertEqual(of(p, TEXT).textAlign, 'justify');
    assertEqual(body.hyphens, 'manual');
    assertEqual(body.getPropertyValue('text-wrap'), 'pretty');
    within(px(of(p, TEXT).marginBottom), 10.8, 0.01, 'half an em between paragraphs');
    // The title and the headings keep their own spacing and alignment, whatever the settings say.
    const title = of(p, '.reader-title');
    assertEqual(title.textAlign, 'start');
    assertEqual(px(title.wordSpacing), 0);
    assertEqual(of(p, 'h2').textAlign, 'start');
    assertEqual(of(p, 'h2').hyphens, 'manual');
    p.close();
});

test('the column is as wide as the measure, and gives way to a narrow window by the margins', async () => {
    const wide = await page({ width: 1000, measure: 555 });
    within(wide.doc.body.getBoundingClientRect().width, 555, 0.5, 'the column in a wide window');
    // Centered between the margins.
    const left = wide.doc.body.getBoundingClientRect().left;
    within(left, (1000 - 555) / 2, 0.5, 'centered');
    wide.close();
    const narrow = await page({ width: 400, measure: 555 });
    within(narrow.doc.body.getBoundingClientRect().width, 400 - 2 * 24, 0.5, 'a window of 400 px with margins of 24 px');
    assertEqual(narrow.root.scrollWidth, 400, 'nothing scrolls sideways');
    narrow.close();
    const margins = await page({ width: 400, measure: 555, settings: { margin: '72px' } });
    within(margins.doc.body.getBoundingClientRect().width, 400 - 2 * 72, 0.5, 'margins of 72 px');
    margins.close();
});

test('a measure that is not written yet leaves the column as wide as the window allows', async () => {
    const p = await page({ width: 600 });
    p.root.style.removeProperty('--reader-measure');
    within(p.doc.body.getBoundingClientRect().width, 600 - 48, 0.5);
    p.close();
});

test('the space between paragraphs is the setting, in em', async () => {
    for (const [spacing, expected] of [['1', 18], ['2', 36], ['0.25', 4.5]]) {
        const p = await page({ settings: { 'paragraph-spacing': spacing } });
        within(px(of(p, TEXT).marginBottom), expected, 0.01, `spacing ${spacing}`);
        assertEqual(of(p, `${TEXT} + p`).textIndent, '0px', 'no indent with spacing');
        p.close();
    }
});

test('with the spacing at 0 the paragraphs close up and the first line of each one after the first is indented by 1.5 em', async () => {
    const p = await page({
        indent: true, settings: { 'paragraph-spacing': '0' },
        body: '<p>One.</p><p>Two.</p><h2>A heading</h2><p>After a heading.</p><p>Three.</p>'
            + '<blockquote><p>A quote.</p></blockquote><p>After a quote.</p><ul><li>one</li></ul><p>After a list.</p>',
    });
    const paragraphs = [...p.doc.querySelectorAll('.reader-body > p')];
    const indent = (el) => p.win.getComputedStyle(el).textIndent;
    const [one, two, afterHeading, three, afterQuote, afterList] = paragraphs;
    assertEqual(indent(one), '0px', 'the first one');
    assertEqual(indent(two), '27px', 'one after a paragraph');
    assertEqual(indent(afterHeading), '0px', 'after a heading');
    assertEqual(indent(three), '27px');
    assertEqual(indent(afterQuote), '0px', 'after a quote');
    assertEqual(indent(afterList), '0px', 'after a list');
    for (const el of paragraphs) assertEqual(p.win.getComputedStyle(el).marginBottom, '0px');
    // The space around the quote and the list does not close with the paragraphs.
    assert(px(of(p, 'blockquote').marginTop) >= 18, 'a quote keeps its space');
    assert(px(of(p, 'ul').marginTop) >= 18, 'a list keeps its space');
    p.close();
});

test('the class indent works on the article as well as on the root', async () => {
    const p = await openPage({ settings: { 'paragraph-spacing': '0' }, body: '<p>One.</p><p>Two.</p>' });
    p.doc.querySelector('article').classList.add('indent');
    assertEqual(of(p, '.reader-body p + p').textIndent, '27px');
    assertEqual(of(p, '.reader-body p').marginBottom, '0px');
    p.close();
});

test('the weight is the setting: 370 on the dark backgrounds, and bold and headings keep their own', async () => {
    for (const [bg, weight] of [['light', '400'], ['sepia', '400'], ['dark', '370'], ['black', '370']]) {
        const p = await openPage({
            bg, settings: { weight }, head: HEAD, body: '<p>Text <strong>bold</strong> and <em>emphasis</em>.</p><h2>A heading</h2>',
        });
        assertEqual(p.win.getComputedStyle(p.doc.body).fontWeight, weight, `${bg}: the text`);
        assertEqual(of(p, 'strong').fontWeight, '700', `${bg}: bold`);
        assertEqual(of(p, '.reader-title').fontWeight, '650', `${bg}: the title`);
        assertEqual(of(p, 'h2').fontWeight, '650', `${bg}: a heading`);
        p.close();
    }
});

test('the title and the subtitle are as the design says', async () => {
    const p = await page();
    const title = of(p, '.reader-title');
    within(px(title.fontSize), 39.6, 0.01, '2.2 em');
    assertEqual(title.fontWeight, '650');
    within(px(title.lineHeight), 43.56, 0.01, 'line height 1.1');
    assertEqual(title.textWrap === undefined ? '' : title.getPropertyValue('text-wrap'), 'balance');
    const dek = of(p, '.reader-dek');
    within(px(dek.fontSize), 20.7, 0.01, '1.15 em');
    assertEqual(dek.fontStyle, 'italic');
    p.close();
});

test('the heading font is its own property and follows the text font by default', async () => {
    const same = await page();
    assertEqual(of(same, '.reader-title').fontFamily, of(same, TEXT).fontFamily);
    same.close();
    const other = await page({ settings: { 'heading-font-family': '"Charis", serif' } });
    assertEqual(of(other, '.reader-title').fontFamily, 'Charis, serif');
    assertEqual(of(other, 'h2').fontFamily, 'Charis, serif');
    assert(of(other, TEXT).fontFamily.startsWith('Literata'));
    other.close();
});

test('the optical size follows the size of each element', async () => {
    const p = await page();
    const opsz = (el) => Number.parseFloat(/"opsz" ([\d.]+)/.exec(el.fontVariationSettings)?.[1]);
    within(opsz(of(p, TEXT)), 18, 0.001, 'the text');
    within(opsz(of(p, '.reader-title')), 39.6, 0.001, 'the title');
    within(opsz(of(p, 'h2')), 24.48, 0.001, 'a heading of 1.36 em');
    within(opsz(p.win.getComputedStyle(p.doc.body)), 18, 0.001, 'the body');
    p.close();
});

test('lining figures in the labels, the tables and the code; text figures in the text', async () => {
    const p = await openPage({
        head: HEAD, body: '<p>1,204</p><div class="table-wrap"><table><tr><td>12</td></tr></table></div><pre><code>0123</code></pre><p>a <code>b</code></p>'
            + '<figure><img alt="" width="10" height="10" src="data:,"><figcaption>Caption 12</figcaption></figure>',
    });
    assertEqual(of(p, TEXT).fontVariantNumeric, 'oldstyle-nums proportional-nums');
    for (const selector of ['td', 'pre', 'p code', '.reader-byline .dim', '.reader-source', 'figcaption']) {
        assert(of(p, selector).fontVariantNumeric.includes('lining-nums'), `${selector}: ${of(p, selector).fontVariantNumeric}`);
    }
    assert(of(p, 'td').fontVariantNumeric.includes('tabular-nums'), 'tables: figures of one width');
    p.close();
});

test('the labels inside the page use the face of the interface and ignore the spacing settings', async () => {
    const p = await page({ settings: { 'word-spacing': '0.1em', 'letter-spacing': '0.05em' } });
    for (const selector of ['.reader-source', '.reader-byline', '.reader-byline .author']) {
        const label = of(p, selector);
        assertEqual(px(label.letterSpacing), 0, `${selector}: letters`);
        assertEqual(px(label.wordSpacing), 0, `${selector}: words`);
        assert(!label.fontFamily.includes('Literata'), `${selector}: ${label.fontFamily}`);
    }
    within(px(of(p, TEXT).letterSpacing), 0.9, 0.01, 'the text takes it');
    within(px(of(p, TEXT).wordSpacing), 1.8, 0.01, 'the text takes it');
    p.close();
});

test('Arabic, Persian and Urdu ignore Letter Spacing and set emphasis in weight, not in italic', async () => {
    for (const lang of ['ar', 'fa', 'ur']) {
        const p = await openPage({
            lang, dir: 'rtl', head: HEAD, settings: { 'letter-spacing': '0.1em' },
            body: '<p>نص <em>مؤكد</em> <code>code</code></p><blockquote><p>اقتباس</p></blockquote>',
        });
        assertEqual(px(of(p, TEXT).letterSpacing), 0, `${lang}: the text`);
        assertEqual(px(of(p, '.reader-title').letterSpacing), 0, `${lang}: the title`);
        assertEqual(of(p, 'em').fontStyle, 'normal', `${lang}: emphasis is no italic`);
        assertEqual(of(p, 'em').fontWeight, '650', `${lang}: emphasis is weight`);
        assertEqual(of(p, 'blockquote').fontStyle, 'normal', `${lang}: a quote is no italic`);
        assertEqual(of(p, '.reader-dek').fontStyle, 'normal', `${lang}: the subtitle is no italic`);
        p.close();
    }
    const english = await openPage({ settings: { 'letter-spacing': '0.1em' }, body: '<p>text <em>emphasis</em></p><blockquote><p>q</p></blockquote>' });
    within(px(of(english, TEXT).letterSpacing), 1.8, 0.01, 'English keeps it');
    assertEqual(of(english, 'em').fontStyle, 'italic');
    assertEqual(of(english, 'blockquote').fontStyle, 'italic');
    english.close();
});

test('the sheets define no property of the settings and use no physical property of the box', async () => {
    for (const name of ['typography', 'themes', 'content']) {
        const text = await (await fetch(new URL(`../css/${name}.css`, import.meta.url))).text();
        const code = text.replace(/\/\*[\s\S]*?\*\//g, '');
        for (const setting of ['font-size', 'line-height', 'paragraph-spacing', 'word-spacing', 'letter-spacing', 'column-width',
            'margin', 'text-align', 'hyphens', 'wrap', 'weight', 'font-family', 'heading-font-family', 'code-font-family', 'measure']) {
            assert(!new RegExp(`--reader-${setting}\\s*:`).test(code), `${name}.css defines --reader-${setting}`);
        }
        // Code never mirrors: its block is the one place that says `left`, with `direction: ltr`.
        const withoutCode = code.replace(/\npre \{[^}]*\}/, '');
        const physical = /^\s*(?:(?:margin|padding)-(?:left|right|top|bottom)|border-(?:left|right|top|bottom)(?:-[a-z]+)?|(?:left|right|top|bottom)|float|(?:min-|max-)?(?:width|height)|text-align:\s*(?:left|right))\b/m;
        const found = physical.exec(withoutCode.replace(/^\s*(?:--)[^\n]*$/gm, ''));
        assert(!found, `${name}.css has a physical property: ${found && found[0].trim()}`);
    }
});
