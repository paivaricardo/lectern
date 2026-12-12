<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Second look at TAR-040 (`a8691c8`)

Paused on 2026-12-12, at Ricardo's request, before it was finished. **Changes
requested**: the first two findings block the merge. Fixing them is not yet an
approval. The findings were closed afterwards, see "Closed" at the end; a reviewer
who did not write the code still has to approve it.

## Findings

1. **Blocks. A code block that holds only numbers vanishes** (`arrange.rs`: 40, 889,
   1365). `line-numbers` is the class that Prism puts on the whole `<pre>`.
   `<p>Saída:</p><pre class="line-numbers language-bash"><code>42</code></pre>` gives
   `Saída:`. Fix: never take a `pre` or a `code` for a line number, with a test.
2. **Blocks. The 4 MiB apply to the page as it came** (`markdown.rs`: 101), so a short
   article with 6 MB of embedded images, styles or scripts is `TooLarge`, though
   `balance` leaves 22 to 460 bytes of it. Fix: apply the limit to what `balance`
   writes, stop `balance` as soon as it passes, and keep a larger limit on the raw
   page. 360 embedded images of 9 kB still would not fit, as those attributes are under
   16 KiB: `balance` could drop `data:` in `src` and `srcset`, once TAR-041 says
   whether Readability needs a small one to know a lazy image.
3. **Should fix. An image in a button inside a `<figure>` is lost** (`buttons.rs`: 71).
   Keep a button with an image when it is in a figure; icons in other buttons still go.
4. Nits: a table without a header with rows `200` and `201` beside code loses the two
   numbers; `<pre>clique em <button>OK</button> agora</pre>` loses `OK`;
   `12 comentários` and `Comentar` come out joined; `<ol><li value="5">` starts at 1.

A button that stands alone as a title (an accordion) is dropped: a known limit, decided
by the manager, as no cheap signal tells it from a menu.

## What was checked

Six of the seven blocking points of the first review are fixed; the `<picture>` that took
122 s was read and not timed. The suite passed (151 tests). Four modes of the fuzzer, with
40,000 pages each: no panic, nothing unsafe, no word lost or repeated in the two that
count words.

## To go on

1. Fix 1, 2 and 3, each with a test.
2. Run the modes `rich`, `richmis` and `page` of the fuzzer, after planting a fault to
   prove that it sees one.
3. Run the hostile sizes again with the new measure, `<picture>` and formulas included.
4. Try `balance` with dom_smoothie on whole pages, and on pages that write its marks.
5. Break rules, then the real pages, then `make lint test`.

`_build/review/` of this worktree, which git ignores, has `setup.sh`, which makes the
harness in an empty folder, with the probe, the cases and the fuzzer's results.

## Closed

Each fix has a test that was seen failing first; the rules of every change were
broken once with `build-aux/mutate.py` (see "How it was checked").

1. **Finding 1, `6f888cb`.** A `<code>` is never the number of a line, and a
   `<pre>` only is the column of a table's cell inside the block (Rouge's). Prism's
   `line-numbers` stays the class of a number on any other element in the code.
   `a_code_block_that_holds_only_numbers_stays`.
2. **Finding 2, `7376dca`.** `balance_within(html, limit)` gives `None` as soon as
   what it writes is longer than the limit; `from_html` refuses the page as it
   came above `MAX_PAGE` (32 MiB) and what `balance` writes above `MAX_HTML`
   (4 MiB). Why 32 MiB is in the comment of `MAX_PAGE`: the time of `balance`
   is linear, the slowest page of 31.9 MiB takes 3.5 s and 66 MB (see 7). A short
   article with 6 MB of embedded images, styles, scripts, drawings or comments
   converts. `balance` still keeps `data:` attributes of less than 16 KiB
   (they are written, and count): dropping them waits for TAR-041, which says
   whether Readability needs a small one to know a lazy image. A side effect:
   a page that grows past 4 MiB when `balance` closes its tags (`<p>a` repeated
   for 4 MB) is refused, and was converted before.
3. **Finding 3, `c27f973`.** A button that holds an `<img>` and stands in a
   `<figure>` is not a control. `an_image_in_a_button_in_a_figure_stays`.
4. **`RAW_TEXT`** is `pub(in crate::content)` (in `7376dca`). `balance` is kept for
   TAR-041, with an `expect(dead_code)` outside the tests, as `from_html` now calls
   `balance_within`.
5. **Nits of finding 4.** Closed: `12 comentários` and `Comentar` (`d5975ec`: a
   space where a word of the text touches the label of a button) and
   `<li value="5">` (`eaa1a61`, and `4125f22` for the first child). Left, on
   purpose:
   - the table without a header with rows `200` and `201` beside code: a single
     number that goes on from the row above or below is read as a line number,
     as it is when it is one; nothing tells a status from a line, and a longer
     run of rows would be as ambiguous;
   - `<pre>clique em <button>OK</button> agora</pre>`: a button in code is the
     copy button, and some pages put one in each line, with text before and after.
6. **What the fuzzer found, `b64141d`.** ammonia removes with their content the
   elements named like SVG or MathML (`<mi>`, `<g>`, `<set>`), also outside
   `<svg>` and `<math>`, where a browser shows their text. A page gets there when
   a comment ends at the first `>` and takes the `<math>` (`<!x<math>`) or a tag
   name takes it (`<w2z<math>`). `balance` drops these tags (`foreign.rs`), and the
   text stays; `annotation` and `annotation-xml` go on with their content.
   About 1,100 pages in 40,000 of each of the fuzzer's `rich` modes lost a word
   before.

7. **Third review, adjustments.**
   - Time of `balance` on a hostile page: a page of 32 MiB that keeps 256
     elements open and repeats a tag that looks for its sibling or its end
     among them (`<h7>` 256 times, then `<h1>`; `<i>` 255 times, then `</b>`)
     took 40 s and 15 s: each tag read the names of up to 256 open elements.
     Each open element now carries its class, a bit for each rule, and its
     hash, found once; the searches compare bits for start and end tags. Same
     pages: 3.5 s and 2.6 s, 66 MB; `<div>` past the depth 1.8 s; the others
     less than 0.5 s. `MAX_PAGE` stays at 32 MiB, and its comment and the plan
     say these numbers.
   - `<li value>` after blank text between `<ol>` and `<li>` is the first item's
     (`<ol>\n<li value="5">`); `<ol start="3">\n<li value="1">` is 1.
   - `a_page_is_not_read_past_the_limit` no longer uses a clock: `balance_reading`
     says how far the tokens went. The end of the last `<svg>` is looked for at
     the first `<svg>` or `<math>`, not before the first token.
   - Rules that no test noticed, seen failing first: `|| is_foreign(tag)` with
     `beyond`, `.take(4)` of the button (2 and 400), `"td"` against `"th"` in
     the column of numbers; and, from the new run of `mutate.py`, where each
     search for an open element stops.
   - A hidden element that a block keeps open (`<a hidden>menu<div>x</a>text</div>`)
     no longer hides what follows its end: `arrange` does not hide an element
     that has a `<wbr data-ends>` of its own inside. A little too much may show
     (`menu`); the page is no longer lost. Footnotes are not touched.
   - The end tag of a dropped tag (`</mi>`) does not use up `beyond` (it was
     the redundant check removed by mistake in the first round).
   - `<xmp>` and the TeX script are escaped only where the text fits in what
     the limit leaves: 32 MiB of `&` used 549 MB, and uses 87 MB (the page
     and a copy).

## How it was checked

- The suite: `make lint test` green after the second merge of `stage-3` (775 tests
  in the core, 168 in the app, 5 doc tests); 168 of the core are of
  `content::markdown`.
- Rules broken: 44 in the first run, of which 32 were noticed; of the 12 left, 9
  got a test, 2 had their code simplified (`th` and `<picture>` were never needed)
  and 1 is the same program (`usize::MAX` against `1 << 30`). The second run, of
  what changed, had 21 rules: 15 noticed, 2 in code that was redundant and
  went away, 4 whose text did not fit the file. The third run, 10 of them,
  noticed all. A fourth run, of the lines of the third review: 50 rules, 33
  noticed at once; of the 17 left, 14 got a test (rerun: all noticed), 1 was code
  that did nothing (a filter on `wbr`, removed) and 2 are the calls of
  `escape_within`, which save memory and not text, see "To go on". The early stop
  of `balance` is now seen in how far the tokens went.
- The fuzzer, modes `rich`, `richmis`, `page` and `hostile`, 40,000 pages each, run
  again after the third review: no panic, nothing unsafe, `hostile` clean, and
  the `empty` and `LOST` of the hidden element with `data-ends` are gone; the
  rest is below. The run of the second review: A fault planted
  (the text `w3z` dropped) is seen by the three as `LOST`, one in the links
  (`javascript:` for `/x`) as `UNSAFE link`. On the fixed code: no panic and
  nothing unsafe. Not clean, as the fuzzer counts words:
  - `LOST`, 17 to 24 in 40,000: a footnote inside a heading takes the text of the
    heading with it, as the rule "the title of the notes goes with them"
    does (`<h3>w3z<li id=n1>...`);
  - `LOST` and `empty`, 7 and 3 in `richmis` and 3 and 1 in `page`, with no notes
    in the pages: an element that the page hides and ends after a block inside
    it, such as `<b style="display:none">a<p>b</b>c`. Closed in the third review:
    `arrange` does not hide an element with a `<wbr data-ends>` of its own;
  - `EXTRA`, 2 to 6: a page that writes `<x-math>` with text and a formula
    inside. `balance` has to let `x-math` through, or a second pass would not
    leave the page as it is;
  - `ORDER`, 1 to 2: words of a table that is not well formed, which the parser
    moves in front of it; no word is lost or repeated.
- Hostile sizes, release build, 145 shapes of 4.19 MB, `<picture>` and formulas
  among them: slowest 2.5 s (2.3 s before; the machine was busy), most memory 954 MB (the
  same on `a511019`), measured again after the classes of the open elements.
- `balance` with dom_smoothie (already in the tree, through `article_scraper`):
  the news, blog, encyclopedia, figure and parse fixtures, Wikipedia's "Elon Musk"
  (1.4 MB, 27,659 words), Hacker News and the turndown test page, from the htmd
  crate, and a copy of each with marks of `balance` written in the page (12 for
  each fixture, 300 for the others): `x-math`, `x-tex`, `x-note`, `x-md-block`,
  `data-noscript`, `data-ends`, `data-number`. Readability gives the same words
  and the same Markdown from the page, from the balanced page and from the page
  balanced twice, and a second pass changes nothing.
- No more than that: dom_smoothie was run only on those pages, and no real page
  of the ones the first review used was left on disk to run again.

## To go on

Known, and left as they are (the third review said not now):

1. A heading followed by a footnote loses the heading when the note is cited
   before it: `<h2>Title</h2><aside id="n1">note</aside><h3>Sub</h3>`. The fuzzer
   counts it as `LOST`, 16 to 19 in 40,000 pages.
2. A page that writes `<x-math>` itself (a mark of `balance`) is read as a formula.
3. `<p>a` repeated for 4 MB is `TooLarge`: each one is closed, and what `balance`
   writes is more than 4 MiB. It was converted before the limit moved.
4. An icon outside the photo of a button, in a `<figure>` that has a photo
   already, stays with the photo.
5. `<button>token</button>s`: a word that goes on after a button is apart from it.
6. An element hidden that a block keeps open shows the text up to its end tag
   (`menu` in `<a hidden>menu<div>x</a>text</div>`): showing a little too much
   is better than losing the article. One inside another with the same name
   (`<b hidden>a<b>c<p>x</b></b>text</p>`) still hides the text after it, as both
   marks point to the inner one.
7. The call sites of `escape_within` (`<xmp>` and the TeX script) are seen by no
   test, as what they save is memory and the result is the same; the function
   is tested.

The review itself, by someone who did not write this code, is the manager's.
