// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// `visibleOf`: the first and the last visible line of a text, over a model of
// its layout (TAR-084, part 3, "The algorithm"). The real layout is tried in
// `position.test.js`; here the geometry is written by hand, so each rule has
// its own case.

import { test, assert, assertEqual } from './support.js'
import { layoutModel } from './fakes.js'
import { visibleOf } from '../js/text-index.js'

const LINE = 'abcdefghij klmnopqrst uvwxyz 0123456789.'.slice(0, 40) // 40 characters

/** `n` lines of 40 characters, stacked from `y = 0`, one column (scrolled). */
function scrolledLines(n, { top = 0 } = {}) {
    return Array.from({ length: n }, (_, row) => ({ text: LINE, x: 0, y: row * 20 - top }))
}

/** Lines in columns of `rows` lines, a column `width` wide, from the left. */
function columns(n, { rows = 10, width = 500, rtl = false, shift = 0, gap = 0 }) {
    return Array.from({ length: n }, (_, row) => {
        const column = Math.floor(row / rows)
        const x = column * (width + gap) - shift
        return { text: LINE, x: rtl ? -x + width - 10 : x, y: (row % rows) * 20 }
    })
}

test('scrolled: the place is the first line in view and the seen the end of the last', () => {
    // Twelve lines of 20 px, the view shows y 100 to 260: lines 5 to 12 are
    // there by their middle (110 .. 250).
    const lines = scrolledLines(30)
    const model = layoutModel({
        lines, scrolled: true,
        area: { left: 0, right: 500, top: 100, bottom: 260 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.kind, 'lines')
    assertEqual(seen.placeIndex, 5 * 40)
    assertEqual(seen.seenIndex, 12 * 40 + 39)
    assertEqual(seen.place, (5 * 40) / 1200)
    assertEqual(seen.seen, (12 * 40 + 40) / 1200)
    assertEqual(seen.endInView, false)
})

test('scrolled: a line whose middle is at the edge is outside, one past it is in', () => {
    const lines = scrolledLines(10)
    // The middle of line 3 is y 70: an area that starts at 70 leaves it out.
    const model = layoutModel({
        lines, scrolled: true,
        area: { left: 0, right: 500, top: 70, bottom: 150 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.placeIndex, 4 * 40)
    assertEqual(seen.seenIndex, 6 * 40 + 39) // the middle of line 6 is y 130; of 7, 150: out
})

test('scrolled: the end is in view when the last line is', () => {
    const model = layoutModel({
        lines: scrolledLines(10), scrolled: true,
        area: { left: 0, right: 500, top: 100, bottom: 300 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.endInView, true)
    assertEqual(seen.seen, 1)
})

test('paged, one column: the place is the first character of the page', () => {
    // Four pages of ten lines, 500 px wide, the view on the third.
    const model = layoutModel({
        lines: columns(40, { rows: 10, width: 500 }), scrolled: false,
        area: { left: 1000, right: 1500, top: 0, bottom: 200 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.placeIndex, 20 * 40)
    assertEqual(seen.seenIndex, 29 * 40 + 39)
    assertEqual(seen.endInView, false)
})

test('paged, two columns: both are in view', () => {
    const model = layoutModel({
        lines: columns(40, { rows: 10, width: 500 }), scrolled: false,
        area: { left: 500, right: 1500, top: 0, bottom: 200 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.placeIndex, 10 * 40)
    assertEqual(seen.seenIndex, 29 * 40 + 39)
})

test('paged, right to left: the first column is the one on the right', () => {
    // Columns run from the right edge (x 1000) towards the left: the first
    // page is at x 500 to 1000, the second at x 0 to 500.
    const lines = Array.from({ length: 20 }, (_, row) => ({
        text: LINE, x: 1000 - Math.floor(row / 10) * 500, y: (row % 10) * 20,
    }))
    const first = layoutModel({
        lines, scrolled: false, rtl: true,
        area: { left: 500, right: 1000, top: 0, bottom: 200 },
    })
    const a = visibleOf(first)
    assertEqual(a.placeIndex, 0)
    assertEqual(a.seenIndex, 10 * 40 - 1)
    const second = layoutModel({
        lines, scrolled: false, rtl: true,
        area: { left: 0, right: 500, top: 0, bottom: 200 },
    })
    const b = visibleOf(second)
    assertEqual(b.placeIndex, 10 * 40)
    assertEqual(b.seenIndex, 20 * 40 - 1)
    assertEqual(b.endInView, true)
})

test('a blank page after the text: the end is in view and no line is answered', () => {
    const model = layoutModel({
        lines: columns(20, { rows: 10, width: 500 }), scrolled: false,
        area: { left: 1000, right: 1500, top: 0, bottom: 200 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.kind, 'blank')
    assertEqual(seen.side, 'after')
    assertEqual(seen.endInView, true)
})

test('a blank page before the text: not the end, and no line is answered', () => {
    const model = layoutModel({
        lines: columns(20, { rows: 10, width: 500 }), scrolled: false,
        area: { left: -500, right: 0, top: 0, bottom: 200 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.kind, 'blank')
    assertEqual(seen.side, 'before')
    assertEqual(seen.endInView, false)
})

test('an article with no text is empty, and so is one that paints nothing', () => {
    const none = layoutModel({
        lines: [], scrolled: true, area: { left: 0, right: 500, top: 0, bottom: 200 },
    })
    assertEqual(visibleOf(none).kind, 'empty')
    const hidden = layoutModel({
        lines: [{ text: '\0'.repeat(300), x: 0, y: 0 }], scrolled: true,
        area: { left: 0, right: 500, top: 0, bottom: 200 },
    })
    assertEqual(visibleOf(hidden).kind, 'empty')
})

test('more than 400 characters in a row that paint nothing do not stop the search', () => {
    const lines = [
        ...scrolledLines(5),
        { text: '\0'.repeat(3000), x: 0, y: 0 },
        ...scrolledLines(5).map((line, i) => ({ ...line, y: 100 + i * 20 })),
    ]
    const model = layoutModel({
        lines, scrolled: true, area: { left: 0, right: 500, top: 0, bottom: 200 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.kind, 'lines')
    assertEqual(seen.placeIndex, 0)
    assertEqual(seen.seenIndex, 5 * 40 + 3000 + 5 * 40 - 1)
    assertEqual(seen.endInView, true)
})

test('text on both sides of the view and none in it is a gap, not a place', () => {
    // Two lines far above and two far below the view.
    const lines = [
        { text: LINE, x: 0, y: -500 }, { text: LINE, x: 0, y: -480 },
        { text: LINE, x: 0, y: 900 }, { text: LINE, x: 0, y: 920 },
    ]
    const model = layoutModel({
        lines, scrolled: true, area: { left: 0, right: 500, top: 0, bottom: 200 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.kind, 'gap')
    // The place of a screen with no text is the next text: the first line below it.
    assertEqual(seen.placeIndex, 80)
    assertEqual(seen.place, 80 / 160)
    assertEqual(seen.seenIndex, 80)
})

test('a view with no size answers nothing', () => {
    const model = layoutModel({
        lines: scrolledLines(5), scrolled: true,
        area: { left: 0, right: 500, top: 50, bottom: 50 },
    })
    assertEqual(visibleOf(model).kind, 'gap')
})

test('a wide table in paged flow counts whole once its box is on the page', () => {
    // Ten lines of text, then a table whose three rows are hidden sideways: their
    // rectangles take the box's (one column, y 200 to 260), then ten lines.
    const box = { left: 0, right: 500, top: 200, bottom: 260 }
    const lines = [
        ...columns(10, { rows: 10, width: 500 }),
        { text: LINE, x: 0, y: 200, box }, { text: LINE, x: 0, y: 220, box },
        { text: LINE, x: 0, y: 240, box },
    ]
    // The text was ten lines on page 0 (y 0 to 200) and the table lies below, as
    // a block of the same page.
    const model = layoutModel({
        lines, scrolled: false, area: { left: 0, right: 500, top: 0, bottom: 300 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.seenIndex, 13 * 40 - 1)
    assertEqual(seen.endInView, true)
})

test('the line that holds the first character is found from its first character on', () => {
    // The middle of the first character of a line is in the view and so is the
    // rest: the place is the start of that line, not of the one before.
    const model = layoutModel({
        lines: scrolledLines(10), scrolled: true,
        area: { left: 0, right: 500, top: 60, bottom: 200 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.placeIndex, 3 * 40)
})

test('it answers as a scan of every character does, for any view', () => {
    // The binary search is the claim: a scan with the same rule must agree on
    // 300 views of three layouts.
    const layouts = [
        { scrolled: true, lines: scrolledLines(120), view: n => ({ left: 0, right: 500, top: n * 7, bottom: n * 7 + 300 }) },
        { scrolled: false, lines: columns(120, { rows: 10, width: 500 }), view: n => ({ left: (n % 12) * 500, right: (n % 12) * 500 + 500, top: 0, bottom: 200 }) },
        { scrolled: false, lines: columns(120, { rows: 10, width: 500 }), view: n => ({ left: (n % 11) * 500, right: (n % 11) * 500 + 1000, top: 0, bottom: 200 }) },
    ]
    for (const layout of layouts) {
        for (let n = 0; n < 100; n++) {
            const model = layoutModel({ lines: layout.lines, scrolled: layout.scrolled, area: layout.view(n) })
            const found = visibleOf(model)
            const scan = scanAll(model)
            assertEqual(found.kind, scan.kind, `kind at ${n}`)
            if (found.kind === 'lines') {
                assertEqual(found.placeIndex, scan.placeIndex, `place at ${n}`)
                assertEqual(found.seenIndex, scan.seenIndex, `seen at ${n}`)
            }
        }
    }
})

test('a text of 200,000 characters takes a few hundred rectangles, not 200,000', () => {
    const lines = scrolledLines(5000)
    const model = layoutModel({
        lines, scrolled: true, area: { left: 0, right: 500, top: 40000, bottom: 40600 },
    })
    const seen = visibleOf(model)
    assertEqual(seen.kind, 'lines')
    assert(model.calls.rect < 400, `${model.calls.rect} rectangles`)
})

/** The same answer by looking at every character in the text. */
function scanAll(model) {
    const mid = rect => model.scrolled
        ? (rect.top + rect.bottom) / 2
        : model.rtl ? -(rect.left + rect.right) / 2 : (rect.left + rect.right) / 2
    const [start, end] = model.scrolled
        ? [model.area.top, model.area.bottom]
        : model.rtl ? [-model.area.right, -model.area.left] : [model.area.left, model.area.right]
    if (!(end > start)) return { kind: 'gap' }
    let first = -1
    let last = -1
    for (let i = 0; i < model.total; i++) {
        const rect = model.rect(i)
        if (!rect) continue
        const m = mid(rect)
        if (m > start && m < end) {
            if (first < 0) first = i
            last = i
        }
    }
    if (first < 0) {
        const painted = Array.from({ length: model.total }, (_, i) => i).filter(i => model.rect(i))
        if (!painted.length) return { kind: 'empty' }
        return { kind: mid(model.rect(painted[0])) >= end ? 'blank' : mid(model.rect(painted.at(-1))) <= start ? 'blank' : 'gap' }
    }
    return { kind: 'lines', placeIndex: first, seenIndex: last }
}
