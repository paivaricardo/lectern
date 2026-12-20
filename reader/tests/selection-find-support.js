// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// What the tests of the selection and of the search share: a real foliate-js
// view with a book of one section, a fake `ctx` that records what the module
// sends, and a few articles. Not part of the page: `meson.build` leaves
// `reader/tests/` out of the package.

const never = () => {}

// Waits for `check()` to be true, looking again at each event of `target` that
// the caller names, or after a macrotask. Never for a time.
export const until = async (check, what = 'a state') => {
    for (let i = 0; i < 20000; i++) {
        const value = check()
        if (value) return value
        await new Promise(resolve => setTimeout(resolve, 0))
    }
    throw new Error(`${what} never came`)
}

// A `ctx` as the shell makes it, with what the tests need to look at it.
export const fakeCtx = view => {
    const sent = []
    const handlers = new Map()
    const ctx = {
        view,
        sent,
        send: message => { sent.push(message) },
        on: (type, handler) => {
            if (handlers.has(type)) throw new Error(`two handlers for ${type}`)
            handlers.set(type, handler)
        },
        log: never,
        // Gives a command to the module, as the shell does.
        command: command => handlers.get(command.type)?.(command),
        handles: type => handlers.has(type),
        of: type => sent.filter(m => m.type === type),
        // The next message of a type that has not been looked at yet.
        next: async type => {
            const at = ctx.cursor?.[type] ?? 0
            const message = await until(() => ctx.of(type)[at], `a ${type} message`)
            ctx.cursor = { ...ctx.cursor, [type]: at + 1 }
            return message
        },
        // Forgets what was sent, so that what comes next is what a step caused.
        forget: () => { sent.length = 0; ctx.cursor = {} },
    }
    return ctx
}

// The book of one section that foliate-js wants, in the shape of its README.
const makeBook = (html, language) => {
    const url = URL.createObjectURL(new Blob([html], { type: 'text/html' }))
    const section = {
        id: 's0',
        load: () => url,
        unload() {},
        createDocument: async () => new DOMParser().parseFromString(html, 'text/html'),
        size: html.length,
    }
    return {
        url,
        book: {
            sections: [section],
            dir: 'ltr',
            toc: [{ label: 'Article', href: 's0' }],
            metadata: { title: 'Article', language },
            rendition: { layout: 'reflowable' },
            resolveHref: () => ({ index: 0, anchor: doc => doc.body }),
            splitTOCHref: href => [href.split('#')[0], null],
            getTOCFragment: doc => doc.body,
            isExternal: href => /^https?:/.test(href),
        },
    }
}

// Opens `html` in a foliate-js view of `width` by `height` pixels. `flow` is
// `scrolled` or `paginated`; `columns` is the most columns of a page.
export const mount = async (html, { flow = 'scrolled', columns = 1, width = 900, height = 600, language = 'en' } = {}) => {
    await import('../vendor/foliate-js/view.js')
    const host = document.createElement('div')
    host.style.cssText = `position:fixed;left:0;top:0;width:${width}px;height:${height}px;background:#fff`
    const view = document.createElement('foliate-view')
    view.style.cssText = 'display:block;width:100%;height:100%'
    host.append(view)
    document.body.append(host)
    const { book, url } = makeBook(html, language)
    const loaded = new Promise(resolve => view.addEventListener('load', e => resolve(e.detail), { once: true }))
    await view.open(book)
    const renderer = view.renderer
    renderer.setAttribute('flow', flow)
    renderer.setAttribute('max-column-count', String(columns))
    renderer.setAttribute('max-inline-size', '555px')
    renderer.setAttribute('margin', '24px')
    renderer.setAttribute('gap', '6%')
    await view.goTo(0)
    const { doc } = await loaded
    const relocates = []
    renderer.addEventListener('relocate', e => relocates.push(e.detail))
    return {
        view, renderer, doc, host, relocates,
        frame: doc.defaultView.frameElement,
        close() {
            // The view stays in the page, out of sight: foliate-js has timers and
            // observers that look at its frame later, and a frame that is gone
            // is an error of the page, which fails the file.
            host.style.left = '-100000px'
        },
    }
}

// A window of the page's own document for the tests that need no view: the
// element is where the test writes its article.
export const plain = (html, css = '') => {
    const box = document.createElement('div')
    box.style.cssText = `position:absolute;left:10px;top:10px;width:300px;font:16px/20px serif;${css}`
    box.innerHTML = html
    document.body.append(box)
    return box
}

const LOREM = 'The quick brown fox jumps over the lazy dog while the reader turns a page and the light changes on the wall, and a long sentence goes on to fill the whole line. '

// The text of paragraph `n`, long enough for several lines.
export const paragraph = (n, times = 3) => `Paragraph ${n}. ${LOREM.repeat(times)}`

// An article with the styles it needs to be laid out the same way every time.
export const article = (body, { css = '', lang = 'en' } = {}) => `<!doctype html>
<html lang="${lang}"><head><meta charset="utf-8"><title>Test</title>
<style>
html { font: 18px/1.6 serif; }
body { margin: 0; }
p { margin: 0 0 1em; }
pre { margin: 1em 0; font: 15px/1.4 monospace; }
${css}
</style></head><body>${body}</body></html>`

// Many paragraphs, numbered.
export const longArticle = (paragraphs = 40, options) => article(
    Array.from({ length: paragraphs }, (_, i) => `<p id="p${i + 1}">${paragraph(i + 1)}</p>`).join('\n'),
    options)

// Selects from (`a`, `ao`) to (`b`, `bo`) in the document `doc`, as a drag would.
export const select = (doc, a, ao, b, bo) => {
    doc.getSelection().setBaseAndExtent(a, ao, b, bo)
}
