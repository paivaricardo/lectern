// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The line of a row that says where the article comes from: the tile, the
//! source and the author.
//!
//! A box cannot say what the design says: the source takes at most 60 % of the
//! line, and when the line is short the author gives way first. A box shares
//! the lack of room among the children by how long each text is, so a long
//! source would shrink before a short author. This layout gives the tile what
//! it asks, then the source up to 60 % of the width, and the author what is
//! left; an author that gets less than its minimum is not shown at all.

use relm4::gtk::{self, glib};

/// What share of the line the source may take.
const SOURCE_SHARE: f64 = 0.6;
/// The most the source may take, of a line of `width`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a share of a width in pixels"
)]
fn cap(width: i32) -> i32 {
    (f64::from(width) * SOURCE_SHARE) as i32
}

/// The space between two of them.
const GAP: i32 = 6;

mod imp {
    use super::{cap, GAP};
    use relm4::gtk::prelude::*;
    use relm4::gtk::subclass::prelude::*;
    use relm4::gtk::{self, glib};

    #[derive(Default)]
    pub struct MetaLayout;

    #[glib::object_subclass]
    impl ObjectSubclass for MetaLayout {
        const NAME: &'static str = "LecternListMetaLayout";
        type Type = super::MetaLayout;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for MetaLayout {}

    impl LayoutManagerImpl for MetaLayout {
        fn measure(
            &self,
            widget: &gtk::Widget,
            orientation: gtk::Orientation,
            _for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let mut children = Vec::new();
            let mut child = widget.first_child();
            while let Some(it) = child {
                child = it.next_sibling();
                if it.should_layout() {
                    children.push(it);
                }
            }
            let (mut minimum, mut natural) = (0, 0);
            for (index, child) in children.iter().enumerate() {
                let (min, nat, _, _) = child.measure(orientation, -1);
                if orientation == gtk::Orientation::Horizontal {
                    // Only the tile cannot be cut.
                    if child.has_css_class("list-tile") {
                        minimum += min;
                    }
                    natural += nat + if index > 0 { GAP } else { 0 };
                } else {
                    minimum = minimum.max(min);
                    natural = natural.max(nat);
                }
            }
            (minimum, natural.max(minimum), -1, -1)
        }

        fn allocate(&self, widget: &gtk::Widget, width: i32, height: i32, baseline: i32) {
            let mut children = Vec::new();
            let mut child = widget.first_child();
            while let Some(it) = child {
                child = it.next_sibling();
                if it.should_layout() {
                    children.push(it);
                }
            }
            let mut x = 0;
            // The tile, then the source, then the author: what each is given.
            let mut left = width;
            let mut placed = false;
            for child in &children {
                let (min, nat, _, _) = child.measure(gtk::Orientation::Horizontal, -1);
                let gap = if placed { GAP } else { 0 };
                let share = if child.has_css_class("list-source") {
                    nat.min(cap(width))
                } else {
                    nat
                };
                let given = share.min(left - gap).max(0);
                if given == 0 || given < min.min(share) {
                    child.set_child_visible(false);
                    continue;
                }
                child.set_child_visible(true);
                placed = true;
                left -= gap;
                x += gap;
                child.size_allocate(&gtk::gdk::Rectangle::new(x, 0, given, height), baseline);
                x += given;
                left -= given;
            }
        }
    }
}

glib::wrapper! {
    /// The layout of the tile, the source and the author of a row.
    pub struct MetaLayout(ObjectSubclass<imp::MetaLayout>) @extends gtk::LayoutManager;
}

impl MetaLayout {
    pub fn new() -> Self {
        glib::Object::new()
    }
}
