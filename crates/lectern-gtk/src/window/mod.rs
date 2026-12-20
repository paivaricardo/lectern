// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The window (TAR-065): the three panes in two arrangements, the breakpoints
//! that choose between them, the toasts, the actions of the catalog and the
//! routing of everything the screens say to one another.
//!
//! The screens never talk to each other: each says something in its `Output`,
//! and the window turns it into the `Input` of whoever must hear it.

pub mod browser;
pub mod focus;
pub mod frame;
pub mod launch;
pub mod layouts;
pub mod main_menu;
pub mod restore;
pub mod style;

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use gettextrs::gettext;
use lectern_core::facade::undo::{UndoKind, Undone};
use lectern_core::facade::{Event, FacadeError, ReaderDoor};
use relm4::gtk::gio;
use relm4::{
    adw, gtk, main_application, Component, ComponentController, ComponentParts, ComponentSender,
    Controller, SimpleComponent,
};

use adw::prelude::*;

use crate::actions::catalog::{self, Owner};
use crate::actions::{self, catalog::Id};
use crate::contract::{
    view_of, AppCore, Area, Button, Layout, Notice, OpenItem, Page, RemovedFont, Services, Toasts,
    UndoId, View, Whereabouts,
};
use crate::core::{ask, listen, words};
use crate::folders::{self, Folders};
use crate::list::{self, List};
use crate::modals::about::AboutDialog;
use crate::preferences::{self, Preferences};
use crate::reader::{self, Reader};
use crate::sections::{self, Sections};
use crate::{save, tags};

use layouts::Layouts;

/// How many letters a toast holds in one line, in the narrow window, with its
/// button: a longer one is shown in as many lines as it takes.
const LONG_TOAST: usize = 28;

/// The class of the toasts while a bar is at the bottom of the window.
const OVER_THE_BAR: &str = "window-toasts-over-the-bar";

/// The sentence of a toast, in a label that wraps.
fn wrapping(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .use_markup(false)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .max_width_chars(48)
        .margin_top(8)
        .margin_bottom(8)
        .css_classes(["heading"])
        .build()
}

/// How long a toast stays, in seconds (`shell.md`, "Toasts").
const TOAST_SECONDS: u32 = 5;

/// The most undo entries whose whereabouts the window remembers: the core
/// forgets the old ones, and the event `UndoGone` says which.
const WHEREABOUTS_LIMIT: usize = 200;
/// How many notices of the sync wait for a toast with an Undo to end.
const WAITING_NOTICES: usize = 3;

/// The actions that mean nothing without an open item: they start disabled,
/// and the window enables them when the list reports one.
const ITEM_ACTIONS: [Id; 8] = [
    Id::Archive,
    Id::Favorite,
    Id::EditTags,
    Id::MoreActions,
    Id::OpenInBrowser,
    Id::CopyLink,
    Id::MoveToFolder,
    Id::Delete,
];

/// The toast on screen.
struct Showing {
    toast: adw::Toast,
    /// What it says: the toolkit forgets the title of a toast that has a
    /// custom one.
    #[cfg(test)]
    said: String,
    /// Which toast it is, to tell that it ended from that another did.
    serial: u64,
    /// What its button takes back, which may stop being possible.
    undo: Option<UndoId>,
    /// The action it is about, also when it can no longer be taken back.
    about: Option<UndoId>,
    /// It is the toast of a disconnect, which cannot outlive its Undo.
    disconnect: bool,
    /// It is in the dialog of Preferences, and closes with it.
    in_preferences: bool,
    /// The notice of the sync that it tells, to go back to the queue if
    /// another toast takes its place.
    found: Option<Found>,
    /// The font that its button brings back, which Ctrl+Z brings back too.
    restore: Option<RemovedFont>,
}

/// What the window does in a section once the sections have shown it.
#[derive(Debug, Clone)]
struct Errand {
    view: View,
    select: Option<crate::contract::ItemId>,
    /// The search to open again.
    search: Option<String>,
}

/// What the sync found, as the person is told.
struct Found {
    notice: Notice,
    /// Another toast took its place once: it does not come back again, or a
    /// person who archives one article after another would see it every time.
    came_back: bool,
}

/// What the sync found while a toast with an Undo was on screen waits for
/// that toast to end, and does not take its place (TAR-069).
#[derive(Default)]
struct Queue {
    waiting: VecDeque<Found>,
    /// The count of toasts shown, for their serials.
    shown: u64,
}

/// The window and what it knows: where the person is, and the screens.
///
/// It does navigation, toasts and the dialogs, and nothing else: each screen
/// holds an [`AppCore`] from its `Init` ([`Services`]), asks it, and listens
/// to its events. A screen that needs a command never needs a change here.
pub struct Window {
    core: AppCore,
    /// What the screens hold. The window says its own toasts through the same
    /// channel, and the tests send one as a screen would.
    services: Services,
    area: Area,
    view: View,
    item: Option<OpenItem>,
    /// The text of the search that is open, if one is.
    search: Option<String>,
    layouts: Layouts,
    layout: Layout,
    page: Page,
    toasts: adw::ToastOverlay,
    showing: Option<Showing>,
    /// Whether the core said that something can be undone.
    undoable: bool,
    /// The notices that wait for a toast with an Undo, and the toasts shown.
    queue: Queue,
    /// Preferences is open, and the toasts are the dialog's.
    in_preferences: bool,
    /// What waits for the sections to say that they show its section.
    errand: Option<Errand>,
    /// Where the person was when each action that has an Undo happened.
    whereabouts: HashMap<UndoId, Whereabouts>,
    root: adw::ApplicationWindow,
    /// Where the focus was last, to give it back when something takes it off
    /// the screen (`focus`).
    place: focus::Place,
    /// The widget that had the focus and went off the screen, while it is
    /// waited for (`Window::keep_the_focus`).
    awaited: focus::Place,
    /// For what the window says to itself after a few frames.
    input: relm4::Sender<Msg>,
    /// How many times the list was asked for the keyboard (`list::Input::Focus`):
    /// the tests see the message through it.
    #[cfg(test)]
    list_asked: Cell<usize>,
    /// The area and the section, for the window to save when it closes: the
    /// handler of `close-request` reads them where the model is out of reach.
    remembered: Rc<Cell<(Area, View)>>,
    sections: Controller<Sections>,
    list: Controller<List>,
    reader: Controller<Reader>,
    folders: Controller<Folders>,
    preferences: Controller<Preferences>,
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    /// Where the person was the last time: the area and the section.
    pub area: Area,
    pub view: View,
    /// The core, which every screen is given.
    pub core: AppCore,
    /// Where the window keeps what it restores (`restore::Restore`: the area,
    /// the section, the size). `None`: it keeps nothing, as when the schema is
    /// not installed or in the tests that do not ask for it. The window opens
    /// at the size that it holds, and saves its state when it closes.
    pub settings: Option<gio::Settings>,
}

/// What it is told.
#[derive(Debug)]
pub enum Msg {
    /// An action of the catalog was fired, by a button, a menu or a key. The
    /// window sends it to the owner.
    Action(Id),
    /// A line for the toast overlay, from any screen: the channel of
    /// [`Toasts`].
    Notice(Notice),
    /// What the core says.
    Core(Event),
    /// The arrangement changed (the window crossed 860 sp).
    LayoutChanged(Layout),
    /// The page of the narrow arrangement changed: Back, a swipe, a choice.
    PageChanged(Page),
    /// Show a page; in the wide arrangement it only remembers it.
    ShowPage(Page),
    /// Take an action back: the one named (the Undo button of its toast), or
    /// the last one (Ctrl+Z, `None`).
    Undo(Option<UndoId>),
    /// Bring a font back, which its toast or Ctrl+Z asks.
    RestoreFont(RemovedFont),
    /// The core answered a restore of a font.
    FontRestored(Result<(), FacadeError>),
    /// Open the reading settings: the button of the toast of a font that is
    /// gone.
    ChooseFont,
    /// A toast went away, however it did (its time, its button, a click on its
    /// cross, another toast): the notices of the sync that waited may show.
    ToastEnded(u64),
    /// The core undid something: `None` when there was nothing to undo.
    Undone(Result<Option<Undone>, FacadeError>),
    /// Go to an article in its section: the button of "Already in the
    /// Archive".
    GoTo {
        view: View,
        item: crate::contract::ItemId,
    },
    /// The sections screen spoke.
    Sections(sections::Output),
    /// The list screen spoke.
    List(list::Output),
    /// The reader screen spoke.
    Reader(reader::Output),
    /// The folders screen spoke.
    Folders(folders::Output),
    /// The preferences screen spoke.
    Preferences(preferences::Output),
    /// The dialog of Preferences closed.
    PreferencesClosed,
    /// Try Again was pressed in the toast of a connection.
    TryAgain,
    /// Something that may have taken the focus off the screen happened: a pane
    /// went away, the focus was cleared, a dialog closed.
    CheckFocus,
    /// The focus was waited for, for a few frames, and it did not come back.
    FocusLost,
    /// The focus goes to the list, whatever the toolkit did with it on the way
    /// (a section was entered).
    FocusList,
    /// The list page came back (Back, Esc): the keyboard goes to the rows if
    /// the toolkit left it on a button of the header.
    FocusLeftOnTheList,
}

/// The list's button for the sidebar is pressed while the pane is on show.
fn tell_the_list_when_the_pane_shows(split: &adw::OverlaySplitView, list: &Controller<List>) {
    let on_list = list.sender().clone();
    split.connect_show_sidebar_notify(move |split| {
        let _ = on_list.send(list::Input::SidebarShown(split.shows_sidebar()));
    });
    list.emit(list::Input::SidebarShown(split.shows_sidebar()));
}

impl SimpleComponent for Window {
    type Init = Init;
    type Input = Msg;
    type Output = ();
    type Root = adw::ApplicationWindow;
    type Widgets = ();

    fn init_root() -> Self::Root {
        adw::ApplicationWindow::builder()
            .application(&main_application())
            .title(gettext("Lectern"))
            .default_width(1400)
            .default_height(900)
            .width_request(layouts::MIN_WIDTH)
            .height_request(layouts::MIN_HEIGHT)
            .build()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the wiring of the whole window, one line for each piece"
    )]
    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        // The one channel of the toasts, and what each screen is given.
        let (toasts_in, notices) = Toasts::channel();
        relm4::spawn_local(notices.forward(sender.input_sender().clone(), Msg::Notice));
        let services = Services {
            core: init.core.clone(),
            toasts: toasts_in,
        };
        let held_services = services.clone();
        listen(&init.core, &sender, Msg::Core);

        let sections = Sections::builder()
            .launch(sections::Init {
                area: init.area,
                view: init.view,
                services: services.clone(),
            })
            .forward(sender.input_sender(), Msg::Sections);
        let list = List::builder()
            .launch(list::Init {
                view: init.view,
                area: init.area,
                services: services.clone(),
            })
            .forward(sender.input_sender(), Msg::List);
        let reader = Reader::builder()
            .launch(reader::Init {
                area: init.area,
                services: services.clone(),
                view: None,
            })
            .forward(sender.input_sender(), Msg::Reader);
        let folders = Folders::builder()
            .launch(folders::Init {
                services: services.clone(),
            })
            .forward(sender.input_sender(), Msg::Folders);
        let preferences = Preferences::builder()
            .launch(preferences::Init { services })
            .forward(sender.input_sender(), Msg::Preferences);
        let input = sender.input_sender().clone();
        preferences.widget().connect_closed(move |_| {
            // The dialog may close with the window, when nobody hears it.
            let _ = input.send(Msg::PreferencesClosed);
        });

        let layouts = Layouts::new();
        layouts.place(sections.widget(), list.widget(), reader.widget());
        let reader_state = reader.model().state();
        let frame = frame::Frame {
            window: &root,
            layouts: &layouts,
            reader: reader.widget(),
            state: &reader_state,
        };
        crate::fullscreen::attach_window(&frame);
        crate::zen::attach_window(&frame);
        tell_the_list_when_the_pane_shows(&layouts.outer_split, &list);
        layouts.name_list(&sections::view_name(init.view));
        layouts.add_breakpoints(&root);
        let input = sender.input_sender().clone();
        layouts.connect_layout_changed(move |layout| input.emit(Msg::LayoutChanged(layout)));
        let input = sender.input_sender().clone();
        layouts.connect_page_changed(move |page| input.emit(Msg::PageChanged(page)));

        let place = focus::nowhere();
        focus::watch(
            &root,
            [sections.widget(), list.widget(), reader.widget()],
            sender.input_sender(),
            &place,
        );

        present_on_activate(&root);

        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&layouts.view));
        root.set_content(Some(&toasts));

        install_actions(&root, sender.input_sender());
        for id in ITEM_ACTIONS.into_iter().chain([Id::Undo]) {
            catalog::set_enabled(&root, id, false);
        }
        catalog::set_enabled(&root, Id::SaveArticle, init.area == Area::ToRead);

        // The style comes before the first frame, and the state of the window
        // is kept from the first moment: the close request, the end of the
        // application and the session that ends all lead to a save.
        style::keep(&root, init.settings.clone());
        let remembered = Rc::new(Cell::new((init.area, init.view)));
        if let Some(settings) = init.settings {
            remember_at_close(&root, settings, Rc::clone(&remembered));
        }

        let model = Self {
            core: init.core,
            services: held_services,
            area: init.area,
            view: init.view,
            item: None,
            search: None,
            layout: layouts.layout(),
            page: layouts.page(),
            layouts,
            toasts,
            showing: None,
            undoable: false,
            queue: Queue::default(),
            in_preferences: false,
            errand: None,
            whereabouts: HashMap::new(),
            root: root.clone(),
            place,
            awaited: focus::nowhere(),
            input: sender.input_sender().clone(),
            #[cfg(test)]
            list_asked: Cell::new(0),
            remembered,
            sections,
            list,
            reader,
            folders,
            preferences,
        };
        // The arrows work at once: the list takes the keyboard when it has its
        // rows (it remembers the request until they come).
        model.ask_the_list_for_the_keyboard();
        ComponentParts { model, widgets: () }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Msg::Action(id) => self.route(id),
            Msg::Notice(notice) => self.show_notice(&notice, &sender),
            Msg::Core(event) => self.on_core(&event, &sender),
            Msg::LayoutChanged(layout) => {
                self.layout = layout;
                if layout == Layout::Pages {
                    // Narrowing keeps the person where they were: on the
                    // article if one is open, on the list if not.
                    self.layouts.show_page(if self.item.is_some() {
                        Page::Reader
                    } else {
                        Page::List
                    });
                }
                self.keep_the_toasts_off_the_bar();
                self.sections.emit(sections::Input::Layout(layout));
                self.list.emit(list::Input::Layout(layout));
                self.reader.emit(reader::Input::Layout(layout));
            }
            Msg::PageChanged(page) => self.on_page_changed(page),
            Msg::ShowPage(page) => self.layouts.show_page(page),
            // A font that was removed has its own pair of commands, and Ctrl+Z
            // brings it back while its toast shows, as the toast does.
            Msg::Undo(None) if self.showing.as_ref().is_some_and(|it| it.restore.is_some()) => {
                if let Some(removed) = self.showing.as_ref().and_then(|it| it.restore.clone()) {
                    sender.input(Msg::RestoreFont(removed));
                }
            }
            Msg::Undo(id) => {
                if let Some(id) = id {
                    let task = self.core.undo(id);
                    ask(&sender, async move { Msg::Undone(task.await.map(Some)) });
                } else {
                    let task = self.core.undo_last();
                    ask(&sender, async move { Msg::Undone(task.await) });
                }
            }
            Msg::RestoreFont(_) | Msg::FontRestored(_) | Msg::ChooseFont => {
                self.on_font(message, &sender);
            }
            Msg::ToastEnded(serial) => self.on_toast_ended(serial, &sender),
            Msg::Undone(Ok(Some(done))) => {
                // "Article archived" is no longer true.
                if self
                    .showing
                    .as_ref()
                    .is_some_and(|showing| showing.about == Some(done.id))
                {
                    self.close_toast();
                }
                self.on_undone(&done);
                // What the undo came to, when the person cannot see it: a
                // toast with no button, which replaces the one on screen.
                if let Some(text) = words::undone(&done) {
                    self.show_notice(&Notice::plain(text), &sender);
                }
            }
            // Nothing to undo: the action is disabled then, and the key does
            // nothing.
            Msg::Undone(Ok(None)) => {}
            Msg::Undone(Err(error)) => {
                self.show_notice(&Notice::plain(words::sentence(&error)), &sender);
            }
            Msg::GoTo { view, item } => self.go_to(Errand {
                view,
                select: Some(item),
                search: None,
            }),
            Msg::Sections(output) => {
                let entered = matches!(output, sections::Output::Entered);
                self.on_sections(output);
                if entered {
                    // The pane closes and the person goes on in the list. The
                    // toolkit moves the focus as it sees fit when the pane
                    // that has it goes away (to the article, in the first
                    // review), so the window says where it goes, afterwards.
                    let input = sender.input_sender().clone();
                    gtk::glib::idle_add_local_once(move || {
                        let _ = input.send(Msg::FocusList);
                    });
                }
            }
            Msg::List(list::Output::Relayed(id)) => self.dispatch(id),
            Msg::List(output) => self.on_list(output),
            Msg::Reader(reader::Output::Actions(actions::Output::Undo)) => {
                sender.input(Msg::Undo(None));
            }
            Msg::Reader(output) => self.on_reader(&output),
            Msg::Folders(folders::Output::Present) => {
                self.folders.widget().present(Some(&self.root));
            }
            Msg::Folders(folders::Output::Accepting(accepting)) => {
                self.sections.emit(sections::Input::Accepting(accepting));
            }
            Msg::Preferences(preferences::Output::Connecting) => self.close_toast(),
            Msg::Preferences(preferences::Output::Present) => {
                self.in_preferences = true;
                self.preferences.widget().present(Some(&self.root));
            }
            Msg::PreferencesClosed => {
                self.in_preferences = false;
                if self.showing.as_ref().is_some_and(|it| it.in_preferences) {
                    self.close_toast();
                }
            }
            Msg::TryAgain => self.preferences.emit(preferences::Input::TryAgain),
            Msg::CheckFocus => self.keep_the_focus(),
            Msg::FocusLost => self.end_the_wait(),
            Msg::FocusList => self.ask_the_list_for_the_keyboard(),
            Msg::FocusLeftOnTheList => self.ask_the_list_if_back_kept_the_keyboard(),
        }
    }

    fn update_view(&self, _widgets: &mut Self::Widgets, _sender: ComponentSender<Self>) {}
}

/// What the window writes in the settings, and the one time that it does.
struct Keeper {
    settings: gio::Settings,
    /// The area and the section, which the model keeps up to date.
    remembered: Rc<Cell<(Area, View)>>,
    /// The state was written: the window is on its way out, and what it reads
    /// of itself from now on (a maximized window that is gone says that it is
    /// not) is no longer the person's.
    saved: Cell<bool>,
}

impl Keeper {
    fn save(&self, window: &adw::ApplicationWindow) {
        if self.saved.replace(true) {
            return;
        }
        let (area, view) = self.remembered.get();
        let (width, height) = window.default_size();
        let state = restore::Restore {
            area,
            view,
            width,
            height,
            maximized: window.is_maximized(),
        };
        // A state that cannot be saved is not worth stopping the window from
        // closing.
        if let Err(error) = state.save(&self.settings) {
            tracing::warn!("the state of the window was not saved: {error}");
        }
    }
}

/// Opening the app again brings its window to the front: the application
/// activates, and the window it holds is presented. It is held weakly, so the
/// application does not keep a window that was closed.
fn present_on_activate(root: &adw::ApplicationWindow) {
    let window = root.downgrade();
    main_application().connect_activate(move |_| {
        if let Some(window) = window.upgrade() {
            window.present();
        }
    });
}

/// Every action, of the window and of the app, comes to the window as a message.
fn install_actions(root: &adw::ApplicationWindow, input: &relm4::Sender<Msg>) {
    let window = input.clone();
    catalog::install_window_actions(root, move |id| window.emit(Msg::Action(id)));
    let app = input.clone();
    catalog::install_app_actions(&main_application(), move |id| app.emit(Msg::Action(id)));
    catalog::install_keys(root);
}

/// The window opens at the size that `settings` holds, and writes there what it
/// is when it closes: by the close button, Ctrl+W, Close Window and Ctrl+Q
/// (which is Close Window), and, for the ways that end the application with
/// no close request (the session that ends), when the application shuts down.
fn remember_at_close(
    root: &adw::ApplicationWindow,
    settings: gio::Settings,
    remembered: Rc<Cell<(Area, View)>>,
) {
    restore::Restore::load(&settings).apply_size(root);
    let keeper = Rc::new(Keeper {
        settings,
        remembered,
        saved: Cell::new(false),
    });
    let held = Rc::clone(&keeper);
    root.connect_close_request(move |window| {
        held.save(window);
        gtk::glib::Propagation::Proceed
    });
    // The application outlives the window's own handlers, so the window is
    // held weakly: the state of one that is gone was saved by its close.
    let window = root.downgrade();
    main_application().connect_shutdown(move |_| {
        if let Some(window) = window.upgrade() {
            keeper.save(&window);
        }
    });
}

/// The page where an action opens what it opens, when the window shows pages:
/// the search and the main menu are the list's, the save popover hangs from the
/// list's header, and the item's menus from the reader's.
fn page_of(id: Id) -> Option<Page> {
    match id {
        Id::Search | Id::SaveArticle | Id::MainMenu => Some(Page::List),
        Id::EditTags | Id::MoveToFolder | Id::MoreActions => Some(Page::Reader),
        _ => None,
    }
}

impl Window {
    /// An action was fired. What acts on the open article goes by the list
    /// first, and so does Undo, which must not overtake the action it is for:
    /// the queue of the list puts them after the choices that came before.
    fn route(&self, id: Id) {
        if ITEM_ACTIONS.contains(&id) || id == Id::Undo {
            self.list.emit(list::Input::Relay(id));
        } else {
            self.dispatch(id);
        }
    }

    /// Sends an action to the screen that owns it.
    fn dispatch(&self, id: Id) {
        // An action that opens something in a pane acts on the pane that is
        // visible: with three pages, the person is taken to the page of that
        // pane first.
        if self.layout == Layout::Pages {
            if let Some(page) = page_of(id) {
                self.layouts.show_page(page);
            }
        }
        match id.owner() {
            Owner::Window => self.on_window_action(id),
            // The status lives in the sections pane, which passes it on.
            Owner::Sections | Owner::Status => self.sections.emit(sections::Input::Action(id)),
            Owner::List => self.list.emit(list::Input::Action(id)),
            Owner::Save => self.list.emit(list::Input::Save(save::Input::Action(id))),
            Owner::Actions => self
                .reader
                .emit(reader::Input::Actions(actions::Input::Action(id))),
            Owner::Tags => self
                .reader
                .emit(reader::Input::Actions(actions::Input::Tags(
                    tags::Input::Action(id),
                ))),
            Owner::Folders if id == Id::MoveToFolder => {
                self.reader
                    .emit(reader::Input::More(actions::more::Input::Folders(
                        folders::MoveInput::Action(id),
                    )));
            }
            Owner::Folders => self.folders.emit(folders::Input::Action(id)),
            Owner::Preferences => self.preferences.emit(preferences::Input::Action(id)),
            Owner::Reader => self.reader.emit(reader::Input::Action(id)),
        }
    }

    /// The page of the narrow arrangement changed: Back, a swipe, a choice.
    fn on_page_changed(&mut self, page: Page) {
        self.page = page;
        self.keep_the_toasts_off_the_bar();
        // The toolkit gives a page that comes the focus as it sees fit: a
        // button of its header, from where the first arrow would go into the
        // text.
        if page == Page::Reader && self.layout == Layout::Pages {
            self.focus_reader();
        }
        // Back to the list: the toolkit gives the keyboard back to the widget
        // that had it there, and a row that left meanwhile (the article was
        // archived or deleted) leaves it on the Back button, from where Enter
        // would open the sections.
        if page == Page::List && self.layout == Layout::Pages {
            let input = self.input.clone();
            focus::after_a_passage(&self.root, move || {
                let _ = input.send(Msg::FocusLeftOnTheList);
            });
        }
    }

    /// The page of the article has its buttons in a bar at the bottom: a toast
    /// there goes over the bar, and not on it (`window.css`).
    fn keep_the_toasts_off_the_bar(&self) {
        if self.layout == Layout::Pages && self.page == Page::Reader {
            self.toasts.add_css_class(OVER_THE_BAR);
        } else {
            self.toasts.remove_css_class(OVER_THE_BAR);
        }
    }

    /// The list page came back: the keyboard goes to the rows if the toolkit
    /// left it on a button of the header.
    fn ask_the_list_if_back_kept_the_keyboard(&self) {
        let pane = self.list.widget().clone();
        let on_a_header_button = GtkWindowExt::focus(&self.root)
            .is_some_and(|focus| focus.is_ancestor(&pane) && focus.is::<gtk::Button>());
        if on_a_header_button {
            self.ask_the_list_for_the_keyboard();
        }
    }

    /// The actions of the window itself.
    fn on_window_action(&self, id: Id) {
        match id {
            Id::ToggleSidebar => self.layouts.toggle_sections(),
            Id::Back => self.layouts.back(),
            // After the command it is for, which the actions may not have sent
            // yet: it comes back as `actions::Output::Undo`.
            Id::Undo => self
                .reader
                .emit(reader::Input::Actions(actions::Input::Action(id))),
            Id::KeyboardShortcuts => {
                catalog::shortcuts_dialog().present(Some(&self.root));
            }
            Id::About => self.show_about(),
            // Quit is Close Window: the window saves its state when it closes,
            // and the application ends with its last window.
            Id::CloseWindow | Id::Quit => self.root.close(),
            _ => {}
        }
    }

    /// Whether the keyboard is somewhere that can be used: on a widget that is
    /// on screen. A focus on nothing, or on a page that went away, sends the
    /// next key nowhere. (A widget that stops being used lets go of the focus
    /// by itself: GTK clears it.)
    fn focus_is_usable(&self) -> bool {
        GtkWindowExt::focus(&self.root).is_some_and(|focus| focus.is_mapped())
    }

    /// Gives the focus back when it was left where there is nothing to see: to
    /// where the person had it, if that is on screen, or else to the pane that
    /// shows (the page when narrow, the list when the panes are side by side).
    /// A dialog that is open needs no care: it makes what lies behind it
    /// inert, so the focus cannot go there
    /// (`the_window_leaves_the_focus_to_a_dialog_that_is_open` proves it).
    ///
    /// A widget that had the focus and is off the screen may be on its way from
    /// one arrangement to the other, in a pane that is unmapped and mapped
    /// again: it is waited for, for a few frames, before the pane that shows
    /// takes its turn. GTK does not wait: it gives the focus to some button in
    /// the meantime, and the list, asked too soon, would take the keyboard from
    /// a search that the person is typing.
    fn keep_the_focus(&self) {
        if let Some(widget) = self.waited_for() {
            if widget.is_mapped() {
                self.awaited.set(None);
                focus::give(&widget);
            }
            return;
        }
        if self.focus_is_usable() || focus::into_the_open_menu(&self.place) {
            return;
        }
        match self.place.upgrade().filter(focus::can_take) {
            Some(widget) if widget.is_mapped() => {
                if focus::give(&widget) {
                    return;
                }
            }
            Some(widget) if widget.is_ancestor(&self.root) => {
                self.awaited.set(Some(&widget));
                let input = self.input.clone();
                focus::after_a_passage(&self.root, move || {
                    let _ = input.send(Msg::FocusLost);
                });
                return;
            }
            _ => {}
        }
        self.give_the_focus_to_the_pane();
    }

    /// The widget that had the focus before a passage and is waited for. A
    /// dialog that opened in the meantime has the focus for itself.
    fn waited_for(&self) -> Option<gtk::Widget> {
        if self.root.visible_dialog().is_some() {
            self.awaited.set(None);
        }
        self.awaited.upgrade()
    }

    /// The frames of a passage went by: the widget that was waited for is back,
    /// or it is on a page that went away, and the pane that shows takes over.
    fn end_the_wait(&self) {
        let Some(widget) = self.waited_for() else {
            return;
        };
        self.awaited.set(None);
        if !(widget.is_mapped() && focus::give(&widget)) {
            self.give_the_focus_to_the_pane();
        }
    }

    /// The focus goes to the pane that shows: the page when narrow, the list
    /// when the panes are side by side.
    fn give_the_focus_to_the_pane(&self) {
        match (self.layouts.layout(), self.layouts.page()) {
            (Layout::Pages, Page::Sections) => {
                focus::into(self.sections.widget());
            }
            (Layout::Pages, Page::Reader) => self.focus_reader(),
            _ => self.ask_the_list_for_the_keyboard(),
        }
    }

    /// The list takes the keyboard: the focus goes to its chosen row, or to the
    /// first one. The window does not choose a widget of the list itself, or
    /// the list would think that the person had put the focus elsewhere and
    /// forget the request that waits for its rows.
    fn ask_the_list_for_the_keyboard(&self) {
        #[cfg(test)]
        self.list_asked.set(self.list_asked.get() + 1);
        self.awaited.set(None);
        self.list.emit(list::Input::Focus);
    }

    /// About Lectern, over the window. The dialog presents itself when it is
    /// built, except in the tests: it is presented here only if that did not
    /// happen, and a dialog is never presented twice.
    fn show_about(&self) {
        let about = AboutDialog::builder().launch(()).detach();
        let dialog = about.widget();
        if self.root.visible_dialog().as_ref() != Some(dialog.upcast_ref()) {
            dialog.present(Some(&self.root));
        }
    }

    /// The actions of the item that is open can be done only where the person
    /// sees it: in To Read, with an article chosen. In another area the list
    /// shows another page and the reader the quiet empty one, so Delete and
    /// Archive would act on an article that is not on screen.
    fn refresh_item_actions(&self) {
        let enabled = self.item.is_some() && self.area == Area::ToRead;
        for id in ITEM_ACTIONS {
            catalog::set_enabled(&self.root, id, enabled);
        }
    }

    /// What the core says that the window cares about: whether Undo has
    /// something to undo, whether Sync Now can be done, and the toast whose
    /// Undo went away.
    fn on_core(&mut self, event: &Event, sender: &ComponentSender<Self>) {
        match event {
            Event::Undo(last) => {
                self.undoable = last.is_some();
                self.sync_undo();
            }
            // What the sync found that the person should know: in a toast,
            // in the words of `core::words`; the screens follow the rest by
            // their own events.
            Event::Notice(found) => {
                if let Some(text) = words::notice(found) {
                    let found = Found {
                        notice: Notice::plain(text),
                        came_back: false,
                    };
                    // A toast with an Undo is the person's own action, and
                    // the Undo is the only way to take it back by the mouse:
                    // the notice of the sync waits for it to end, as it does
                    // for the notice before it. What the person does next
                    // still takes its place at once.
                    if (self.showing.as_ref())
                        .is_some_and(|it| it.undo.is_some() || it.found.is_some())
                    {
                        if self.queue.waiting.len() < WAITING_NOTICES {
                            self.queue.waiting.push_back(found);
                        }
                    } else {
                        // Now, and not by the queue of the toasts: the toast
                        // of an action may be there already, and this one
                        // would take its Undo away.
                        self.show_found(found, sender);
                    }
                }
            }
            Event::UndoGone(id) => {
                // The entry leaves the list when its undo begins, before the
                // answer: where it happened is kept until then (`on_undone`).
                if self
                    .showing
                    .as_ref()
                    .is_some_and(|showing| showing.undo == Some(*id))
                {
                    self.take_the_undo_away();
                }
            }
            // `UndoGone` may come before the answer of the command that made
            // the toast: ask again at each reload.
            Event::Reload => {
                self.undoable = self.core.last_undo().is_some();
                self.sync_undo();
                if self
                    .showing
                    .as_ref()
                    .and_then(|showing| showing.undo)
                    .is_some_and(|undo| !self.core.can_undo(undo))
                {
                    self.take_the_undo_away();
                }
            }
            _ => {}
        }
    }

    /// What the toast on screen would take back can no longer be taken back:
    /// it keeps its text and loses its button. The toast of a disconnect has
    /// nothing left to say (a new connection began): it closes.
    fn take_the_undo_away(&mut self) {
        match &mut self.showing {
            Some(showing) if !showing.disconnect => {
                showing.undo = None;
                showing.toast.set_button_label(None);
            }
            _ => self.close_toast(),
        }
    }

    /// The notices of the fonts: the button of a removal and the button of a
    /// font that is missing.
    fn on_font(&mut self, message: Msg, sender: &ComponentSender<Self>) {
        match message {
            Msg::RestoreFont(removed) => {
                self.close_toast();
                let task = self.core.restore_font(removed);
                ask(sender, async move { Msg::FontRestored(task.await) });
            }
            Msg::FontRestored(Err(_)) => {
                let text = crate::reading::font_actions::restore_failed();
                self.show_notice(&Notice::plain(text), sender);
            }
            Msg::ChooseFont => {
                // The action of the article column: it is off when no article
                // is open, and nothing happens then.
                let _ = gtk::prelude::WidgetExt::activate_action(
                    &self.root,
                    "win.reading-settings",
                    None,
                );
            }
            _ => {}
        }
    }

    /// Undo is on when the core has something to take back, and also while
    /// the notice of a removed font shows: Ctrl+Z brings the font back.
    fn sync_undo(&self) {
        let font = self
            .showing
            .as_ref()
            .is_some_and(|showing| showing.restore.is_some());
        catalog::set_enabled(&self.root, Id::Undo, font || self.undoable);
    }

    /// Closes the toast on screen, wherever it is. One that went away by itself
    /// takes no harm.
    fn close_toast(&mut self) {
        if let Some(showing) = self.showing.take() {
            showing.toast.dismiss();
            // The person may not have had the time to read it.
            if let Some(found) = showing.found.filter(|found| !found.came_back) {
                self.queue.waiting.push_front(Found {
                    came_back: true,
                    ..found
                });
            }
            self.sync_undo();
        }
    }

    fn on_sections(&mut self, output: sections::Output) {
        match output {
            sections::Output::AreaChosen(area) => {
                self.area = area;
                self.refresh_item_actions();
                // What is saved goes to To Read: the key is of that area only.
                catalog::set_enabled(&self.root, Id::SaveArticle, area == Area::ToRead);
                self.remembered.set((self.area, self.view));
                self.list.emit(list::Input::Area(area));
                self.reader.emit(reader::Input::Area(area));
            }
            sections::Output::ViewChosen { view, name } => {
                self.view = view;
                self.tell_the_actions();
                self.remembered.set((self.area, self.view));
                self.layouts.name_list(&name);
                self.list.emit(list::Input::Show { view, name });
                // Only now is the list in the section where the article is (or
                // in Inbox, if its folder is gone: so are its articles).
                // An answer about another section (the person's, or the one of
                // an errand that gave way) leaves it waiting for its own.
                if self.errand.as_ref().is_some_and(|errand| {
                    errand.view == view
                        || (view == View::Inbox
                            && matches!(errand.view, View::Folder(_) | View::Tag(_)))
                }) {
                    if let Some(errand) = self.errand.take() {
                        self.run(errand);
                        // What it selects would be under the pane.
                        self.layouts.hide_overlaid_sidebar();
                    }
                }
                if self.layout == Layout::Pages {
                    self.layouts.show_page(Page::List);
                }
            }
            sections::Output::Entered => {
                self.layouts.hide_overlaid_sidebar();
                if self.layout == Layout::Pages {
                    self.layouts.show_page(Page::List);
                }
            }
            sections::Output::GaveUp => self.errand = None,
            sections::Output::Drop { item, to } => {
                self.folders.emit(folders::Input::Drop { item, to });
            }
            sections::Output::Renamed(name) => {
                // The page of the list is called by it too: a folder that the
                // app opens in has no other name until the sections say it.
                self.layouts.name_list(&name);
                self.list.emit(list::Input::Name(name));
            }
            sections::Output::MenuOpened(view) => {
                let (folder, tag) = match view {
                    View::Folder(folder) => (Some(folder), None),
                    View::Tag(tag) => (None, Some(tag)),
                    _ => (None, None),
                };
                self.folders.emit(folders::Input::Target(folder));
                self.reader
                    .emit(reader::Input::Actions(actions::Input::Tags(
                        tags::Input::Target(tag),
                    )));
            }
        }
    }

    fn on_list(&mut self, output: list::Output) {
        match output {
            list::Output::Selected(item) => {
                // The keys that waited for the article that left are not for
                // one that the person chose by hand (TAR-069).
                if self.list.model().chosen_by_the_person() {
                    self.reader
                        .emit(reader::Input::Actions(actions::Input::Picked));
                }
                self.item = item;
                self.refresh_item_actions();
                self.reader.emit(reader::Input::Open(item));
            }
            list::Output::Updated(item) => {
                self.item = Some(item);
                self.reader.emit(reader::Input::Update(item));
            }
            list::Output::Activated(_) => {
                if self.layout == Layout::Pages {
                    self.layouts.show_page(Page::Reader);
                } else {
                    self.focus_reader();
                }
            }
            list::Output::Searching(text) => {
                self.search = text;
                self.tell_the_actions();
            }
            // Who takes the article is for `folders` to say, and the sidebar
            // to show.
            list::Output::Dragging(item) => self.folders.emit(folders::Input::Dragging(item)),
            list::Output::Empty(empty) => self.reader.emit(reader::Input::ListEmpty(empty)),
            list::Output::Found { item, view } => self.go_to(Errand {
                view,
                select: Some(item),
                search: None,
            }),
            // Sent on by `update`.
            list::Output::Relayed(_) => {}
        }
    }

    /// Enter on the list, with the panes side by side: the focus goes to the
    /// article, so that the arrows and the space read it (`shell.md`, "To
    /// Read's keys"). The article is the content of the reader's pane, not its
    /// header, and the focus is its scrolled area, never the text (`focus`);
    /// while the article is still coming, it is the page that shows instead.
    fn focus_reader(&self) {
        self.awaited.set(None);
        let pane = self.reader.widget();
        if !focus::into_the_article(pane) {
            focus::into_the_empty_page(pane);
            focus::into_the_article_when_it_comes(&self.root, pane);
        }
    }

    fn on_reader(&mut self, output: &reader::Output) {
        match output {
            reader::Output::Actions(actions::Output::Enabled(Id::Undo, enabled)) => {
                self.undoable = *enabled;
                self.sync_undo();
            }
            reader::Output::Actions(actions::Output::Enabled(id, enabled)) => {
                catalog::set_enabled(&self.root, *id, *enabled);
            }
            // A like has no toast, but its Undo goes back to where it
            // happened all the same (TAR-069).
            reader::Output::Actions(actions::Output::Liked(undo)) => {
                self.remember_whereabouts(*undo);
            }
            reader::Output::Actions(actions::Output::Left(item)) => {
                if self.list.model().open_apart() == Some(*item) {
                    self.reader
                        .emit(reader::Input::Actions(actions::Input::Stayed(*item)));
                } else {
                    self.list.emit(list::Input::Left(*item));
                }
            }
            // Asked by `update`.
            reader::Output::Actions(actions::Output::Undo) => {}
            reader::Output::Link(address) => {
                browser::open(&self.root, address, &self.services.toasts);
            }
            reader::Output::Titled(title) => self.layouts.name_reader(title),
        }
    }

    /// The actions leave an article in the list only where the core says that
    /// it does not belong, and need the section on screen and a search to ask
    /// (TAR-069).
    fn tell_the_actions(&self) {
        self.reader
            .emit(reader::Input::Actions(actions::Input::Showing {
                view: self.view,
                searching: self.search.is_some(),
            }));
    }

    /// Goes to the section of the errand, in To Read, and does there what it
    /// says. In another section it waits for the sections to show it
    /// (`on_sections`): the list hears `Show` first and `Select` after, or it
    /// would lose the article with the rows of the old section.
    fn go_to(&mut self, errand: Errand) {
        if self.area != Area::ToRead {
            self.sections.emit(sections::Input::Area(Area::ToRead));
            self.on_sections(sections::Output::AreaChosen(Area::ToRead));
        }
        // While another errand waits, the section on screen is about to change.
        if errand.view == self.view && self.errand.is_none() {
            self.run(errand);
        } else {
            self.sections.emit(sections::Input::Select(errand.view));
            self.errand = Some(errand);
        }
    }

    fn run(&self, errand: Errand) {
        match (errand.search, errand.select) {
            (Some(text), item) => self.list.emit(list::Input::Search { text, item }),
            (None, Some(item)) => self.list.emit(list::Input::Select(item)),
            (None, None) => {}
        }
    }

    /// An action was taken back: the person returns to where it happened (the
    /// section and the search), or, when the window did not see it happen, to
    /// where the article is now. The article is the one that came back, which
    /// may no longer be the one that was open: the list moves on to the next
    /// row when one leaves, and its toast comes after that.
    fn on_undone(&mut self, done: &Undone) {
        let before = self.whereabouts.remove(&done.id);
        // It is in front of the person, and of no row of this section.
        let open = self.item.map(|item| item.id);
        if open.is_some() && open == done.item && open == self.list.model().open_apart() {
            return;
        }
        // The account comes back, and the person stays where they are.
        if done.kind == UndoKind::Disconnect {
            return;
        }
        let place = done.place.as_ref().map(|place| view_of(place.destination));
        // A search, Favorites and a tag show articles of many places. Inbox,
        // Archive and a folder show their own: one that is elsewhere was open
        // there without being of them (a result, after its search).
        let view = match &before {
            Some(before)
                if before.search.is_none()
                    && matches!(before.view, View::Inbox | View::Archive | View::Folder(_)) =>
            {
                place.or(Some(before.view))
            }
            Some(before) => Some(before.view),
            None => place,
        };
        let open = before.as_ref().and_then(|before| before.open);
        if let Some(view) = view {
            self.go_to(Errand {
                view,
                select: done.item.or(open),
                search: before.and_then(|before| before.search),
            });
        }
    }

    /// One toast at a time, with plain text and, when the action can be
    /// taken back, an Undo button that does the same as Ctrl+Z, but for that
    /// action only. A toast asks the core whether its Undo is still possible
    /// before it shows the button, and again at each reload.
    ///
    /// While Preferences is open the toast goes to the dialog (`preferences.md`,
    /// "Widgets"): the window's own would be behind it, out of reach of a click.
    fn show_notice(&mut self, notice: &Notice, sender: &ComponentSender<Self>) {
        self.close_toast();
        let toast = adw::Toast::builder()
            .title(&notice.text)
            .use_markup(false)
            .timeout(if notice.stays { 0 } else { TOAST_SECONDS })
            .build();
        // The toolkit's title is one line, cut with an ellipsis: a sentence of
        // the sync would lose its reason in the narrow window. A long one is
        // shown by a label that wraps, in place of the title.
        let long = notice.text.chars().count() > LONG_TOAST;
        if long {
            toast.set_custom_title(Some(&wrapping(&notice.text)));
        }
        self.queue.shown += 1;
        let serial = self.queue.shown;
        let ended = sender.input_sender().clone();
        let (root, place) = (self.root.downgrade(), Rc::clone(&self.place));
        toast.connect_dismissed(move |_| {
            if let Some(root) = root.upgrade() {
                focus::out_of_the_toast(&root, &place);
            }
            ended.emit(Msg::ToastEnded(serial));
        });
        let mut showing = Showing {
            toast: toast.clone(),
            #[cfg(test)]
            said: notice.text.clone(),
            serial,
            undo: None,
            about: None,
            disconnect: notice.disconnect.is_some(),
            in_preferences: self.in_preferences,
            found: None,
            restore: None,
        };
        let input = sender.input_sender().clone();
        match notice.button.clone() {
            Some(Button::Undo(undo)) if self.core.can_undo(undo) => {
                self.remember_whereabouts(undo);
                toast.set_button_label(Some(&Id::Undo.label()));
                toast.connect_button_clicked(move |_| input.emit(Msg::Undo(Some(undo))));
                showing.undo = Some(undo);
                showing.about = Some(undo);
            }
            Some(Button::Undo(_)) | None => {}
            Some(Button::Show { item, view }) => {
                toast.set_button_label(Some(&gettext("Show")));
                toast.connect_button_clicked(move |_| input.emit(Msg::GoTo { view, item }));
            }
            Some(Button::TryAgain) => {
                toast.set_button_label(Some(&gettext("Try Again")));
                toast.connect_button_clicked(move |_| input.emit(Msg::TryAgain));
            }
            Some(Button::RestoreFont(removed)) => {
                toast.set_button_label(Some(&Id::Undo.label()));
                showing.restore = Some(removed.clone());
                toast
                    .connect_button_clicked(move |_| input.emit(Msg::RestoreFont(removed.clone())));
            }
            Some(Button::ChooseFont) => {
                toast.set_button_label(Some(&crate::reading::font_actions::choose_font_label()));
                toast.connect_button_clicked(move |_| input.emit(Msg::ChooseFont));
            }
        }
        if let Some(undo) = notice.disconnect {
            // The toast closing, however it closes, is what ends the
            // disconnect: after Undo it does nothing.
            let core = self.core.clone();
            toast.connect_dismissed(move |_| core.finish_disconnect(undo).detach());
        }
        if self.in_preferences {
            self.preferences.widget().add_toast(toast);
        } else {
            self.toasts.add_toast(toast);
        }
        if long {
            self.say_the_toast(&notice.text);
        }
        self.showing = Some(showing);
        self.sync_undo();
    }

    /// The toolkit tells a screen reader the title of a toast, and one with a
    /// label in its place is only "A toast appeared" (libadwaita 1.10,
    /// `show_toast` in `adw-toast-overlay.c`): the sentence is said here.
    fn say_the_toast(&self, text: &str) {
        let place: gtk::Widget = if self.in_preferences {
            self.preferences.widget().clone().upcast()
        } else {
            self.toasts.clone().upcast()
        };
        crate::status::announce::say(&place, text, gtk::AccessibleAnnouncementPriority::Medium);
    }

    /// A toast left the screen. It may be an old one that another replaced:
    /// only when none is on screen do the notices that wait go.
    fn on_toast_ended(&mut self, serial: u64, sender: &ComponentSender<Self>) {
        if self.showing.as_ref().is_some_and(|it| it.serial == serial) {
            self.showing = None;
            self.sync_undo();
        }
        if self.showing.is_none() {
            if let Some(found) = self.queue.waiting.pop_front() {
                self.show_found(found, sender);
            }
        }
    }

    /// Tells what the sync found.
    fn show_found(&mut self, found: Found, sender: &ComponentSender<Self>) {
        self.show_notice(&found.notice, sender);
        if let Some(showing) = &mut self.showing {
            showing.found = Some(found);
        }
    }

    fn remember_whereabouts(&mut self, undo: UndoId) {
        if self.whereabouts.len() >= WHEREABOUTS_LIMIT {
            let core = &self.core;
            self.whereabouts.retain(|id, _| core.can_undo(*id));
        }
        self.whereabouts.insert(
            undo,
            Whereabouts {
                view: self.view,
                search: self.search.clone(),
                open: self.item.map(|item| item.id),
            },
        );
    }
}

#[cfg(test)]
mod archive_tests;
#[cfg(test)]
mod crossing_tests;
#[cfg(test)]
mod dialog_key_tests;
#[cfg(test)]
mod errand_tests;
#[cfg(test)]
mod font_notice_tests;
#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod keyboard_tests;
#[cfg(test)]
mod mockup_pictures;
#[cfg(test)]
mod names_tests;
#[cfg(test)]
mod page_tests;
#[cfg(test)]
mod passage_tests;
#[cfg(test)]
mod picture_tests;
#[cfg(test)]
mod portuguese_tests;
#[cfg(test)]
mod reading_tests;
#[cfg(test)]
mod rules_tests;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod shell_tests;
#[cfg(test)]
mod stage_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tour_tests;
#[cfg(test)]
mod undo_tests;
