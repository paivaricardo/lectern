// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Save with its real neighbours: the whole window, the real list and a real
//! core, with real keys. What the screen alone cannot prove: Ctrl+N gives the
//! keyboard back to the list, a save changes neither the choice nor the
//! article that is open, and the new article is at the top by the core's
//! event. (That the key is To Read's only is the window's: `rules_tests`.)

use relm4::gtk::gdk::{Key, ModifierType};
use relm4::gtk::prelude::*;
use relm4::{adw, gtk};

use crate::contract::{Area, INBOX};
use crate::testing::display::{
    draw_content, press, resize, start_application, wait_for_frames, wait_until,
};
use crate::testing::fixture::Fixture;
use crate::testing::widget_inspection::{
    find_all_descendants_by_css_class, find_all_descendants_by_type, find_descendant_by_css_class,
    find_descendant_by_type,
};
use crate::testing::ComponentTester;
use crate::window::{Init, Window};

const NONE: ModifierType = ModifierType::empty();
const CTRL: ModifierType = ModifierType::CONTROL_MASK;

struct Shell {
    _tester: ComponentTester<Window>,
    window: adw::ApplicationWindow,
}

fn shell() -> Shell {
    start_application();
    let fixture = Fixture::with_library();
    let core = fixture.core();
    let tester = ComponentTester::<Window>::launch_keeping(
        Init {
            area: Area::ToRead,
            view: INBOX,
            core,
            settings: None,
        },
        fixture,
    );
    let window = tester.widget().clone();
    // Broadway dies now and then when the rows are drawn again (`draw_content`).
    draw_content(&window, false);
    window.present();
    wait_until("the shell to open", || window.is_mapped());
    resize(&window, 1400, 900);
    let shell = Shell {
        _tester: tester,
        window,
    };
    wait_until("the rows", || shell.titles().len() >= 3);
    // The window gives the list the keyboard at its start.
    wait_until("the keyboard on a row", || shell.focused().is_some());
    shell
}

impl Shell {
    fn list_view(&self) -> gtk::ListView {
        find_descendant_by_type(&self.window).expect("the list")
    }

    fn selection(&self) -> gtk::SingleSelection {
        self.list_view()
            .model()
            .and_downcast()
            .expect("a single selection")
    }

    /// The titles on screen, from the top.
    fn titles(&self) -> Vec<String> {
        let mut rows = find_all_descendants_by_css_class(&self.list_view(), "list-row");
        rows.retain(gtk::Widget::is_mapped);
        rows.sort_by(|a, b| {
            let y = |widget: &gtk::Widget| {
                widget
                    .compute_bounds(&self.window)
                    .map_or(0.0, |bounds| bounds.y())
            };
            y(a).total_cmp(&y(b))
        });
        rows.iter().filter_map(title_of).collect()
    }

    /// The title of the row that has the keyboard, if one does: the keyboard
    /// is on the item of the view, which holds the row.
    fn focused(&self) -> Option<String> {
        let focus = GtkWindowExt::focus(&self.window)?;
        // The scrolled area around the rows takes the keyboard too, and does
        // nothing with the arrows: that is not a row.
        if !focus.is_ancestor(&self.list_view()) {
            return None;
        }
        find_all_descendants_by_css_class(&focus, "list-row")
            .first()
            .and_then(title_of)
    }

    fn popover(&self) -> gtk::Popover {
        find_all_descendants_by_type::<gtk::MenuButton>(&self.window)
            .into_iter()
            .find(|button| button.icon_name().as_deref() == Some("list-add-symbolic"))
            .and_then(|button| button.popover())
            .expect("the popover of Save")
    }

    fn open_save(&self) {
        press(Key::n, CTRL);
        wait_until("the popover", || self.popover().is_mapped());
    }

    fn close_save(&self) {
        press(Key::Escape, NONE);
        wait_until("the popover to close", || !self.popover().is_mapped());
    }
}

fn title_of(row: &gtk::Widget) -> Option<String> {
    find_descendant_by_css_class(row, "list-title")
        .and_downcast::<gtk::Label>()
        .map(|label| label.label().to_string())
}

#[gtk::test]
fn after_esc_and_after_a_save_the_arrows_go_on_moving_in_the_list() {
    let shell = shell();
    press(Key::Down, NONE);
    let before = shell.focused().expect("a row");

    shell.open_save();
    shell.close_save();
    wait_until("the keyboard on the row", || {
        shell.focused().as_deref() == Some(before.as_str())
    });
    press(Key::Down, NONE);
    let after = shell.focused().expect("a row");
    assert_ne!(before, after, "the arrow moved the keyboard on");

    shell.open_save();
    let entry: gtk::Entry = find_descendant_by_type(&shell.popover()).expect("the entry");
    entry.set_text("example.org/another-new-one");
    press(Key::Return, NONE);
    wait_until("the popover to close", || !shell.popover().is_mapped());
    wait_until("the keyboard on the row", || {
        shell.focused().as_deref() == Some(after.as_str())
    });
    press(Key::Down, NONE);
    assert_ne!(shell.focused().as_deref(), Some(after.as_str()));
}

#[gtk::test]
fn a_new_article_is_at_the_top_of_inbox_and_the_choice_does_not_move() {
    let shell = shell();
    press(Key::Down, NONE);
    press(Key::Return, NONE);
    wait_until("the choice", || shell.selection().selected_item().is_some());
    let chosen = shell.selection().selected_item().expect("a choice");
    let at = shell.selection().selected();
    let top = shell.titles()[0].clone();

    shell.open_save();
    let entry: gtk::Entry = find_descendant_by_type(&shell.popover()).expect("the entry");
    entry.set_text("https://example.org/a-brand-new-one");
    press(Key::Return, NONE);
    wait_until("the popover to close", || !shell.popover().is_mapped());

    wait_until("the new article at the top", || {
        shell.titles().first().is_some_and(|first| *first != top)
    });
    wait_for_frames(&shell.window, 2);
    let moved = shell.selection();
    assert_eq!(
        moved.selected_item().as_ref(),
        Some(&chosen),
        "the same article is chosen"
    );
    assert_eq!(
        moved.selected(),
        at + 1,
        "one row lower, since one came above"
    );
}

/// At the three widths, from the list and from the article, after Esc and after
/// a save. The narrow window shows one page: from the article, Ctrl+N goes to
/// the page of the list, where "+" is, and the keyboard stays there on the row
/// of the article, one Enter away from it.
#[gtk::test]
fn the_keyboard_goes_back_to_the_list_and_to_the_article_at_each_width() {
    for (width, height) in [(1400, 900), (1024, 768), (400, 800)] {
        for reading in [false, true] {
            let case = format!("{width}, reading {reading}");
            let shell = shell();
            resize(&shell.window, width, height);
            press(Key::Down, NONE);
            let row = shell.focused().expect("a row");
            if reading {
                press(Key::Return, NONE);
                wait_until("the article", || {
                    GtkWindowExt::focus(&shell.window)
                        .is_some_and(|focus| focus.is_mapped() && focus.is::<gtk::ScrolledWindow>())
                });
            }
            let before = GtkWindowExt::focus(&shell.window);
            for save in [false, true] {
                shell.open_save();
                if save {
                    let entry: gtk::Entry =
                        find_descendant_by_type(&shell.popover()).expect("the entry");
                    entry.set_text("example.org/one-more");
                    press(Key::Return, NONE);
                } else {
                    press(Key::Escape, NONE);
                }
                wait_until("the popover to close", || !shell.popover().is_mapped());
                wait_until(&case, || {
                    if reading && width == 400 {
                        shell.focused().as_deref() == Some(row.as_str())
                    } else {
                        GtkWindowExt::focus(&shell.window) == before
                    }
                });
            }
            shell.window.destroy();
        }
    }
}
