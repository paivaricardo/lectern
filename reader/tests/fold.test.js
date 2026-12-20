// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

import { test, assert, assertEqual } from './support.js'
import { Folded, foldQuery } from '../js/fold.js'

const fold = (s, locale) => foldQuery(s, locale)

test('accents and case fold to the plain lower case letter', () => {
    assertEqual(fold('Ação'), 'acao')
    assertEqual(fold('CAFÉ'), 'cafe')
    assertEqual(fold('naïve Zoë Ångström'), 'naive zoe angstrom')
    assertEqual(fold('Straße'), 'strasse')
    assertEqual(fold('Œuvre Æon Ørsted Łódź'), 'oeuvre aeon orsted lodz')
})

test('"ano" finds "año" and "har" finds "här": the accents of Latin, Greek, Cyrillic, Hebrew and Arabic go', () => {
    assertEqual(fold('a\u00f1o'), 'ano');
    assertEqual(fold('h\u00e4r'), 'har');
    assertEqual(fold('\u03ac\u03bd\u03b8\u03c1\u03c9\u03c0\u03bf\u03c2'), fold('\u03b1\u03bd\u03b8\u03c1\u03c9\u03c0\u03bf\u03c3'));
    assertEqual(fold('\u0439'), '\u0438');
    // Hebrew points and Arabic vowel signs
    assertEqual(fold('\u05e9\u05c1\u05b8\u05dc\u05d5\u05b9\u05dd'), fold('\u05e9\u05dc\u05d5\u05dd'));
    assertEqual(fold('\u0643\u0650\u062a\u064e\u0627\u0628'), fold('\u0643\u062a\u0627\u0628'));
});

test('in the other scripts a mark or a part of a syllable is the word, and is compared whole', () => {
    // Devanagari: the vowel sign is the difference between "की" and "का"
    assert(fold('\u0915\u0940') !== fold('\u0915\u093e'));
    assertEqual(fold('\u0915\u0940'), '\u0915\u0940');
    assert(fold('\u092e\u0947\u0930\u093e') !== fold('\u092e\u0930\u0940'));
    // Thai: "กิน" is not "กน"
    assertEqual(fold('\u0e01\u0e34\u0e19'), '\u0e01\u0e34\u0e19');
    assert(fold('\u0e01\u0e34\u0e19') !== fold('\u0e01\u0e31\u0e19'));
    // Hangul: a syllable is not its first jamo
    assertEqual(fold('\uac00'), '\uac00');
    assert(fold('\uac00') !== fold('\uac01'));
    // Tamil, Bengali
    assert(fold('\u0b95\u0bbf') !== fold('\u0b95\u0bc1'));
    assert(fold('\u0995\u09bf') !== fold('\u0995\u09be'));
});

// A text written composed and written decomposed is the same text: each pair is [composed, decomposed].
const WRITTEN_TWICE = {
    Hangul: ['\ud55c\uad6d\uc5b4', '\u1112\u1161\u11ab\u1100\u116e\u11a8\u110b\u1165'],
    'kana with a voicing mark': ['\u304c\u304e', '\u304b\u3099\u304d\u3099'],
    'Devanagari, a letter with a nukta': ['\u0929\u092e', '\u0928\u093c\u092e'],
    Bengali: ['\u0995\u09cb\u09a8', '\u0995\u09c7\u09be\u09a8'],
    Tamil: ['\u0b95\u0bca\u0b9f\u0bc1', '\u0b95\u0bc6\u0bbe\u0b9f\u0bc1'],
    Myanmar: ['\u1026\u1038', '\u1025\u102e\u1038'],
};

test('in the scripts that are compared whole, a text written composed finds one written decomposed, and the other way round', () => {
    for (const [name, [composed, decomposed]] of Object.entries(WRITTEN_TWICE)) {
        assert(composed !== decomposed, name);
        assertEqual(fold(decomposed), fold(composed), name);
        assertEqual(fold(composed), composed.toLowerCase().normalize('NFC'), name);
    }
});

test('a Hangul syllable written in jamo is the syllable, and not the one that has fewer of them', () => {
    assertEqual(fold('\u1100\u1161'), fold('\uac00'));
    assertEqual(fold('\u1100\u1161\u11a8'), fold('\uac01'));
    assertEqual(fold('\uac00\u11a8'), fold('\uac01'), 'a syllable and a final consonant');
    assert(fold('\u1100\u1161') !== fold('\uac01'));
    assert(fold('\u1100') !== fold('\uac00'));
    assert(fold('\u1100\u1161\u11a8') !== fold('\uac00'));
    // two syllables in a row are two groups: the consonant that begins one is not the end of the one before
    assertEqual(fold('\u1100\u1161\u1100\u1161'), fold('\uac00\uac00'));
});

test('the place of a group is the place of the whole of it, whichever way it is written', () => {
    const hangul = new Folded();
    hangul.add('\u1112\u1161\u11ab\u1100\u1161', 'a'); // "한" in three jamo, and "가" in two
    assertEqual(hangul.finish().text, '\ud55c\uac00');
    assertEqual(hangul.locate(0), { source: 'a', offset: 0 });
    assertEqual(hangul.locate(0, true), { source: 'a', offset: 3 });
    assertEqual(hangul.locate(1), { source: 'a', offset: 3 });
    assertEqual(hangul.locate(1, true), { source: 'a', offset: 5 });
    const bengali = new Folded();
    bengali.add('\u0995\u09c7\u09be\u09a8', 'b'); // a letter and two vowel signs that compose to one, then a letter
    assertEqual(bengali.finish().text, '\u0995\u09cb\u09a8');
    assertEqual(bengali.locate(0), { source: 'b', offset: 0 });
    assertEqual(bengali.locate(0, true), { source: 'b', offset: 3 });
    assertEqual(bengali.locate(1), { source: 'b', offset: 0 });
    assertEqual(bengali.locate(1, true), { source: 'b', offset: 3 });
    assertEqual(bengali.locate(2), { source: 'b', offset: 3 });
    assertEqual(bengali.locate(2, true), { source: 'b', offset: 4 });
    // a letter that NFC leaves as two (a nukta letter of the table of exclusions): both are the whole group
    const nukta = new Folded();
    nukta.add('\u0958', 'c');
    assertEqual(nukta.finish().text, '\u0915\u093c');
    assertEqual(nukta.locate(0), { source: 'c', offset: 0 });
    assertEqual(nukta.locate(1, true), { source: 'c', offset: 1 });
    assertEqual(nukta.locate(0, true), { source: 'c', offset: 1 });
});

test('a joiner inside a group does not end it', () => {
    // a zero width joiner is not there, and the nukta after it is still the nukta of the letter before it
    assertEqual(fold('\u0928\u200d\u093c'), fold('\u0929'));
    assertEqual(fold('\u1112\u200d\u1161\u200d\u11ab'), fold('\ud55c'));
});

test('a mark that begins another string, after a letter of a script compared whole, is kept as it is', () => {
    // a vowel sign in an element of its own, as `<span>क</span><span>ी</span>` has it
    const f = new Folded();
    f.add('\u0915', 1);
    f.add('\u0940', 2);
    assertEqual(f.finish().text, '\u0915\u0940');
    assertEqual(f.locate(1), { source: 2, offset: 0 });
    // but after a Latin letter it is an accent, and goes
    const g = new Folded();
    g.add('e', 1);
    g.add('\u0301', 2);
    assertEqual(g.finish().text, 'e');
});

test('where a script has case it is folded: Armenian, Georgian', () => {
    assertEqual(fold('\u0531\u0575\u0532'), fold('\u0561\u0575\u0562'));
});

test('a mark in the middle of a kept script does not take the next Latin letter with it', () => {
    // "की" then "a\u0301": the first mark stays, the second goes
    const f = new Folded();
    f.add('\u0915\u0940 a\u0301', 1);
    assertEqual(f.finish().text, '\u0915\u0940 a');
});

test('a letter written decomposed folds like the one written whole', () => {
    assertEqual(fold('e\u0301'), fold('\u00e9'))
    assertEqual(fold('A\u030a'), 'a')
})

test('ligatures and compatibility forms fold to their letters', () => {
    assertEqual(fold('\ufb01nal'), 'final')
    assertEqual(fold('x\u00b2'), 'x2')
    assertEqual(fold('\uff21\uff22'), 'ab')
})

test('white space of every kind is one space, and none at the ends', () => {
    assertEqual(fold('  a \n\t b\u00a0\u00a0c\u2003d  '), 'a b c d')
    assertEqual(fold('   '), '')
})

test('format characters are not there: a soft hyphen, a zero width space', () => {
    assertEqual(fold('extra\u00adordinary'), 'extraordinary')
    assertEqual(fold('a\u200bb\u200dc'), 'abc')
})

test('the locale decides the case of the letters that differ', () => {
    // in Turkish the capital I is a dotless i, and the dotted capital İ is an i
    assertEqual(fold('I', 'tr'), '\u0131')
    assertEqual(fold('I', 'en'), 'i')
    assertEqual(fold('İ', 'tr'), 'i')
    assertEqual(fold('İ', 'en'), 'i')
    // a tag that Intl refuses does not throw
    assertEqual(fold('Ação', 'not a tag!'), 'acao')
})

test('the greek final sigma is the sigma', () => {
    assertEqual(fold('ΛΟΓΟΣ'), fold('λόγος'))
})

test('every folded unit knows where it came from, in the original text', () => {
    const f = new Folded()
    f.add('Caf\u00e9 au', 'a')
    const t = f.finish().text
    assertEqual(t, 'cafe au')
    const e = f.locate(3)
    assertEqual(e, { source: 'a', offset: 3 })
    assertEqual(f.locate(3, true), { source: 'a', offset: 4 })
    // the end of "au" is the end of the string
    assertEqual(f.locate(t.length - 1, true), { source: 'a', offset: 7 })
})

test('a combining mark after the letter is inside the end of the match', () => {
    const f = new Folded()
    f.add('re\u0301sume\u0301!', 'a')
    assertEqual(f.finish().text, 'resume!')
    // "e" followed by U+0301: the end is after the mark
    assertEqual(f.locate(1, true), { source: 'a', offset: 3 })
    assertEqual(f.locate(5, true), { source: 'a', offset: 8 })
})

test('a letter that folds to two keeps one place for both', () => {
    const f = new Folded()
    f.add('Stra\u00dfe', 'a')
    assertEqual(f.finish().text, 'strasse')
    assertEqual(f.locate(4), { source: 'a', offset: 4 })
    assertEqual(f.locate(5), { source: 'a', offset: 4 })
    assertEqual(f.locate(5, true), { source: 'a', offset: 5 })
})

test('several strings join, and a place says which one it is', () => {
    const f = new Folded()
    f.add('foo', 1)
    f.add('Bar', 2)
    f.add('', 3)
    f.add('baz', 4)
    assertEqual(f.finish().text, 'foobarbaz')
    assertEqual(f.locate(2), { source: 1, offset: 2 })
    assertEqual(f.locate(3), { source: 2, offset: 0 })
    assertEqual(f.locate(6), { source: 4, offset: 0 })
    assertEqual(f.locate(8, true), { source: 4, offset: 3 })
})

test('white space across strings is still one space, and a block boundary is one too', () => {
    const f = new Folded()
    f.add('end ', 1)
    f.add(' start', 2)
    assertEqual(f.finish().text, 'end start')
    const g = new Folded()
    g.add('one', 1)
    g.space()
    g.space()
    g.add('two', 2)
    assertEqual(g.finish().text, 'one two')
    // the space between blocks has no place of its own
    assertEqual(g.locate(3), null)
    assertEqual(g.locate(4), { source: 2, offset: 0 })
})

test('astral characters stay whole, and a lone surrogate does not throw', () => {
    const f = new Folded()
    f.add('a\u{1d400}b\ud800c', 1)
    const t = f.finish().text
    assert(t.startsWith('a') && t.endsWith('c'), t)
    // 𝐀 (mathematical bold A) is a plain a after NFKD
    assertEqual(t.slice(0, 3), 'aab')
    assertEqual(f.locate(1, true), { source: 1, offset: 3 })
})

test('the end of a text that ends in white space is the last letter', () => {
    const f = new Folded()
    f.add('word   ', 1)
    assertEqual(f.finish().text, 'word')
    assertEqual(f.locate(3, true), { source: 1, offset: 4 })
})

test('folding 200,000 characters, with the time in the log', () => {
    const word = 'Cora\u00e7\u00e3o, \u00e1gua e \u00e7ucar; '
    const f = new Folded('pt')
    const t0 = performance.now()
    f.add(word.repeat(Math.ceil(200000 / word.length)), 1)
    const ms = performance.now() - t0
    assert(f.length > 150000)
    console.log(`folding 200,000 characters: ${Math.round(ms)} ms`)
})

