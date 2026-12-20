// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The data of `reader/protocol/`: the numbers of `limits.json` against the ones that `protocol.js` has
// written (by name and by value), and every message of `golden/refused/` against the decoder. The page
// itself never reads these files: its policy would not let it, and they are not installed.

import { test, assert, assertEqual } from './support.js';
import { LIMITS, ProtocolError, decodeCommand, decodeMessage } from '../js/protocol.js';

const folder = new URL('../protocol/', import.meta.url);
const json = async (path) => (await fetch(new URL(path, folder))).json();

// `limits.json` name -> the name in `LIMITS`
const NAMES = {
    max_message_bytes: 'messageBytes',
    max_depth: 'depth',
    max_selection_chars: 'selectionChars',
    max_rects: 'rects',
    max_word_chars: 'wordChars',
    max_href_chars: 'hrefChars',
    max_key_chars: 'keyChars',
    max_note_spans: 'noteSpans',
    max_span_chars: 'spanChars',
    max_note_chars: 'noteChars',
    max_families: 'families',
    max_family_chars: 'familyChars',
    max_error_chars: 'errorChars',
    max_module_chars: 'moduleChars',
    max_query_chars: 'queryChars',
    max_css_chars: 'cssChars',
    max_margin: 'margin',
    max_column_width: 'columnWidth',
    max_visit: 'visit',
    max_language_chars: 'languageChars',
    max_id_digits: 'idDigits',
    max_pages: 'pages',
    max_matches: 'matches',
    max_coordinate: 'coordinate',
};

test('every limit of limits.json is one of the page, by name and by value, and the page has no other', async () => {
    const { version, ...limits } = await json('limits.json');
    assertEqual(version, 1);
    for (const [name, value] of Object.entries(limits)) {
        assert(name in NAMES, `limits.json has a limit that the page does not know: ${name}`);
        assertEqual(LIMITS[NAMES[name]], value, name);
    }
    for (const name of Object.keys(NAMES)) assert(name in limits, `${name} is not in limits.json`);
    // the page's own limits that are not on the list of the core: the errors and the css, which are not the protocol's rules
    const known = new Set(Object.values(NAMES));
    assertEqual(Object.keys(LIMITS).filter((name) => !known.has(name)), []);
});

/** Puts `value` at `path` of `object`, which the path says to exist. */
function put(object, path, value) {
    let at = object;
    for (const step of path.slice(0, -1)) at = at[step];
    at[path.at(-1)] = value;
}

/** What a `fill` of a refused file builds: a text, or an array, of the length that the file asks for. */
function build(entry, limits, limitName, extra) {
    const count =
        typeof entry.length === 'number'
            ? entry.length
            : limits[limitName] + (entry.length === 'limit+1' ? 1 : 0) + extra;
    if (entry.as === 'array') return Array.from({ length: count }, () => structuredClone(entry.with));
    const prefix = entry.prefix ?? '';
    return prefix + entry.with.repeat(Math.max(0, count - (entry.prefix_counts ? prefix.length : 0)));
}

function inputOf(file, limits, extra = 0) {
    if (file.text !== undefined) return file.text;
    const input = structuredClone(file.input);
    for (const entry of file.fill ?? []) put(input, entry.path, build(entry, limits, file.limit, extra));
    return JSON.stringify(input);
}

const decoderOf = (file) => (file.direction === 'command' ? decodeCommand : decodeMessage);

test('every message of golden/refused/ is refused by the decoder of the page, and the same file at the limit is read', async () => {
    const names = await json('golden/refused/index.json');
    const { version, ...limits } = await json('limits.json');
    assert(names.length >= 80, `${names.length} files`);
    const unrefused = [];
    const unread = [];
    for (const name of names) {
        const file = await json(`golden/refused/${name}`);
        const decode = decoderOf(file);
        let refused = false;
        try {
            decode(inputOf(file, limits));
        } catch (error) {
            refused = error instanceof ProtocolError;
        }
        if (!refused) unrefused.push(name);
        // a limit that was one past: one less must be read (when the file says the length by the limit)
        if (file.limit && file.fill?.some((entry) => entry.length === 'limit+1')) {
            try {
                decode(inputOf(file, limits, -1));
            } catch {
                unread.push(name);
            }
        }
    }
    assertEqual(unrefused, [], 'not refused');
    assertEqual(unread, [], 'refused at the limit');
});
