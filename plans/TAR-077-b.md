<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# TAR-077 part B: one whole tour of the app, and large libraries

Proof that a person can live one day in the app and lose nothing. The tests run
the whole window (`Window`, the real list, reader, sidebar, Preferences and
status) over the real core and the fake Instapaper, on a library in a file, so
that the app can be closed and opened again. After each step they look at three
places: the **screen** (titles, sidebar counts, status lines, toast, open page),
the **library** (what the core says about the rows and the place) and the
**server** (the record of the fake: exactly the calls that were told, none twice,
none missing). The core and the fake share one clock that the test moves.

Code: `crates/lectern-gtk/src/window/tour_tests.rs` (the tour) and
`crates/lectern-gtk/src/window/tour_tests/sizes.rs` (the sizes).

## The harness

- `World` owns the fake server, the keyring, the folder with the library file
  and the runtime. `open_core` opens the core as the app does; `close_core`
  closes it. `Tour` is one window over one core, with three kinds of readers
  (`titles`, `sidebar`, `status_lines`, `toast`, `open`; `row`, `shelves`,
  `place_of`; `told`, `pulls`, `parses`) and the person's actions (a key, the
  token pasted in Preferences, `select`, `read_to`, `touch_the_page`, the
  network, another device, close and open again).
- `told()` is the record since the last look, and it moves the look: each step
  asks for what the server heard _in that step_, rendered as `archive 2`,
  `like 3`, `folder 7 1`, `progress 4 40%`, `pull` and so on.
- The network is driven through the system's `NetworkMonitor` (the banner of the
  list owns it and tells the core), not through the core, as in the app.
- The holds of the core (10 s for a deletion, 2 s of debounce for a push) are
  crossed by moving the clock and by Ctrl+R (Sync Now).

## The steps of the tour and what proves each

| Step | Test | What proves it |
| --- | --- | --- |
| 1. No account: the list is empty, the status says "Not connected" | `the_first_sync_fills_the_library_and_a_read_that_stops_keeps_its_place` | screen: no rows; server: no call |
| 2. Connect with a token: the first sync fills the library, once | same | screen: four rows in order, counts 4/1/1/1; library: the same; server: `me`, `folders`, `tags`, `pull` and the texts, nothing else |
| 3. Read to 40% and leave; come back | same | library: the place; server: one `progress 40%` and no echo; screen: the page resumes there |
| 4. Search: the server hears nothing | same | screen: the result; server: unchanged |
| 5. Archive and Favorite, each undone | `archive_and_favorite_each_go_once_and_each_undo_goes_once` | each change goes once on the next cycle; a change undone before the sync cancels and goes never; undone after, goes back once |
| 6. Tag and move to a folder, each undone | `a_tag_and_a_move_each_go_once_and_each_undo_goes_once` | the same three places, with the tag popover and the move menu |
| 7. Delete, undo within the 10 s hold, and undo after the delete was sent | `a_deletion_is_held_back_and_its_undo_after_it_was_sent_saves_the_article_again` | within the hold the server never hears of it; after, Undo saves it again (toast, article on top) |
| 8. Save an address; the network goes and comes back three times with a change in each | `an_address_is_saved_and_goes_once_and_the_network_that_leaves_holds_each_change_for_its_return` | `status.waiting` counts what waits; each change goes once on the return |
| 9. Another device changes the same things | `another_device_changes_the_same_things_and_nothing_goes_back_to_it` | screen and library follow the pull; server: only reads (a pull never echoes) |
| 10. Two devices change one article | `two_devices_that_change_the_same_article_end_with_the_same_article` | library and server agree at the end |
| 11. The other device moves the place of an open page | `a_page_that_the_person_touched_is_not_moved_by_the_other_device_and_a_band_offers_the_place` | untouched page moves by itself; touched page stays and a band offers "Go There" |
| 12. The text of an open article changes by the sync | `the_text_and_the_title_of_the_article_that_is_open_follow_the_sync_and_keep_the_place` | an archived article opened offline says "Not Downloaded Yet"; back online the text comes by itself from one `parse`; a title renamed on the phone shows on the page and in the list and the place stays |
| 13. Close and open again with changes waiting | `closing_with_changes_that_wait_and_opening_again_leaves_everything_where_it_was_and_sends_each_once` | section, rows, counts, place and the waiting changes survive; each change goes once on the return |
| 14. The account changes | `the_account_changes_and_the_old_one_is_left_as_it_was_on_the_server` | the question names the 6 articles; nothing is removed before the answer; only reads for the new account; the old account is untouched |
| 15. The sync switch off | `with_the_switch_off_the_whole_day_leaves_nothing_on_the_server_not_even_after_closing_and_opening`, `what_was_done_with_the_switch_off_goes_once_when_it_is_turned_on_and_the_local_article_stays` | `fake.calls()` does not grow in the whole day, nor on close and open; on again, each change goes once and the article that is only here asks and stays |

### Trying to break it

| What the owner does without meaning to | Test | Result |
| --- | --- | --- |
| Acts while the sync runs (the answer is held) | `acting_while_the_pull_is_on_its_way_keeps_the_action_on_screen_and_sends_it_once` | the old answer does not undo what the person did; each change once |
| Acts on an article that the sync takes away (open, and with a change waiting) | `the_sync_takes_away_the_article_that_is_open_and_the_next_key_does_not_act_on_a_ghost`, `a_change_for_an_article_that_the_other_device_deleted_is_refused_once_and_the_library_follows` | the page moves to a real article; the next key acts on it; a refused change is sent once and does not wait for ever |
| Undoes after the sync sent it | step 5, 6 and 7 | goes back once |
| Closes in the middle of a sync | `closing_in_the_middle_of_a_sync_ends_in_time_and_opening_again_sends_nothing_twice` | closes and opens in about 100 ms; nothing is sent again |
| Two devices change one article | step 10 | the same article at the end |
| The token stops being valid in the middle | `a_token_that_stops_in_the_middle_of_a_sync_is_said_once_nothing_is_lost_and_nothing_is_sent_twice` | "Instapaper needs a new token", the change once, asking again does not knock; a new token and nothing goes twice |
| 500 and 429 | `a_server_that_fails_with_500_and_then_says_429_is_asked_once_each_time_and_loses_nothing` | the change waits after a 500 and goes once; the 429 says "slow down" and the next ask inside the wait never reaches the server |
| The network goes and comes back three times | step 8, and `a_network_that_goes_and_comes_back_three_times_in_the_middle_of_a_sync_ends_in_one_clean_state` | one clean state, one change |

## Sizes

`tour_tests/sizes.rs` seeds 1,000 and 20,000 made-up articles on the fake
server, connects (the first sync is the pull of all of them), closes and opens
again, and measures. The number is the **longest time the main loop was held**:
the longest gap of a timer that asks to run every 2 ms. It is printed (lines
beginning `TAR-077 sizes`) and **not asserted**: it is the machine's as much as
the app's. One run, a debug build, on the shared machine:

| What | 1,000: longest hold | 20,000: longest hold |
| --- | --- | --- |
| The first sync (the pull brings all the articles in) | 33 ms (took 2.2 s) | 23 ms (took 18 s) |
| The first frame after closing and opening the window | 49 ms | 53 ms |
| The scroll, 60 screens | 21 ms | 21 ms |
| J held down, 60 repeats | 19 ms | 19 ms |
| The search, a key at a time | 12 ms | 12 ms |
| End, to the oldest article (every page held) | 22 ms | 25 ms |
| A sync that brings 200, with every page held | 77 ms | **109 ms** |

The 20,000 test (`twenty_thousand_articles`) is `#[ignore]`: it takes 36 s, of
which the 20,000 bookmarks of the fake and the first pull are most; the 1,000
test takes 9.6 s and stays in the suite. Run the other by hand:

```text
make test TEST_ARGS='-p lectern-gtk window::tour_tests::sizes -- --ignored'
```

### The one number above 100 ms

A sync that brings 200 articles, after the person pressed End (so the list holds
all 20,000 rows), holds the loop for about 108 ms. Cause, measured by timing the
two halves of the handler of `Input::Reloaded` in `list/mod.rs` (the timing was
removed):

- About 40 ms in `Rows::reloaded` and `put` (`core/rows.rs`): for each of the
  200 new rows the held rows are scanned for its id (`self.rows.iter().position`,
  200 x 20,000 comparisons, since the new rows are not held), and each goes into
  the `Vec` with `insert`, which moves the whole tail (and the 200 that fell off
  the end leave with `remove` the same way).
- About 50 ms in `Rows::apply_all` (`list/rows.rs`): only the rows that a page
  appends at the end are grouped in one change of the store; the 200 inserts at
  the top and the 200 removes at the bottom are 400 changes of the store, each
  with its own `items_changed` for the selection and the view.

What would fix it, not done here: a set of the held ids built once in `put` (a
row that is not in it needs no scan); and in `apply_all` to group the inserts that
follow each other (`at`, `at + 1`, ...) and the removes at the same place into one
splice of the store. Without the case of End (the list holds the first pages
only) the same sync holds the loop for 9 ms. It is a debug build: the optimized
one runs this kind of loop several times faster.

## What the tour found

No fault of the app that loses data or sends what it should not. See the report
of the task for the observations that belong to other parts.

## What was not proved

- The real Instapaper (the rules of its API as the fake knows them), a real
  NetworkManager (the monitor is driven through its signal), a process killed
  with SIGKILL (a close that does not come), and what the screen draws (the tests
  look at the widgets and the page's scroll, not at pixels; those are the
  pictures of part A).
- The release build: every measure is a debug build.
- A library of 20,000 with a pull that takes more than one cycle to arrive.
