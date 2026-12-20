// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every action of the app, in one place: its name, its label, its shortcut,
//! its icon, the screen that answers it and the section of the shortcuts
//! window it belongs to.
//!
//! Buttons, menu items, tooltips and the shortcuts window read from here, so
//! that an action is named the same way everywhere ("same words everywhere",
//! `shell.md`, "Tooltips") and a key is decided once.
//!
//! This file belongs to the contract of the screens (TAR-064): a screen never
//! edits it. An action it is missing goes to the manager as a request in its
//! task note, with the name, the label, the key and the owner it proposes.
//!
//! How a screen uses it:
//!
//! - a button: `button.set_action_name(Some(Id::Search.detailed_name()))`,
//!   and the tooltip from [`Id::set_tooltip`];
//! - a menu item: `gio::MenuItem::new(Some(&label), Some(detailed_name))`,
//!   or [`Id::menu_item`];
//! - the handler: the window fires every action as a `Msg::Action(Id)` to
//!   [`Id::owner`], so that the owner implements it once, wherever the button
//!   that asked is;
//! - the state: `window::Window` enables and disables an action by [`Id`],
//!   from what the screens report ([`crate::contract::OpenItem`] and the
//!   others).

use std::cell::Cell;
use std::rc::Rc;

use gettextrs::{gettext, pgettext};
use relm4::{adw, gtk};

use gtk::{gio, glib, prelude::*};

/// Which action group an action lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// The window's own, `win.`, which the window installs.
    Window,
    /// The application's, `app.`.
    App,
}

/// Which screen answers an action. The window sends the `Id` to it as the
/// owner's own `Input::Action(Id)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Owner {
    Window,
    Sections,
    List,
    Save,
    Actions,
    Tags,
    Folders,
    Preferences,
    Status,
    Reader,
}

/// A section of the shortcuts window (`preferences.md`, "Keyboard shortcuts").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    General,
    Navigation,
    Items,
}

impl Section {
    /// The sections in the order of the dialog.
    pub const ALL: [Self; 3] = [Self::General, Self::Navigation, Self::Items];

    /// A word for the section that tests can compare, not translated.
    #[cfg(test)]
    fn title_key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Navigation => "navigation",
            Self::Items => "items",
        }
    }

    /// The title, translated.
    pub fn title(self) -> String {
        match self {
            Self::General => pgettext("shortcut window", "General"),
            Self::Navigation => pgettext("shortcut window", "Navigation"),
            Self::Items => pgettext("shortcut window", "Items"),
        }
    }
}

/// The keys of an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    /// Decided: this action has no key.
    None,
    /// The accelerators, in GTK's syntax (`<Control>n`, `Delete`). The first
    /// is the one the tooltip shows.
    Keys(&'static [&'static str]),
}

/// What an action says when it is in its other state: Archive, on an
/// archived article, is Move to Inbox, with the same key.
#[derive(Debug, Clone, Copy)]
pub struct Alternate {
    pub label: fn() -> String,
    pub icon: &'static str,
}

/// One action.
#[derive(Debug, Clone, Copy)]
pub struct Def {
    pub id: Id,
    /// The name in its group, as `gio` has it: `archive` in `win.archive`.
    pub name: &'static str,
    pub group: Group,
    /// The name, in header capitalization, ellipsis included, translated.
    /// The tooltip, the accessible label, the menu item and the shortcuts
    /// window all say this.
    pub label: fn() -> String,
    /// The other state, for the one action that has two.
    pub alternate: Option<Alternate>,
    /// The symbolic icon of its button, when it has one (`icons.md`).
    pub icon: Option<&'static str>,
    pub shortcut: Shortcut,
    /// The line below it in the shortcuts window, when the spec has one.
    pub subtitle: Option<fn() -> String>,
    pub owner: Owner,
    pub section: Section,
}

macro_rules! actions {
    ($( $id:ident {
        name: $name:literal,
        group: $group:ident,
        label: $label:expr,
        $(alternate: $alternate:expr,)?
        icon: $icon:expr,
        shortcut: $shortcut:expr,
        $(subtitle: $subtitle:expr,)?
        owner: $owner:ident,
        section: $section:ident $(,)?
    } ),* $(,)?) => {
        /// The identity of an action: what a screen sends and receives.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Id { $($id),* }

        /// Every action, in the order of the shortcuts window.
        pub const ALL: &[Def] = &[ $( Def {
            id: Id::$id,
            name: $name,
            group: Group::$group,
            label: || $label,
            alternate: actions!(@alternate $($alternate)?),
            icon: $icon,
            shortcut: $shortcut,
            subtitle: actions!(@subtitle $($subtitle)?),
            owner: Owner::$owner,
            section: Section::$section,
        } ),* ];
    };
    (@subtitle) => { None };
    (@subtitle $subtitle:expr) => { Some(|| $subtitle) };
    (@alternate) => { None };
    (@alternate $alternate:expr) => { Some($alternate) };
}

actions! {
    // General
    SaveArticle {
        name: "save-article", group: Window, label: gettext("Save an Article…"),
        icon: Some("list-add-symbolic"), shortcut: Shortcut::Keys(&["<Control>n"]),
        subtitle: gettext("In To Read"),
        owner: Save, section: General,
    },
    SyncNow {
        name: "sync-now", group: Window, label: gettext("Sync Now"),
        icon: Some("view-refresh-symbolic"), shortcut: Shortcut::Keys(&["<Control>r"]),
        subtitle: gettext("Instapaper, the feed service and your subscriptions"),
        owner: Status, section: General,
    },
    MainMenu {
        name: "main-menu", group: Window, label: gettext("Main Menu"),
        icon: Some("open-menu-symbolic"), shortcut: Shortcut::Keys(&["F10"]),
        owner: List, section: General,
    },
    Preferences {
        name: "preferences", group: Window, label: gettext("Preferences"),
        icon: None, shortcut: Shortcut::Keys(&["<Control>comma"]),
        owner: Preferences, section: General,
    },
    KeyboardShortcuts {
        name: "shortcuts", group: App, label: gettext("Keyboard Shortcuts"),
        icon: None, shortcut: Shortcut::Keys(&["<Control>question"]),
        owner: Window, section: General,
    },
    About {
        name: "about", group: Window, label: gettext("About Lectern"),
        icon: None, shortcut: Shortcut::None,
        owner: Window, section: General,
    },
    CloseWindow {
        name: "close-window", group: Window, label: gettext("Close Window"),
        icon: None, shortcut: Shortcut::Keys(&["<Control>w"]),
        owner: Window, section: General,
    },
    Quit {
        name: "quit", group: App, label: gettext("Quit"),
        icon: None, shortcut: Shortcut::Keys(&["<Control>q"]),
        owner: Window, section: General,
    },
    // Navigation
    AreaDiscover {
        name: "area-discover", group: Window, label: gettext("Discover"),
        icon: Some("compass-symbolic"), shortcut: Shortcut::Keys(&["<Control>1"]),
        owner: Sections, section: Navigation,
    },
    AreaToRead {
        name: "area-to-read", group: Window, label: gettext("To Read"),
        icon: Some("user-bookmarks-symbolic"), shortcut: Shortcut::Keys(&["<Control>2"]),
        owner: Sections, section: Navigation,
    },
    AreaDocuments {
        name: "area-documents", group: Window, label: gettext("My Documents"),
        icon: Some("text-x-generic-symbolic"), shortcut: Shortcut::Keys(&["<Control>3"]),
        owner: Sections, section: Navigation,
    },
    AreaBooks {
        name: "area-books", group: Window, label: gettext("Books"),
        icon: Some("book-symbolic"), shortcut: Shortcut::Keys(&["<Control>4"]),
        owner: Sections, section: Navigation,
    },
    ToggleSidebar {
        name: "toggle-sidebar", group: Window, label: gettext("Toggle Sidebar"),
        icon: Some("sidebar-show-symbolic"), shortcut: Shortcut::Keys(&["F9"]),
        owner: Window, section: Navigation,
    },
    NextItem {
        name: "next-item", group: Window, label: gettext("Next Item"),
        icon: None, shortcut: Shortcut::Keys(&["j"]),
        owner: List, section: Navigation,
    },
    PreviousItem {
        name: "previous-item", group: Window, label: gettext("Previous Item"),
        icon: None, shortcut: Shortcut::Keys(&["k"]),
        owner: List, section: Navigation,
    },
    Search {
        name: "search", group: Window, label: gettext("Search"),
        icon: Some("edit-find-symbolic"), shortcut: Shortcut::Keys(&["<Control>f"]),
        subtitle: gettext("In the list"),
        owner: List, section: Navigation,
    },
    Back {
        name: "back", group: Window, label: gettext("Back"),
        icon: Some("go-previous-symbolic"), shortcut: Shortcut::Keys(&["<Alt>Left"]),
        owner: Window, section: Navigation,
    },
    // Items
    Archive {
        name: "archive", group: Window, label: pgettext("action", "Archive"),
        alternate: Alternate { label: || gettext("Move to Inbox"), icon: "inbox-symbolic" },
        icon: Some("box-symbolic"), shortcut: Shortcut::Keys(&["a"]),
        subtitle: gettext("On an archived article, Move to Inbox"),
        owner: Actions, section: Items,
    },
    Favorite {
        name: "favorite", group: Window, label: gettext("Favorite"),
        icon: Some("star-symbolic"), shortcut: Shortcut::Keys(&["l"]),
        owner: Actions, section: Items,
    },
    EditTags {
        name: "edit-tags", group: Window, label: gettext("Edit Tags"),
        icon: Some("tag-symbolic"), shortcut: Shortcut::Keys(&["t"]),
        owner: Tags, section: Items,
    },
    MoreActions {
        name: "more-actions", group: Window, label: gettext("More Actions"),
        icon: Some("view-more-symbolic"), shortcut: Shortcut::None,
        owner: Actions, section: Items,
    },
    OpenInBrowser {
        name: "open-in-browser", group: Window, label: gettext("Open in Browser"),
        icon: None, shortcut: Shortcut::Keys(&["<Control>o"]),
        subtitle: gettext("For a document, its original file"),
        owner: Actions, section: Items,
    },
    CopyLink {
        name: "copy-link", group: Window, label: gettext("Copy Link"),
        icon: None, shortcut: Shortcut::Keys(&["<Control>l"]),
        owner: Actions, section: Items,
    },
    MoveToFolder {
        name: "move-to-folder", group: Window, label: gettext("Move to Folder…"),
        icon: None, shortcut: Shortcut::None,
        owner: Folders, section: Items,
    },
    Delete {
        name: "delete", group: Window, label: gettext("Delete"),
        icon: None, shortcut: Shortcut::Keys(&["Delete"]),
        owner: Actions, section: Items,
    },
    Undo {
        name: "undo", group: Window, label: gettext("Undo"),
        icon: None, shortcut: Shortcut::Keys(&["<Control>z"]),
        subtitle: gettext("The last action, then the ones before it"),
        owner: Window, section: Items,
    },
    // The "+" beside Folders is out of the reach of Tab: this is its key.
    NewFolder {
        name: "new-folder", group: Window, label: gettext("New Folder…"),
        icon: Some("list-add-symbolic"), shortcut: Shortcut::Keys(&["<Shift><Control>n"]),
        subtitle: gettext("In To Read"),
        owner: Folders, section: Items,
    },
    // The sidebar's own menus: no key, since they act on the row in focus.
    RenameFolder {
        name: "rename-folder", group: Window, label: gettext("Rename Folder…"),
        icon: None, shortcut: Shortcut::None,
        owner: Folders, section: Items,
    },
    // The same two for the folders of To Read and the groups of Discover: the
    // screen that opened the menu knows which one.
    MoveUp {
        name: "move-up", group: Window, label: gettext("Move Up"),
        icon: None, shortcut: Shortcut::None,
        owner: Folders, section: Items,
    },
    MoveDown {
        name: "move-down", group: Window, label: gettext("Move Down"),
        icon: None, shortcut: Shortcut::None,
        owner: Folders, section: Items,
    },
    DeleteFolder {
        name: "delete-folder", group: Window, label: gettext("Delete Folder"),
        icon: None, shortcut: Shortcut::None,
        owner: Folders, section: Items,
    },
    RenameTag {
        name: "rename-tag", group: Window, label: gettext("Rename Tag…"),
        icon: None, shortcut: Shortcut::None,
        owner: Tags, section: Items,
    },
    ConnectInstapaper {
        name: "connect-instapaper", group: Window, label: gettext("Connect Instapaper…"),
        icon: None, shortcut: Shortcut::None,
        owner: Preferences, section: General,
    },
    ConnectInstapaperAgain {
        name: "connect-instapaper-again", group: Window,
        label: gettext("Connect Instapaper Again"),
        icon: Some("dialog-warning-symbolic"), shortcut: Shortcut::None,
        owner: Preferences, section: General,
    },
}

/// A key that GTK's own widgets answer and that the shortcuts window lists
/// all the same: Esc, Enter and the menu key. No action is behind it.
#[derive(Debug, Clone, Copy)]
pub struct NativeKey {
    pub label: fn() -> String,
    pub keys: &'static [&'static str],
    pub section: Section,
    /// The action it follows in the shortcuts window, in the order of the
    /// spec; `None` puts it last in its section.
    pub after: Option<Id>,
    /// The line below it, when the spec has one.
    pub subtitle: Option<fn() -> String>,
}

/// The keys that belong to GTK's widgets.
pub const NATIVE_KEYS: &[NativeKey] = &[
    NativeKey {
        label: || gettext("Close One Thing at a Time"),
        keys: &["Escape"],
        section: Section::General,
        after: Some(Id::KeyboardShortcuts),
        subtitle: Some(|| gettext("A popover, a search, a panel, Zen mode, then fullscreen")),
    },
    NativeKey {
        label: || gettext("Open the Item"),
        keys: &["Return"],
        section: Section::Navigation,
        after: Some(Id::PreviousItem),
        subtitle: Some(|| gettext("In the list")),
    },
    NativeKey {
        label: || gettext("Context Menu"),
        keys: &["Menu", "<Shift>F10"],
        section: Section::Navigation,
        after: Some(Id::Search),
        subtitle: Some(|| gettext("Of the folder, the site or the text in focus")),
    },
];

/// Keys that two actions may share, because the focus or the state decides
/// which one answers (`preferences.md`, "The same key twice"). Each entry is
/// the accelerator and the reason. Empty in Stage 3: the actions that share
/// a key (Find in Article, More Actions in fullscreen) come with Stage 4.
pub const SHARED_KEYS: &[(&str, &str)] = &[];

impl Id {
    /// The definition of this action.
    pub fn def(self) -> &'static Def {
        // The macro writes the enum and the table in the same order, and a
        // test checks it.
        &ALL[self as usize]
    }

    /// The name of the action as buttons and menu items take it:
    /// `win.archive`.
    pub fn detailed_name(self) -> String {
        let def = self.def();
        match def.group {
            Group::Window => format!("win.{}", def.name),
            Group::App => format!("app.{}", def.name),
        }
    }

    /// The action behind a detailed name, if it is one of ours.
    pub fn from_detailed_name(name: &str) -> Option<Self> {
        ALL.iter()
            .map(|def| def.id)
            .find(|id| id.detailed_name() == name)
    }

    /// The screen that answers it.
    pub fn owner(self) -> Owner {
        self.def().owner
    }

    /// The label, translated.
    pub fn label(self) -> String {
        (self.def().label)()
    }

    /// The label of the other state, when it has one.
    pub fn alternate_label(self) -> Option<String> {
        self.def().alternate.map(|alternate| (alternate.label)())
    }

    /// The icon of its button, in the state asked for: `other` is the
    /// alternate one (an archived article).
    pub fn icon(self, other: bool) -> Option<&'static str> {
        let def = self.def();
        match (other, def.alternate) {
            (true, Some(alternate)) => Some(alternate.icon),
            _ => def.icon,
        }
    }

    /// The accelerators to install, as GTK takes them.
    pub fn accels(self) -> &'static [&'static str] {
        match self.def().shortcut {
            Shortcut::None => &[],
            Shortcut::Keys(keys) => keys,
        }
    }

    /// What the shortcut looks like, as the person's keyboard writes it
    /// ("Ctrl+F"), or `None` when the action has no key.
    pub fn shortcut_label(self) -> Option<String> {
        self.accels().first().and_then(|accel| accel_label(accel))
    }

    /// What the action is called in a state: the name alone, for a screen
    /// reader and for the tooltip. `other` is the alternate state.
    pub fn name(self, other: bool) -> String {
        if other {
            self.alternate_label().unwrap_or_else(|| self.label())
        } else {
            self.label()
        }
    }

    /// The tooltip, as `shell.md`, "Tooltips", has it: the name, then its
    /// shortcut, dimmed. `other` is the alternate state.
    pub fn tooltip_markup(self, other: bool) -> String {
        let name = glib::markup_escape_text(&self.name(other));
        match self.shortcut_label() {
            Some(keys) => format!(
                "{name} <span alpha=\"60%\">{}</span>",
                glib::markup_escape_text(&keys)
            ),
            None => name.to_string(),
        }
    }

    /// Gives a widget this action's tooltip and, as its accessible label, the
    /// name alone, which is what a screen reader should say.
    pub fn set_tooltip(self, widget: &impl IsA<gtk::Widget>, other: bool) {
        let widget = widget.upcast_ref::<gtk::Widget>();
        widget.set_tooltip_markup(Some(&self.tooltip_markup(other)));
        let name = self.name(other);
        widget.update_property(&[gtk::accessible::Property::Label(&name)]);
        // A `GtkMenuButton` is a shell around a toggle button, and the toggle
        // is what a screen reader focuses: it needs the name too.
        if widget.is::<gtk::MenuButton>() {
            if let Some(inner) = widget.first_child() {
                inner.update_property(&[gtk::accessible::Property::Label(&name)]);
            }
        }
    }

    /// Whether a press of its key is one action, however long the key is held.
    /// A keyboard repeats a key that is held some thirty times a second, and
    /// the core answers faster than that: a Delete held for a second would
    /// delete twenty articles, and an L held for four would fill the Undo
    /// list and take the Undo of everything before it. The keys that only move
    /// (J, K) go on.
    pub fn once_a_press(self) -> bool {
        matches!(
            self,
            Self::Archive | Self::Favorite | Self::Delete | Self::Undo | Self::OpenInBrowser
        )
    }

    /// A menu item with the label of this action.
    pub fn menu_item(self) -> gio::MenuItem {
        gio::MenuItem::new(Some(&self.label()), Some(&self.detailed_name()))
    }
}

/// An accelerator as the person reads it, or `None` if GTK cannot parse it.
fn accel_label(accel: &str) -> Option<String> {
    let (key, modifiers) = gtk::accelerator_parse(accel)?;
    Some(gtk::accelerator_get_label(key, modifiers).to_string())
}

/// How a key of the catalog reaches its action.
///
/// GTK offers the accelerators of the application to a window **before** the
/// widget in focus. That is right for `Ctrl+N` and wrong for `a`: with the
/// cursor in the search entry, the "a" would archive the open article instead
/// of being typed (the same for `Delete` and for `Ctrl+Z`, which is the entry's
/// own undo). So a key that a text entry also means goes by the other way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// An accelerator of the application: it acts wherever the focus is.
    Accelerator,
    /// A key of the window's `ShortcutController`, in the bubble phase: the
    /// focused widget has it first, and the window gets what the widget did
    /// not take. Letters, Shift and a letter, `Delete`, `Ctrl+Z`.
    Typed,
}

/// Which way an accelerator, in GTK's syntax, reaches its action.
pub fn delivery_of(accel: &str) -> Delivery {
    use gtk::gdk::{Key, ModifierType};

    let Some((key, modifiers)) = gtk::accelerator_parse(accel) else {
        return Delivery::Accelerator;
    };
    let plain = (modifiers - ModifierType::SHIFT_MASK).is_empty();
    let text_key = key.to_unicode().is_some_and(char::is_alphanumeric) || key == Key::Delete;
    let entry_undo = modifiers == ModifierType::CONTROL_MASK && key == Key::z;
    if (plain && text_key) || entry_undo {
        Delivery::Typed
    } else {
        Delivery::Accelerator
    }
}

/// Installs the keys of the catalog on `window`: the accelerators on its
/// application, the typed keys on the window itself. The window does it once,
/// when it is built.
pub fn install_keys(window: &adw::ApplicationWindow) {
    if let Some(app) = window.application() {
        install_accels(&app);
    }
    let down = Rc::new(KeyDown::default());
    window.add_controller(down.controller());
    // The release of a key goes to the window that has the keyboard by then
    // (the browser that Ctrl+O opened): nothing is down in one that lost it.
    let lost = Rc::clone(&down);
    window.connect_is_active_notify(move |_| lost.forget());
    window.add_controller(typed_keys(&down));
}

/// The key that is down, to tell the press of a key from its repeats: GTK
/// sends both as the same event. Only the last key pressed repeats.
#[derive(Debug, Default)]
pub struct KeyDown {
    code: Cell<Option<u32>>,
    repeats: Cell<bool>,
}

impl KeyDown {
    fn pressed(&self, code: u32) {
        self.repeats
            .set(self.code.replace(Some(code)) == Some(code));
    }

    fn released(&self, code: u32) {
        if self.code.get() == Some(code) {
            self.forget();
        }
    }

    fn forget(&self) {
        self.code.set(None);
        self.repeats.set(false);
    }

    /// Watches the keys of a window before anything answers them. It stops
    /// only the repeats of an accelerator that acts once a press: a letter is
    /// left to the widget in focus, which may be an entry.
    fn controller(self: &Rc<Self>) -> gtk::EventControllerKey {
        let controller = gtk::EventControllerKey::new();
        controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        let down = Rc::clone(self);
        controller.connect_key_pressed(move |_, key, code, state| {
            down.pressed(code);
            if down.repeats.get() && is_accelerator_once_a_press(key, state) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        let down = Rc::clone(self);
        controller.connect_key_released(move |_, _, code, _| down.released(code));
        controller
    }
}

/// Whether this is the accelerator of an action that acts once a press.
fn is_accelerator_once_a_press(key: gtk::gdk::Key, state: gtk::gdk::ModifierType) -> bool {
    let state = state & gtk::accelerator_get_default_mod_mask();
    ALL.iter()
        .filter(|def| def.id.once_a_press())
        .flat_map(|def| def.id.accels())
        .filter(|accel| delivery_of(accel) == Delivery::Accelerator)
        .filter_map(|accel| gtk::accelerator_parse(*accel))
        .any(|(wanted, modifiers)| wanted == key.to_lower() && modifiers == state)
}

/// Installs the accelerators of the catalog on `app`: the keys that no text
/// entry means. The keys are the application's, so they work in every window.
pub fn install_accels(app: &impl IsA<gtk::Application>) {
    for def in ALL {
        let accels: Vec<&str> = def
            .id
            .accels()
            .iter()
            .copied()
            .filter(|accel| delivery_of(accel) == Delivery::Accelerator)
            .collect();
        app.set_accels_for_action(&def.id.detailed_name(), &accels);
    }
    // The text size of the reader: its actions are the popover's, on the window.
    for id in [
        super::reader::Id::LargerText,
        super::reader::Id::SmallerText,
        super::reader::Id::ResetTextSize,
    ] {
        app.set_accels_for_action(&id.detailed_name(), id.def().keys);
    }
}

/// The name of the controller of the typed keys.
pub const TYPED_KEYS: &str = "lectern-typed-keys";

/// The keys that a text entry means too, as a controller for the window, in
/// the bubble phase: an entry in focus takes what it types, and what it does
/// not take reaches the window and its action. Not while the focus is in an
/// open popover or in anything that edits text (`shell.md`, "To Read's
/// keys": "never in an entry or an open popover"): a key that the entry does
/// not take, such as `Ctrl+Z` with nothing to undo, would act on the article.
pub fn typed_keys(down: &Rc<KeyDown>) -> gtk::ShortcutController {
    let controller = gtk::ShortcutController::new();
    controller.set_name(Some(TYPED_KEYS));
    controller.set_propagation_phase(gtk::PropagationPhase::Bubble);
    for def in ALL {
        for accel in def.id.accels() {
            if delivery_of(accel) != Delivery::Typed {
                continue;
            }
            let Some(trigger) = gtk::ShortcutTrigger::parse_string(accel) else {
                continue;
            };
            let id = def.id;
            let name = id.detailed_name();
            let down = Rc::clone(down);
            let action = gtk::CallbackAction::new(move |window, _| {
                if !a_typed_key_may_act(window, |focus| typed_key_may_act(id, focus)) {
                    return glib::Propagation::Proceed;
                }
                if down.repeats.get() && id.once_a_press() {
                    return glib::Propagation::Stop;
                }
                match window.activate_action(&name, None) {
                    Ok(()) => glib::Propagation::Stop,
                    // A disabled action leaves the key to whoever wants it.
                    Err(_) => glib::Propagation::Proceed,
                }
            });
            controller.add_shortcut(gtk::Shortcut::new(Some(trigger), Some(action)));
        }
    }
    // Reading Settings (R), which the popover installs on the window.
    let settings = super::reader::Id::ReadingSettings;
    let action = gtk::CallbackAction::new(move |window, _| {
        if a_typed_key_may_act(window, typed_keys_may_act)
            && window
                .activate_action(&settings.detailed_name(), None)
                .is_ok()
        {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    let trigger = gtk::ShortcutTrigger::parse_string(settings.def().keys[0]);
    controller.add_shortcut(gtk::Shortcut::new(trigger, Some(action)));
    controller
}

/// Whether a typed key that reached `window` may act: never with a dialog over
/// the window, since the typed keys are the list's and the article's, and least
/// of all when the focus is nowhere; else as `may_act` says of the focus.
fn a_typed_key_may_act(window: &gtk::Widget, may_act: impl Fn(&gtk::Widget) -> bool) -> bool {
    let focus = window
        .root()
        .and_then(|root| root.focus())
        .filter(|_| window.is::<gtk::Window>());
    let over_a_dialog = window
        .downcast_ref::<adw::ApplicationWindow>()
        .is_some_and(|window| {
            adw::prelude::AdwApplicationWindowExt::visible_dialog(window).is_some()
        });
    !over_a_dialog && focus.is_none_or(|focus| may_act(&focus))
}

/// Whether a typed key may act while `focus` has the focus: not in a popover
/// and not in a widget that edits text.
pub fn typed_keys_may_act(focus: &gtk::Widget) -> bool {
    let editing = focus.is::<gtk::Editable>()
        || focus.is::<gtk::TextView>()
        || focus.ancestor(gtk::Editable::static_type()).is_some()
        || focus.ancestor(gtk::TextView::static_type()).is_some();
    let in_popover = focus.ancestor(gtk::Popover::static_type()).is_some();
    !editing && !in_popover
}

/// The same, for one action. Delete is a key of the list and of the article:
/// on a section it would read as Delete Folder (`shell.md`, "To Read's keys").
fn typed_key_may_act(id: Id, focus: &gtk::Widget) -> bool {
    let in_sections =
        focus.is::<adw::Sidebar>() || focus.ancestor(adw::Sidebar::static_type()).is_some();
    typed_keys_may_act(focus) && !(id == Id::Delete && in_sections)
}

/// Adds a stateless action to the application for each action of the app's
/// group that the application does not have yet, each calling `on_activate`
/// with its [`Id`]. Quit is the application's own and is not touched.
pub fn install_app_actions(
    map: &impl IsA<gio::ActionMap>,
    on_activate: impl Fn(Id) + Clone + 'static,
) {
    for def in ALL.iter().filter(|def| def.group == Group::App) {
        if map.lookup_action(def.name).is_some() {
            continue;
        }
        let action = gio::SimpleAction::new(def.name, None);
        let id = def.id;
        let on_activate = on_activate.clone();
        action.connect_activate(move |_, _| on_activate(id));
        map.add_action(&action);
    }
}

/// Adds a stateless action to `map` for each action of the window's group,
/// each calling `on_activate` with its [`Id`]. The window is the one that
/// does it, once, and sends the id to the owner.
pub fn install_window_actions(
    map: &impl IsA<gio::ActionMap>,
    on_activate: impl Fn(Id) + Clone + 'static,
) {
    for def in ALL.iter().filter(|def| def.group == Group::Window) {
        let action = gio::SimpleAction::new(def.name, None);
        let id = def.id;
        let on_activate = on_activate.clone();
        action.connect_activate(move |_, _| on_activate(id));
        map.add_action(&action);
    }
}

/// Enables or disables the action `id` of a window's group, as the screens
/// report what can be done. A disabled action also silences its key.
pub fn set_enabled(map: &impl IsA<gio::ActionMap>, id: Id, enabled: bool) {
    if let Some(action) = map
        .lookup_action(id.def().name)
        .and_downcast::<gio::SimpleAction>()
    {
        action.set_enabled(enabled);
    }
}

/// The accelerators that more than one action or native key uses, with the
/// ones that `allowed` lets through left out.
pub fn repeated_keys(
    entries: &[(String, &'static [&'static str])],
    allowed: &[(&str, &str)],
) -> Vec<String> {
    let mut seen: Vec<(String, &str)> = Vec::new();
    let mut repeated = Vec::new();
    for (who, keys) in entries {
        for key in *keys {
            if allowed.iter().any(|(accel, _)| accel == key) {
                continue;
            }
            if let Some((_, first)) = seen.iter().find(|(seen, _)| seen == key) {
                repeated.push(format!("{key}: {first} and {who}"));
            } else {
                seen.push(((*key).to_string(), who));
            }
        }
    }
    repeated
}

/// One line of the shortcuts window: the label and the accelerators, in GTK's
/// syntax and separated by a space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutRow {
    pub label: String,
    pub accelerators: String,
    /// The line below it, translated.
    pub subtitle: Option<String>,
}

/// The lines of the shortcuts window, section by section, written from the
/// catalog in the order of `preferences.md`, "Keyboard shortcuts": the actions
/// that have a key, each native key after the action that the spec puts it
/// behind.
pub fn shortcut_rows() -> Vec<(Section, Vec<ShortcutRow>)> {
    let native_row = |native: &NativeKey| ShortcutRow {
        label: (native.label)(),
        accelerators: native.keys.join(" "),
        subtitle: native.subtitle.map(|subtitle| subtitle()),
    };
    Section::ALL
        .into_iter()
        .map(|section| {
            let mut rows = Vec::new();
            for def in ALL.iter().filter(|def| def.section == section) {
                if let Shortcut::Keys(keys) = def.shortcut {
                    rows.push(ShortcutRow {
                        label: (def.label)(),
                        accelerators: keys.join(" "),
                        subtitle: def.subtitle.map(|subtitle| subtitle()),
                    });
                }
                for native in NATIVE_KEYS
                    .iter()
                    .filter(|native| native.section == section && native.after == Some(def.id))
                {
                    rows.push(native_row(native));
                }
            }
            for native in NATIVE_KEYS
                .iter()
                .filter(|native| native.section == section && native.after.is_none())
            {
                rows.push(native_row(native));
            }
            (section, rows)
        })
        .collect()
}

/// The shortcuts window, written from [`shortcut_rows`].
pub fn shortcuts_dialog() -> adw::ShortcutsDialog {
    let dialog = adw::ShortcutsDialog::new();
    for (section, rows) in shortcut_rows() {
        let group = adw::ShortcutsSection::new(Some(&section.title()));
        for row in rows {
            let item = adw::ShortcutsItem::new(&row.label, &row.accelerators);
            if let Some(subtitle) = &row.subtitle {
                item.set_subtitle(subtitle);
            }
            group.add(item);
        }
        dialog.add(group);
    }
    dialog
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<(String, &'static [&'static str])> {
        let mut entries: Vec<_> = ALL
            .iter()
            .map(|def| (def.name.to_string(), def.id.accels()))
            .collect();
        entries.extend(
            NATIVE_KEYS
                .iter()
                .map(|native| ((native.label)(), native.keys)),
        );
        entries
    }

    #[gtk::test]
    fn every_action_has_a_name_a_decided_shortcut_and_a_tooltip() {
        for def in ALL {
            let who = def.name;
            // The name: unique, and one that `gio` takes.
            assert!(
                !def.name.is_empty()
                    && def.name.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
                "{who}: a name in lower case with hyphens"
            );
            assert_eq!(
                ALL.iter().filter(|other| other.name == def.name).count(),
                1,
                "{who}: its name is used once"
            );
            assert!(gio::Action::name_is_valid(def.name), "{who}");
            // The label is what every place says.
            let label = def.id.label();
            assert!(!label.trim().is_empty(), "{who}: a label");
            assert_eq!(label, label.trim(), "{who}: no stray spaces");
            // The shortcut is decided: none, or keys that GTK understands.
            if let Shortcut::Keys(keys) = def.shortcut {
                assert!(!keys.is_empty(), "{who}: keys, or Shortcut::None");
                for key in keys {
                    assert!(
                        gtk::accelerator_parse(*key).is_some(),
                        "{who}: {key} is no accelerator"
                    );
                }
            }
            // The tooltip: the name, with the key when there is one.
            let tooltip = def.id.tooltip_markup(false);
            assert!(
                tooltip.starts_with(&*glib::markup_escape_text(&label)),
                "{who}"
            );
            assert_eq!(
                tooltip.contains("<span alpha=\"60%\">"),
                !def.id.accels().is_empty(),
                "{who}: the key is in the tooltip when there is one"
            );
            gtk::pango::parse_markup(&tooltip, '\0')
                .unwrap_or_else(|error| panic!("{who}: the tooltip is not markup: {error}"));
            // An icon has to be one the sheet names.
            if let Some(icon) = def.icon {
                assert!(icon.ends_with("-symbolic"), "{who}: {icon}");
            }
        }
    }

    #[gtk::test]
    fn no_shortcut_is_used_twice() {
        assert_eq!(repeated_keys(&entries(), SHARED_KEYS), Vec::<String>::new());
    }

    #[test]
    fn the_checker_names_the_keys_that_are_used_twice_and_lets_the_decided_ones_through() {
        let entries = vec![
            ("archive".to_string(), &["a"][..]),
            ("also-a".to_string(), &["<Control>q", "a"][..]),
            ("find".to_string(), &["<Control>f"][..]),
            ("find-in-article".to_string(), &["<Control>f"][..]),
        ];

        assert_eq!(
            repeated_keys(&entries, &[]),
            [
                "a: archive and also-a",
                "<Control>f: find and find-in-article"
            ]
        );
        assert_eq!(
            repeated_keys(&entries, &[("<Control>f", "the focus decides")]),
            ["a: archive and also-a"]
        );
    }

    #[test]
    fn the_table_is_in_the_order_of_the_ids() {
        for (index, def) in ALL.iter().enumerate() {
            assert_eq!(def.id as usize, index, "{}", def.name);
        }
    }

    #[test]
    fn the_names_of_the_actions_are_said_once() {
        // "Same words everywhere": two actions never share a label, except
        // the alternate state, which is the same action.
        let mut seen = Vec::new();
        for def in ALL {
            let label = (def.label)();
            assert!(!seen.contains(&label), "{label} is said twice");
            seen.push(label);
            if let Some(alternate) = def.alternate {
                let label = (alternate.label)();
                assert!(!seen.contains(&label), "{label} is said twice");
                seen.push(label);
            }
        }
    }

    #[test]
    fn the_ids_round_trip_through_their_detailed_names() {
        for def in ALL {
            assert_eq!(
                Id::from_detailed_name(&def.id.detailed_name()),
                Some(def.id)
            );
        }
        assert_eq!(Id::from_detailed_name("win.nothing"), None);
        assert_eq!(Id::Archive.detailed_name(), "win.archive");
        assert_eq!(Id::Quit.detailed_name(), "app.quit");
    }

    #[gtk::test]
    fn the_tooltip_has_the_name_and_the_dimmed_shortcut() {
        assert_eq!(
            Id::Search.tooltip_markup(false),
            "Search <span alpha=\"60%\">Ctrl+F</span>"
        );
        assert_eq!(Id::About.tooltip_markup(false), "About Lectern");
        // The spec writes the keys the way GTK does, with one exception: GTK
        // says "Delete" where `shell.md` and the mockups say "Del". The tooltip
        // follows GTK until the owner decides (TAR-064 report).
        for (id, label) in [
            (Id::Delete, "Delete"),
            (Id::MainMenu, "F10"),
            (Id::Back, "Alt+Left"),
            (Id::Preferences, "Ctrl+,"),
            (Id::KeyboardShortcuts, "Ctrl+?"),
            (Id::NextItem, "J"),
        ] {
            assert_eq!(id.shortcut_label().as_deref(), Some(label), "{id:?}");
        }
        // The one action with two states says the other one's name, with the
        // same key.
        assert_eq!(
            Id::Archive.tooltip_markup(true),
            "Move to Inbox <span alpha=\"60%\">A</span>"
        );
        assert_eq!(Id::Archive.icon(false), Some("box-symbolic"));
        assert_eq!(Id::Archive.icon(true), Some("inbox-symbolic"));
    }

    #[gtk::test]
    fn the_tooltip_reaches_the_widget() {
        let button = gtk::Button::new();
        Id::Search.set_tooltip(&button, false);

        assert_eq!(
            button.tooltip_markup().as_deref(),
            Some("Search <span alpha=\"60%\">Ctrl+F</span>")
        );
    }

    #[gtk::test]
    fn the_window_gets_every_action_and_each_one_reports_its_id() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let group = gio::SimpleActionGroup::new();
        let fired = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&fired);
        install_window_actions(&group, move |id| log.borrow_mut().push(id));

        let in_window = ALL.iter().filter(|def| def.group == Group::Window);
        for def in in_window {
            assert!(group.has_action(def.name), "{}", def.name);
            group.activate_action(def.name, None);
        }
        assert_eq!(
            fired.borrow().len(),
            ALL.iter().filter(|def| def.group == Group::Window).count()
        );
        assert!(!group.has_action("quit"), "the application owns Quit");

        // A disabled action does not fire, and neither does its key.
        set_enabled(&group, Id::Archive, false);
        fired.borrow_mut().clear();
        group.activate_action("archive", None);
        assert!(fired.borrow().is_empty());
        set_enabled(&group, Id::Archive, true);
        group.activate_action("archive", None);
        assert_eq!(*fired.borrow(), [Id::Archive]);
    }

    #[gtk::test]
    fn the_keys_of_the_catalog_reach_the_application() {
        let app = gtk::Application::new(None::<&str>, gio::ApplicationFlags::NON_UNIQUE);
        install_accels(&app);

        // Letters, Delete and Ctrl+Z are not the application's: see `Delivery`.
        assert!(app.accels_for_action("win.archive").is_empty());
        assert!(app.accels_for_action("win.delete").is_empty());
        assert!(app.accels_for_action("win.undo").is_empty());
        assert_eq!(app.accels_for_action("win.search"), ["<Control>f"]);
        assert_eq!(app.accels_for_action("app.quit"), ["<Control>q"]);
        assert!(app.accels_for_action("win.about").is_empty());
        assert_eq!(app.actions_for_accel("<Control>n"), ["win.save-article"]);
    }

    #[gtk::test]
    fn the_shortcuts_window_lists_every_key_once_in_its_section() {
        let rows = shortcut_rows();
        let sections: Vec<Section> = rows.iter().map(|(section, _)| *section).collect();
        assert_eq!(sections, Section::ALL);

        let lines: Vec<(&str, &ShortcutRow)> = rows
            .iter()
            .flat_map(|(section, rows)| rows.iter().map(move |row| (section.title_key(), row)))
            .collect();
        // Every action that has a key is there, with all its keys.
        for def in ALL {
            let label = (def.label)();
            let found = lines.iter().filter(|(_, row)| row.label == label).count();
            match def.shortcut {
                Shortcut::Keys(keys) => {
                    assert_eq!(found, 1, "{label} is listed once");
                    let row = lines.iter().find(|(_, row)| row.label == label);
                    assert_eq!(
                        row.map(|(_, row)| row.accelerators.clone()),
                        Some(keys.join(" "))
                    );
                }
                Shortcut::None => assert_eq!(found, 0, "{label} has no key to list"),
            }
        }
        // And the native ones.
        for native in NATIVE_KEYS {
            let label = (native.label)();
            assert!(lines.iter().any(|(_, row)| row.label == label), "{label}");
        }
        // The dialog is built from them without a warning.
        let _dialog = shortcuts_dialog();
    }

    #[gtk::test]
    fn the_keys_of_the_spec_are_the_catalogs() {
        // `shell.md`, "To Read's keys", and `preferences.md`, "Keyboard
        // shortcuts": the one place that a key is decided is this table, and
        // each action that has a key is in it.
        let table: &[(Id, &[&str])] = &[
            (Id::SaveArticle, &["<Control>n"]),
            (Id::SyncNow, &["<Control>r"]),
            (Id::MainMenu, &["F10"]),
            (Id::Preferences, &["<Control>comma"]),
            (Id::KeyboardShortcuts, &["<Control>question"]),
            (Id::CloseWindow, &["<Control>w"]),
            (Id::Quit, &["<Control>q"]),
            (Id::AreaDiscover, &["<Control>1"]),
            (Id::AreaToRead, &["<Control>2"]),
            (Id::AreaDocuments, &["<Control>3"]),
            (Id::AreaBooks, &["<Control>4"]),
            (Id::ToggleSidebar, &["F9"]),
            (Id::NextItem, &["j"]),
            (Id::PreviousItem, &["k"]),
            (Id::Search, &["<Control>f"]),
            (Id::Back, &["<Alt>Left"]),
            (Id::Archive, &["a"]),
            (Id::Favorite, &["l"]),
            (Id::EditTags, &["t"]),
            (Id::OpenInBrowser, &["<Control>o"]),
            (Id::CopyLink, &["<Control>l"]),
            (Id::Delete, &["Delete"]),
            (Id::Undo, &["<Control>z"]),
            (Id::NewFolder, &["<Shift><Control>n"]),
        ];
        for (id, keys) in table {
            assert_eq!(id.accels(), *keys, "{id:?}");
        }
        // Every other action has none, by decision.
        for def in ALL {
            if !table.iter().any(|(id, _)| *id == def.id) {
                assert_eq!(def.shortcut, Shortcut::None, "{}", def.name);
            }
        }
    }

    #[gtk::test]
    fn the_catalog_has_the_actions_of_this_stage_and_not_those_of_the_next() {
        let names: Vec<&str> = ALL.iter().map(|def| def.name).collect();
        for wanted in ["move-up", "move-down", "connect-instapaper", "shortcuts"] {
            assert!(names.contains(&wanted), "{wanted}");
        }
        // Reading Settings and Export Annotations… come with Stages 4 and 6:
        // an action with no screen behind it is a dead item in a menu.
        for later in ["reading-settings", "export-annotations"] {
            assert!(!names.contains(&later), "{later} is not for this stage");
        }
        // `preferences.md` opens the shortcuts window with `app.shortcuts`.
        assert_eq!(Id::KeyboardShortcuts.detailed_name(), "app.shortcuts");
    }

    #[gtk::test]
    fn the_shortcuts_window_has_the_sections_the_order_and_the_lines_of_the_spec() {
        let rows = shortcut_rows();
        let labels = |section: Section| -> Vec<String> {
            rows.iter()
                .find(|(found, _)| *found == section)
                .map_or_else(Vec::new, |(_, rows)| {
                    rows.iter().map(|row| row.label.clone()).collect()
                })
        };
        assert_eq!(
            labels(Section::General),
            [
                "Save an Article…",
                "Sync Now",
                "Main Menu",
                "Preferences",
                "Keyboard Shortcuts",
                "Close One Thing at a Time",
                "Close Window",
                "Quit",
            ]
        );
        assert_eq!(
            labels(Section::Navigation),
            [
                "Discover",
                "To Read",
                "My Documents",
                "Books",
                "Toggle Sidebar",
                "Next Item",
                "Previous Item",
                "Open the Item",
                "Search",
                "Context Menu",
                "Back",
            ]
        );
        assert_eq!(
            labels(Section::Items),
            [
                "Archive",
                "Favorite",
                "Edit Tags",
                "Open in Browser",
                "Copy Link",
                "Delete",
                "Undo",
                "New Folder…",
            ]
        );

        // The line below it, where the spec has one.
        let subtitle = |label: &str| -> Option<String> {
            rows.iter()
                .flat_map(|(_, rows)| rows)
                .find(|row| row.label == label)
                .and_then(|row| row.subtitle.clone())
        };
        assert_eq!(subtitle("Save an Article…").as_deref(), Some("In To Read"));
        assert_eq!(
            subtitle("Archive").as_deref(),
            Some("On an archived article, Move to Inbox")
        );
        assert_eq!(subtitle("Search").as_deref(), Some("In the list"));
        assert_eq!(subtitle("Open the Item").as_deref(), Some("In the list"));
        assert_eq!(
            subtitle("Close One Thing at a Time").as_deref(),
            Some("A popover, a search, a panel, Zen mode, then fullscreen")
        );
        assert_eq!(subtitle("Main Menu"), None);
    }

    #[gtk::test]
    fn the_keys_that_a_text_entry_means_are_typed_and_the_rest_are_accelerators() {
        use Delivery::{Accelerator, Typed};
        for (accel, way) in [
            ("a", Typed),
            ("j", Typed),
            ("<Shift>a", Typed),
            ("Delete", Typed),
            ("<Control>z", Typed),
            ("<Control>f", Accelerator),
            ("<Control>n", Accelerator),
            ("<Control>1", Accelerator),
            ("<Control>comma", Accelerator),
            ("<Alt>Left", Accelerator),
            ("F9", Accelerator),
            ("F10", Accelerator),
            ("Escape", Accelerator),
        ] {
            assert_eq!(delivery_of(accel), way, "{accel}");
        }
    }

    #[gtk::test]
    fn a_typed_key_does_not_act_in_a_popover_or_in_a_text_field() {
        let entry = gtk::Entry::new();
        let popover = gtk::Popover::builder().child(&gtk::Button::new()).build();
        let list = gtk::ListBox::new();

        assert!(typed_keys_may_act(list.upcast_ref()));
        assert!(!typed_keys_may_act(entry.upcast_ref()));
        let text = entry.first_child().expect("the text inside the entry");
        assert!(!typed_keys_may_act(&text), "the GtkText of an entry");
        assert!(!typed_keys_may_act(
            popover.child().expect("a child").upcast_ref()
        ));
        assert!(!typed_keys_may_act(gtk::TextView::new().upcast_ref()));
    }
}
