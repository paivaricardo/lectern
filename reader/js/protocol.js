// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The messages between the page and the app, written and read with the rules of
// `reader/PROTOCOL.md` and of `crates/lectern-core/src/reader/protocol.rs`. The
// two ends are one contract: the examples of `reader/protocol/golden/` are read
// by the tests of both, and a rule that changes here changes there.
//
// What comes in is hostile (the page shows somebody else's article, and the
// app's text is only as good as the app), and what goes out must be what the
// app will take. So both directions are rebuilt field by field from a table of
// what is allowed: a field that is not in the table is left behind, a field
// that breaks a rule is a typed `ProtocolError`, and nothing of the text that
// was refused is ever put in the error.

export const VERSION = 1;

/** The limits of PROTOCOL.md; characters are counted as the core counts them (code points). */
export const LIMITS = Object.freeze({
    messageBytes: 1 << 20,
    depth: 6,
    selectionChars: 50_000,
    rects: 64,
    wordChars: 128,
    hrefChars: 2048,
    keyChars: 32,
    noteSpans: 128,
    spanChars: 4_000,
    noteChars: 16_000,
    families: 16,
    familyChars: 128,
    errorChars: 2_000,
    moduleChars: 64,
    queryChars: 256,
    languageChars: 35,
    idDigits: 20,
    pages: 100_000,
    matches: 10_000,
    visit: Number.MAX_SAFE_INTEGER,
    coordinate: 1_000_000,
    cssChars: 128 * 1024,
    margin: 200,
    columnWidth: 200,
});

/** Every article of the reader is opened by an address that starts so, then its id. */
export const ARTICLE_PREFIX = 'lectern://reader/article/';

const UINT32_MAX = 0xffff_ffff;

/**
 * Why a message was refused. `rule` is `too-big`, `too-deep`, `malformed`,
 * `version`, `unknown-type` or `field`; for a `field`, `field` names it and
 * `problem` is `too-long`, `too-many`, `not-finite`, `out-of-range` or
 * `invalid`. The text says the rule and the field, never a value.
 */
export class ProtocolError extends Error {
    constructor(rule, field = null, problem = null) {
        super(field ? `the field \`${field}\` is refused: ${problem}` : `the message is ${rule}`);
        this.name = 'ProtocolError';
        this.rule = rule;
        this.field = field;
        this.problem = problem;
    }
}

const malformed = () => new ProtocolError('malformed');
const refuse = (field, problem) => new ProtocolError('field', field, problem);

// --- The rules of a field --------------------------------------------------------

const hasOwn = (object, key) => Object.prototype.hasOwnProperty.call(object, key);
const isObject = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);

const LONE_SURROGATE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/;
const CONTROL = /\p{Cc}/u;

function number(field, value, low, high) {
    if (typeof value !== 'number') throw malformed();
    if (!Number.isFinite(value)) throw refuse(field, 'not-finite');
    if (value < low || value > high) throw refuse(field, 'out-of-range');
    return value;
}

const unit = (field, value) => number(field, value, 0, 1);
const coordinate = (field, value) => number(field, value, -LIMITS.coordinate, LIMITS.coordinate);
const extent = (field, value) => number(field, value, 0, LIMITS.coordinate);

function uint(field, value) {
    if (typeof value !== 'number' || !Number.isInteger(value) || value < 0 || value > UINT32_MAX) {
        throw malformed();
    }
    return value;
}

function flag(field, value) {
    if (typeof value !== 'boolean') throw malformed();
    return value;
}

/** How many characters, counting one past `most` at the most: a hostile text is not walked whole. */
function countedUpTo(text, most) {
    let n = 0;
    // eslint-disable-next-line no-unused-vars
    for (const _ of text) {
        if (++n > most) break;
    }
    return n;
}

/** A text of at most `most` characters, with no NUL and no lone surrogate (it may be empty). */
function limited(field, value, most) {
    if (typeof value !== 'string') throw malformed();
    if (countedUpTo(value, most) > most) throw refuse(field, 'too-long');
    if (value.includes('\0') || LONE_SURROGATE.test(value)) throw refuse(field, 'invalid');
    return value;
}

function filled(field, value, most) {
    limited(field, value, most);
    if (value === '') throw refuse(field, 'invalid');
    return value;
}

/** A text that is not empty and has no control character: a key, an address. */
function addressLike(field, value, most) {
    filled(field, value, most);
    if (CONTROL.test(value)) throw refuse(field, 'invalid');
    return value;
}

const address = (field, value) => addressLike(field, value, LIMITS.hrefChars);

/** The schemes that an address that leaves the page may have; the page sends no other, the app takes no other. */
const SCHEMES = ['http', 'https', 'mailto'];

/** An address of the web or of a mail: `http`, `https` or `mailto` (in any case) with something after it, no other scheme. */
function webAddress(field, value) {
    address(field, value);
    const colon = value.indexOf(':');
    const scheme = colon < 0 ? '' : value.slice(0, colon).toLowerCase();
    if (!SCHEMES.includes(scheme) || colon === value.length - 1) throw refuse(field, 'invalid');
    return value;
}

function count(field, array, most) {
    if (!Array.isArray(array)) throw malformed();
    if (array.length > most) throw refuse(field, 'too-many');
    return array;
}

/** `value` must be one of the words. */
const oneOf = (words) => (field, value) => {
    if (typeof value !== 'string' || !words.includes(value)) throw malformed();
    return value;
};

// --- Objects, field by field -------------------------------------------------------

const REQUIRED = 'required';
const OPTIONAL = 'optional';
const FLAG = 'flag'; // default false: left out when false

/**
 * Rebuilds an object from the table of its fields: `[name, rule, mode]`. A field
 * that the table does not know is not copied (an unknown field is ignored, as
 * the protocol says). An optional field may be absent or `null`; a flag may be
 * absent and is left out when false, as the core writes it.
 */
function build(source, table) {
    if (!isObject(source)) throw malformed();
    const out = {};
    for (const [name, rule, mode] of table) {
        const there = hasOwn(source, name) && source[name] !== undefined;
        const value = there ? source[name] : undefined;
        if (mode === REQUIRED) {
            if (!there) throw malformed();
            out[name] = rule(name, value);
        } else if (mode === OPTIONAL) {
            if (!there || value === null) continue;
            out[name] = rule(name, value);
        } else {
            if (!there) continue;
            if (flag(name, value)) out[name] = true;
        }
    }
    return out;
}

const RECT = [
    ['x', coordinate, REQUIRED],
    ['y', coordinate, REQUIRED],
    ['width', extent, REQUIRED],
    ['height', extent, REQUIRED],
];
const rect = (field, value) => build(value, RECT.map(([name, rule, mode]) => [name, (_, v) => rule(field, v), mode]));

const PAGE = [
    ['page', uint, REQUIRED],
    ['pages', uint, REQUIRED],
];
function page(field, value) {
    const out = build(value, PAGE);
    if (out.pages === 0 || out.pages > LIMITS.pages) throw refuse('pages', 'out-of-range');
    if (out.page === 0 || out.page > out.pages) throw refuse('page', 'out-of-range');
    return out;
}

const SPAN = [
    ['text', (field, v) => limited('note', v, LIMITS.spanChars), REQUIRED],
    ['bold', flag, FLAG],
    ['italic', flag, FLAG],
    ['code', flag, FLAG],
    ['href', (field, v) => webAddress('note', v), OPTIONAL],
];
function note(field, value) {
    count('note', value, LIMITS.noteSpans);
    if (value.length === 0) throw refuse('note', 'invalid');
    let characters = 0;
    const spans = value.map((span) => {
        const out = build(span, SPAN);
        characters += countedUpTo(out.text, LIMITS.spanChars);
        return out;
    });
    if (characters > LIMITS.noteChars) throw refuse('note', 'too-long');
    return spans;
}

const TARGETS = {
    external: [['href', (f, v) => webAddress('href', v), REQUIRED]],
    internal: [['href', (f, v) => address('href', v), REQUIRED]],
    footnote: [
        ['href', (f, v) => address('href', v), REQUIRED],
        ['note', note, REQUIRED],
    ],
};
function target(field, value) {
    if (!isObject(value) || typeof value.kind !== 'string' || !hasOwn(TARGETS, value.kind)) {
        throw malformed();
    }
    return { kind: value.kind, ...build(value, TARGETS[value.kind]) };
}

function rects(field, value) {
    count('rects', value, LIMITS.rects);
    return value.map((one) => rect('rects', one));
}

function families(field, value) {
    count('families', value, LIMITS.families);
    if (value.length === 0) throw refuse('families', 'invalid');
    return value.map((family) => filled('families', family, LIMITS.familyChars));
}

function articleAddress(field, value) {
    if (typeof value !== 'string' || !value.startsWith(ARTICLE_PREFIX)) throw refuse(field, 'invalid');
    const id = value.slice(ARTICLE_PREFIX.length);
    if (!/^[0-9]+$/.test(id)) throw refuse(field, 'invalid');
    if (id.length > LIMITS.idDigits) throw refuse(field, 'too-long');
    return value;
}

function language(field, value) {
    if (typeof value !== 'string' || !/^[A-Za-z0-9-]+$/.test(value)) throw refuse(field, 'invalid');
    if (value.length > LIMITS.languageChars) throw refuse(field, 'too-long');
    return value;
}

function goTo(field, value) {
    if (typeof value === 'string') return oneOf(['next', 'previous', 'start', 'end'])(field, value);
    if (isObject(value) && hasOwn(value, 'place')) return { place: unit(field, value.place) };
    throw malformed();
}

/** A whole number from `low` to `high`. */
const whole = (low, high) => (field, value) => {
    if (typeof value !== 'number' || !Number.isInteger(value)) throw malformed();
    if (value < low || value > high) throw refuse(field, 'out-of-range');
    return value;
};

/** Which opening of which article: the app raises it by one at each `open`. */
const visitOf = whole(1, LIMITS.visit);

const ATTRS = [
    ['layout', oneOf(['scrolled', 'paged', 'two']), REQUIRED],
    ['background', oneOf(['system', 'light', 'sepia', 'dark', 'black']), REQUIRED],
    ['theme', oneOf(['light', 'dark']), REQUIRED],
    ['indent', flag, REQUIRED],
    ['margin', whole(0, LIMITS.margin), REQUIRED],
    ['column_width', whole(1, LIMITS.columnWidth), REQUIRED],
];
const attrs = (field, value) => build(value, ATTRS);

// --- The types ---------------------------------------------------------------------------

/** Each type: the table of its fields, and a `check` for what spans two fields. */
const MESSAGES = {
    ready: { fields: [] },
    relocate: {
        fields: [
            ['place', unit, REQUIRED],
            ['seen', unit, REQUIRED],
            ['page', page, OPTIONAL],
            ['end_in_view', flag, REQUIRED],
            ['moved', flag, FLAG],
            ['columns', whole(1, 2), REQUIRED],
            ['visit', visitOf, REQUIRED],
        ],
        check(out) {
            if (out.place > out.seen) throw refuse('seen', 'out-of-range');
        },
    },
    selection: {
        fields: [
            ['text', (f, v) => limited('text', v, LIMITS.selectionChars), REQUIRED],
            ['rects', rects, REQUIRED],
            ['collapsed', flag, REQUIRED],
            ['truncated', flag, FLAG],
            ['visit', visitOf, REQUIRED],
        ],
        check(out) {
            if (out.collapsed && !(out.text === '' && out.rects.length === 0)) {
                throw refuse('collapsed', 'invalid');
            }
        },
    },
    'context-menu': {
        fields: [
            ['x', coordinate, REQUIRED],
            ['y', coordinate, REQUIRED],
            ['on_selection', flag, REQUIRED],
            ['link', (f, v) => webAddress('link', v), OPTIONAL],
            ['word', (f, v) => filled('word', v, LIMITS.wordChars), OPTIONAL],
            ['visit', visitOf, REQUIRED],
        ],
    },
    key: {
        fields: [
            ['key', (f, v) => addressLike('key', v, LIMITS.keyChars), REQUIRED],
            ['ctrl', flag, FLAG],
            ['alt', flag, FLAG],
            ['shift', flag, FLAG],
            ['meta', flag, FLAG],
            ['repeat', flag, FLAG],
            ['visit', visitOf, REQUIRED],
        ],
    },
    link: {
        fields: [
            ['target', target, REQUIRED],
            ['rect', rect, OPTIONAL],
            ['visit', visitOf, REQUIRED],
        ],
    },
    'find-result': {
        fields: [
            ['id', uint, REQUIRED],
            ['index', uint, OPTIONAL],
            ['total', uint, REQUIRED],
            ['visit', visitOf, REQUIRED],
        ],
        check(out) {
            if (out.total > LIMITS.matches) throw refuse('total', 'out-of-range');
            if (out.index !== undefined && out.index >= out.total) throw refuse('index', 'out-of-range');
        },
    },
    'fonts-missing': { fields: [['families', families, REQUIRED], ['visit', visitOf, REQUIRED]] },
    error: {
        fields: [
            ['module', (f, v) => addressLike('module', v, LIMITS.moduleChars), OPTIONAL],
            ['text', (f, v) => filled('text', v, LIMITS.errorChars), REQUIRED],
            ['visit', visitOf, OPTIONAL],
        ],
    },
};

const COMMANDS = {
    open: {
        fields: [
            ['address', articleAddress, REQUIRED],
            ['language', language, OPTIONAL],
            ['dir', oneOf(['ltr', 'rtl']), REQUIRED],
            ['place', unit, OPTIONAL],
            ['visit', visitOf, REQUIRED],
        ],
    },
    wheel: {
        fields: [
            ['x', coordinate, REQUIRED],
            ['y', coordinate, REQUIRED],
            ['dx', coordinate, REQUIRED],
            ['dy', coordinate, REQUIRED],
            ['notch', flag, REQUIRED],
        ],
    },
    goto: { fields: [['to', goTo, REQUIRED]] },
    find: {
        fields: [
            ['id', uint, REQUIRED],
            ['query', (f, v) => filled('query', v, LIMITS.queryChars), REQUIRED],
            ['step', oneOf(['first', 'next', 'previous']), REQUIRED],
        ],
    },
    'find-clear': { fields: [] },
    'clear-selection': { fields: [] },
    caret: { fields: [['on', flag, REQUIRED]] },
    style: {
        fields: [
            ['css', (f, v) => limited('css', v, LIMITS.cssChars), REQUIRED],
            ['attrs', attrs, REQUIRED],
        ],
    },
};

const KINDS = { message: MESSAGES, command: COMMANDS };

/** The `type`s that the page may send, and the app may send. */
export const MESSAGE_TYPES = Object.freeze(Object.keys(MESSAGES));
export const COMMAND_TYPES = Object.freeze(Object.keys(COMMANDS));

/** Reads an object (no `v`) of a kind as the table says, or throws a `ProtocolError`. */
function normalize(object, kind) {
    const types = KINDS[kind];
    if (!isObject(object) || typeof object.type !== 'string') throw malformed();
    if (!hasOwn(types, object.type)) throw new ProtocolError('unknown-type');
    const { fields, check } = types[object.type];
    const out = { type: object.type, ...build(object, fields) };
    check?.(out);
    return out;
}

// --- Reading and writing --------------------------------------------------------------------

/** How deep the brackets of a JSON text go: a pass before the parser, which has a limit of its own. */
function depthOf(text) {
    let now = 0;
    let deepest = 0;
    let inString = false;
    let escaped = false;
    for (let i = 0; i < text.length; i++) {
        const c = text.charCodeAt(i);
        if (inString) {
            if (escaped) escaped = false;
            else if (c === 0x5c) escaped = true;
            else if (c === 0x22) inString = false;
            continue;
        }
        if (c === 0x22) inString = true;
        else if (c === 0x7b || c === 0x5b) deepest = Math.max(deepest, ++now);
        else if (c === 0x7d || c === 0x5d) now = Math.max(0, now - 1);
    }
    return deepest;
}

const encoder = new TextEncoder();

function tooBig(text) {
    // A UTF-16 unit is at least one byte, and at most three: the exact count only when it can matter.
    if (text.length > LIMITS.messageBytes) return true;
    if (text.length * 3 <= LIMITS.messageBytes) return false;
    return encoder.encode(text).length > LIMITS.messageBytes;
}

/** The fields that are whole numbers: written with a point or an exponent (`1.0`, `1e2`) they are refused as malformed. */
const WHOLE_FIELDS = new Set(['visit', 'id', 'index', 'total', 'page', 'pages', 'margin', 'column_width', 'columns']);

/**
 * The reviver of `JSON.parse`: it sees the source text of a number where the engine gives it (`context.source`), so that
 * `1.0` is not taken for `1`. An engine that does not give it reads both as the same number.
 */
function noPointInAWholeNumber(key, value, context) {
    if (WHOLE_FIELDS.has(key) && typeof value === 'number' && typeof context?.source === 'string' && /[.eE]/.test(context.source)) {
        throw malformed();
    }
    return value;
}

function decode(text, kind) {
    if (typeof text !== 'string') throw malformed();
    if (tooBig(text)) throw new ProtocolError('too-big');
    if (depthOf(text) > LIMITS.depth) throw new ProtocolError('too-deep');
    let parsed;
    try {
        parsed = JSON.parse(text, noPointInAWholeNumber);
    } catch (error) {
        throw error instanceof ProtocolError ? error : malformed();
    }
    if (!isObject(parsed)) throw malformed();
    if (typeof parsed.v !== 'number') throw malformed();
    if (parsed.v !== VERSION) throw new ProtocolError('version');
    return normalize(parsed, kind);
}

function encode(object, kind) {
    const out = normalize(object, kind);
    const text = JSON.stringify({ v: VERSION, ...out });
    if (tooBig(text)) throw new ProtocolError('too-big');
    return text;
}

/** What the app sent, as an object with no `v`, or a `ProtocolError`. */
export const decodeCommand = (text) => decode(text, 'command');
/** What the page sent (the tests of the page and the examples read it). */
export const decodeMessage = (text) => decode(text, 'message');
/** What the page sends: the text of the message, with `v`, or a `ProtocolError`. */
export const encodeMessage = (message) => encode(message, 'message');
/** What the app sends (the tests of the page use it). */
export const encodeCommand = (command) => encode(command, 'command');
