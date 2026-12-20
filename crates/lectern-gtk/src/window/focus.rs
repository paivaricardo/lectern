// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where the keyboard is, and keeping it somewhere that can be used.
//!
//! The focus is never left on a page that went away. What can take it off the
//! screen says so (a pane that comes back after a move, the focus cleared when
//! its widget is unmapped, a dialog that closes), and the window looks at it
//! afterwards, when the arrangement has settled (`Window::keep_the_focus`). It
//! gives the focus back to where the person had it, if that is still on
//! screen.
//!
//! In the article the focus is the scrolled area and never the text in it:
//! GTK scrolls to a label that takes the focus, and the person would lose the
//! place of the reading.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use relm4::gtk::glib::WeakRef;
use relm4::{adw, gtk};

use adw::prelude::*;

use super::Msg;

/// The widget that had the focus last.
pub type Place = Rc<WeakRef<gtk::Widget>>;

/// A place that holds nothing yet.
pub fn nowhere() -> Place {
    Rc::new(WeakRef::new())
}

/// Tells the window when the focus may be somewhere that cannot be used, and
/// keeps `place` up to date.
pub fn watch(
    root: &adw::ApplicationWindow,
    panes: [&adw::ToolbarView; 3],
    input: &relm4::Sender<Msg>,
    place: &Place,
) {
    for pane in panes {
        // A pane that is moved to the other arrangement, or to another page,
        // is unmapped and mapped again: the pages are on screen only after the
        // second.
        let notice = input.clone();
        pane.connect_map(move |_| {
            let _ = notice.send(Msg::CheckFocus);
        });
    }
    let notice = input.clone();
    let place = Rc::clone(place);
    root.connect_focus_widget_notify(move |window| {
        if let Some(focus) = GtkWindowExt::focus(window) {
            // A toast is not a place to go back to: it is about to go.
            if !is_in_a_toast(&focus) {
                place.set(Some(&focus));
            }
        } else {
            let _ = notice.send(Msg::CheckFocus);
        }
    });
    let notice = input.clone();
    root.connect_visible_dialog_notify(move |window| {
        if window.visible_dialog().is_none() {
            let _ = notice.send(Msg::CheckFocus);
        }
    });
}

/// Whether `widget` is in a toast (its Undo, its Close).
fn is_in_a_toast(widget: &gtk::Widget) -> bool {
    gtk::glib::Type::from_name("AdwToastWidget")
        .is_some_and(|toast| widget.ancestor(toast).is_some())
}

/// The toast on screen is going: if the focus is in it, it goes back to where
/// the person had it, and not to the first button of the window, which is where
/// the toolkit puts it.
pub fn out_of_the_toast(root: &adw::ApplicationWindow, place: &Place) {
    if GtkWindowExt::focus(root).is_some_and(|focus| is_in_a_toast(&focus)) {
        if let Some(widget) = place.upgrade().filter(WidgetExt::is_mapped) {
            give(&widget);
        }
    }
}

/// The frames that a pane takes, at most, to go from one arrangement to the
/// other: it is unmapped in one and mapped again in the next ones.
const PASSAGE: u8 = 3;

/// Calls `then` when `root` has drawn the frames of a passage.
pub fn after_a_passage(root: &adw::ApplicationWindow, then: impl Fn() + 'static) {
    let left = Cell::new(PASSAGE);
    root.add_tick_callback(move |_, _| {
        if left.get() > 0 {
            left.set(left.get() - 1);
            return gtk::glib::ControlFlow::Continue;
        }
        then();
        gtk::glib::ControlFlow::Break
    });
}

/// Whether `widget` takes the focus when asked: it is used and focusable (that
/// it is on screen is for the window to say).
pub fn can_take(widget: &gtk::Widget) -> bool {
    widget.is_sensitive() && widget.is_focusable()
}

/// Gives the focus to `widget`, without selecting the text of an entry: a key
/// typed next would replace it.
pub fn give(widget: &gtk::Widget) -> bool {
    match widget.downcast_ref::<gtk::Text>() {
        Some(text) => text.grab_focus_without_selecting(),
        None => widget.grab_focus(),
    }
}

/// Gives the focus to the next line of the menu that `place` is in, if the menu
/// is still open: a line that stops being usable lets go of the focus (Move Up,
/// when the menu opens on the first folder), and the keys would go to what is
/// behind the menu. Whether it went.
pub fn into_the_open_menu(place: &Place) -> bool {
    place
        .upgrade()
        .and_then(|line| line.ancestor(gtk::Popover::static_type()))
        .is_some_and(|menu| menu.is_mapped() && menu.child_focus(gtk::DirectionType::TabForward))
}

/// Gives the focus to what is inside `pane`: its content first (the rows, the
/// article), the buttons of its header if it has none. Whether it went.
pub fn into(pane: &adw::ToolbarView) -> bool {
    let direction = gtk::DirectionType::TabForward;
    pane.content()
        .is_some_and(|content| content.child_focus(direction))
        || pane.child_focus(direction)
}

/// The scrolled area of the article that is on screen, under `content`. A page
/// that says that there is nothing to read scrolls too, and goes away when the
/// article comes, with the focus that it was given: it is not the article.
pub fn scroller_of(content: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
    scroller_in(content, false)
}

/// The first scrolled area on screen under `content`, the one of a page that
/// says that there is nothing to read too.
fn any_scroller_of(content: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
    scroller_in(content, true)
}

/// `content`, if it is a scrolled area, or the first in what it holds. The
/// status pages are looked into only `with_status_pages`.
///
/// It calls itself by its name: through a `&dyn Fn`, LLVM 23 inlined it into
/// itself at `opt-level = 3` until the memory of the machine was over.
fn scroller_in(content: &gtk::Widget, with_status_pages: bool) -> Option<gtk::ScrolledWindow> {
    if !content.is_visible() || (!with_status_pages && content.is::<adw::StatusPage>()) {
        return None;
    }
    if let Some(scroller) = content.downcast_ref::<gtk::ScrolledWindow>() {
        return Some(scroller.clone());
    }
    let mut child = content.first_child();
    while let Some(widget) = child {
        if let Some(found) = scroller_in(&widget, with_status_pages) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

/// The view of the article that is on screen, under `content`: the secure page
/// (or, when it stopped, its own page with the way to try again).
fn view_of(content: &gtk::Widget) -> Option<gtk::Widget> {
    if !content.is_visible() || !content.is_child_visible() {
        return None;
    }
    if content.has_css_class(crate::webview::view::CSS_CLASS) {
        return Some(content.clone());
    }
    let mut child = content.first_child();
    while let Some(widget) = child {
        if let Some(found) = view_of(&widget) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

/// Gives the focus to the article: its page. Whether it went.
pub fn into_the_article(pane: &adw::ToolbarView) -> bool {
    let Some(content) = pane.content() else {
        return false;
    };
    match view_of(&content) {
        // The page itself takes the keyboard, and not a widget inside it: a key
        // that goes to the page is read by its script. The page of "The Reader
        // Stopped" has a button, which `child_focus` finds.
        Some(view) => match view
            .downcast_ref::<gtk::Stack>()
            .and_then(gtk::Stack::visible_child)
        {
            Some(child) if child.is::<webkit6::WebView>() => child.grab_focus(),
            _ => view.child_focus(gtk::DirectionType::TabForward),
        },
        // A page of the column that scrolls and is not the view.
        None => scroller_of(&content).is_some_and(|scroller| scroller.grab_focus()),
    }
}

/// Gives the focus to what the reader shows when it has no article.
pub fn into_the_empty_page(pane: &adw::ToolbarView) -> bool {
    pane.content()
        .and_then(|content| any_scroller_of(&content))
        .is_some_and(|scroller| scroller.grab_focus())
}

/// How long an article that was entered before it came is waited for, and how
/// often the window looks. It comes from the disk, in a moment; after this the
/// person is doing something else.
const COMING_LIMIT: Duration = Duration::from_secs(5);
const COMING_POLL: Duration = Duration::from_millis(50);

/// Gives the focus to the article of `pane` when it comes: it was entered while
/// it was still being read from the library. A focus that goes out of the pane in
/// the meantime was taken there by the person, and stays. One that moves inside
/// it was moved by GTK, which gives a page that comes a button of its header.
pub fn into_the_article_when_it_comes(root: &adw::ApplicationWindow, pane: &adw::ToolbarView) {
    let before = GtkWindowExt::focus(root);
    let (root, pane) = (root.downgrade(), pane.downgrade());
    let started = Instant::now();
    gtk::glib::timeout_add_local(COMING_POLL, move || {
        let (Some(root), Some(pane)) = (root.upgrade(), pane.upgrade()) else {
            return gtk::glib::ControlFlow::Break;
        };
        let moved = GtkWindowExt::focus(&root)
            .is_some_and(|focus| Some(&focus) != before.as_ref() && !focus.is_ancestor(&pane));
        if moved || into_the_article(&pane) || started.elapsed() >= COMING_LIMIT {
            return gtk::glib::ControlFlow::Break;
        }
        gtk::glib::ControlFlow::Continue
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::display::{start_application, wait_for_frames, wait_until};

    /// A window on screen with a pane that has a button in its header and one
    /// in its content.
    fn pane() -> (gtk::Window, adw::ToolbarView, gtk::Button, gtk::Button) {
        start_application();
        let header = gtk::Button::with_label("header");
        let content = gtk::Button::with_label("content");
        // The content of a pane is a container, as the panes of the window are.
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&content);
        let pane = adw::ToolbarView::new();
        pane.add_top_bar(&header);
        pane.set_content(Some(&column));
        let window = gtk::Window::builder().child(&pane).build();
        shown(&window);
        // The focus is lost, as it is when `into` is wanted.
        GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
        (window, pane, header, content)
    }

    /// Presents `window` and waits until it is on screen and has the focus.
    fn shown(window: &gtk::Window) {
        window.present();
        wait_until("the window", || window.is_mapped() && window.is_active());
        wait_for_frames(window, 2);
    }

    #[gtk::test]
    fn the_page_that_says_there_is_nothing_to_read_is_not_the_article() {
        start_application();
        let pages = gtk::Overlay::new();
        pages.set_child(Some(&adw::StatusPage::new()));
        let article = gtk::ScrolledWindow::new();
        article.set_visible(false);
        pages.add_overlay(&article);
        assert_eq!(scroller_of(pages.upcast_ref()), None);
        assert!(any_scroller_of(pages.upcast_ref()).is_some(), "it scrolls");

        article.set_visible(true);

        assert_eq!(scroller_of(pages.upcast_ref()), Some(article));
    }

    #[gtk::test]
    fn a_pane_is_entered_by_its_content_before_its_header() {
        let (window, pane, header, content) = pane();

        assert!(into(&pane));

        assert!(content.has_focus(), "the content has the focus");
        assert!(!header.has_focus());
        window.destroy();
    }

    #[gtk::test]
    fn a_pane_with_nothing_in_its_content_is_entered_by_its_header() {
        let (window, pane, header, _content) = pane();
        pane.set_content(None::<&gtk::Widget>);
        wait_for_frames(&window, 2);

        assert!(into(&pane));

        assert!(header.has_focus());
        window.destroy();
    }

    #[gtk::test]
    fn a_widget_that_is_not_used_does_not_take_the_focus() {
        let button = gtk::Button::new();
        assert!(can_take(button.upcast_ref()));

        button.set_sensitive(false);
        assert!(!can_take(button.upcast_ref()));

        let label = gtk::Label::new(None);
        label.set_focusable(false);
        assert!(!can_take(label.upcast_ref()));
    }

    #[gtk::test]
    fn the_text_of_an_entry_is_not_selected_when_it_gets_the_focus_back() {
        start_application();
        let entry = gtk::SearchEntry::new();
        let window = gtk::Window::builder().child(&entry).build();
        shown(&window);
        entry.set_text("rust async");
        let text: gtk::Text = crate::testing::widget_inspection::find_descendant_by_type(&entry)
            .expect("the text of the entry");
        text.set_position(4);

        assert!(give(text.upcast_ref()));

        assert_eq!(
            GtkWindowExt::focus(&window).as_ref(),
            Some(text.upcast_ref())
        );
        assert_eq!(text.selection_bounds(), None, "nothing is selected");
        assert_eq!(text.position(), 4, "the cursor stays");
        window.destroy();
    }

    #[gtk::test]
    fn the_article_is_the_visible_scrolled_area_and_never_a_hidden_one() {
        let hidden = gtk::ScrolledWindow::new();
        hidden.set_visible(false);
        let shown = gtk::ScrolledWindow::new();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&hidden);
        content.append(&shown);

        assert_eq!(scroller_of(content.upcast_ref()), Some(shown));

        content.set_visible(false);
        assert_eq!(scroller_of(content.upcast_ref()), None);
    }
}
