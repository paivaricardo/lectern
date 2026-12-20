// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The article that is read with the keyboard (`shell.md`, "To Read's keys"):
//! Enter on the list puts the focus on the scrolled area of the real reader,
//! and the arrows, the space and Page Down scroll it from there; the text
//! never takes the focus, so the place of the reading stays.

use lectern_core::facade::row::ArticleText;
use lectern_core::library::types::{Content, ContentSource};
use relm4::{adw, gtk};

use gtk::gdk::{Key, ModifierType};

use super::tests::{open_on, window_of};
use super::*;
use crate::testing::display::{press, resize, wait_for_frames, wait_until};
use crate::testing::fixture::Fixture;
use crate::testing::widget_inspection::find_all_descendants_by_type;
use crate::testing::ComponentTester;

/// A text of many paragraphs, which scrolls in any window of the tests.
fn long_text() -> Content {
    let markdown = (0..120)
        .map(|n| format!("Paragraph {n}. {}", "Some words of the text. ".repeat(12)))
        .collect::<Vec<_>>()
        .join("\n\n");
    Content {
        markdown,
        plain_text: String::new(),
        words: None,
        paywalled: false,
        direction: None,
        language: None,
        images: Vec::new(),
        source: ContentSource::Local,
        fetched_at: jiff::Timestamp::from_second(1).expect("a time"),
    }
}

/// The window, with the long article open in the real reader, wide.
fn reading() -> (
    ComponentTester<Window>,
    adw::ApplicationWindow,
    gtk::ScrolledWindow,
) {
    let fixture = Fixture::with_articles(3);
    let (core, script) = fixture.scripted();
    script
        .on
        .text
        .answer_with(|_| Ok(ArticleText::Ready(Box::new(long_text()))));
    let shell = open_on(core, fixture);
    let window = window_of(&shell);
    resize(&window, 1400, 900);
    shell.send_input(Msg::List(list::Output::Selected(Some(OpenItem {
        id: crate::contract::ItemId(3),
        archived: false,
        liked: false,
    }))));
    let reader = shell.model().reader.widget().clone();
    let scroller = wait_for_the_article(&shell, &window, &reader);
    (shell, window, scroller)
}

/// The scrolled area of the article, once it has text to scroll.
fn wait_for_the_article(
    shell: &ComponentTester<Window>,
    window: &adw::ApplicationWindow,
    reader: &adw::ToolbarView,
) -> gtk::ScrolledWindow {
    let found = std::cell::RefCell::new(None);
    wait_until("the article to be built", || {
        shell.process_events();
        let scroller = find_all_descendants_by_type::<gtk::ScrolledWindow>(reader)
            .into_iter()
            .find(|scroller| {
                scroller.is_mapped()
                    && scroller.vadjustment().upper() > scroller.vadjustment().page_size() * 2.0
            });
        *found.borrow_mut() = scroller.clone();
        scroller.is_some()
    });
    wait_for_frames(window, 2);
    found.into_inner().expect("the scrolled area")
}

fn enter_on_the_list(shell: &ComponentTester<Window>, window: &adw::ApplicationWindow) {
    shell.send_input(Msg::List(list::Output::Activated(crate::contract::ItemId(
        3,
    ))));
    shell.process_events();
    wait_for_frames(window, 2);
}

#[gtk::test]
fn enter_gives_the_focus_to_the_scrolled_area_of_the_article_and_not_to_its_text() {
    let (shell, window, scroller) = reading();
    let before = scroller.vadjustment().value();

    enter_on_the_list(&shell, &window);

    wait_until("the focus on the article", || scroller.has_focus());
    let focus = GtkWindowExt::focus(&window).expect("a focus");
    assert_eq!(focus, scroller.clone().upcast::<gtk::Widget>(), "{focus:?}");
    assert_eq!(
        scroller.vadjustment().value(),
        before,
        "the place did not move"
    );
}

#[gtk::test]
fn the_arrows_the_space_and_page_down_scroll_the_article_from_where_enter_left_the_focus() {
    let (shell, window, scroller) = reading();
    enter_on_the_list(&shell, &window);
    wait_until("the focus on the article", || scroller.has_focus());
    let adjustment = scroller.vadjustment();

    for (name, key) in [
        ("Down", Key::Down),
        ("Space", Key::space),
        ("Page Down", Key::Page_Down),
    ] {
        let before = adjustment.value();
        press(key, ModifierType::empty());
        wait_until(name, || {
            shell.process_events();
            adjustment.value() > before
        });
        assert!(scroller.has_focus(), "{name}: the focus stays");
    }

    // And back up: the keys that read are the keys of the scrolled area.
    let before = adjustment.value();
    press(Key::Up, ModifierType::empty());
    wait_until("Up", || {
        shell.process_events();
        adjustment.value() < before
    });
}
