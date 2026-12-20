// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The text of an article as an index of characters, and what of it is on the
// screen (`plans/TAR-084.md`, part 3, "The algorithm"). A place is the number of
// a character in the text of the section, from 0 to `total`, so that it is the
// same in scrolled, paged and two columns, at any size of type, and it is what
// the phone's number is compared with.
//
// Two layers. `visibleOf(model)` is the algorithm and knows nothing of the DOM:
// it asks a model for the rectangle of a character and for the next one that
// paints something, so it is tested over layouts written by hand. `TextIndex`
// (below) is the DOM: the text nodes, the one-character `Range`s and the
// rectangles, with the scroll boxes of the page taken into account.

import {
    ELEMENT, nodeType, parentNode, localName, textOf, bounding, windowOf, frameElementOf,
} from './dom.js'

/**
 * What is on the screen, as one of:
 *
 * - `{kind: 'lines', place, seen, placeIndex, seenIndex, endInView}`: the first
 *   visible line starts at `placeIndex`, the last one ends at `seenIndex` (the
 *   last character of it), both also as a fraction of the text.
 * - `{kind: 'blank', side, endInView}`: the view has no text. `side` says where
 *   all of it is: `'after'` is a blank page after the text (the end is in view),
 *   `'before'` one before it.
 * - `{kind: 'empty'}`: the text has no character that paints anything.
 * - `{kind: 'gap'}`: there is text on both sides of the view and none in it: the
 *   place is the next text (`place`, `seen`, `placeIndex` and `seenIndex` of it,
 *   as for lines, and no `endInView`); or the view has no size: no place at all.
 *
 * `model` is `{total, rect(i), nextPainted(i, dir), area, scrolled, rtl}`:
 * `rect(i)` the rectangle of a painted character in the coordinates of `area`
 * (null when it paints nothing); `nextPainted(i, dir)` the first painted index
 * at or after `i` (`dir` 1) or at or before it (`dir` -1), or -1; `area` the
 * reading area `{left, right, top, bottom}`.
 */
export function visibleOf(model) {
    const { total } = model
    if (!(total > 0)) return { kind: 'empty' }
    const first = model.nextPainted(0, 1)
    const last = model.nextPainted(total - 1, -1)
    if (first < 0 || last < 0) return { kind: 'empty' }

    const axis = axisOf(model)
    if (!(axis.end > axis.start)) return { kind: 'gap' }

    // -1 before the reading area, 0 in it, 1 after it: by the middle of the
    // character, which is on the middle of its line.
    const sideOf = index => {
        const middle = axis.middle(model.rect(index))
        return middle <= axis.start ? -1 : middle >= axis.end ? 1 : 0
    }
    const sideAt = (index, dir) => {
        const painted = model.nextPainted(index, dir)
        return painted < 0 ? dir : sideOf(painted)
    }

    if (sideOf(first) > 0) return { kind: 'blank', side: 'before', endInView: false }
    if (sideOf(last) < 0) return { kind: 'blank', side: 'after', endInView: true }

    // Document order is monotone in the layout (a column, then its rows), so
    // the first character that is not before the area, and the last that is not
    // after it, are found by bisection: about forty rectangles for 20,000
    // characters.
    let low = first
    let high = last
    while (low < high) {
        const middle = low + ((high - low) >> 1)
        if (sideAt(middle, 1) >= 0) high = middle
        else low = middle + 1
    }
    const firstIn = model.nextPainted(low, 1)

    low = first
    high = last
    while (low < high) {
        const middle = low + ((high - low + 1) >> 1)
        if (sideAt(middle, -1) <= 0) low = middle
        else high = middle - 1
    }
    const lastIn = model.nextPainted(low, -1)

    // Text on both sides and none in view (a screen of one image): the place is
    // the next text, the first that is not before the view.
    if (firstIn < 0 || lastIn < 0 || lastIn < firstIn) return gapBefore(firstIn, total)
    if (sideOf(firstIn) !== 0 || sideOf(lastIn) !== 0) return gapBefore(firstIn, total)

    // The first and the last character whose middle is in the reading area: the
    // characters of a line share their middle, so these are the ends of the first
    // and of the last line that show.
    const placeIndex = firstIn
    const seenIndex = lastIn
    return {
        kind: 'lines',
        place: placeIndex / total,
        seen: (seenIndex + 1) / total,
        placeIndex,
        seenIndex,
        endInView: seenIndex >= last,
    }
}

/** `{kind: 'gap'}`, with the next text as its place when there is one. */
function gapBefore(next, total) {
    return next >= 0 ? { kind: 'gap', place: next / total, seen: next / total, placeIndex: next, seenIndex: next } : { kind: 'gap' }
}

/** The axis of reading: down when scrolled, along the columns when paged. */
function axisOf({ scrolled, rtl, area }) {
    if (scrolled) {
        return {
            start: area.top,
            end: area.bottom,
            middle: rect => (rect.top + rect.bottom) / 2,
        }
    }
    // Right to left, the columns run from the right: negate x so that reading
    // always goes up.
    if (rtl) {
        return {
            start: -area.right,
            end: -area.left,
            middle: rect => -(rect.left + rect.right) / 2,
        }
    }
    return {
        start: area.left,
        end: area.right,
        middle: rect => (rect.left + rect.right) / 2,
    }
}

// --- The DOM ---------------------------------------------------------------------

// The document of an article is somebody else's: these are the prototypes of the
// page's own realm, taken once, and called on the node (see `dom.js`).
const createRange = Document.prototype.createRange
const createTreeWalker = Document.prototype.createTreeWalker
const bodyOf = Object.getOwnPropertyDescriptor(Document.prototype, 'body').get
const setStart = Range.prototype.setStart
const setEnd = Range.prototype.setEnd
const selectNodeContents = Range.prototype.selectNodeContents
const rangeRects = Range.prototype.getClientRects
const nextNode = TreeWalker.prototype.nextNode
const getAttributeOf = Element.prototype.getAttribute
const scrollWidthOf = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollWidth').get
const clientWidthOf = Object.getOwnPropertyDescriptor(Element.prototype, 'clientWidth').get
const scrollHeightOf = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollHeight').get
const clientHeightOf = Object.getOwnPropertyDescriptor(Element.prototype, 'clientHeight').get

const SKIPPED = new Set(['script', 'style', 'noscript', 'template'])
const SHOW_ELEMENT = 0x1
const SHOW_TEXT = 0x4
const FILTER_ACCEPT = 1
const FILTER_SKIP = 3
const FILTER_REJECT = 2

/** A painted rectangle of a range, or null: the first one with an area. */
function firstRect(range) {
    for (const rect of Array.from(rangeRects.call(range))) {
        if (rect.width > 0 && rect.height > 0) return rect
    }
    return null
}

/**
 * The text of the section on show: its text nodes in document order (none of
 * `script`, `style`, `noscript` or `template`), numbered by the character.
 * The index is in UTF-16 units, as a JavaScript string is.
 */
export class TextIndex {
    #doc
    #nodes = []
    #starts = []
    #total = 0
    #rects = new Map()
    #paints = new Map()
    #boxes = new Map()

    constructor(doc) {
        this.#doc = doc
        const body = bodyOf.call(doc)
        if (!body) return
        const filter = {
            acceptNode: node => {
                if (nodeType(node) === ELEMENT) {
                    return SKIPPED.has(localName(node)) ? FILTER_REJECT : FILTER_SKIP
                }
                return textOf(node).length > 0 ? FILTER_ACCEPT : FILTER_SKIP
            },
        }
        const walker = createTreeWalker.call(doc, body, SHOW_ELEMENT | SHOW_TEXT, filter)
        for (let node = nextNode.call(walker); node; node = nextNode.call(walker)) {
            this.#starts.push(this.#total)
            this.#nodes.push(node)
            this.#total += textOf(node).length
        }
        this.#starts.push(this.#total)
    }

    get total() {
        return this.#total
    }

    get document() {
        return this.#doc
    }

    /** Forgets the rectangles: the layout changed. */
    invalidate() {
        this.#rects.clear()
        this.#paints.clear()
        this.#boxes.clear()
    }

    /** The index of the text node that holds character `index`. */
    nodeAt(index) {
        let low = 0
        let high = this.#nodes.length - 1
        while (low < high) {
            const middle = (low + high + 1) >> 1
            if (this.#starts[middle] <= index) low = middle
            else high = middle - 1
        }
        return low
    }

    /** A range of one character, `index` clamped to the text; null for a text with none. */
    rangeAt(index) {
        if (this.#total === 0) return null
        const at = Math.max(0, Math.min(this.#total - 1, Math.floor(index)))
        const k = this.nodeAt(at)
        const range = createRange.call(this.#doc)
        const offset = at - this.#starts[k]
        setStart.call(range, this.#nodes[k], offset)
        setEnd.call(range, this.#nodes[k], offset + 1)
        return range
    }

    /** The index of a point of the text (a text node and an offset into it); -1 when it is not in the text. */
    indexOf(node, offset) {
        const k = this.#nodes.indexOf(node)
        return k < 0 ? -1 : this.#starts[k] + offset
    }

    /** The rectangle of a character in the coordinates of the section, or null when it paints nothing. */
    rectOf(index) {
        if (index < 0 || index >= this.#total) return null
        if (this.#rects.has(index)) return this.#rects.get(index)
        const rect = firstRect(this.rangeAt(index))
        const own = rect && { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom }
        this.#rects.set(index, own)
        return own
    }

    /** Whether a text node paints anything: false lets a search step over all of it. */
    #nodePaints(k) {
        if (!this.#paints.has(k)) {
            const range = createRange.call(this.#doc)
            selectNodeContents.call(range, this.#nodes[k])
            this.#paints.set(k, firstRect(range) !== null)
        }
        return this.#paints.get(k)
    }

    /**
     * The first character at or after `index` (`dir` 1), or at or before it
     * (`dir` -1), that paints something; -1 when there is none. A text node
     * that paints nothing is stepped over whole, so a hidden block or a long run
     * of collapsed space has no limit.
     */
    nextPainted(index, dir) {
        let at = Math.floor(index)
        while (at >= 0 && at < this.#total) {
            const k = this.nodeAt(at)
            if (!this.#nodePaints(k)) {
                at = dir > 0 ? this.#starts[k + 1] : this.#starts[k] - 1
                continue
            }
            const low = this.#starts[k]
            const high = this.#starts[k + 1] - 1
            for (; at >= low && at <= high; at += dir) {
                if (this.rectOf(at)) return at
            }
        }
        return -1
    }

    /**
     * The nearest ancestor of the text node `k` that is a box of its own with
     * rows or columns that it hides (overflow other than `visible` and more
     * content than room), below the body; or null.
     */
    boxOf(k) {
        if (this.#boxes.has(k)) return this.#boxes.get(k)
        const body = bodyOf.call(this.#doc)
        let found = null
        for (let el = parentNode(this.#nodes[k]); el && el !== body && nodeType(el) === ELEMENT; el = parentNode(el)) {
            const style = getComputedStyle(el)
            if (style.overflowX === 'visible' && style.overflowY === 'visible') continue
            if (scrollWidthOf.call(el) > clientWidthOf.call(el) + 1
                || scrollHeightOf.call(el) > clientHeightOf.call(el) + 1) {
                found = el
                break
            }
        }
        this.#boxes.set(k, found)
        return found
    }

    /**
     * Where a place that falls in what a box hides goes: the first character of
     * the box. `index` itself when it is on a row that shows.
     */
    unhidden(index) {
        const rect = this.rectOf(index)
        if (!rect) return index
        const k = this.nodeAt(index)
        const box = this.boxOf(k)
        if (!box) return index
        const edge = bounding(box)
        const hidden = rect.right > edge.right + 1 || rect.left < edge.left - 1
            || rect.bottom > edge.bottom + 1 || rect.top < edge.top - 1
        if (!hidden) return index
        let first = k
        while (first > 0 && this.boxOf(first - 1) === box) first--
        return this.#starts[first]
    }

}

const indexes = new WeakMap()

/** The index of the text of `doc`, made once for each document. */
export function indexOfDocument(doc) {
    let index = indexes.get(doc)
    if (!index) {
        index = new TextIndex(doc)
        indexes.set(doc, index)
    }
    return index
}

/** The part of the number that a screen can hold: a margin that the paginator keeps in scrolled flow. */
const DEFAULT_MARGIN = 48

/**
 * The model of the layout that `visibleOf` reads, for the section on show in
 * `renderer`: the rectangles are in the viewport of the shell, so that the
 * reading area is the box that clips the article (foliate's `#container`),
 * inset by the margin at the top and the bottom when scrolled (its own visible
 * range does the same).
 */
export function domModel(index, renderer) {
    const doc = index.document
    const frame = frameElementOf(windowOf(doc))
    if (!frame) return null
    const container = clippingAncestor(frame)
    if (!container) return null
    index.invalidate()

    const scrolled = renderer.getAttribute('flow') === 'scrolled'
    const rtl = !scrolled && renderer.getAttribute('dir') === 'rtl'
    const edge = bounding(container)
    const margin = scrolled ? marginOf(renderer) : 0
    const area = {
        left: edge.left, right: edge.right,
        top: edge.top + margin, bottom: edge.bottom - margin,
    }
    const offset = bounding(frame)
    const clamp = (value, low, high) => Math.max(low, Math.min(high, value))

    const rect = i => {
        const raw = index.rectOf(i)
        if (!raw) return null
        const box = index.boxOf(index.nodeAt(i))
        let own = raw
        if (box) {
            // Text that a box hides sideways is on the screen by its box, so it
            // counts with the page that the box is on; rows it hides below go to
            // the box's bottom edge.
            const around = bounding(box)
            const top = clamp(raw.top, around.top, around.bottom)
            own = {
                left: around.left, right: around.right,
                top, bottom: clamp(raw.bottom, top, around.bottom),
            }
        }
        return {
            left: own.left + offset.left, right: own.right + offset.left,
            top: own.top + offset.top, bottom: own.bottom + offset.top,
        }
    }
    return {
        total: index.total,
        rect,
        nextPainted: (i, dir) => index.nextPainted(i, dir),
        area,
        scrolled,
        rtl,
    }
}

function marginOf(renderer) {
    const value = parseFloat(getAttributeOf.call(renderer, 'margin'))
    return Number.isFinite(value) ? value : DEFAULT_MARGIN
}

/**
 * The box that clips the article: the parent of the frame's parent in
 * foliate-js's paginator (`#container`, which scrolls), else the nearest
 * ancestor that clips.
 */
function clippingAncestor(frame) {
    const clips = el => {
        const style = getComputedStyle(el)
        return style.overflowX !== 'visible' || style.overflowY !== 'visible'
    }
    const parent = parentNode(frame)
    const grand = parent && parentNode(parent)
    if (grand && nodeType(grand) === ELEMENT && clips(grand)) return grand
    for (let el = parent; el && nodeType(el) === ELEMENT; el = parentNode(el)) {
        if (clips(el)) return el
    }
    return null
}
