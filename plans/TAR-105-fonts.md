<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# TAR-105, part 2 · The fonts of the reading settings

The list of fonts is one list in two places: the Font, Heading Font and Code Font
pages of the reading popover (`reading/fonts_page.rs`) and the Custom Fonts
subpage of Preferences (`preferences/custom_fonts.rs`). What they share lives in
`reading/font_actions.rs`, so neither copies the other.

## Decisions

- The popover puts the header and the Back button around each page: `fonts_page::page`
  returns a page with a title and a body only. `custom_fonts::page` is a subpage of
  `AdwPreferencesDialog` and has its own header.
- The list is a `GtkListView` over a `GListStore`: rows are made for what is on screen,
  so two hundred families cost what twenty do. A name is a `GtkLabel` with a Pango
  family attribute, set with `set_text`: never markup. The remove button, the check and
  the caption live in the same row widget.
- The lines of a list are plain values (`Line`, `Face`, `Pick`), built by a pure
  function from the settings, the custom fonts and a test of "is this family
  installed". The widgets only draw them. Plain values of my own stand for `FontEntry`
  until the second contract is in (`Custom`, `Origin`).
- GTK 4.24 makes up to about two hundred rows before it only makes the ones in view
  (measured on the headless display: 200 lines, 200 rows; 2 000 or 20 000 lines, 205 rows), so
  the cost of the list stops growing at two hundred families; the test proves that bound.
- In Preferences a font that is added only joins the list ("These fonts join the list in
  Reading"); on the pages of the popover it is also chosen for that page's role.
- Undo of a removal and the button of the missing-font toast are `Toast` actions of this
  file; the window's `Notice` has no such button yet, so through `Services.toasts` the
  popover shows the text only. Preferences uses the dialog's own `add_toast` and has Undo.
- The font that is chosen with `GtkFontDialog` or imported is also chosen for the role
  of the page it was added on.

## Steps

- [x] This plan.
- [x] `pango` with feature `v1_56` in `lectern-gtk` (`add_font_file`): a request for the manager.
- [x] `font_actions`: the plain values, the lines of each role, the notes and the names.
- [x] `font_actions`: the list widget (`ListView`, a name in its own face, the check, the remove button).
- [x] `font_actions`: the registration of font files with Pango, the dialogs, the sentences of import errors, the missing font.
- [x] `fonts_page::page` for Text, Heading and Code.
- [x] `preferences/custom_fonts::page`.
- [x] The actions against the core (after the contract): add, import, remove with Undo, choose, the missing font toast.
- [x] Tests: `reading::fonts_tests` (lines, list, a click and Enter, the mark, focus, screen reader, import ok and refused, remove and Undo three times, missing once per session, twenty pages leave nothing alive) and `window::font_notice_tests`.
- [x] Pictures, light, dark, wide, narrow, in `_build/`.
- [x] `make lint`; `reading::` and the notices of the window pass.
- [ ] The picture of the Preferences subpage; point 11 (the signal 11).

## Where this stopped (2026-12-20, afternoon of the second shift)

The tree compiles, `make lint` is clean, and `reading::` (83 tests), `window::font_notice_tests`
(6) pass. What changed since the pause: the list is a `GtkListBox`; the notices have their own
buttons (`Button::RestoreFont`, `Button::ChooseFont`); Ctrl+Z brings a font back while its notice
shows (and the window turns Undo on for that, found by a test); the font notice of a missing font
is said once per session for each font; `FONT_ROW` is on and the three rows work; the package
fonts (Lexend among them) are registered with Pango at the start (`main.rs`).

Not done, on purpose: point 11 (the signal 11 of GTK in `the_subpage_of_custom_fonts_in_pictures`,
see below) is not closed; the pictures build the second dialog only after the first is gone and the
Preferences subpage has no picture of its own yet. The notes below stay for whoever takes it.

### The review of 8edd022 (AJUSTES, eleven points) and the manager's decisions

Decided: the list is a `GtkListBox`; the notice button is two closed variants
`Button::RestoreFont(RemovedFont)` and `Button::ChooseFont` (no function inside);
`Toast`, `Say` and `say_in` go; Ctrl+Z brings the font back while that notice shows.

Written, not compiled, not tested (all in the wip commit):

- Decisions: `contract.rs` (`Button::RestoreFont`, `Button::ChooseFont`,
  `Notice::with_restore_font`, `with_choose_font`, re-export of `RemovedFont`);
  `window/mod.rs` (`Showing.restore`, `Msg::RestoreFont`, `Msg::FontRestored`,
  `Msg::ChooseFont` which activates `win.reading-settings`, Ctrl+Z arm of `Msg::Undo(None)`).
- 1 keyboard: `FontList` is a `ListBox` that changes the rows in place (same widgets
  when the key `pick|name` is the same); a removed row gives the focus to its neighbour.
  "Custom" is the head inside the first custom row, not a row of its own.
- 2 Undo of the wrong font: the notice names the font ("“X” removed") and carries
  its own `RemovedFont`; the window shows one notice at a time.
- 3 mark before the answer: `Load::{Waiting,Ready,Failed}` in `State`, `choose_lines`
  gives no mark unless `Ready`; `FontList::set_problem` says "The fonts could not be read."
- 4 screen reader: each row has Label (name), Description (note) and `Selected` only
  on the chosen one; the check is hidden from the reader.
- 5 sentences: `import_failed`, `add_failed`, `pick_failed`, `remove_failed`,
  `restore_failed`, `read_failed`; the copy failure serves both causes.
- 6 slow import: `Fonts.asked` counter; an import chooses its font only if nothing
  was asked since it began.
- 7 leaks: the list holds `Fonts` weakly, the page owns `Fonts` and the list (`keep_with`
  on `connect_realize`), `Fonts::drop` aborts the listener (`glib::JoinHandle`).
- 8 own face: `register_file` returns the family that Pango added (diff of the
  families before and after); `Machine.registered` maps the entry family to it.
- 9 cut text: notes and names wrap (`WordChar`); "Missing file" comes first.
- Also: `Machine::detect` reads `AdwStyleManager` document and monospace fonts; the
  samples of System Font and System Monospace are drawn in them at the size of the
  others; the chosen row is scrolled to the middle when the list is first laid out
  (`scroll_wanted`, `vadjustment::changed`); Custom Fonts is an `AdwPreferencesPage`
  (standard widths); `preferences.css` block rewritten for `list.font-list`.
- Open API for the manager: `Fonts::warn_if_missing()` now takes no closure and shows
  `Notice::with_choose_font` (the window opens the reading settings, not the Font page).

NOT done: point 10 (the tests: rewrite `fonts_tests.rs` for the new API and for the
widgets a person meets: the mark, the single click through the list's own
`GestureClick` pressed/released at the row, Enter with `press`, the names for a screen
reader with `test_accessible_has_property/state`, the file filter with a `GFileInfo`,
registration in Pango with an SDK font whose family name is patched in a copy,
100 pages dropped leave nothing: `Weak<Fonts>` and one read per event, unusual sizes
(100 letters, 200 % with `gtk_xft_dpi`, 332 px), a window test for `RestoreFont`,
Ctrl+Z, two removals and `ChooseFont`, then break each rule once with `schemata.py`);
new pictures with the six fonts registered; `make lint`, `make test`, `make fmt`
(check `git status` after it); report to the manager.

### Point 11, the signal 11 (found, not closed)

Reproduced under gdb: `flatpak run --allow=devel ... gdb` works (script
`gdbrun.sh`/`gdbloop.sh` were in the scratchpad: the command is the HEADLESS one of
`make -n test` plus `--allow=devel` and `gdb -batch -ex run -ex 'bt 12' --args BIN
--exact TEST --test-threads=1`). 2 crashes in about 8 runs of
`the_subpage_of_custom_fonts_in_pictures` at 8edd022 + merges. Both on the main
thread inside GTK, in `gtk_css_value_equal(NULL, ...)` called from
`gtk_css_border_values_compute_changes_and_affects` <- `gtk_css_style_change_init` <-
`gtk_css_node_do_ensure_style`: a style whose border value is NULL is compared with the
new one. First crash came from `gtk_viewport_scroll_to` <- `gtk_widget_compute_bounds`
<- focus moved by `adw_widget_focus_child` in `maybe_resize_tick_cb` (the initial
focus of the AdwDialog) into a `GtkListBox` (the two ButtonRows list of the subpage);
the second came from plain `gtk_css_node_validate_internal` in a frame update, with no
focus. So it is not the focus: it is the style validation of this dialog, and it is in
GTK 4.24 / libadwaita, not in my Rust (no unsafe, forbidden in the workspace). Suspects,
not proved: a CSS transition or a style that is animated while the dialog of the first
round is `force_close`d and the second is built at once; my `.font-list` /
`.font-list-manage` CSS (`border-radius`, `border-top` in `preferences.css`) changing
border values (the new CSS no longer sets borders on the rows); the `GtkListView`
(gone now). What was NOT run: the probe that tells them apart. The probe is below; it
was built in a throwaway worktree and the build was stopped. Variants by env `PROBE`:
`plain`, `buttons`, `nolist`, `noheight`, `noclose`, `one`, `photo`, `frames`, `keep`.
Run each ~20 times under gdb; if `plain` (a label in a dialog) crashes too, it is GTK/
Broadway and not this code: then say so with the small program, and keep the test from
it by building the second dialog only after the first is destroyed and settled.

```rust
    #[gtk::test]
    fn crash_probe() {
        let variant = std::env::var("PROBE").unwrap_or_default();
        let has = |name: &str| variant.split(',').any(|part| part == name);
        let application = start_application();
        let window = adw::ApplicationWindow::new(&application);
        window.present();
        wait_until("the window", || window.is_mapped());
        let (customs, _) = sample();
        let rounds = if has("one") { 1 } else { 2 };
        let mut kept = Vec::new();
        for (stem, customs) in [("probe-a", customs), ("probe-b", Vec::new())]
            .into_iter()
            .take(rounds)
        {
            let page = if has("plain") {
                let toolbar = adw::ToolbarView::new();
                toolbar.add_top_bar(&adw::HeaderBar::new());
                toolbar.set_content(Some(&gtk::Label::new(Some("hello"))));
                adw::NavigationPage::builder()
                    .title("Probe")
                    .child(&toolbar)
                    .build()
            } else if has("buttons") {
                let add = gtk::ListBox::builder()
                    .selection_mode(gtk::SelectionMode::None)
                    .css_classes(["boxed-list"])
                    .build();
                add.append(&adw::ButtonRow::builder().title("One").build());
                add.append(&adw::ButtonRow::builder().title("Two").build());
                let toolbar = adw::ToolbarView::new();
                toolbar.add_top_bar(&adw::HeaderBar::new());
                toolbar.set_content(Some(&add));
                adw::NavigationPage::builder()
                    .title("Probe")
                    .child(&toolbar)
                    .build()
            } else {
                let parts = crate::preferences::custom_fonts::build();
                parts
                    .list
                    .set_lines(manage_lines(&customs, &|name| name != "Vollkorn"));
                parts
                    .list
                    .widget()
                    .set_visible(!customs.is_empty() && !has("nolist"));
                let page = parts.page.clone();
                kept.push(parts);
                page
            };
            let dialog = adw::PreferencesDialog::new();
            if !has("noheight") {
                dialog.set_content_height(700);
            }
            dialog.push_subpage(&page);
            dialog.present(Some(&window));
            wait_until("the dialog", || dialog.is_mapped());
            wait_for_frames(&window, if has("frames") { 10 } else { 2 });
            if has("photo") {
                photograph(window.upcast_ref(), stem);
            }
            if !has("noclose") {
                dialog.force_close();
            }
            kept.truncate(if has("keep") { 9 } else { 0 });
        }
        window.destroy();
    }

```

### The first command of whoever goes on

`cd ~/amb_code/worktrees/lectern/tar-105-reading-fonts && git log --oneline -3`, then
`heavy.sh make make cargo ARGS='check -p lectern-gtk'` (queue, background) and fix what
it says in `reading/font_actions.rs`, `reading/fonts_page.rs`, `preferences/custom_fonts.rs`,
`window/mod.rs`; then rewrite `reading/fonts_tests.rs`; then `make fmt` (revert any
file that is not mine), `make lint`, `make test TEST_ARGS='-p lectern-gtk reading::'`.
