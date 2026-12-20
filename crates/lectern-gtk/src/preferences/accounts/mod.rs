// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Accounts page of the Preferences, with the group of Instapaper
//! (TAR-073; `preferences.md`, "Accounts").
//!
//! What the group shows for each state is [`shape::Shape`], plain values that
//! have their own tests; this file is the glue: it asks the core, listens to it
//! and copies the shape to the widgets.
//!
//! The rules that matter most, because this is where a secret and the person's
//! articles are handled:
//!
//! - **The token is never kept.** It is read from the field into a `Secret`
//!   (which hides itself in `Debug`) at the moment of `connect`, and goes
//!   nowhere else: not the model, not an input, not a log, not a toast. The
//!   field is emptied when the dialog closes, when the connection works, on
//!   Disconnect and when the question of another account is cancelled.
//! - **A connection is wanted only while the dialog is.** `connect` is asked
//!   with [`ask_while_wanted`]: giving the [`Wanted`] up stops the work in the
//!   core, and an answer that was already on its way is dropped by its ticket.
//! - **Only a refusal turns the token red.** An offline machine or a server
//!   that does not answer keeps the text, says so in a toast and offers Try
//!   Again; the toast is the window's, and so is Undo.
//! - **Another account asks first.** The answer `OtherAccount(question)` opens
//!   an alert with the two numbers; the group keeps reading "Connecting…"
//!   behind it. Dropping the question is Cancel, and nothing has changed.
//! - **The focus is never lost.** A row that locks (the token, while it
//!   connects) or goes away (Get a Token, after a connection) would leave the
//!   dialog with no focus, and then Esc closes nothing and what is typed goes
//!   nowhere. After each change the focus goes to the token if it is free, or
//!   to the page.

mod shape;

use std::time::Duration;

use gettextrs::{gettext, ngettext};
use jiff::Timestamp;
use lectern_core::facade::account::{Connection, Disconnected, Question, Unsynced};
use lectern_core::facade::state::{Account, Status};
use lectern_core::facade::{Event, FacadeError};
use lectern_core::secrets::Secret;
use relm4::adw::prelude::*;
use relm4::{adw, gtk, ComponentParts, ComponentSender, SimpleComponent};

use crate::actions::catalog::Id;
use crate::contract::{Notice, Services};
use crate::core::latest::{Latest, Ticket};
use crate::core::{ask, ask_while_wanted, listen, words, Wanted};
use crate::status::wake::{wall, Wake};
use shape::{Facts, Shape};

/// Where Instapaper's own page for a token is: the row "Get a Token".
const GET_TOKEN: &str = "https://www.instapaper.com/developers/applications";

/// The cards fill the page to its margins, 576 px in a dialog of 640, as drawn.
///
/// `AdwPreferencesPage` begins to hold its column back at 400 sp of the 600 that
/// it may have: here it takes all the room there is, up to the same 600. The
/// clamp is the page's own, and it has no property for it.
fn fill_the_page(page: &gtk::Widget) {
    let mut child = page.first_child();
    while let Some(widget) = child {
        if let Some(clamp) = widget.downcast_ref::<adw::Clamp>() {
            clamp.set_tightening_threshold(clamp.maximum_size());
            return;
        }
        fill_the_page(&widget);
        child = widget.next_sibling();
    }
}

/// What it takes to start it.
#[derive(Debug)]
pub struct Init {
    pub services: Services,
}

/// What the person has said to the question of the saved articles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    /// "Keep in Lectern".
    Keep,
    /// "Send to Instapaper".
    Send,
    /// Closed with no answer: nothing is marked.
    Closed,
}

/// What it says.
#[derive(Debug)]
pub enum Output {
    /// A connection begins, by the button, by Enter or by Try Again.
    Connecting,
}

/// What it is told. Everything but `TryAgain`, `Presenting` and
/// `DialogClosed` is the page's own wiring: nobody outside sends it.
#[derive(Debug)]
pub enum Input {
    /// The window is about to present the dialog: the times are counted again.
    Presenting,
    /// The page is on screen: a question that waited for it is asked.
    Mapped,
    /// The dialog closed: an attempt is given up and the token forgotten.
    DialogClosed,
    /// The minute (or the hour, or the day) that the time tells has turned.
    Wake(u64),
    /// Try Again in the toast of a connection nobody heard.
    TryAgain,
    /// What the core says.
    Core(Event),
    /// The token field changed.
    Typed,
    /// Connect, or Enter in the token field.
    Connect,
    /// The answer of `connect` or `replace_account`, with the ticket of the
    /// attempt that asked.
    Connected(Ticket, Result<Connection, FacadeError>),
    /// "Remove and Connect", from the alert of another account.
    Replace(Ticket),
    /// Cancel or Esc, from the same alert.
    GiveUp(Ticket),
    Disconnect,
    Disconnected(Result<Disconnected, FacadeError>),
    /// The switch changed position.
    Switched(bool),
    SyncSet(Result<Option<Unsynced>, FacadeError>),
    /// The person answered the question of the saved articles.
    SavedAnswer(Ticket, Saved),
    SavedAnswered(Result<(), FacadeError>),
    SyncNow,
    /// Get a Token.
    GetToken,
    Launched(bool),
}

/// What the page is doing about the connection.
enum Phase {
    Idle,
    /// `connect` or `replace_account` is asked. Dropping it stops the work.
    #[expect(dead_code, reason = "held for its Drop: dropping it stops the work")]
    Connecting(Wanted),
    /// The alert of another account is open.
    Asking(Asked),
}

/// The question of another account, with its alert.
struct Asked {
    ticket: Ticket,
    /// Dropped, it is Cancel.
    question: Question,
    alert: adw::AlertDialog,
}

/// The question of the saved articles, with its alert.
struct Pending {
    ticket: Ticket,
    unsynced: Unsynced,
    alert: adw::AlertDialog,
}

/// The page.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a separate thing that is under way"
)]
pub struct Accounts {
    services: Services,
    page: adw::PreferencesPage,
    /// The field holds the token: this is the only place it is.
    token: adw::PasswordEntryRow,
    spinner: adw::Spinner,
    status: Status,
    now: Timestamp,
    /// The field has text. The text itself stays in the field.
    filled: bool,
    refused: bool,
    phase: Phase,
    /// Which attempt an answer belongs to.
    attempts: Latest,
    /// Which question an alert belongs to.
    questions: Latest,
    pending: Option<Pending>,
    /// The question of the saved articles that came when nobody was looking:
    /// it is asked when the page is on screen again.
    deferred: Option<Unsynced>,
    /// The dialog is open: the time on the row is kept true.
    open: bool,
    wake: Wake,
    disconnecting: bool,
    switching: Option<bool>,
    shape: Shape,
}

#[relm4::component(pub)]
impl SimpleComponent for Accounts {
    type Init = Init;
    type Input = Input;
    type Output = Output;

    view! {
        #[root]
        adw::PreferencesPage {
            add_css_class: "preferences-accounts",
            set_name: Some("accounts"),
            set_title: &gettext("Accounts"),
            set_icon_name: Some("avatar-default-symbolic"),

            add = &adw::PreferencesGroup {
                set_title: &gettext("Instapaper"),
                // The group's description is markup, and it holds a name that
                // comes from outside.
                #[watch]
                set_description: Some(&gtk::glib::markup_escape_text(&model.shape.description)),

                // The account.
                #[name = "account_row"]
                add = &adw::ActionRow {
                    // The name comes from outside: never as markup.
                    set_use_markup: false,
                    #[watch]
                    set_visible: model.shape.account.is_some(),
                    #[watch]
                    set_title: model.shape.account.as_ref().map_or("", |a| a.title.as_str()),
                    #[watch]
                    set_subtitle: model.shape.account.as_ref().map_or("", |a| a.subtitle.as_str()),

                    add_prefix = &adw::Avatar {
                        set_size: 32,
                        set_show_initials: false,
                        // The colour comes from the name, so it is the same
                        // each time.
                        #[watch]
                        set_text: model.shape.account.as_ref().map(|a| a.title.as_str()),
                    },
                    #[name = "warning"]
                    add_suffix = &gtk::Image {
                        set_icon_name: Some("dialog-warning-symbolic"),
                        add_css_class: "warning",
                        set_valign: gtk::Align::Center,
                        #[watch]
                        set_visible: model.shape.account.as_ref().is_some_and(|a| a.warning),
                    },
                    #[name = "sync_now"]
                    add_suffix = &gtk::Button {
                        set_icon_name: "view-refresh-symbolic",
                        add_css_class: "flat",
                        set_valign: gtk::Align::Center,
                        #[watch]
                        set_visible: model.shape.account.as_ref().is_some_and(|a| a.sync_now.is_some()),
                        #[watch]
                        set_sensitive: model.shape.account.as_ref().is_some_and(|a| a.sync_now == Some(true)),
                        connect_clicked => Input::SyncNow,
                    },
                },

                // Sync To Read with Instapaper.
                #[name = "switch"]
                add = &adw::SwitchRow {
                    set_title: &gettext("Sync To Read with Instapaper"),
                    #[watch]
                    set_visible: model.shape.switch.is_some(),
                    #[watch]
                    set_subtitle: model.shape.switch.as_ref().map_or("", |s| s.subtitle.as_str()),
                    // The page moving the switch is not the person.
                    #[block_signal(switch_handler)]
                    #[watch]
                    set_active: model.shape.switch.as_ref().is_some_and(|s| s.on),
                    #[watch]
                    set_sensitive: model.shape.switch.as_ref().is_some_and(|s| s.sensitive),
                    connect_active_notify[input] => move |row| {
                        let _ = input.send(Input::Switched(row.is_active()));
                    } @switch_handler,
                },

                // The three rows for a token.
                #[name = "get_token"]
                add = &adw::ActionRow {
                    set_title: &gettext("Get a Token"),
                    set_subtitle: &gettext("On Instapaper’s site, create an app, open it and choose Generate access token. It is shown only once, so copy it right away."),
                    set_activatable: true,
                    #[watch]
                    set_visible: model.shape.token_rows,
                    add_suffix = &gtk::Image {
                        set_icon_name: Some("adw-external-link-symbolic"),
                    },
                    connect_activated => Input::GetToken,
                },

                add = &model.token.clone(),

                #[name = "connect"]
                add = &adw::ButtonRow {
                    add_css_class: "suggested-action",
                    #[watch]
                    set_title: &model.shape.connect_label,
                    #[watch]
                    set_visible: model.shape.token_rows,
                    #[watch]
                    set_sensitive: model.shape.connect_sensitive,
                    connect_activated => Input::Connect,
                },

                #[name = "disconnect"]
                add = &adw::ButtonRow {
                    add_css_class: "destructive-action",
                    set_title: &gettext("Disconnect"),
                    #[watch]
                    set_visible: model.shape.disconnect.is_some(),
                    #[watch]
                    set_sensitive: model.shape.disconnect == Some(true),
                    connect_activated => Input::Disconnect,
                },
            },
        }
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let services = init.services;
        listen(&services.core, &sender, Input::Core);
        // A signal sends by the channel, not by the sender of the component.
        let input = sender.input_sender().clone();

        let token = adw::PasswordEntryRow::new();
        token.set_title(&gettext("Personal Token"));
        token.connect_changed({
            let input = input.clone();
            move |_| {
                let _ = input.send(Input::Typed);
            }
        });
        token.connect_entry_activated({
            let input = input.clone();
            move |_| {
                let _ = input.send(Input::Connect);
            }
        });
        let spinner = adw::Spinner::new();
        spinner.set_size_request(16, 16);
        spinner.set_valign(gtk::Align::Center);
        spinner
            .upcast_ref::<gtk::Widget>()
            .update_property(&[gtk::accessible::Property::Label(&gettext("Connecting…"))]);
        token.add_suffix(&spinner);
        // The spinner comes before the eye, as drawn: the suffixes are a box
        // with the eye in it, and the spinner was added after it.
        if let Some(suffixes) = spinner.parent().and_downcast::<gtk::Box>() {
            if let Some(eye) = suffixes
                .first_child()
                .filter(|child| child != spinner.upcast_ref::<gtk::Widget>())
            {
                suffixes.reorder_child_after(&eye, Some(&spinner));
            }
        }

        let status = services.core.status();
        let mut model = Self {
            services,
            page: root.clone(),
            token,
            spinner,
            status,
            now: wall(),
            filled: false,
            refused: false,
            phase: Phase::Idle,
            attempts: Latest::default(),
            questions: Latest::default(),
            pending: None,
            deferred: None,
            open: false,
            wake: Wake::default(),
            disconnecting: false,
            switching: None,
            shape: placeholder_shape(),
        };
        model.reshape();

        // With nothing in focus the dialog hears no Esc: the page can have it.
        root.set_focusable(true);
        root.connect_map({
            let input = input.clone();
            move |_| {
                let _ = input.send(Input::Mapped);
            }
        });
        let widgets = view_output!();
        fill_the_page(root.upcast_ref());
        // The icon-only buttons have a tooltip with their name and key, and the
        // name is their accessible label.
        Id::SyncNow.set_tooltip(&widgets.sync_now, false);
        let needs_token = gettext("Needs a New Token");
        widgets.warning.set_tooltip_text(Some(&needs_token));
        widgets
            .warning
            .update_property(&[gtk::accessible::Property::Label(&needs_token)]);

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        self.now = wall();
        match message {
            Input::Presenting => {
                self.open = true;
                self.refresh();
            }
            Input::Core(Event::Reload) => self.refresh(),
            Input::Mapped => {
                if let Some(unsynced) = self.deferred.take() {
                    self.offer_saved(unsynced, &sender);
                }
            }
            Input::Wake(token) => self.wake.fired(token),
            Input::DialogClosed => {
                self.open = false;
                self.give_up();
            }
            Input::Core(Event::Status(status)) => self.status = status,
            Input::Core(_) => {}
            Input::Typed => {
                // Only whether there is a token: the token itself is read when
                // it is used, and by nothing else.
                self.filled = self.has_token();
                // Typing clears the red.
                self.refused = false;
            }
            Input::Connect | Input::TryAgain => self.connect(&sender),
            Input::Connected(ticket, answer) => self.connected(ticket, answer, &sender),
            Input::Replace(ticket) => self.replace(ticket, &sender),
            Input::GiveUp(ticket) => {
                if self.questions.is_current(ticket) && matches!(self.phase, Phase::Asking(_)) {
                    // Dropping the question is Cancel; the new token is discarded.
                    self.phase = Phase::Idle;
                    self.forget_token();
                }
            }
            Input::Disconnect => self.disconnect(&sender),
            Input::Disconnected(answer) => {
                self.disconnecting = false;
                self.refresh();
                match answer {
                    // The window owns Undo, and ends the disconnect when the
                    // toast goes.
                    Ok(done) => self.services.toasts.show(Notice::disconnected(
                        gettext("Instapaper disconnected"),
                        done.undo,
                    )),
                    Err(error) => self.services.toasts.error(&error),
                }
            }
            Input::Switched(on) => self.switched(on, &sender),
            Input::SyncSet(answer) => {
                self.switching = None;
                self.refresh();
                match answer {
                    Ok(Some(unsynced)) => self.offer_saved(unsynced, &sender),
                    Ok(None) => {}
                    Err(error) => self.services.toasts.error(&error),
                }
            }
            Input::SavedAnswer(ticket, saved) => self.saved_answered(ticket, saved, &sender),
            Input::SavedAnswered(answer) => {
                if let Err(error) = answer {
                    self.services.toasts.error(&error);
                }
            }
            Input::SyncNow => {
                if self.shape.account.as_ref().and_then(|a| a.sync_now) == Some(true) {
                    // The action of the window: its owner, the status, knows
                    // which cycle the person asked for and says why it failed.
                    let _ = self
                        .page
                        .activate_action(&Id::SyncNow.detailed_name(), None);
                }
            }
            Input::GetToken => self.open_instapaper(&sender),
            Input::Launched(worked) => {
                if !worked {
                    self.services.toasts.show(Notice::plain(gettext(
                        "Lectern could not open the browser.",
                    )));
                }
            }
        }
        self.reshape();
        self.keep_the_time_true(&sender);
    }

    fn post_view() {
        // The token's row is built by hand, so its state is copied here.
        model.token.set_visible(model.shape.token_rows);
        model.token.set_sensitive(model.shape.token_sensitive);
        model.spinner.set_visible(model.shape.spinner);
        // Only a refusal turns it red, and a screen reader hears it too.
        if model.shape.error {
            model.token.add_css_class("error");
        } else {
            model.token.remove_css_class("error");
        }
        model.say_if_invalid(model.shape.error);
        model.keep_the_focus();
    }
}

impl Accounts {
    /// The widget that had the focus may have been locked or hidden by the
    /// change: with no focus in the dialog, Esc does not reach it and what is
    /// typed goes nowhere. The focus goes to the token if it is free, or to
    /// the page. An alert that is open has its own focus: it is left alone.
    fn keep_the_focus(&self) {
        let asking = matches!(self.phase, Phase::Asking(_)) || self.pending.is_some();
        if asking || !self.page.is_mapped() {
            return;
        }
        let page = self.page.upcast_ref::<gtk::Widget>();
        let lost = self.page.root().is_some_and(|root| {
            gtk::prelude::RootExt::focus(&root).is_none_or(|focus| &focus == page)
        });
        if !lost {
            return;
        }
        if self.shape.token_rows && self.shape.token_sensitive {
            self.token.grab_focus_without_selecting();
        } else {
            self.page.grab_focus();
        }
    }

    /// A token that was refused is invalid to a screen reader, as it is red to
    /// the eye.
    fn say_if_invalid(&self, invalid: bool) {
        let text = self
            .token
            .delegate()
            .map(gtk::prelude::Cast::upcast::<gtk::Widget>);
        for widget in std::iter::once(self.token.clone().upcast::<gtk::Widget>()).chain(text) {
            if invalid {
                widget.update_state(&[gtk::accessible::State::Invalid(
                    gtk::AccessibleInvalidState::True,
                )]);
            } else {
                // Not "false": a state that was never set is what a field that
                // nobody refused has.
                widget.reset_state(gtk::AccessibleState::Invalid);
            }
        }
    }

    /// Wakes the page for the next moment that the time on the row changes,
    /// while the dialog is open, and for no other.
    fn keep_the_time_true(&mut self, sender: &ComponentSender<Self>) {
        let next: Option<Duration> = self
            .open
            .then(|| shape::changes_in(&self.status, self.now))
            .flatten();
        let input = sender.input_sender().clone();
        self.wake.arm(next, false, move |token| {
            let _ = input.send(Input::Wake(token));
        });
    }

    /// The question of the saved articles, now if the page is on screen and
    /// when it is again if not: asking in an alert over a dialog that is
    /// closed would open a window of its own. Dropped, it marks nothing and the
    /// core asks again: so it is when the account is leaving, or left, and there
    /// is nowhere to send them.
    fn offer_saved(&mut self, unsynced: Unsynced, sender: &ComponentSender<Self>) {
        let connected = matches!(self.status.account, Account::Connected { .. });
        if self.disconnecting || !connected {
            return;
        }
        if self.page.is_mapped() {
            self.ask_saved(unsynced, sender);
        } else {
            self.deferred = Some(unsynced);
        }
    }

    /// Whether the field has something to connect with: a character that is not
    /// a space. It is looked for one character at a time, up to the first, so
    /// that the token itself is not copied at each key.
    fn has_token(&self) -> bool {
        let length = self
            .token
            .delegate()
            .and_downcast::<gtk::Text>()
            .map_or(0, |text| i32::from(text.text_length()));
        (0..length).any(|at| !self.token.chars(at, at + 1).trim().is_empty())
    }

    /// The shape that the widgets copy.
    fn reshape(&mut self) {
        self.shape = Shape::of(&Facts {
            status: &self.status,
            now: self.now,
            filled: self.filled,
            busy: !matches!(self.phase, Phase::Idle),
            refused: self.refused,
            disconnecting: self.disconnecting,
            switching: self.switching,
        });
    }

    /// Reads the core's status again: after a command whose event may not have
    /// come yet, so that the page never shows the old account for a moment.
    fn refresh(&mut self) {
        self.status = self.services.core.status();
    }

    /// The token in the field, for the one call that needs it: `None` when the
    /// field is empty, or holds only spaces.
    fn secret(&self) -> Option<Secret> {
        let text = self.token.text();
        let text = text.trim();
        (!text.is_empty()).then(|| Secret::new(text))
    }

    /// Empties the field and puts its bullets back.
    fn forget_token(&mut self) {
        self.token.set_text("");
        // The eye closes with the text: a token typed next is not on view.
        if let Some(text) = self.token.delegate().and_downcast::<gtk::Text>() {
            text.set_visibility(false);
        }
        self.filled = false;
        self.refused = false;
    }

    /// Gives up whatever the person has not finished, and forgets the token:
    /// the dialog closed, or Disconnect was pressed. The attempt is dropped
    /// (the core stops it), the alerts close, and no answer that is on its way
    /// is heard.
    fn give_up(&mut self) {
        self.attempts.cancel();
        self.questions.cancel();
        if let Phase::Asking(asked) = std::mem::replace(&mut self.phase, Phase::Idle) {
            // Closing it says Cancel to a question that is dropped anyway.
            asked.alert.force_close();
        }
        if let Some(pending) = self.pending.take() {
            pending.alert.force_close();
        }
        self.forget_token();
    }

    fn connect(&mut self, sender: &ComponentSender<Self>) {
        if !matches!(self.phase, Phase::Idle) || !self.shape.connect_sensitive {
            return;
        }
        let Some(token) = self.secret() else { return };
        self.refused = false;
        // What the toast on screen says of the last attempt is over.
        let _ = sender.output(Output::Connecting);
        let ticket = self.attempts.ask();
        let attempt = self.services.core.connect(token);
        let wanted = ask_while_wanted(
            sender,
            async move { Input::Connected(ticket, attempt.await) },
        );
        self.phase = Phase::Connecting(wanted);
    }

    fn connected(
        &mut self,
        ticket: Ticket,
        answer: Result<Connection, FacadeError>,
        sender: &ComponentSender<Self>,
    ) {
        // The dialog closed, or the attempt was replaced: nobody asked for this.
        if !self.attempts.is_current(ticket) {
            return;
        }
        self.phase = Phase::Idle;
        match answer {
            Ok(Connection::Connected { unsynced }) => {
                self.forget_token();
                self.refresh();
                if let Some(unsynced) = unsynced {
                    self.offer_saved(unsynced, sender);
                }
            }
            Ok(Connection::OtherAccount(question)) => self.ask_other(question, sender),
            Err(error) => {
                // The text stays, for correction or for Try Again. Only a
                // refusal paints it.
                self.refused = matches!(error, FacadeError::InvalidToken);
                let (text, again) = words::connection(&error);
                self.services.toasts.show(if again {
                    Notice::with_try_again(text)
                } else {
                    Notice::plain(text)
                });
            }
        }
    }

    /// The alert of another account (DEC-053). The group keeps reading
    /// "Connecting…" behind it.
    fn ask_other(&mut self, question: Question, sender: &ComponentSender<Self>) {
        let ticket = self.questions.ask();
        let alert = adw::AlertDialog::new(
            Some(&gettext("Connect a Different Account?")),
            Some(&other_account_body(&question)),
        );
        alert.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("replace", &gettext("Remove and Connect")),
        ]);
        alert.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
        alert.set_default_response(Some("cancel"));
        alert.set_close_response("cancel");
        // Two responses side by side, as drawn, when the dialog has the room.
        alert.set_prefer_wide_layout(true);
        let input = sender.input_sender().clone();
        alert.connect_response(None, move |_, response| {
            let _ = input.send(match response {
                "replace" => Input::Replace(ticket),
                _ => Input::GiveUp(ticket),
            });
        });
        alert.present(Some(&self.page));
        focus_response(&alert, &gettext("Cancel"));
        self.phase = Phase::Asking(Asked {
            ticket,
            question,
            alert,
        });
    }

    /// "Remove and Connect".
    fn replace(&mut self, ticket: Ticket, sender: &ComponentSender<Self>) {
        let wanted = matches!(&self.phase, Phase::Asking(asked) if asked.ticket == ticket)
            && self.questions.is_current(ticket);
        if !wanted {
            return;
        }
        let Phase::Asking(asked) = std::mem::replace(&mut self.phase, Phase::Idle) else {
            return;
        };
        let ticket = self.attempts.ask();
        let attempt = self.services.core.replace_account(asked.question);
        let wanted = ask_while_wanted(
            sender,
            async move { Input::Connected(ticket, attempt.await) },
        );
        self.phase = Phase::Connecting(wanted);
    }

    fn disconnect(&mut self, sender: &ComponentSender<Self>) {
        if self.disconnecting || self.shape.disconnect != Some(true) {
            return;
        }
        // An attempt that was running is given up, as the mockup does.
        self.give_up();
        self.disconnecting = true;
        let task = self.services.core.disconnect();
        // Waited for to the end, also when the dialog closes meanwhile: the
        // toast with Undo must come, so that the window ends the disconnect.
        ask(sender, async move { Input::Disconnected(task.await) });
    }

    fn switched(&mut self, on: bool, sender: &ComponentSender<Self>) {
        let Account::Connected { sync, .. } = &self.status.account else {
            return;
        };
        // The switch also moves when the page shows a new state: that is not
        // the person.
        if self.shape.switch.is_none() || self.switching.is_some() || on == *sync {
            return;
        }
        self.switching = Some(on);
        let task = self.services.core.set_sync(on);
        ask(sender, async move { Input::SyncSet(task.await) });
    }

    /// The question of the articles that live only in Lectern (DEC-068).
    fn ask_saved(&mut self, unsynced: Unsynced, sender: &ComponentSender<Self>) {
        if let Some(old) = self.pending.take() {
            old.alert.force_close();
        }
        let ticket = self.questions.ask();
        let count = u32::try_from(unsynced.count()).unwrap_or(u32::MAX);
        let body = ngettext(
            "{} article that you saved is only in Lectern. Send it to Instapaper, or keep it only here?",
            "{} articles that you saved are only in Lectern. Send them to Instapaper, or keep them only here?",
            count,
        )
        .replace("{}", &unsynced.count().to_string());
        // The answer is for good, and the text says it.
        let body = format!(
            "{body} {}",
            gettext("Lectern does not ask about these articles again.")
        );
        let alert = adw::AlertDialog::new(
            Some(&gettext("Send Saved Articles to Instapaper?")),
            Some(&body),
        );
        alert.add_responses(&[
            ("keep", &gettext("Keep in Lectern")),
            ("send", &gettext("Send to Instapaper")),
        ]);
        alert.set_response_appearance("send", adw::ResponseAppearance::Suggested);
        // What stays on the machine is the answer that sends nothing: Enter
        // and the first focus are on it. It is for good, as the text says.
        alert.set_default_response(Some("keep"));
        // Closing it without an answer marks nothing.
        alert.set_close_response("close");
        let input = sender.input_sender().clone();
        alert.connect_response(None, move |_, response| {
            let _ = input.send(Input::SavedAnswer(
                ticket,
                match response {
                    "keep" => Saved::Keep,
                    "send" => Saved::Send,
                    _ => Saved::Closed,
                },
            ));
        });
        alert.present(Some(&self.page));
        focus_response(&alert, &gettext("Keep in Lectern"));
        self.pending = Some(Pending {
            ticket,
            unsynced,
            alert,
        });
    }

    fn saved_answered(&mut self, ticket: Ticket, saved: Saved, sender: &ComponentSender<Self>) {
        if !self.questions.is_current(ticket) {
            return;
        }
        let Some(pending) = self.pending.take() else {
            return;
        };
        if pending.ticket != ticket {
            self.pending = Some(pending);
            return;
        }
        let send = match saved {
            Saved::Closed => return,
            Saved::Keep => false,
            Saved::Send => true,
        };
        let task = self.services.core.answer_unsynced(pending.unsynced, send);
        ask(sender, async move { Input::SavedAnswered(task.await) });
    }

    fn open_instapaper(&self, sender: &ComponentSender<Self>) {
        let window = self.page.root().and_downcast::<gtk::Window>();
        let input = sender.input_sender().clone();
        gtk::UriLauncher::new(GET_TOKEN).launch(
            window.as_ref(),
            gtk::gio::Cancellable::NONE,
            move |result| {
                let _ = input.send(Input::Launched(result.is_ok()));
            },
        );
    }
}

/// What the alert of another account says: the two numbers are real counts,
/// with their plural forms, and what is only in Lectern stays.
fn other_account_body(question: &Question) -> String {
    let articles = question.articles();
    let changes = question.changes();
    let name = question.username();
    let number = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
    let lost = |one: &str, many: &str| {
        ngettext(one, many, number(changes)).replace("{}", &changes.to_string())
    };
    let first = match (articles, name) {
        (0, Some(name)) => gettext("No articles from {} are in Lectern.").replace("{}", name),
        (0, None) => gettext("No articles from the account that was connected are in Lectern."),
        (n, name) => {
            let text = ngettext(
                "The article from {name} will be removed from Lectern.",
                "The {n} articles from {name} will be removed from Lectern.",
                number(n),
            );
            let name =
                name.map_or_else(|| gettext("the account that was connected"), str::to_owned);
            text.replace("{n}", &n.to_string()).replace("{name}", &name)
        }
    };
    let second = match (articles, changes) {
        (0, 0) => String::new(),
        (0, _) => lost(
            "{} change that was not sent yet will be lost.",
            "{} changes that were not sent yet will be lost.",
        ),
        (1, 0) => gettext("It stays on Instapaper."),
        (1, _) => lost(
            "It stays on Instapaper, but {} change that was not sent yet will be lost.",
            "It stays on Instapaper, but {} changes that were not sent yet will be lost.",
        ),
        (_, 0) => gettext("They stay on Instapaper."),
        (_, _) => lost(
            "They stay on Instapaper, but {} change that was not sent yet will be lost.",
            "They stay on Instapaper, but {} changes that were not sent yet will be lost.",
        ),
    };
    let stays = gettext("What is only in Lectern stays, such as articles that were never sent.");
    if second.is_empty() {
        format!("{first}\n\n{stays}")
    } else {
        format!("{first} {second}\n\n{stays}")
    }
}

/// Puts the focus on the button of the response that `label` names. The
/// default response is only the Enter key's: the focus goes to the last
/// response that was added, which here is the destructive or the sending one.
fn focus_response(alert: &adw::AlertDialog, label: &str) {
    let button = descendants::<gtk::Button>(alert)
        .into_iter()
        .find(|button| button.label().is_some_and(|text| text == label));
    if let Some(button) = button {
        alert.set_focus(Some(&button));
    }
}

/// A shape for the first moment of `init`, replaced before anything is drawn.
fn placeholder_shape() -> Shape {
    Shape::of(&Facts {
        status: &Status::nothing(),
        now: Timestamp::UNIX_EPOCH,
        filled: false,
        busy: false,
        refused: false,
        disconnecting: false,
        switching: None,
    })
}

/// Every widget of type `W` under `widget`.
fn descendants<W: IsA<gtk::Widget>>(widget: &impl IsA<gtk::Widget>) -> Vec<W> {
    let mut found = Vec::new();
    let mut stack = vec![widget.clone().upcast::<gtk::Widget>()];
    while let Some(next) = stack.pop() {
        let mut child = next.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if let Some(typed) = widget.downcast_ref::<W>() {
                found.push(typed.clone());
            }
            stack.push(widget);
        }
    }
    found
}

#[cfg(test)]
mod tests;
