// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// Folding of text for finding: no accents, no case, one space for any run of
// white space, no format characters (a soft hyphen, a zero width joiner). Marks
// come off only the letters of the scripts where a mark is an accent that the
// reader may leave out: Latin, Greek, Cyrillic, Hebrew and Arabic ("ano" finds
// "año", "har" finds "här"). In the others (the vowels of Devanagari and Thai, the
// jamo of Hangul) a mark or a part of a syllable is the word: "की" does not find
// "का" and "가" does not find "각"; they are compared whole, in NFC, with the case
// folded where there is one.
//
// A letter of those scripts and what goes with it (its marks, or the jamo of its
// syllable) are one group, and the group is composed as a whole: the jamo "ᄒ ᅡ ᆫ"
// and the syllable "한", the kana "か" with its voicing mark and "が", the nukta
// that follows "न" and the letter "ऩ" are each found by the other, and a match
// begins and ends where the whole group does. A group is of one string: what
// follows in another text node (a mark in an element of its own) is not in it.
//
// The text that comes out is only for comparing; what the reader sees is the text
// that went in, and every character that comes out remembers where it came
// from, so that a match is drawn over the original characters.
//
// Pure functions of strings: no document, no window. `find.js` feeds them the
// text nodes of the section.

// Letters that carry no accent that NFKD can take off, and that the collation of
// base letters still sees as the plain letter (or the two plain letters).
const OWN = new Map(
    Object.entries({
        '\u00df': 'ss',
        '\u00e6': 'ae',
        '\u0153': 'oe',
        '\u00f8': 'o',
        '\u0111': 'd',
        '\u00f0': 'd',
        '\u0142': 'l',
        '\u0127': 'h',
        '\u00fe': 'th',
        '\u03c2': '\u03c3',
    }),
);

const WHITE = /^\s$/u;
const MARK = /^\p{M}$/u;
const INVISIBLE = /^[\p{Cf}\p{Cc}]$/u;
const MARKS = /\p{M}/gu;
// The scripts whose marks are accents (and Common: digits and signs, which have no marks to speak of).
const ACCENTED =
    /^[\p{Script=Latin}\p{Script=Greek}\p{Script=Cyrillic}\p{Script=Hebrew}\p{Script=Arabic}\p{Script=Common}]$/u;

// The folding of one code point that is not ASCII, in the locale of the text:
// `{out, accented, lower}`. `out` is a string, '' for one that is not there, null for a
// combining mark (which follows the letter before it); `accented` is whether the
// code point is of a script whose marks are taken off; `lower` is the code point in
// lower case, as it goes into a group of a script that is compared whole.
const fold1 = (cp, locale, memo) => {
    let got = memo.get(cp);
    if (got !== undefined) return got;
    const s = String.fromCodePoint(cp);
    if (WHITE.test(s)) got = { out: ' ', accented: true };
    else if (INVISIBLE.test(s)) got = { out: '', accented: true };
    else if (MARK.test(s)) got = { out: null, accented: true };
    else {
        // Lower case first: in Turkish the dotted capital İ is an i, and the
        // dotless capital I is a dotless ı, which is another letter there.
        let t;
        try {
            t = s.toLocaleLowerCase(locale);
        } catch {
            t = s.toLowerCase();
        }
        const base = String.fromCodePoint(s.normalize('NFD').codePointAt(0));
        const accented = ACCENTED.test(base);
        let out = '';
        if (accented) {
            // and again after NFKD: the compatibility forms, such as a mathematical capital, come out as capitals
            t = t.normalize('NFKD').replace(MARKS, '').toLowerCase();
            for (const ch of t) out += OWN.get(ch) ?? ch;
            // a group of white space that NFKD made: a space
            if (/^\s+$/u.test(out)) out = ' ';
        } else out = t.normalize('NFC');
        got = { out, accented, lower: t };
    }
    memo.set(cp, got);
    return got;
};

// What a code point is in a Hangul syllable: a leading consonant (L), a vowel (V), a
// trailing consonant (T), or a syllable of its own that has no trailing one (LV) or has (LVT).
const hangul = (cp) => {
    if ((cp >= 0x1100 && cp <= 0x115f) || (cp >= 0xa960 && cp <= 0xa97c)) return 'L';
    if ((cp >= 0x1160 && cp <= 0x11a7) || (cp >= 0xd7b0 && cp <= 0xd7c6)) return 'V';
    if ((cp >= 0x11a8 && cp <= 0x11ff) || (cp >= 0xd7cb && cp <= 0xd7fb)) return 'T';
    if (cp >= 0xac00 && cp <= 0xd7a3) return (cp - 0xac00) % 28 === 0 ? 'LV' : 'LVT';
    return null;
};
// Whether a jamo goes on the syllable that has `before` as its last part.
const joinsSyllable = (before, now) => (now === 'V' && before === 'L') || (now === 'T' && (before === 'V' || before === 'LV'));

export class Folded {
    /** `locale` is a language tag (the article's); a tag that Intl refuses is `en`. */
    constructor(locale = 'en') {
        try {
            locale = Intl.getCanonicalLocales(locale)[0] ?? 'en';
        } catch {
            locale = 'en';
        }
        this.locale = locale;
        this.turkic = /^(tr|az)(-|$)/.test(locale);
        this.memo = new Map();
        this.text = '';
        // For each unit of `text`: where it starts and where it ends in the
        // string that it came from (-1 for a space that came from no string).
        this.starts = [];
        this.ends = [];
        // Where each string began in `text`: [{from, source}], in order.
        this.runs = [];
        this.lastSpace = true;
        // whether the last letter is of a script whose marks are taken off
        this.accented = true;
        this.runIndex = null;
    }

    get length() {
        return this.text.length;
    }

    /** Appends `str`, which belongs to `source` (anything: a text node). */
    add(str, source) {
        const { starts, ends, memo, locale } = this;
        let text = '';
        let group = -1; // the index in `starts` where the last code point's units begin
        // A letter of a script that is compared whole, and what has gone with it so far
        // (`raw`, in lower case): it is composed and written when something else begins.
        let held = null;
        const from = this.text.length;
        const base = starts.length;
        const flush = () => {
            if (!held) return;
            const out = held.single ? held.out : held.raw.normalize('NFC');
            for (let k = 0; k < out.length; k++) {
                starts.push(held.start);
                ends.push(held.end);
            }
            text += out;
            this.lastSpace = false;
            this.accented = false;
            group = -1;
            held = null;
        };
        for (let p = 0; p < str.length; ) {
            const cp = str.codePointAt(p);
            const len = cp > 0xffff ? 2 : 1;
            let out;
            let lower = null;
            let accented = true;
            if (cp < 0x80) {
                if (cp === 0x20 || (cp >= 9 && cp <= 13)) out = ' ';
                else if (cp < 0x20 || cp === 0x7f) out = '';
                else if (cp === 0x49 && this.turkic) ({ out } = fold1(cp, locale, memo));
                else out = cp >= 0x41 && cp <= 0x5a ? String.fromCharCode(cp + 32) : String.fromCharCode(cp);
            } else ({ out, accented, lower } = fold1(cp, locale, memo));
            if (out === null && !held && !this.accented) {
                // A mark with no letter before it in this string, after one of a script compared whole: it stays, as it is.
                out = String.fromCodePoint(cp);
                lower = out;
                accented = false;
            }
            if (held) {
                const kind = hangul(cp);
                // a mark, or the jamo that goes on the syllable, joins the group; a joiner is not there
                if (out === null || (!accented && joinsSyllable(held.kind, kind))) {
                    held.raw += out === null ? String.fromCodePoint(cp) : lower;
                    held.kind = kind;
                    held.end = p + len;
                    held.single = false;
                    p += len;
                    continue;
                }
                if (out === '') {
                    p += len;
                    continue;
                }
                flush();
            }
            if (!accented) {
                held = { raw: lower, out, kind: hangul(cp), start: p, end: p + len, single: true };
            } else if (out === null) {
                // A combining mark of an accented letter: it stays with the letter before it.
                if (group >= 0) for (let i = group; i < ends.length; i++) ends[i] = p + len;
            } else if (out === ' ') {
                if (!this.lastSpace) {
                    text += ' ';
                    starts.push(p);
                    ends.push(p + len);
                    group = starts.length - 1;
                    this.lastSpace = true;
                } else if (group >= 0 && text.length && text[text.length - 1] === ' ') {
                    ends[ends.length - 1] = p + len;
                }
            } else if (out !== '') {
                group = starts.length;
                for (let k = 0; k < out.length; k++) {
                    starts.push(p);
                    ends.push(p + len);
                }
                text += out;
                this.lastSpace = false;
                this.accented = true;
            }
            p += len;
        }
        flush();
        if (starts.length > base) this.runs.push({ from, source });
        this.text += text;
    }

    /** A boundary that is a space and belongs to no string (between two blocks). */
    space() {
        if (this.lastSpace) return;
        this.text += ' ';
        this.starts.push(-1);
        this.ends.push(-1);
        this.lastSpace = true;
    }

    /** Ends the text: no space at its end. */
    finish() {
        if (this.text.endsWith(' ')) {
            this.text = this.text.slice(0, -1);
            this.starts.pop();
            this.ends.pop();
            const last = this.runs[this.runs.length - 1];
            if (last && last.from >= this.text.length) this.runs.pop();
        }
        return this;
    }

    /**
     * The index in `text` of the first unit at or after `offset` of `source`, a
     * string that was added; -1 when `source` was never added, and the index of
     * the next string when nothing of it is at or after the offset.
     */
    indexAt(source, offset) {
        if (!this.runIndex) this.runIndex = new Map(this.runs.map((run, i) => [run.source, i]));
        const at = this.runIndex.get(source);
        if (at === undefined) return -1;
        const from = this.runs[at].from;
        let to = at + 1 < this.runs.length ? this.runs[at + 1].from : this.text.length;
        while (to > from && this.starts[to - 1] < 0) to--;
        let lo = from;
        let hi = to;
        while (lo < hi) {
            const mid = (lo + hi) >> 1;
            if (this.starts[mid] >= offset) hi = mid;
            else lo = mid + 1;
        }
        return lo === to && at + 1 < this.runs.length ? this.runs[at + 1].from : lo;
    }

    /**
     * The string and the offset in it for the unit `i` of `text`: its start
     * (`end` false) or its end (`end` true). A unit with no string gives null.
     */
    locate(i, end = false) {
        const offset = (end ? this.ends : this.starts)[i];
        if (offset === undefined || offset < 0) return null;
        // the last run that begins at or before i
        let lo = 0;
        let hi = this.runs.length - 1;
        while (lo < hi) {
            const mid = (lo + hi + 1) >> 1;
            if (this.runs[mid].from <= i) lo = mid;
            else hi = mid - 1;
        }
        return { source: this.runs[lo].source, offset };
    }
}

/** A query as it is looked for: folded, with no space at either end. */
export const foldQuery = (query, locale) => {
    const folded = new Folded(locale);
    folded.add(query, null);
    return folded.finish().text;
};
