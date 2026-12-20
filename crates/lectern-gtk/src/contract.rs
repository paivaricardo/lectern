// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The words the screens share: the small types that cross from one screen to
//! another, so that no screen has to import another screen's own file.
//!
//! This file belongs to the contract of the screens (TAR-064), with
//! `actions/catalog.rs`, `core/` and `testing/`: a screen never edits it. What
//! a screen is missing goes to the manager as a request in its task note.
//! Types of the library (`ItemId`, `FolderId`, `TagId`, `View`) are the core's
//! own and are used as they are.

pub use lectern_core::facade::input::Destination;
pub use lectern_core::facade::undo::UndoId;
pub use lectern_core::facade::AppCore;
pub use lectern_core::library::types::{FolderId, ItemId, TagId, View};
pub use lectern_core::reader::fonts::RemovedFont;

/// Inbox, the main section of To Read: the one place that names it, so that
/// a screen writes `INBOX` and not the core's variant.
pub const INBOX: View = View::Inbox;

/// The four areas of the area selector, in the order of Ctrl+1 to Ctrl+4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Area {
    Discover,
    ToRead,
    Documents,
    Books,
}

impl Area {
    /// The areas in the order of the selector.
    pub const ALL: [Self; 4] = [Self::Discover, Self::ToRead, Self::Documents, Self::Books];
}

/// How the three panes are arranged (shell.md, "Layout").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layout {
    /// Above 860 sp: the sections pane, the list and the reader side by side.
    /// Up to 1180 sp the sections pane is an overlay on top of the list, but
    /// the arrangement is the same one.
    Split,
    /// Up to 860 sp: three pages, one at a time.
    Pages,
}

/// The page that shows while the layout is [`Layout::Pages`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Sections,
    List,
    Reader,
}

/// A line for the toast overlay (shell.md, "Toasts"): plain text, with a
/// button when there is something to do about it.
///
/// The window shows one at a time, dismisses the one on screen before it adds
/// the next, and never reads the text as markup: it holds the names of
/// articles, folders and sites. While Preferences is open the toast is the
/// dialog's, since the window's own would be behind it, and it closes with the
/// dialog: the screen that says it does not need to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// What happened, in sentence case and already translated.
    pub text: String,
    pub button: Option<Button>,
    /// A disconnect that its toast closes: when this toast goes away, whatever
    /// the reason (the time ran out, another toast came, the window closed),
    /// the window calls `finish_disconnect`, which deletes the token that
    /// Undo would have given back.
    pub disconnect: Option<UndoId>,
    /// It stays until the person closes it, or until another one comes.
    pub stays: bool,
}

/// The button of a toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Button {
    /// Undo: takes back the action that `UndoId` names. The window asks the
    /// core whether it still can before it shows the button, and again at each
    /// reload (`UndoGone` may have come before the answer of the command).
    Undo(UndoId),
    /// Show: "Already in the Archive", with a button that goes to the article,
    /// in the section it is in.
    Show { item: ItemId, view: View },
    /// Try Again: the connection of the account, which Preferences asks for
    /// once more (`preferences::Input::TryAgain`).
    TryAgain,
    /// Undo of a font that was removed: the window gives it back to the core
    /// (`restore_font`) and so does Ctrl+Z while the toast shows. It carries
    /// the font, so that it is never another one that comes back.
    RestoreFont(RemovedFont),
    /// Choose Font…: opens the reading settings, where the font is chosen.
    ChooseFont,
}

impl Notice {
    /// A notice with no button.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            button: None,
            disconnect: None,
            stays: false,
        }
    }

    /// A notice with Undo, for the action that `undo` takes back.
    pub fn with_undo(text: impl Into<String>, undo: UndoId) -> Self {
        Self {
            text: text.into(),
            button: Some(Button::Undo(undo)),
            disconnect: None,
            stays: false,
        }
    }

    /// The notice of a disconnect: Undo brings the account back, and the toast
    /// closing finishes it.
    pub fn disconnected(text: impl Into<String>, undo: UndoId) -> Self {
        Self {
            disconnect: Some(undo),
            ..Self::with_undo(text, undo)
        }
    }

    /// A notice with a button that shows `item` in `view`.
    pub fn with_show(text: impl Into<String>, item: ItemId, view: View) -> Self {
        Self {
            text: text.into(),
            button: Some(Button::Show { item, view }),
            disconnect: None,
            stays: false,
        }
    }

    /// The notice of a font that was removed, with Undo.
    pub fn with_restore_font(text: impl Into<String>, removed: RemovedFont) -> Self {
        Self {
            text: text.into(),
            button: Some(Button::RestoreFont(removed)),
            disconnect: None,
            stays: false,
        }
    }

    /// The notice of a font that is gone, with a button to choose another.
    pub fn with_choose_font(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            button: Some(Button::ChooseFont),
            disconnect: None,
            stays: false,
        }
    }

    /// The notice of a connection that did not go through, with Try Again: it
    /// stays, since it is the only trace of what happened.
    pub fn with_try_again(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            button: Some(Button::TryAgain),
            disconnect: None,
            stays: true,
        }
    }
}

/// The section of the list where an article that is in `place` shows.
pub fn view_of(place: Destination) -> View {
    match place {
        Destination::Inbox => INBOX,
        Destination::Archive => View::Archive,
        Destination::Folder(folder) => View::Folder(folder),
    }
}

/// Dragging an article onto a folder, Inbox or Archive in the sidebar
/// (`shell.md`, "Folders"): the data is the article's id, as an `i64`. The list
/// starts the drag (`provider`), and the sidebar's rows accept it (`target`);
/// the sidebar says `Output::Drop` and the folders screen moves the article.
pub mod drag {
    use relm4::gtk::{self, gdk, glib};

    use super::ItemId;

    /// What a row of the list offers when it is dragged.
    pub fn provider(item: ItemId) -> gdk::ContentProvider {
        gdk::ContentProvider::for_value(&glib::prelude::ToValue::to_value(&item.0))
    }

    /// A target that takes an article, for a row of the sidebar.
    pub fn target(on_drop: impl Fn(ItemId) -> bool + 'static) -> gtk::DropTarget {
        let target = gtk::DropTarget::new(glib::Type::I64, gdk::DragAction::MOVE);
        target.connect_drop(move |_, value, _, _| {
            value.get::<i64>().is_ok_and(|id| on_drop(ItemId(id)))
        });
        target
    }
}

/// The one way into the toasts: a screen holds a clone and shows a [`Notice`]
/// whenever it needs, with no output to wire and no word to the window. The
/// window listens, shows one at a time and owns the Undo.
#[derive(Debug, Clone)]
pub struct Toasts(relm4::Sender<Notice>);

impl Toasts {
    /// A channel for the notices: the window keeps the receiver and the
    /// screens the `Toasts`. A test of a screen keeps the receiver to see what
    /// it said.
    pub fn channel() -> (Self, relm4::Receiver<Notice>) {
        let (sender, receiver) = relm4::channel();
        (Self(sender), receiver)
    }

    /// Shows `notice`. Never blocks and never fails: a window that is gone
    /// has nobody to tell.
    pub fn show(&self, notice: Notice) {
        let _ = self.0.send(notice);
    }

    /// Tells `error` as a toast, in the words of [`crate::core::words`].
    pub fn error(&self, error: &lectern_core::facade::FacadeError) {
        self.show(Notice::plain(crate::core::words::sentence(error)));
    }
}

/// What every screen is given at birth, in its `Init`: the core to ask and to
/// listen to, and the way to the toasts. A screen subscribes to the events it
/// needs by itself, with `core.subscribe()`; the window does not feed it.
#[derive(Debug, Clone)]
pub struct Services {
    pub core: AppCore,
    pub toasts: Toasts,
}

/// Where the person was when an action that can be undone happened: undoing
/// it returns there (`shell.md`, "Decided with the owner", question 3). The
/// window notes it when the toast of the action comes, and uses it when the
/// action is undone, whichever screen did it.
#[derive(Debug, Clone, PartialEq)]
pub struct Whereabouts {
    /// The section on screen.
    pub view: View,
    /// The text of the search that was open, if one was.
    pub search: Option<String>,
    /// The article that was open, if any.
    pub open: Option<ItemId>,
}

/// What a window of the screens knows about the item that is on screen,
/// for the actions that depend on it: Archive or Move to Inbox, Favorite on or
/// off, which menu items exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenItem {
    pub id: ItemId,
    pub archived: bool,
    pub liked: bool,
}
