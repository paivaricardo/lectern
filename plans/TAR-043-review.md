<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Second look at TAR-043 (`a2bf0e3`)

Paused on 2026-12-12, at Ricardo's request, before it was finished. **Small changes
requested.** The fixes of the first review are good, and nothing they broke was found.
Line numbers are in `metrics.rs`.

## Findings

1. **An article that is mostly a list or a quote in English is "surely" English** (584).
   A title and a last line in Hebrew around five talk titles in English give `en`, left
   to right; it should be no answer for both. Lowering the quarter is not enough. Better:
   keep it, and also leave a doubt when the first line with letters is in the other
   script. The cost was two English texts that went from `en` to none.
2. **Among the other scripts, letters still decide.** A Chinese sentence about a Greek
   word gives `el`. Fix: the contest by words again, between Chinese or Japanese
   characters and the rest.
3. **Letters of no known script count as "other"** (𝑓, 𝐴, the ligature `ﬁ`), so an English
   text with formulas gets no language and no direction. Fix: no doubt when
   `detect_script(&other)` is `None`.
4. Nits: "8 MB take less than half a second" (567) is false for some scripts (1.5 s in
   Thai); a Japanese text with kanji only is `zh`, which comes from whatlang.

On 117 new texts, right / none / wrong: 63 / 39 / 15 today, 66 / 47 / 4 with the three
fixes; the direction goes from 6 wrong to 0. Two of the three sets were written to make
the rule err. The 466 Latin texts did not change.

## To go on

1. Apply findings 1 to 3, each with a test, and correct the sentence of nit 4.
2. Finish the rules: 33 of 58 ran. Three went unnoticed and need a test: the doubt from a
   fifth instead of a quarter; in doubt, the direction when the other script is unknown;
   whatlang reading all the words when Latin wins. From a clean tree:
   `python3 -B build-aux/mutate.py crates/lectern-core/src/content/metrics.rs content::metrics _build/review/rules-second-look.toml 34`
3. `make lint test`.
4. After TAR-040 is in `stage-3`: the shared `markdown::options()`, and the formulas out of
   the search text and of the count, together.

`_build/review/` of this worktree, which git ignores, has the 117 texts with the expected
answers (`fresh-texts.json`), the rules with their results, and the three fixes as a patch
that was never compiled (`prototype-not-compiled.patch`).

## Closed

The review of this round asked for adjustments to the fix of finding 3, made in the
note "After the round of adjustments" of `plans/TAR-043.md`.

Findings 1 to 3 and nit 4 are closed in `metrics.rs`, each test seen failing first:

1. A doubt also stays when the first line with letters is in the other script
   (`opens_in_other`: the first line that has a letter once its addresses are out,
   with as many words in the other script as in Latin or more). The quarter stays.
2. Among the others, the contest by words between the characters of Chinese and
   Japanese and the rest (`split_characters`); a tie goes to the characters.
3. The doubt asks that `whatlang::detect_script(&other)` know the script: letters
   of no script make none.
4. The sentence about 8 MB now says up to 1.5 s, with Thai the slowest. The
   Japanese text of kanji only that is `zh` stays: it comes from whatlang.

On the 117 fresh texts, right / none / wrong: 66 / 47 / 4, and 0 wrong directions
(105 right, 12 none). The 4 wrong: two Japanese texts that whatlang takes for
Chinese (a short title, kanji only), and two texts that have no language to give,
Hawaiian (`zu`) and Hindi in Latin letters (`jv`). Two English texts went from `en`
to none, the cost that finding 1 named. The 466 Latin texts were not run again (they
are not in `_build/review/`); the tests of Latin did not change.

The rules: the 23 of the new code and rules 34 to 58 of the list (25) were broken one
at a time. The three that the first round missed have a test now: the doubt from a fifth
(`a_fifth_of_the_words_in_another_script_is_no_doubt`), the direction in doubt when the
other script is unknown (`letters_of_no_script_are_no_doubt`), and whatlang reading all
the words when Latin wins (`the_letters_of_the_smaller_script_do_not_choose_the_script`).
Six more went unnoticed at first (2 of the new code, 4 of the list), got a test, and
then all turned a test red:

- the first line with letters, and not only the first line;
- the weight of the words in Latin in a first line ("Hello world שלום" is English);
- Latin up to U+02AF, and not only U+017F (Romanian);
- a letter of the other script that goes leaves a space (a digit between letters);
- a sign alone is no word (a danda);
- the end of a script is the first end tag with its own name.

The step that waits for TAR-040 is still open (`plans/TAR-043.md`).
