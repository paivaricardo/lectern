// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The two arrangements of the window, as `shell.md` draws them ("Layout" and
//! "Breakpoints"), with no relm4 and no screen in them.
//!
//! An `AdwMultiLayoutView` holds two layouts and moves the same three
//! children, the sections pane, the list and the reader, between them. The
//! children are whole panes (`AdwToolbarView`s), each with its header bar, so
//! a move changes their parent and nothing inside them.
//!
//! What a move keeps and what it loses was proved in
//! `testing/widget_proofs.rs`; the plan of TAR-064 (`plans/TAR-064.md`) sums it
//! up. In short: the selection, the scroll position, the focus and the text of
//! an entry stay; an `AdwAnimation` whose widget is moved jumps to its end.

use std::cell::Cell;
use std::rc::Rc;

use gettextrs::gettext;
use relm4::{adw, gtk};

use adw::prelude::*;

use crate::contract::{Layout, Page};

/// The id of the slot, and of the child, that holds the sections pane.
pub const SLOT_SECTIONS: &str = "sections";
/// The id of the slot, and of the child, that holds the list.
pub const SLOT_LIST: &str = "list";
/// The id of the slot, and of the child, that holds the reader.
pub const SLOT_READER: &str = "reader";

/// The name of the arrangement with the panes side by side.
const SPLIT: &str = "split";
/// The name of the arrangement with the three pages.
const PAGES: &str = "pages";

/// The width of the sections pane, in sp: fixed, since it fits the four
/// labeled areas.
pub const SECTIONS_WIDTH: f64 = 296.0;
/// The list's share of the split view that holds it.
pub const LIST_WIDTH_FRACTION: f64 = 0.35;
/// The narrowest the list gets, in sp.
pub const LIST_MIN_WIDTH: f64 = 320.0;
/// The widest the list gets, in sp.
pub const LIST_MAX_WIDTH: f64 = 400.0;
/// Up to this width, in sp, the sections pane is an overlay.
pub const MEDIUM_BREAKPOINT: f64 = 1180.0;
/// Up to this width, in sp, the window has three pages.
pub const NARROW_BREAKPOINT: f64 = 860.0;
/// The smallest window, in sp. Libadwaita asks every window that has
/// breakpoints for one. The design gives none: this is the width of the
/// phones GNOME targets, and it leaves the 400 sp of the narrow screenshots
/// room to spare.
pub const MIN_WIDTH: i32 = 360;
/// The smallest window's height, in sp.
pub const MIN_HEIGHT: i32 = 294;

/// The arrangements of the window, and the handles that the window and its
/// breakpoints need. Cloning it clones the handles, not the widgets.
#[derive(Clone)]
pub struct Layouts {
    /// Holds both arrangements and the three children.
    pub view: adw::MultiLayoutView,
    /// "split": the sections pane is its sidebar, and it overlays when
    /// collapsed.
    pub outer_split: adw::OverlaySplitView,
    /// "split": the list and the reader.
    pub inner_split: adw::NavigationSplitView,
    /// "pages": its sidebar is the pair sections and list, its content the
    /// reader. Always collapsed.
    pub outer_pages: adw::NavigationSplitView,
    /// "pages": its sidebar is the sections, its content the list. Always
    /// collapsed.
    pub inner_pages: adw::NavigationSplitView,
    /// The page of the list in each arrangement, and the page of the reader:
    /// their titles are what the Back button of the next page says and what a
    /// screen reader announces, so they follow what the pane shows.
    list_pages: [adw::NavigationPage; 2],
    reader_pages: [adw::NavigationPage; 2],
    /// Whether the person wants the sections pane shown when the panes are
    /// side by side. Narrowing past the first breakpoint hides it over the
    /// list; widening again puts back what the person had chosen, not what
    /// libadwaita left.
    wide_sidebar: Rc<Cell<bool>>,
}

/// A navigation page around a slot.
fn page_of(slot: &str, title: &str) -> adw::NavigationPage {
    adw::NavigationPage::new(&adw::LayoutSlot::new(slot), title)
}

fn name_pages(pages: &[adw::NavigationPage; 2], title: &str, generic: &str) {
    let title = if title.is_empty() { generic } else { title };
    for page in pages {
        page.set_title(title);
    }
}

impl Layouts {
    /// Builds both arrangements, with no children yet: see [`Self::place`].
    pub fn new() -> Self {
        let outer_split = adw::OverlaySplitView::builder()
            .min_sidebar_width(SECTIONS_WIDTH)
            .max_sidebar_width(SECTIONS_WIDTH)
            .sidebar(&adw::LayoutSlot::new(SLOT_SECTIONS))
            .build();
        let list_pages = [
            page_of(SLOT_LIST, &gettext("List")),
            page_of(SLOT_LIST, &gettext("List")),
        ];
        let reader_pages = [
            page_of(SLOT_READER, &gettext("Reader")),
            page_of(SLOT_READER, &gettext("Reader")),
        ];
        let inner_split = adw::NavigationSplitView::builder()
            .sidebar_width_fraction(LIST_WIDTH_FRACTION)
            .min_sidebar_width(LIST_MIN_WIDTH)
            .max_sidebar_width(LIST_MAX_WIDTH)
            .sidebar(&list_pages[0])
            .content(&reader_pages[0])
            .build();
        outer_split.set_content(Some(&inner_split));
        let split = adw::Layout::new(&outer_split);
        split.set_name(Some(SPLIT));

        let inner_pages = adw::NavigationSplitView::builder()
            .collapsed(true)
            .sidebar(&page_of(SLOT_SECTIONS, &gettext("Sections")))
            .content(&list_pages[1])
            .build();
        let outer_pages = adw::NavigationSplitView::builder()
            .collapsed(true)
            .sidebar(&adw::NavigationPage::new(
                &inner_pages,
                &gettext("Sections"),
            ))
            .content(&reader_pages[1])
            .build();
        let pages = adw::Layout::new(&outer_pages);
        pages.set_name(Some(PAGES));

        let view = adw::MultiLayoutView::new();
        view.add_layout(split);
        view.add_layout(pages);
        view.set_layout_name(SPLIT);

        let wide_sidebar = Rc::new(Cell::new(true));
        let chosen = Rc::clone(&wide_sidebar);
        outer_split.connect_collapsed_notify(move |split| {
            // Widening past the breakpoint: the pane is what the person chose
            // for the wide arrangement.
            if !split.is_collapsed() {
                split.set_show_sidebar(chosen.get());
            }
        });

        Self {
            view,
            outer_split,
            inner_split,
            outer_pages,
            inner_pages,
            list_pages,
            reader_pages,
            wide_sidebar,
        }
    }

    /// Names the page of the list by the section it shows ("Inbox"); an empty
    /// name is the generic one.
    pub fn name_list(&self, title: &str) {
        name_pages(&self.list_pages, title, &gettext("List"));
    }

    /// Names the page of the reader by the article it shows; an empty title is
    /// the generic one.
    pub fn name_reader(&self, title: &str) {
        name_pages(&self.reader_pages, title, &gettext("Reader"));
    }

    #[cfg(test)]
    pub(crate) fn list_pages(&self) -> [adw::NavigationPage; 2] {
        self.list_pages.clone()
    }

    #[cfg(test)]
    pub(crate) fn reader_pages(&self) -> [adw::NavigationPage; 2] {
        self.reader_pages.clone()
    }

    /// Hands the three panes to the view, which puts each one in the slot of
    /// the arrangement that shows. Call it once.
    pub fn place(
        &self,
        sections: &impl IsA<gtk::Widget>,
        list: &impl IsA<gtk::Widget>,
        reader: &impl IsA<gtk::Widget>,
    ) {
        self.view.set_child(SLOT_SECTIONS, sections);
        self.view.set_child(SLOT_LIST, list);
        self.view.set_child(SLOT_READER, reader);
    }

    /// The arrangement that shows now.
    pub fn layout(&self) -> Layout {
        layout_of(&self.view)
    }

    /// The page that shows in the "pages" arrangement. The arrangement does
    /// not say which one is on screen: the two navigation views do.
    pub fn page(&self) -> Page {
        page_in(&self.outer_pages, &self.inner_pages)
    }

    /// Shows `page` in the "pages" arrangement. In "split" it only remembers
    /// it, for the next time the window gets narrow.
    pub fn show_page(&self, page: Page) {
        self.outer_pages.set_show_content(page == Page::Reader);
        self.inner_pages.set_show_content(page != Page::Sections);
    }

    /// With the sections pane over the list (the medium width), closes it:
    /// entering a section is the end of what the pane was opened for. In the
    /// wide arrangement the pane stays, and in the narrow one it is a page.
    pub fn hide_overlaid_sidebar(&self) {
        if self.outer_split.is_collapsed() {
            self.outer_split.set_show_sidebar(false);
        }
    }

    /// Shows or hides the sections, whatever the arrangement: the pane in the
    /// wide ones (which stays hidden or shown until the person says
    /// otherwise), the page of the sections in the narrow one, which is left
    /// again for the list. The narrow one never touches the pane, or widening
    /// the window later would find it hidden.
    pub fn toggle_sections(&self) {
        if self.layout() == Layout::Pages {
            self.show_page(if self.page() == Page::Sections {
                Page::List
            } else {
                Page::Sections
            });
        } else {
            let show = !self.outer_split.shows_sidebar();
            // Side by side, the choice stays until the person makes another;
            // over the list it is only for the moment.
            if !self.outer_split.is_collapsed() {
                self.wide_sidebar.set(show);
            }
            self.outer_split.set_show_sidebar(show);
        }
    }

    /// Goes one page back in the narrow arrangement: from the reader to the
    /// list, from the list to the sections. It reads the page from the
    /// widgets, not from a copy, so that two Backs in a row go back two pages.
    /// In the wide arrangement there is no page to go back from.
    pub fn back(&self) {
        if self.layout() != Layout::Pages {
            return;
        }
        match self.page() {
            Page::Reader => self.show_page(Page::List),
            Page::List => self.show_page(Page::Sections),
            Page::Sections => {}
        }
    }

    /// Calls `callback` each time the page changes, by a call of
    /// [`Self::show_page`], the Back button, the swipe or Alt+Left.
    pub fn connect_page_changed(&self, callback: impl Fn(Page) + Clone + 'static) {
        // The closures are connected to the two views: holding the views
        // strongly in them would make each view own itself, and a window
        // closed would never free its panes.
        let layouts = (self.outer_pages.downgrade(), self.inner_pages.downgrade());
        let notify = move |_: &adw::NavigationSplitView| {
            if let (Some(outer), Some(inner)) = (layouts.0.upgrade(), layouts.1.upgrade()) {
                callback(page_in(&outer, &inner));
            }
        };
        self.outer_pages.connect_show_content_notify(notify.clone());
        self.inner_pages.connect_show_content_notify(notify);
    }

    /// Calls `callback` each time the arrangement changes.
    pub fn connect_layout_changed(&self, callback: impl Fn(Layout) + 'static) {
        self.view
            .connect_layout_name_notify(move |view| callback(layout_of(view)));
    }

    /// Adds the two breakpoints of `shell.md` to `window`:
    ///
    /// ```text
    /// max-width: 1180sp  ->  outer_split.collapsed = true
    /// max-width: 860sp   ->  view.layout-name = "pages"
    /// ```
    ///
    /// The rest of what the narrow breakpoint changes (each area's
    /// `AdwSidebar` goes to page mode, the area switcher moves to a bottom
    /// bar, the reader's actions to its bottom bar) is done by the panes
    /// themselves when they hear `LayoutChanged`, since the setters of a
    /// breakpoint cannot reach into another component's widgets, nor widgets
    /// that do not exist yet when the window is built.
    pub fn add_breakpoints(&self, window: &adw::ApplicationWindow) {
        let medium = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            MEDIUM_BREAKPOINT,
            adw::LengthUnit::Sp,
        ));
        medium.add_setter(&self.outer_split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(medium);

        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            NARROW_BREAKPOINT,
            adw::LengthUnit::Sp,
        ));
        narrow.add_setter(&self.view, "layout-name", Some(&PAGES.to_value()));
        window.add_breakpoint(narrow);
    }
}

/// Keeps the cursor and the selection of an entry through a move between
/// arrangements.
///
/// A trap of `AdwMultiLayoutView`: the move unmaps the entry and maps it
/// again, and GTK focuses it again on the way, which selects all its text, so
/// that the next key the person types replaces the lot. This notes the cursor
/// and the selection when the entry is unmapped and puts them back in the idle
/// that follows the map, after GTK is done with the focus. Call it once for
/// each entry that sits in a pane that moves: the search entry of the list,
/// the entries of a popover that hangs from a pane.
pub fn keep_selection(entry: &(impl IsA<gtk::Editable> + IsA<gtk::Widget>)) {
    let saved = Rc::new(Cell::new(None));
    let noted = Rc::clone(&saved);
    entry.connect_unmap(move |entry| {
        let editable = entry.upcast_ref::<gtk::Editable>();
        let cursor = editable.position();
        noted.set(Some(
            editable.selection_bounds().unwrap_or((cursor, cursor)),
        ));
    });
    entry.connect_map(move |entry| {
        // The first map has nothing to give back.
        let Some((start, end)) = saved.take() else {
            return;
        };
        let entry = entry.clone();
        gtk::glib::idle_add_local_once(move || {
            let editable = entry.upcast_ref::<gtk::Editable>();
            if start == end {
                editable.set_position(start);
            } else {
                editable.select_region(start, end);
            }
        });
    });
}

impl Default for Layouts {
    fn default() -> Self {
        Self::new()
    }
}

/// The arrangement that `view` shows.
fn layout_of(view: &adw::MultiLayoutView) -> Layout {
    match view.layout_name().as_deref() {
        Some(PAGES) => Layout::Pages,
        _ => Layout::Split,
    }
}

/// The page that the two navigation views of "pages" show.
fn page_in(outer: &adw::NavigationSplitView, inner: &adw::NavigationSplitView) -> Page {
    if outer.shows_content() {
        Page::Reader
    } else if inner.shows_content() {
        Page::List
    } else {
        Page::Sections
    }
}
