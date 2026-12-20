// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A row of the list, as `shell.md` draws it ("The list row"): the source and
//! the author, the title (two lines at most), the footer (the reading, up to
//! two tags and "+N", the marks, the date) and the thumbnail.
//!
//! A row is built once for each widget the list view makes (`setup`), and
//! only filled when it is bound to an article, so that twenty thousand
//! articles cost the few dozen widgets that are on screen. A row that changes
//! is filled again where it is ([`Entry::set`]): the others are not touched,
//! and the selection and the scroll stay.
//!
//! The titles, the sources, the authors and the tags come from outside: they
//! are shown as text, never as markup.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gettextrs::{gettext, pgettext};
use lectern_core::facade::row::{Reading, Row};
use relm4::gtk::prelude::*;
use relm4::gtk::{self, glib};
use relm4::typed_view::list::RelmListItem;

use super::day::{self, Formats};
use super::meta::MetaLayout;
use super::place::{self, Place};
use super::thumbs::{Cached, Thumbs};
use crate::contract::{drag, AppCore, ItemId, View};
use crate::core::words::title_of;
use lectern_core::library::types::Residence;

/// How many tags a row names before "+N".
const TAGS: usize = 2;

/// What every row of a list shares.
pub struct Context {
    /// The section on screen: the Archive's own rows carry no Archive mark.
    pub view: Cell<View>,
    /// Whether an account is connected: only then does a row that lives only
    /// in Lectern say so.
    pub connected: Cell<bool>,
    /// The clock, in seconds since the Unix epoch: a test sets its own.
    pub clock: Cell<fn() -> i64>,
    /// The calendar of the person.
    pub zone: glib::TimeZone,
    pub formats: Formats,
    pub thumbs: Rc<Thumbs>,
    /// The rows are the results of a search of the whole library (TAR-068): one
    /// that is not in Inbox names its place, and shows one tag and not two.
    pub names_place: Cell<bool>,
}

impl Context {
    pub fn new(core: AppCore, view: View) -> Rc<Self> {
        Rc::new(Self {
            view: Cell::new(view),
            connected: Cell::new(false),
            clock: Cell::new(now),
            zone: glib::TimeZone::local(),
            formats: Formats::translated(),
            thumbs: Rc::new(Thumbs::new(core)),
            names_place: Cell::new(false),
        })
    }

    /// The context of a second list beside this one (the results of a search),
    /// which shares its thumbnails.
    pub fn alongside(other: &Self, view: View) -> Rc<Self> {
        Rc::new(Self {
            view: Cell::new(view),
            connected: Cell::new(other.connected.get()),
            clock: Cell::new(other.clock.get()),
            zone: other.zone.clone(),
            formats: Formats::translated(),
            thumbs: Rc::clone(&other.thumbs),
            names_place: Cell::new(false),
        })
    }
}

/// The clock of the app: seconds since the Unix epoch.
fn now() -> i64 {
    glib::real_time() / 1_000_000
}

/// An article of the list, as the view holds it.
pub struct Entry {
    shared: Rc<Shared>,
}

struct Shared {
    context: Rc<Context>,
    row: RefCell<Row>,
    /// The widgets that show it now, when it is on screen.
    bound: RefCell<Option<RowView>>,
    /// The image the thumbnail was asked for, and the work that asks.
    thumb: RefCell<(Option<String>, Option<glib::JoinHandle<()>>)>,
}

impl Entry {
    pub fn new(context: &Rc<Context>, row: Row) -> Self {
        Self {
            shared: Rc::new(Shared {
                context: Rc::clone(context),
                row: RefCell::new(row),
                bound: RefCell::new(None),
                thumb: RefCell::new((None, None)),
            }),
        }
    }

    /// The same row, to hold while the view calls back: a `Ref` of the store's
    /// entry must not be held when the keyboard moves, since the view binds
    /// and unbinds rows then.
    pub fn clone_handle(&self) -> Self {
        Self {
            shared: Rc::clone(&self.shared),
        }
    }

    pub fn id(&self) -> ItemId {
        self.shared.row.borrow().item.id
    }

    /// Whether the person sees any of it in `scroll`, or all of it when `whole`.
    pub fn is_seen_in(&self, scroll: &gtk::ScrolledWindow, whole: bool) -> bool {
        let bound = self.shared.bound.borrow();
        let Some(view) = bound.as_ref().filter(|view| view.root.is_mapped()) else {
            return false;
        };
        view.root.compute_bounds(scroll).is_some_and(|place| {
            let (top, bottom) = (f64::from(place.y()), f64::from(place.y() + place.height()));
            let height = f64::from(scroll.height());
            if whole {
                top >= 0.0 && bottom <= height
            } else {
                bottom > 0.0 && top < height
            }
        })
    }

    /// Gives the keyboard to the row, where it is.
    pub fn take_focus(&self) {
        let widget = self
            .shared
            .bound
            .borrow()
            .as_ref()
            .and_then(|view| view.root.parent());
        if let Some(widget) = widget {
            widget.grab_focus();
        }
    }

    /// What the view says of the row to a screen reader.
    #[cfg(test)]
    pub fn accessible(&self) -> Option<(String, String)> {
        let bound = self.shared.bound.borrow();
        let item = bound.as_ref()?.item.borrow().upgrade()?;
        Some((
            item.accessible_label().to_string(),
            item.accessible_description().to_string(),
        ))
    }

    /// Replaces what the entry says, and draws it again if it is on screen.
    pub fn set(&self, row: Row) {
        *self.shared.row.borrow_mut() = row;
        self.shared.show();
    }

    /// Draws it again if it is on screen (the day turned, the account came).
    pub fn refresh(&self) {
        self.shared.show();
    }

    /// Whether it is on screen.
    pub fn is_bound(&self) -> bool {
        self.shared.bound.borrow().is_some()
    }

    /// The thumbnail was asked for and had no image: ask again.
    pub fn retry_thumbnail(&self) {
        self.shared.thumb.borrow_mut().0 = None;
        self.shared.show();
    }
}

impl Shared {
    fn show(self: &Rc<Self>) {
        let Some(view) = self.bound.borrow().clone() else {
            return;
        };
        let row = self.row.borrow();
        view.fill(&row, &self.context);
        view.id.set(row.item.id.0);
        let wanted = row.item.image_url.clone();
        drop(row);
        self.show_thumbnail(&view, wanted);
    }

    fn show_thumbnail(self: &Rc<Self>, view: &RowView, wanted: Option<String>) {
        let mut thumb = self.thumb.borrow_mut();
        if thumb.0 == wanted && wanted.is_some() {
            return;
        }
        if let Some(work) = thumb.1.take() {
            work.abort();
        }
        thumb.0.clone_from(&wanted);
        view.picture.set_paintable(gtk::gdk::Paintable::NONE);
        view.thumb.remove_css_class("list-thumb-missing");
        let Some(address) = wanted else {
            view.thumb.set_visible(false);
            return;
        };
        match self.context.thumbs.cached(&address) {
            Some(Cached::Image(texture)) => {
                view.picture.set_paintable(Some(&texture));
                view.thumb.set_visible(true);
            }
            Some(Cached::Missing) => view.thumb.set_visible(false),
            // The room is kept while it comes, so that the title does not
            // move when the picture arrives.
            None => {
                view.thumb.set_visible(true);
                let view = view.clone();
                let work = self
                    .context
                    .thumbs
                    .load(address, move |texture| match texture {
                        Some(texture) => view.picture.set_paintable(Some(&texture)),
                        // The room stays while the row is on screen: a row
                        // that gets shorter under the eyes moves the one the
                        // person reads. It goes when the row is made again.
                        None => view.thumb.add_css_class("list-thumb-missing"),
                    });
                thumb.1 = Some(work);
            }
        }
    }
}

impl RelmListItem for Entry {
    type Root = gtk::Box;
    type Widgets = RowView;

    fn setup(item: &gtk::ListItem) -> (Self::Root, Self::Widgets) {
        let view = RowView::build();
        *view.item.borrow_mut() = item.downgrade();
        // A click selects the row and opens it. The view would select by the
        // pointer being over a row if it were told to activate on a single
        // click, and the wheel would then open articles under a still pointer.
        let click = gtk::GestureClick::new();
        click.set_button(gtk::gdk::BUTTON_PRIMARY);
        let weak = item.downgrade();
        click.connect_released(move |gesture, _, x, y| {
            let (Some(item), Some(widget)) = (weak.upgrade(), gesture.widget()) else {
                return;
            };
            if !widget.contains(x, y) {
                return;
            }
            let at = item.position();
            let _ =
                widget.activate_action("list.select-item", Some(&(at, false, false).to_variant()));
            let _ = widget.activate_action("list.activate-item", Some(&at.to_variant()));
        });
        view.root.add_controller(click);
        (view.root.clone(), view)
    }

    fn bind(&mut self, widgets: &mut Self::Widgets, _root: &mut Self::Root) {
        *self.shared.bound.borrow_mut() = Some(widgets.clone());
        // The thumbnail is asked for again: what the widget showed was another
        // article's.
        self.shared.thumb.borrow_mut().0 = None;
        self.shared.show();
    }

    fn unbind(&mut self, _widgets: &mut Self::Widgets, root: &mut Self::Root) {
        // The widget may show another article next, which nobody drags.
        root.remove_css_class(DRAGGED);
        *self.shared.bound.borrow_mut() = None;
        let mut thumb = self.shared.thumb.borrow_mut();
        thumb.0 = None;
        if let Some(work) = thumb.1.take() {
            work.abort();
        }
    }
}

/// The widgets of one row.
#[derive(Clone)]
pub struct RowView {
    pub root: gtk::Box,
    /// The item of the view that holds the row: the one a screen reader finds.
    item: Rc<RefCell<glib::WeakRef<gtk::ListItem>>>,
    id: Rc<Cell<i64>>,
    meta: gtk::Box,
    badge: gtk::Label,
    source: gtk::Label,
    author: gtk::Label,
    title: gtk::Label,
    pub thumb: gtk::Overlay,
    pub picture: gtk::Picture,
    ring: gtk::DrawingArea,
    ring_value: Rc<Cell<f64>>,
    done: gtk::Image,
    reading: gtk::Label,
    chips: Vec<gtk::Label>,
    /// Where a result of a search lives (TAR-068).
    place: Place,
    archived: gtk::Image,
    only_here: gtk::Image,
    star: gtk::Image,
    date: gtk::Label,
}

fn caption(css: &[&str]) -> gtk::Label {
    let label = gtk::Label::builder()
        .xalign(0.0)
        .css_classes(css.iter().map(ToString::to_string).collect::<Vec<_>>())
        .build();
    label.add_css_class("caption");
    label
}

fn mark(icon: &str, css: &str) -> gtk::Image {
    gtk::Image::builder()
        .icon_name(icon)
        .pixel_size(12)
        .css_classes([css])
        .visible(false)
        .build()
}

/// The class of a row whose article is being dragged.
const DRAGGED: &str = "list-dragged";

/// What a row says of the drag of its article: that it began and, once, that
/// it ended, however it ended.
///
/// The article may leave the list in the middle (a sync), and its row with it:
/// a row that is out of the window reaches nobody. So the end is told through
/// the view that held the row when the drag began, or the sidebar would stay
/// dimmed.
#[derive(Clone)]
struct DragTeller {
    row: glib::WeakRef<gtk::Box>,
    /// The view that was told of the beginning and not yet of the end.
    told: Rc<RefCell<Option<glib::WeakRef<gtk::Widget>>>>,
}

impl DragTeller {
    fn new(row: &gtk::Box) -> Self {
        Self {
            row: row.downgrade(),
            told: Rc::default(),
        }
    }

    fn begin(&self, item: ItemId) {
        let Some(row) = self.row.upgrade() else {
            return;
        };
        let Some(view) = row.ancestor(gtk::ListView::static_type()) else {
            return;
        };
        row.add_css_class(DRAGGED);
        let _ = view.activate_action("dragging.begin", Some(&item.0.to_variant()));
        *self.told.borrow_mut() = Some(view.downgrade());
    }

    fn end(&self) {
        if let Some(row) = self.row.upgrade() {
            row.remove_css_class(DRAGGED);
        }
        let told = self.told.borrow_mut().take();
        if let Some(view) = told.and_then(|view| view.upgrade()) {
            let _ = view.activate_action("dragging.end", None);
        }
    }
}

impl RowView {
    #[expect(
        clippy::too_many_lines,
        reason = "one widget after the other, in the order they are on the row"
    )]
    fn build() -> Self {
        let badge = gtk::Label::builder()
            .css_classes(["list-tile"])
            .valign(gtk::Align::Center)
            .build();
        let source = caption(&["list-source"]);
        source.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let author = caption(&["list-author", "dim-label"]);
        author.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        meta.set_layout_manager(Some(MetaLayout::new()));
        meta.add_css_class("list-meta");
        meta.append(&badge);
        meta.append(&source);
        meta.append(&author);

        let title = gtk::Label::builder()
            .css_classes(["list-title"])
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();

        // With a thumbnail beside them the two share what its height adds to
        // theirs, as the rows of the mockup's grid do: the meta line in the
        // middle of its half, the title at the top of the other.
        meta.set_vexpand(true);
        meta.set_valign(gtk::Align::Center);
        title.set_vexpand(true);
        title.set_valign(gtk::Align::Start);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 3);
        text.set_hexpand(true);
        text.append(&meta);
        text.append(&title);

        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .build();
        // The picture lies over a square that is always the same: in a box, it
        // would grow to the height of the text beside it when that is large.
        let thumb = gtk::Overlay::builder()
            .css_classes(["list-thumb"])
            .valign(gtk::Align::Start)
            .halign(gtk::Align::End)
            .margin_top(2)
            .overflow(gtk::Overflow::Hidden)
            .visible(false)
            .build();
        thumb.set_size_request(64, 64);
        thumb.add_overlay(&picture);

        let top = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        top.append(&text);
        top.append(&thumb);

        // The footer.
        let ring_value = Rc::new(Cell::new(0.0));
        let ring = gtk::DrawingArea::builder()
            .css_classes(["list-ring"])
            .content_width(16)
            .content_height(16)
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        ring.set_draw_func({
            let value = Rc::clone(&ring_value);
            move |area, cairo, width, height| draw_ring(area, cairo, width, height, value.get())
        });
        let done = gtk::Image::builder()
            .icon_name("object-select-symbolic")
            .pixel_size(12)
            .css_classes(["success"])
            .visible(false)
            .build();
        let reading = caption(&["list-reading", "numeric"]);
        let chips_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        chips_box.set_hexpand(true);
        chips_box.set_overflow(gtk::Overflow::Hidden);
        let chips: Vec<gtk::Label> = (0..=TAGS)
            .map(|index| {
                let chip = caption(if index < TAGS {
                    &["tag-chip", "list-chip"][..]
                } else {
                    &["list-more"][..]
                });
                chip.set_ellipsize(gtk::pango::EllipsizeMode::End);
                chip.set_max_width_chars(16);
                chip.set_visible(false);
                chips_box.append(&chip);
                chip
            })
            .collect();
        let place = Place::build();
        let archived = mark("box-symbolic", "list-mark");
        archived.set_tooltip_text(Some(&gettext("Archived")));
        let only_here = mark("cloud-disabled-symbolic", "list-mark");
        only_here.set_tooltip_text(Some(&gettext("Only in Lectern")));
        let star = mark("starred-symbolic", "list-mark");
        star.update_property(&[gtk::accessible::Property::Label(&gettext("Favorite"))]);
        let date = caption(&["list-date", "dim-label", "numeric"]);

        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        footer.add_css_class("list-footer");
        for widget in [
            ring.upcast_ref::<gtk::Widget>(),
            done.upcast_ref(),
            reading.upcast_ref(),
            chips_box.upcast_ref(),
            place.widget().upcast_ref(),
            archived.upcast_ref(),
            only_here.upcast_ref(),
            star.upcast_ref(),
            date.upcast_ref(),
        ] {
            footer.append(widget);
        }

        let root = gtk::Box::new(gtk::Orientation::Vertical, 3);
        root.add_css_class("list-row");
        root.append(&top);
        root.append(&footer);

        // Dragging an article onto a folder in the sidebar (`contract::drag`).
        let id = Rc::new(Cell::new(0));
        let source_of_drag = gtk::DragSource::new();
        source_of_drag.set_actions(gtk::gdk::DragAction::MOVE);
        source_of_drag.connect_prepare({
            let id = Rc::clone(&id);
            move |_, _, _| Some(drag::provider(ItemId(id.get())))
        });
        // The sidebar dims the folders that cannot take it, while it is held:
        // `Rows` answers these two actions (`dragging.begin`, `dragging.end`).
        // The signals are heard with their values as they come (the drag
        // itself is not needed), so that a test can say them.
        let teller = DragTeller::new(&root);
        source_of_drag.connect_local("drag-begin", false, {
            let (id, teller) = (Rc::clone(&id), teller.clone());
            move |_| {
                teller.begin(ItemId(id.get()));
                None
            }
        });
        source_of_drag.connect_local("drag-cancel", false, {
            let teller = teller.clone();
            move |_| {
                teller.end();
                Some(false.to_value())
            }
        });
        source_of_drag.connect_local("drag-end", false, move |_| {
            teller.end();
            None
        });
        root.add_controller(source_of_drag);

        Self {
            root,
            item: Rc::new(RefCell::new(glib::WeakRef::new())),
            id,
            meta,
            badge,
            source,
            author,
            title,
            thumb,
            picture,
            ring,
            ring_value,
            done,
            reading,
            chips,
            place,
            archived,
            only_here,
            star,
            date,
        }
    }

    /// Writes the row in the widgets.
    fn fill(&self, row: &Row, context: &Context) {
        let item = &row.item;
        let title = title_of(item);
        self.title.set_label(&title);

        // The meta line.
        let site = item
            .domain
            .as_deref()
            .map(|domain| domain.strip_prefix("www.").unwrap_or(domain))
            .filter(|domain| !domain.is_empty());
        let author = item.author.as_deref().filter(|author| !author.is_empty());
        self.badge.set_visible(site.is_some());
        self.source.set_visible(site.is_some());
        if let Some(site) = site {
            self.source.set_label(site);
            self.badge.set_label(&initial_of(site));
            for index in 0..TILE_COLORS {
                self.badge.remove_css_class(&format!("list-tile-{index}"));
            }
            self.badge
                .add_css_class(&format!("list-tile-{}", tile_color(site)));
        }
        self.author.set_visible(author.is_some());
        self.author.set_label(author.unwrap_or_default());
        self.meta.set_visible(site.is_some() || author.is_some());

        // The reading.
        let (ring, done, text) = match row.reading() {
            Reading::NotDownloaded => (None, false, gettext("Not downloaded")),
            Reading::NotStarted { minutes } => (
                None,
                false,
                minutes.map_or_else(String::new, |minutes| minutes_of(minutes.get(), false)),
            ),
            Reading::Started { progress, left } => (
                Some(progress),
                false,
                left.map_or_else(|| percent(progress), |left| minutes_of(left.get(), true)),
            ),
            Reading::Finished => (None, true, gettext("Finished")),
        };
        self.ring.set_visible(ring.is_some());
        if let Some(progress) = ring {
            self.ring_value.set(progress);
            self.ring.queue_draw();
        }
        self.done.set_visible(done);
        self.reading.set_visible(!text.is_empty());
        self.reading.set_label(&text);
        // Started and finished are told in full strength, the rest is dimmed.
        for (class, on) in [("dim-label", ring.is_none() && !done), ("success", done)] {
            if on {
                self.reading.add_css_class(class);
            } else {
                self.reading.remove_css_class(class);
            }
        }

        // The tags: two, or one when the row names its place (TAR-068).
        let place = Place::of(row, context.names_place.get());
        self.place.show(place.as_ref());
        let named = if place.is_some() {
            place::TAGS_WITH_PLACE
        } else {
            TAGS
        };
        for (index, chip) in self.chips.iter().enumerate() {
            let label = if index < named {
                row.tags.get(index).map(|tag| tag.name.clone())
            } else if index == TAGS && row.tags.len() > named {
                Some(format!("+{}", row.tags.len() - named))
            } else {
                None
            };
            chip.set_visible(label.is_some());
            chip.set_label(&label.unwrap_or_default());
        }

        // The marks, and the date.
        self.archived.set_visible(
            item.archived && context.view.get() != View::Archive && !context.names_place.get(),
        );
        self.only_here
            .set_visible(item.residence == Residence::Local && context.connected.get());
        self.star.set_visible(item.liked);
        self.date.set_label(&day::label(
            item.saved_at.as_second(),
            (context.clock.get())(),
            &context.zone,
            &context.formats,
        ));

        let description = self.description(row, site, author, text);
        if let Some(item) = self.item.borrow().upgrade() {
            item.set_accessible_label(&title);
            item.set_accessible_description(&description);
        }
        self.root.update_property(&[
            gtk::accessible::Property::Label(&title),
            gtk::accessible::Property::Description(&description),
        ]);
    }

    /// What a screen reader says besides the title: where it comes from, the
    /// time left or the state, the marks, the tags and the date. The view reads
    /// the item that holds the row, not the row inside it.
    fn description(
        &self,
        row: &Row,
        site: Option<&str>,
        author: Option<&str>,
        text: String,
    ) -> String {
        let marks = [
            (self.star.is_visible(), gettext("Favorite")),
            (self.archived.is_visible(), gettext("Archived")),
            (self.only_here.is_visible(), gettext("Only in Lectern")),
        ];
        [
            site.map(str::to_owned),
            author.map(str::to_owned),
            Some(text),
        ]
        .into_iter()
        .flatten()
        .chain(
            marks
                .into_iter()
                .filter_map(|(on, words)| on.then_some(words)),
        )
        .chain(self.place.words())
        .chain(row.tags.iter().map(|tag| tag.name.clone()))
        .chain([self.date.label().to_string()])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// "12 min", or "5 min left".
fn minutes_of(minutes: u32, left: bool) -> String {
    let text = if left {
        pgettext("list row, reading time left", "{} min left")
    } else {
        pgettext("list row, reading time", "{} min")
    };
    text.replace("{}", &minutes.to_string())
}

/// "40%", for an article that was started and whose length is not known.
fn percent(progress: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a share from 0 to 1, as a whole number from 0 to 100"
    )]
    let whole = (progress.clamp(0.0, 1.0) * 100.0).round() as u32;
    pgettext("list row, share read", "{}%").replace("{}", &whole.to_string())
}

/// How many colors the tile of a site may have.
const TILE_COLORS: usize = 8;

/// The letter on the tile of a site.
fn initial_of(site: &str) -> String {
    site.chars()
        .find(|letter| letter.is_alphanumeric())
        .map_or_default(|letter| letter.to_uppercase().collect())
}

/// A color for a site, always the same one.
fn tile_color(site: &str) -> usize {
    site.bytes().fold(0_usize, |sum, byte| {
        sum.wrapping_mul(31).wrapping_add(usize::from(byte))
    }) % TILE_COLORS
}

/// The ring of an article that was started: the share read in the accent
/// color, on a faint track. The CSS gives the widget the accent as its color;
/// the track is the text color of the row, faint.
fn draw_ring(
    area: &gtk::DrawingArea,
    cairo: &gtk::cairo::Context,
    width: i32,
    height: i32,
    value: f64,
) {
    let (width, height) = (f64::from(width), f64::from(height));
    // The ring of the mockup: 16 px across, a stroke of 3 px, with the ends of
    // the arc cut square (`.progress-ring`).
    let radius = width.min(height) / 2.0 - 1.5;
    let (x, y) = (width / 2.0, height / 2.0);
    cairo.set_line_width(3.0);
    let track = area
        .parent()
        .map_or_else(|| area.color(), |parent| parent.color());
    cairo.set_source_rgba(
        f64::from(track.red()),
        f64::from(track.green()),
        f64::from(track.blue()),
        0.18,
    );
    cairo.arc(x, y, radius, 0.0, std::f64::consts::TAU);
    let _ = cairo.stroke();
    let accent = area.color();
    cairo.set_source_rgba(
        f64::from(accent.red()),
        f64::from(accent.green()),
        f64::from(accent.blue()),
        f64::from(accent.alpha()),
    );
    cairo.set_line_cap(gtk::cairo::LineCap::Butt);
    let start = -std::f64::consts::FRAC_PI_2;
    cairo.arc(
        x,
        y,
        radius,
        start,
        start + std::f64::consts::TAU * value.clamp(0.0, 1.0),
    );
    let _ = cairo.stroke();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_has_always_the_same_color_and_a_letter() {
        assert_eq!(tile_color("example.org"), tile_color("example.org"));
        assert!(tile_color("example.org") < TILE_COLORS);
        assert_eq!(initial_of("éclair.example"), "É");
        assert_eq!(initial_of("_x.example"), "X");
    }
}
