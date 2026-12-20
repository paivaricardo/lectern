// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// What an address in an article is, before anybody follows it. The text of an
// article is somebody else's, so the rule is short and shut: only an address
// that is a fragment of the article itself (`#note-3`) is ours to follow; any
// other that names a place (a scheme, or two slashes) goes to the app, which
// decides whether and how to open it; and what names no place at all (a
// relative path, which the article has nothing to be relative to) is dead.
//
// It is read as the browser reads it, so that nothing hides from the rule what
// the browser would still follow: the spaces and control characters around an
// address and the tabs and line breaks inside it are not part of it
// (`" java\tscript:x"` is `javascript:x`), the scheme has no case, and `\` is a
// slash.

// Leading and trailing C0 controls and spaces go; tabs and line breaks go everywhere (the URL standard).
const edges = /^[\u0000-\u0020]+|[\u0000-\u0020]+$/g;
const inside = /[\t\n\r]/g;

const SCHEME = /^[A-Za-z][A-Za-z0-9+.-]*:/;
const TWO_SLASHES = /^[/\\]{2}/;

/** The address as the browser would read it: no edges, no tab or line break. */
export function cleaned(raw) {
    return typeof raw === 'string' ? raw.replace(edges, '').replace(inside, '') : '';
}

/**
 * Says what an address is:
 *
 * - `{kind: 'internal', fragment}`: only a fragment of this article (`fragment`
 *   is the text after `#`, as written, maybe empty for the top);
 * - `{kind: 'external', href}`: it names a place (any scheme, `mailto:` and
 *   `javascript:` too, or two slashes, which take `https:`); `href` is the
 *   address as the standard writes it, with no control character, no tab, the
 *   scheme in lower case;
 * - `{kind: 'dead'}`: it is not text, it is empty, it is a path with nothing to
 *   be relative to, or it does not parse.
 *
 * It never throws, and nothing of the address reaches a selector.
 */
export function classify(raw) {
    const text = cleaned(raw);
    if (text === '') return { kind: 'dead' };
    if (text[0] === '#') return { kind: 'internal', fragment: text.slice(1) };
    let place;
    if (SCHEME.test(text)) place = text;
    else if (TWO_SLASHES.test(text)) place = `https:${text}`;
    else return { kind: 'dead' };
    try {
        return { kind: 'external', href: new URL(place).href };
    } catch {
        return { kind: 'dead' };
    }
}
