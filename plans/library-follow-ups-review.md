<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Review of library-follow-ups (`377cb23`)

Paused on 2026-12-12, at Ricardo's request, before it was finished. Nothing found
blocks the merge into `stage-3`, but no rule was broken by the reviewer, and the
merges with TAR-057 and TAR-058 were not compiled by them. The manager broke ten
rules of their own choice (items, images, schema, content): the tests noticed all.

## Findings

Closed in the commits that follow the review, see "Closed" below; L1 stays with the search
branch.

- **M1 (medium, closed). With the cache folder deleted, the prefetch never brings the images
  back.** `images::fetched` deletes the item's row, and no row means done, so
  `unfetched` gives nothing and `of_item` gives `None`. Case:
  `e_the_cache_folder_is_deleted`. Fix: one function that makes every item with a
  cover or images pending again, for the prefetch to call when the folder is missing
  or empty. Before TAR-059.
- **M2 (medium, closed). A clock that was once ahead leaves a text and its images out for
  decades.** Case: `c_a_clock_that_was_wrong`. Fix: in both queries of `unfetched`,
  also accept `not_before > now + longest_wait`, as `sync/outbox/queue.rs` of TAR-058
  does. Before TAR-059.
- **L1 (low). The merge with TAR-055 breaks `a_search_stays_in_its_section`**:
  `sections()` calls `set_archived` and then `set_folder`, and now the last one wins.
  Fix: `set_place` there. The patch is in `plans/TAR-055.md` of its branch.
- **L2 (low, closed). Failed attempts at a text outlive a change of home.**
  When an item gets a bookmark or another URL, `unmark_unavailable` removes only the
  mark, so Instapaper's parse may start with the attempts nearly spent.

## Closed

- **M1.** `images::refetch_all` makes every item with a cover or cited images pending
  again, with no attempt and no wait, in one statement. Nothing calls it yet: TAR-059
  must, once per loss of the folder of the image cache, before any download of the
  session and with none in flight, and record that the loss was handled; repeating it
  resets attempts and waits. Test:
  `every_image_is_to_be_downloaded_again_when_the_cache_is_lost`.
- **M2.** Both `unfetched` queries also accept `not_before > now + LONGEST_WAIT`.
  `content::LONGEST_WAIT` is a day, as the outbox of TAR-058 will use, and TAR-059 must never postpone
  further than that. Tests: `a_wait_longer_than_any_the_caller_gives_is_a_wrong_clock`,
  in `content` and in `images`.
- **L2.** Real, but not where the review looked. A mark already clears the attempts
  (the trigger of `content`), so `unmark_unavailable` had none to leave; the attempts
  that outlived the change were those of an item with no mark yet. The trigger
  `fetches_after_new_home` now drops the attempts at the text when `url` or `remote_id`
  changes, and the same value written again changes nothing. Test:
  `a_new_home_starts_the_attempts_again`, seen failing first.
- **Rules broken.** 36 rules, one at a time: 35 noticed. The one that no test notices is
  `still_has` taking an item that is gone as the same: it is the same behavior, as
  `fetched` and `postpone` then change no row. Four were unnoticed at first (the
  attempts and the wait of `refetch_all`, its row that is already there, and the delete
  of the new home taking every kind); the tests now see them. Two more, found by the
  second review, were unnoticed and now are: `NEW.url <> OLD.url` in the new-home
  trigger (an item with no URL that gets one) and a `LONGEST_WAIT` of an hour (pinned
  by `the_longest_wait_is_a_day`). Also noticed: the
  parentheses of `KEPT_OFFLINE`, the place in `merge` (archived and folder), the answer
  of `set_place`, the reset of `attempts` and of `not_before` in each of the three
  triggers, `OF item_id` in `fetches_after_content_update`, and `Instant` reading a
  damaged value.

## What was checked

- 21,000 random steps over 30 libraries, checked after each step: no article in no
  list, counts equal to the lists, 1,475 undos gave back the exact place. Only 45
  merges were valid: `merge` deserves a longer run.
- `unfetched` and `cited` always matched separate queries; instants keep whole seconds,
  and a damaged one is `InvalidData`. One such row makes the whole Inbox list fail.
- With 20,000 items and TAR-055 merged, in three of six shapes of library: no query is
  in the position of the search; the worst stayed under 45 ms.

## To go on

1. Done: see "Closed".
2. Compile and test with TAR-057 and TAR-058. Git finds no conflict with either.
3. The last three shapes of library: a first sync, half archived with 20 folders, all in
   Favorites; and the queries of the outbox and of the pull.
4. Done: `make lint test` on the merge of `stage-3`, see "Closed".

The programs are in `_build/review/` of this worktree, which git ignores: `probes.rs`,
`perf.rs` and `perf.log`. The top of each says how to run it.
