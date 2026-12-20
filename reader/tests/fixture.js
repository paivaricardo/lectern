// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// A page of an article for the tests of the style sheets: an iframe with the
// three sheets of `reader/css/` and, beside them, what the core would write: the
// sheet of the settings (the properties of `css/VARIABLES.md`, the way
// `reader/style.rs` writes them) in `adoptedStyleSheets`, as the shell does, and
// the attributes of the root (`PageAttrs`). The tests that follow are no test of
// the core, so the values are the defaults of the design written by hand.
//
// This file is no test: the bench runs only `*.test.js`.

const CSS = new URL('../css/', import.meta.url);

export const DEFAULTS = {
    'font-family': '"Literata", "Noto Serif", Georgia, serif',
    'heading-font-family': 'var(--reader-font-family)',
    'code-font-family': '"Adwaita Mono", "Source Code Pro", "DejaVu Sans Mono", monospace',
    'font-size': '18px',
    'line-height': '1.6',
    'paragraph-spacing': '1',
    'word-spacing': '0em',
    'letter-spacing': '0em',
    'column-width': '65',
    'margin': '24px',
    'text-align': 'start',
    'hyphens': 'auto',
    'wrap': 'wrap',
    'weight': '400',
};

/** The sheet of the settings: one `:root` rule of custom properties. */
export function settingsSheet(settings = {}) {
    const all = { ...DEFAULTS, ...settings };
    return `:root {\n${Object.entries(all).map(([k, v]) => `  --reader-${k}: ${v};`).join('\n')}\n}\n`;
}

const DARK = new Set(['dark', 'black']);

/**
 * Opens a page in an iframe of `width` by `height` and gives
 * `{frame, doc, win, root, close}` when the sheets and the page are loaded.
 *
 * - `bg`: the value of `data-bg`; `theme` is `data-theme`, by default the one
 *   that `bg` gives, and for `system` the light one.
 * - `layout`: `data-layout`; `indent` the class of the same name.
 * - `lang` and `dir` go on the root; `head` is the markup of the head of the
 *   article, `body` the markup of the body.
 * - `settings`: the properties to change; `measure` is `--reader-measure`
 *   (pixels), which the script of the page writes.
 */
export async function openPage({
    bg = 'light', theme, layout = 'scrolled', indent = false, lang = 'en', dir = 'ltr',
    width = 1000, height = 700, body = '', head = '', settings = {}, measure = 555,
} = {}) {
    const dataTheme = theme ?? (DARK.has(bg) ? 'dark' : 'light');
    const frame = document.createElement('iframe');
    frame.style.cssText = `position:fixed;left:0;top:0;border:0;width:${width}px;height:${height}px;`;
    const links = ['typography', 'themes', 'content']
        .map((name) => `<link rel="stylesheet" href="${new URL(`${name}.css`, CSS)}">`).join('');
    frame.srcdoc = `<!doctype html><html lang="${lang}" dir="${dir}" data-layout="${layout}" data-bg="${bg}" `
        + `data-theme="${dataTheme}"${indent ? ' class="indent"' : ''}><head><meta charset="utf-8">${links}</head>`
        + `<body><article>${head}<div class="reader-body">${body}</div></article></body></html>`;
    const loaded = new Promise((resolve) => frame.addEventListener('load', resolve, { once: true }));
    document.body.append(frame);
    await loaded;
    const win = frame.contentWindow;
    const doc = frame.contentDocument;
    const sheet = new win.CSSStyleSheet();
    sheet.replaceSync(settingsSheet(settings));
    doc.adoptedStyleSheets = [sheet];
    doc.documentElement.style.setProperty('--reader-measure', `${measure}px`);
    return { frame, doc, win, root: doc.documentElement, close: () => frame.remove() };
}

/**
 * The same page in the real thing: the shell of the page (`js/shell.js`), the
 * `foliate-view` and the paginator of foliate-js (`vendor/foliate-js`), with the
 * `style` and `open` commands that the app sends. The shell reads the three
 * sheets of `reader/css/`, puts them in the section when it loads, writes the
 * attributes of the root and tells the paginator the flow, the margin, the gap,
 * the columns and the width; this file only plays the app and serves the
 * article (an empty one of the bench, `articles/98.html`, is given the markup
 * of the test when it loads).
 *
 * Gives `{view, shell, renderer, doc, win, root, columns, size, close, lines}`:
 * `size` is the width of a page, `columns` the number in it, `renderer.pages`
 * the number of pages, and `lines()` every line of text as
 * `{text, column, page, top, bottom}` (`column` and `page` from 0).
 *
 * `bg`, `theme`, `layout`, `indent`, `lang`, `dir`, `head`, `body`, `settings`
 * as in `openPage`; `columnWidth` is the setting in characters and `margin`
 * the one in pixels; the view is `width` by `height`. With `article` (a number)
 * the article is `reader/tests/articles/<article>.html`, served with its policy,
 * and `head` and `body` are not used.
 */
export async function openReal({
    bg = 'light', theme, layout = 'paged', indent = false, lang = 'en', dir = 'ltr',
    width = 700, height = 420, body = '', head = '', settings = {}, columnWidth = 65, margin = 24, article = null,
} = {}) {
    const [{ start }, { createMemoryTransport }] = await Promise.all([import('../js/shell.js'), import('../js/transport-memory.js')]);
    await import('../vendor/foliate-js/view.js');
    const dataTheme = theme ?? (DARK.has(bg) ? 'dark' : 'light');

    const holder = document.createElement('div');
    holder.style.cssText = `position:fixed;left:0;top:0;width:${width}px;height:${height}px;`;
    const view = document.createElement('foliate-view');
    holder.append(view);
    document.body.append(holder);
    // Before the shell's own listener: the frame is empty until the article is written in it.
    if (article === null) {
        // The article of the test is the empty one, `articles/98.html`; what the test brings goes in when it loads.
        view.addEventListener('load', ({ detail: { doc } }) => {
            doc.documentElement.lang = lang;
            doc.documentElement.dir = dir;
            doc.body.innerHTML = `<article>${head}<div class="reader-body">${body}</div></article>`;
        });
    }
    const step = (name, promise) => {
        let timer;
        const stuck = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`stuck at ${name}`)), 5000); });
        return Promise.race([promise, stuck]).finally(() => clearTimeout(timer));
    };
    const transport = createMemoryTransport();
    const rootElement = document.createElement('div');
    const shell = await step('start', start({ transport, modules: [], createView: () => view, root: () => rootElement, log() {} }));
    await step('style', transport.deliver({
        v: 1, type: 'style', css: settingsSheet(settings),
        attrs: { layout, background: bg, theme: dataTheme, indent, margin, column_width: columnWidth },
    }));
    await step('open', transport.deliver({ v: 1, type: 'open', visit: 1, address: `lectern://reader/article/${article ?? 98}`, dir, language: lang }));
    // `open` may end before the section has loaded: wait for the document that is on show.
    let doc = null;
    for (let tries = 0; !doc && tries < 500; tries++) {
        doc = shell.view.renderer?.getContents?.()[0]?.doc ?? null;
        if (!doc) await new Promise((resolve) => setTimeout(resolve, 10));
    }
    if (!doc) throw new Error(`the section never loaded: ${JSON.stringify(transport.ofType('error'))}`);
    const win = doc.defaultView;
    await step('fontsChecked', shell.styler.fontsChecked);
    await step('fonts.ready', doc.fonts.ready);
    // The observers of the paginator draw the pages again: wait until the layout holds still
    // (no screen here, so no frames to wait for).
    const reading = () => `${view.renderer.pages}/${view.renderer.size}/${doc.documentElement.scrollWidth}/${doc.body.getBoundingClientRect().width}`;
    for (let still = 0, last = ''; still < 3;) {
        await new Promise((resolve) => setTimeout(resolve, 20));
        const now = reading();
        still = now === last ? still + 1 : 0;
        last = now;
    }

    const { renderer } = view;
    const columns = renderer.getAttribute('max-column-count') === '2' ? 2 : 1;
    return {
        view, shell, renderer, doc, win, root: doc.documentElement, columns,
        get size() { return renderer.size; },
        close() { view.close?.(); holder.remove(); },
        lines(root = doc.body) {
            const range = doc.createRange();
            const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT);
            const found = [];
            const stride = renderer.size / columns;
            while (walker.nextNode()) {
                const node = walker.currentNode;
                if (!node.textContent.trim()) continue;
                range.selectNodeContents(node);
                for (const rect of range.getClientRects()) {
                    if (rect.width === 0) continue;
                    const column = Math.floor(rect.left / stride);
                    found.push({ text: node.textContent.trim().slice(0, 24), column, page: Math.floor(column / columns), top: rect.top, bottom: rect.bottom });
                }
            }
            return found;
        },
    };
}

/** Writes what the paginator of foliate-js writes in a section of its own (`paginator.js`, `columnize`). */
export function paginate({ doc, win }, { columns = 1 } = {}) {
    const style = win.getComputedStyle(doc.documentElement);
    const margin = parseFloat(style.getPropertyValue('--reader-margin'));
    const measure = parseFloat(style.getPropertyValue('--reader-measure'));
    const width = win.innerWidth;
    const height = win.innerHeight;
    const column = Math.min(measure, width / columns - 2 * margin);
    const gap = width / columns - column;
    const important = (el, values) => {
        for (const [key, value] of Object.entries(values)) el.style.setProperty(key, value, 'important');
    };
    important(doc.documentElement, {
        'box-sizing': 'border-box', 'column-width': `${Math.trunc(column)}px`, 'column-gap': `${gap}px`,
        'column-fill': 'auto', height: `${height}px`, padding: `0 ${gap / 2}px`, overflow: 'hidden',
        'overflow-wrap': 'break-word', position: 'static', border: '0', margin: '0', 'max-height': 'none',
        'max-width': 'none', 'min-height': 'none', 'min-width': 'none', '-webkit-line-box-contain': 'block glyphs replaced',
    });
    important(doc.body, { 'max-height': 'none', 'max-width': 'none', margin: '0' });
    for (const el of doc.body.querySelectorAll('img, svg, video')) {
        important(el, { 'max-height': `${height - 96}px`, 'object-fit': 'contain', 'break-inside': 'avoid', 'box-sizing': 'border-box' });
    }
    return { width, height, column, gap };
}

/** The number of pages of a paginated page: the width of the columns over the width of the view. */
export function pageCount({ doc, win }) {
    return Math.ceil(doc.documentElement.scrollWidth / win.innerWidth - 0.001);
}

/** The page (from 0) of each line of text of `root`, as `{text, page, top}`, for the pages of `width`. */
export function linesByPage(page, root = page.doc.body) {
    const { doc, win } = page;
    const range = doc.createRange();
    const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const found = [];
    while (walker.nextNode()) {
        const node = walker.currentNode;
        if (!node.textContent.trim()) continue;
        range.selectNodeContents(node);
        for (const rect of range.getClientRects()) {
            if (rect.width === 0) continue;
            found.push({ text: node.textContent.trim().slice(0, 24), page: Math.floor((rect.left + win.scrollX) / win.innerWidth), top: Math.round(rect.top) });
        }
    }
    return found;
}

// --- Colours ----------------------------------------------------------------

/** `[r, g, b, a]` (0 to 255, a from 0 to 1) of a computed colour: `rgb()`, `rgba()` or `color(srgb ...)`. */
export function parseColor(text) {
    const numbers = (text.match(/-?\d*\.?\d+(?:e-?\d+)?%?/g) || []).map(Number.parseFloat);
    if (text.startsWith('color(srgb')) {
        const [r, g, b, a = 1] = numbers;
        return [r * 255, g * 255, b * 255, a];
    }
    if (text.startsWith('rgb')) {
        const [r, g, b, a = 1] = numbers;
        return [r, g, b, a];
    }
    throw new Error(`a colour that the bench cannot read: ${text}`);
}

/** `top` laid over `under`: both `[r, g, b, a]`, the result opaque when `under` is. */
export function over(top, under) {
    const a = top[3] + under[3] * (1 - top[3]);
    return [0, 1, 2].map((i) => (top[i] * top[3] + under[i] * under[3] * (1 - top[3])) / a).concat(a);
}

const channel = (v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
};
const luminance = ([r, g, b]) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);

/** The WCAG contrast ratio of two opaque colours. */
export function contrast(a, b) {
    const [high, low] = [luminance(a), luminance(b)].sort((x, y) => y - x);
    return (high + 0.05) / (low + 0.05);
}
