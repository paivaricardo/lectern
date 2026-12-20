// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A `Door` for the tests of the screens that need to say what the core
//! answers, or to see what a screen asked.
//!
//! It stands in front of a real core (see [`super::fixture::Fixture`]) and
//! forwards to it what the test does not script. **Every method of the door
//! has one place on the script, named after it, in [`On`]**, and the place
//! works the same way for all of them:
//!
//! ```ignore
//! script.on.save_url.answer(Saved::Added(id));      // the next ask gets this
//! script.on.save_url.fail(FacadeError::Offline);    // the one after fails
//! script.on.save_url.asked();                       // every ask, in order
//! let gate = script.on.connect.hold();              // asks wait until released
//! gate.waiting();                                   // how many wait
//! gate.answer(connection);                          // the oldest gets this
//! gate.dropped();                                   // asks dropped before an answer
//! ```
//!
//! What the screen asked is written down whatever the test scripts. A method
//! that is not scripted forwards to the core of the fixture, a real one; the
//! lists and the undo have an answer of their own (the `world` and `undoable`
//! of the [`Script`]).
//!
//! A held answer is what shows "Connecting..." or "Downloading..." on the
//! screen, and an `Attempt` that the screen dropped before its answer (the
//! dialog closed) shows in [`Gate::dropped`]: the screen did not wait for it.
//!
//! Every method is written out in the `impl Door`, and the compiler says which
//! one this file lacks when `Door` grows; a test (`scripted_tests`) asks each
//! one and checks that its place wrote it down, and the place is a field of
//! [`On`] that the test must name, so a new method is not forgotten there
//! either.

use std::collections::VecDeque;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use lectern_core::content::images::CachedImage;
use lectern_core::facade::account::{Connection, Disconnected, Question, Unsynced};
use lectern_core::facade::answer::{Saved, Search};
use lectern_core::facade::events::{Events, Hub};
use lectern_core::facade::input::{Address, Destination, Document, Fraction, Name, SaveTo};
use lectern_core::facade::list::Position;
use lectern_core::facade::row::{ArticleText, FolderEntry, MoveChoices, Page, Row, Sidebar};
use lectern_core::facade::state::{Network, Settings, Status};
use lectern_core::facade::task::{Attempt, Task};
use lectern_core::facade::testing::Release;
use lectern_core::facade::undo::{Step, UndoId, UndoKind, UndoList, Undone};
use lectern_core::facade::{AppCore, Door, FacadeError};
use lectern_core::library::items::Cursor;
use lectern_core::library::search::Scope;
use lectern_core::library::settings::SyncInterval;
use lectern_core::library::tags::TagCount;
use lectern_core::library::types::{Folder, FolderId, Item, ItemId, Tag, TagId, View};
use lectern_core::secrets::Secret;
use relm4::tokio::runtime::Handle;

type ListHook = Box<dyn Fn(View, Option<Cursor>, u32) -> Result<Page, FacadeError> + Send>;
type RowsHook = Box<dyn Fn(Vec<ItemId>) -> Result<Vec<Row>, FacadeError> + Send>;
type SearchHook = Box<dyn Fn(Scope, String) -> Result<Option<Search>, FacadeError> + Send>;

/// What the test scripts and what the door writes down.
///
/// The short forms that came first (`world`, the hooks of `list`, `rows` and
/// `search`, `status`, the entries of the undo list, and what was asked of
/// `undo`, `undo_last`, `sync_now`, `finish_disconnect` and `move_to`) are
/// kept as they are; [`On`] is the form that every method has.
pub struct Script {
    /// Every method of the door: what was asked of it, what it answers, and
    /// the answers held back.
    pub on: On,
    /// The articles that `list`, `rows` and `item` answer from, newest first,
    /// unless a hook says otherwise: a test changes a row here (archives it,
    /// removes it) to say what the core would answer next.
    pub world: Mutex<Vec<Row>>,
    /// The answer of `list`, when it is not the world's.
    pub list: Mutex<Option<ListHook>>,
    /// The answer of `rows`, when it is not the world's.
    pub rows: Mutex<Option<RowsHook>>,
    /// The answer of `search`, when it is not the core's.
    pub search: Mutex<Option<SearchHook>>,
    /// The status, when it is not the core's.
    pub status: Mutex<Option<Status>>,
    /// The entries of the undo list, in the order they were made.
    pub undoable: Mutex<Vec<(UndoId, UndoKind)>>,
    /// What `undo` and `undo_last` give back: the article it selects.
    pub undone_item: Mutex<Option<ItemId>>,
    /// What was asked: `undo(id)`.
    pub undone: Mutex<Vec<UndoId>>,
    /// What was asked: `undo_last()`, how many times.
    pub undo_last_calls: Mutex<usize>,
    /// What was asked: `sync_now()`, how many times.
    pub syncs: Mutex<usize>,
    /// What was asked: `finish_disconnect(id)`.
    pub finished: Mutex<Vec<UndoId>>,
    /// What was asked: `move_to(item, to)`.
    pub moved: Mutex<Vec<(ItemId, Destination)>>,
    /// When it is set, `move_to` fails with this error.
    pub moves_fail: Mutex<Option<FacadeError>>,
    /// The counter of the ids: one list for the whole door.
    ids: Mutex<UndoList>,
    /// When it is set, `subscribe` gives the events of this hub and not the
    /// core's: the reader's script says the events of both
    /// (`scripted_reader`).
    events: Mutex<Option<Arc<Hub>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

// --- What every method of the door has ----------------------------------------

/// How a method hands its answer back: a command is a [`Task`], a query an
/// [`Attempt`], and the door makes either one ready, or held.
pub trait Output<T>: Sized {
    /// The answer, known already.
    fn ready(answer: Result<T, FacadeError>) -> Self;
    /// An answer that waits for the test.
    fn held(runtime: &Handle) -> (Self, Release<T>);
}

impl<T: Send + 'static> Output<T> for Task<T> {
    fn ready(answer: Result<T, FacadeError>) -> Self {
        Task::ready(answer)
    }

    fn held(runtime: &Handle) -> (Self, Release<T>) {
        Task::held(runtime)
    }
}

impl<T: Send + 'static> Output<T> for Attempt<T> {
    fn ready(answer: Result<T, FacadeError>) -> Self {
        Attempt::ready(answer)
    }

    fn held(runtime: &Handle) -> (Self, Release<T>) {
        Attempt::held(runtime)
    }
}

/// What was asked of a method, in order, whatever else the test scripts.
pub struct Spy<A> {
    asked: Mutex<Vec<A>>,
}

impl<A> Default for Spy<A> {
    fn default() -> Self {
        Self {
            asked: Mutex::new(Vec::new()),
        }
    }
}

impl<A: Clone> Spy<A> {
    /// Every ask so far, the first first. An argument that is a single value
    /// is that value; two or more come as a tuple, in the order of the method.
    pub fn asked(&self) -> Vec<A> {
        lock(&self.asked).clone()
    }

    /// How many times it was asked.
    pub fn times(&self) -> usize {
        lock(&self.asked).len()
    }

    /// The last ask.
    pub fn last_asked(&self) -> Option<A> {
        lock(&self.asked).last().cloned()
    }

    fn note(&self, asked: A) {
        lock(&self.asked).push(asked);
    }
}

/// The answer that a test gives a method, for one ask or for every one.
type Rule<A, T> = Arc<dyn Fn(&A) -> Result<T, FacadeError> + Send + Sync>;

/// A command or a query of the door: what was asked, what it answers instead
/// of the core, and the asks that wait for the test.
///
/// The order of what it does with an ask: if the test holds it, it waits; if
/// an answer was queued (`answer`, `fail`), that one; if there is a rule
/// (`answer_with`), the rule; and if there is none, what the door does when
/// nobody scripted the method.
pub struct Slot<A, T> {
    runtime: Handle,
    spy: Spy<A>,
    state: Mutex<SlotState<A, T>>,
}

struct SlotState<A, T> {
    replies: VecDeque<Result<T, FacadeError>>,
    rule: Option<Rule<A, T>>,
    gate: Option<Gate<T>>,
}

enum Plan<A, T> {
    Hold(Gate<T>),
    Reply(Result<T, FacadeError>),
    Rule(Rule<A, T>),
    Otherwise,
}

impl<A, T> Deref for Slot<A, T> {
    type Target = Spy<A>;

    fn deref(&self) -> &Spy<A> {
        &self.spy
    }
}

impl<A: Clone, T: Send + 'static> Slot<A, T> {
    pub(super) fn new(runtime: &Handle) -> Self {
        Self {
            runtime: runtime.clone(),
            spy: Spy::default(),
            state: Mutex::new(SlotState {
                replies: VecDeque::new(),
                rule: None,
                gate: None,
            }),
        }
    }

    /// The next ask that is not held gets this answer.
    pub fn answer(&self, value: T) {
        lock(&self.state).replies.push_back(Ok(value));
    }

    /// The next ask that is not held fails with `error`.
    pub fn fail(&self, error: FacadeError) {
        lock(&self.state).replies.push_back(Err(error));
    }

    /// Every ask that is not held, and has no answer queued, is answered by
    /// `rule`, until [`Slot::unscript`].
    pub fn answer_with(&self, rule: impl Fn(&A) -> Result<T, FacadeError> + Send + Sync + 'static) {
        lock(&self.state).rule = Some(Arc::new(rule));
    }

    /// From now on every ask waits, until the gate is opened: the screen shows
    /// what it shows while it waits, and the test says when the answer comes.
    pub fn hold(&self) -> Gate<T> {
        let gate = Gate::new();
        lock(&self.state).gate = Some(gate.clone());
        gate
    }

    /// Forgets the answers queued, the rule and the gate (the asks that wait
    /// stay where they are): what was asked is kept.
    pub fn unscript(&self) {
        let mut state = lock(&self.state);
        state.replies.clear();
        state.rule = None;
        state.gate = None;
    }

    /// What the door does with an ask: the one place where a method of the
    /// door goes through. `otherwise` is what it does when the test said
    /// nothing.
    pub fn reply<O: Output<T>>(&self, asked: A, otherwise: impl FnOnce() -> O) -> O {
        let plan = {
            let mut state = lock(&self.state);
            self.spy.note(asked.clone());
            if let Some(gate) = state.gate.as_ref().filter(|gate| gate.is_holding()) {
                Plan::Hold(gate.clone())
            } else if let Some(reply) = state.replies.pop_front() {
                Plan::Reply(reply)
            } else if let Some(rule) = state.rule.clone() {
                Plan::Rule(rule)
            } else {
                Plan::Otherwise
            }
        };
        match plan {
            Plan::Hold(gate) => {
                let (output, release) = O::held(&self.runtime);
                gate.keep(release);
                output
            }
            Plan::Reply(reply) => O::ready(reply),
            Plan::Rule(rule) => O::ready(rule(&asked)),
            Plan::Otherwise => otherwise(),
        }
    }
}

/// A method that answers at once with the value itself, and not with a task:
/// `status`, `last_undo` and `can_undo`. It cannot fail and it cannot wait,
/// so it has the answers and the rule, and what was asked.
pub struct Now<A, T> {
    spy: Spy<A>,
    state: Mutex<NowState<A, T>>,
}

type NowRule<A, T> = Arc<dyn Fn(&A) -> T + Send + Sync>;

struct NowState<A, T> {
    replies: VecDeque<T>,
    rule: Option<NowRule<A, T>>,
}

impl<A, T> Deref for Now<A, T> {
    type Target = Spy<A>;

    fn deref(&self) -> &Spy<A> {
        &self.spy
    }
}

impl<A: Clone, T> Now<A, T> {
    fn new() -> Self {
        Self {
            spy: Spy::default(),
            state: Mutex::new(NowState {
                replies: VecDeque::new(),
                rule: None,
            }),
        }
    }

    /// The next ask gets this answer.
    pub fn answer(&self, value: T) {
        lock(&self.state).replies.push_back(value);
    }

    /// Every ask with no answer queued is answered by `rule`, until
    /// [`Now::unscript`].
    pub fn answer_with(&self, rule: impl Fn(&A) -> T + Send + Sync + 'static) {
        lock(&self.state).rule = Some(Arc::new(rule));
    }

    /// Forgets the answers queued and the rule: what was asked is kept.
    pub fn unscript(&self) {
        let mut state = lock(&self.state);
        state.replies.clear();
        state.rule = None;
    }

    fn reply(&self, asked: A, otherwise: impl FnOnce() -> T) -> T {
        let (reply, rule) = {
            let mut state = lock(&self.state);
            self.spy.note(asked.clone());
            (state.replies.pop_front(), state.rule.clone())
        };
        match (reply, rule) {
            (Some(reply), _) => reply,
            (None, Some(rule)) => rule(&asked),
            (None, None) => otherwise(),
        }
    }
}

/// The asks of a method that the test holds back, until it answers them.
pub struct Gate<T> {
    shared: Arc<GateShared<T>>,
}

struct GateShared<T> {
    open: AtomicBool,
    waiting: Mutex<VecDeque<Release<T>>>,
    arrived: AtomicUsize,
    /// How many were dropped before they were answered, and are not in the
    /// queue any more.
    lost: AtomicUsize,
}

impl<T> Clone for Gate<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<T> Gate<T> {
    fn new() -> Self {
        Self {
            shared: Arc::new(GateShared {
                open: AtomicBool::new(false),
                waiting: Mutex::new(VecDeque::new()),
                arrived: AtomicUsize::new(0),
                lost: AtomicUsize::new(0),
            }),
        }
    }

    fn is_holding(&self) -> bool {
        !self.shared.open.load(Ordering::SeqCst)
    }

    fn keep(&self, release: Release<T>) {
        self.shared.arrived.fetch_add(1, Ordering::SeqCst);
        lock(&self.shared.waiting).push_back(release);
    }

    /// How many asks came to the gate, whatever became of them.
    pub fn arrived(&self) -> usize {
        self.shared.arrived.load(Ordering::SeqCst)
    }

    /// How many asks wait for an answer, and are still wanted.
    pub fn waiting(&self) -> usize {
        lock(&self.shared.waiting)
            .iter()
            .filter(|release| !release.is_dropped())
            .count()
    }

    /// How many asks were dropped by the screen before they were answered: it
    /// stopped waiting. An `Attempt` that is dropped stops a moment after, so
    /// a test waits for this to say what it expects, and a `Task` is never
    /// counted, since it runs on.
    pub fn dropped(&self) -> usize {
        let waiting = lock(&self.shared.waiting)
            .iter()
            .filter(|release| release.is_dropped())
            .count();
        self.shared.lost.load(Ordering::SeqCst) + waiting
    }

    /// Answers the oldest ask that has not been answered. It says whether the
    /// answer found somebody: `false` when no ask came, and for an ask that
    /// its screen had dropped.
    pub fn answer(&self, value: T) -> bool {
        self.release(Ok(value))
    }

    /// The same, with a failure.
    pub fn fail(&self, error: FacadeError) -> bool {
        self.release(Err(error))
    }

    fn release(&self, answer: Result<T, FacadeError>) -> bool {
        let Some(release) = lock(&self.shared.waiting).pop_front() else {
            return false;
        };
        let received = release.answer(answer);
        if !received {
            self.shared.lost.fetch_add(1, Ordering::SeqCst);
        }
        received
    }

    /// From now on the asks do not wait: they go the way they would without
    /// the gate. The asks that wait, wait still.
    pub fn open(&self) {
        self.shared.open.store(true, Ordering::SeqCst);
    }
}

/// What `replace_account` was asked: the question has no copy, so what it said
/// is written down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionAsked {
    pub username: Option<String>,
    pub articles: u64,
    pub changes: u64,
}

impl QuestionAsked {
    fn of(question: &Question) -> Self {
        Self {
            username: question.username().map(str::to_owned),
            articles: question.articles(),
            changes: question.changes(),
        }
    }
}

/// Every method of the door, named after it. See the [module](self).
pub struct On {
    pub close: Slot<(), ()>,
    pub set_network: Spy<Network>,
    pub subscribe: Spy<()>,
    pub status: Now<(), Status>,
    pub last_undo: Now<(), Option<UndoKind>>,
    pub can_undo: Now<UndoId, bool>,
    pub sidebar: Slot<(usize, Option<TagId>), Sidebar>,
    pub folders: Slot<(), Vec<Folder>>,
    pub folder_entries: Slot<(), Vec<FolderEntry>>,
    pub tags: Slot<(String, usize), Vec<TagCount>>,
    pub move_choices: Slot<ItemId, MoveChoices>,
    pub item_for_address: Slot<Address, Option<Item>>,
    pub settings: Slot<(), Settings>,
    pub list: Slot<(View, Option<Cursor>, u32), Page>,
    pub rows: Slot<Vec<ItemId>, Vec<Row>>,
    pub item: Slot<ItemId, Row>,
    pub search: Slot<(Scope, String), Option<Search>>,
    pub search_page: Slot<(Search, usize, usize), Vec<Row>>,
    pub text: Slot<ItemId, ArticleText>,
    pub image: Slot<String, Option<CachedImage>>,
    pub download_again: Slot<ItemId, ()>,
    pub save_url: Slot<(Address, SaveTo), Saved>,
    pub upload: Slot<Document, Saved>,
    pub move_to: Slot<(ItemId, Destination), Option<UndoId>>,
    pub set_liked: Slot<(ItemId, bool), Option<UndoId>>,
    pub add_tag: Slot<(ItemId, Name), Option<UndoId>>,
    pub remove_tag: Slot<(ItemId, TagId), Option<UndoId>>,
    pub delete: Slot<ItemId, UndoId>,
    pub record_progress: Slot<(ItemId, Fraction, Fraction), ()>,
    pub create_folder: Slot<Name, Folder>,
    pub rename_folder: Slot<(FolderId, Name), UndoId>,
    pub delete_folder: Slot<FolderId, UndoId>,
    pub reorder_folders: Slot<Vec<FolderId>, UndoId>,
    pub create_tag: Slot<Name, Tag>,
    pub rename_tag: Slot<(TagId, Name), Option<UndoId>>,
    pub undo: Slot<UndoId, Undone>,
    pub undo_last: Slot<(), Option<Undone>>,
    pub connect: Slot<Secret, Connection>,
    pub replace_account: Slot<QuestionAsked, Connection>,
    pub disconnect: Slot<(), Disconnected>,
    pub finish_disconnect: Slot<UndoId, ()>,
    pub set_sync: Slot<bool, Option<Unsynced>>,
    pub answer_unsynced: Slot<(Unsynced, bool), ()>,
    pub set_sync_interval: Slot<SyncInterval, ()>,
    pub sync_now: Slot<(), ()>,
}

impl On {
    fn new(runtime: &Handle) -> Self {
        Self {
            close: Slot::new(runtime),
            set_network: Spy::default(),
            subscribe: Spy::default(),
            status: Now::new(),
            last_undo: Now::new(),
            can_undo: Now::new(),
            sidebar: Slot::new(runtime),
            folders: Slot::new(runtime),
            folder_entries: Slot::new(runtime),
            tags: Slot::new(runtime),
            move_choices: Slot::new(runtime),
            item_for_address: Slot::new(runtime),
            settings: Slot::new(runtime),
            list: Slot::new(runtime),
            rows: Slot::new(runtime),
            item: Slot::new(runtime),
            search: Slot::new(runtime),
            search_page: Slot::new(runtime),
            text: Slot::new(runtime),
            image: Slot::new(runtime),
            download_again: Slot::new(runtime),
            save_url: Slot::new(runtime),
            upload: Slot::new(runtime),
            move_to: Slot::new(runtime),
            set_liked: Slot::new(runtime),
            add_tag: Slot::new(runtime),
            remove_tag: Slot::new(runtime),
            delete: Slot::new(runtime),
            record_progress: Slot::new(runtime),
            create_folder: Slot::new(runtime),
            rename_folder: Slot::new(runtime),
            delete_folder: Slot::new(runtime),
            reorder_folders: Slot::new(runtime),
            create_tag: Slot::new(runtime),
            rename_tag: Slot::new(runtime),
            undo: Slot::new(runtime),
            undo_last: Slot::new(runtime),
            connect: Slot::new(runtime),
            replace_account: Slot::new(runtime),
            disconnect: Slot::new(runtime),
            finish_disconnect: Slot::new(runtime),
            set_sync: Slot::new(runtime),
            answer_unsynced: Slot::new(runtime),
            set_sync_interval: Slot::new(runtime),
            sync_now: Slot::new(runtime),
        }
    }
}

/// A page of `view` from `world`, as the core would give it: newest first,
/// after the cursor, at most `limit` rows, and where the next begins.
fn serve(world: &[Row], view: View, after: Option<Cursor>, limit: u32) -> Page {
    let after = after.map(Position::from);
    let mut rest: Vec<&Row> = world
        .iter()
        .filter(|row| row.belongs_to(view))
        .filter(|row| after.is_none_or(|after| row.position() > after))
        .collect();
    rest.sort_by_key(|row| row.position());
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = rest.len() > limit;
    let rows: Vec<Row> = rest.into_iter().take(limit).cloned().collect();
    let next = rows
        .last()
        .filter(|_| more)
        .map(|row| row.position().cursor());
    Page { rows, next }
}

impl Script {
    fn new(runtime: &Handle) -> Self {
        Self {
            on: On::new(runtime),
            world: Mutex::default(),
            list: Mutex::default(),
            rows: Mutex::default(),
            search: Mutex::default(),
            status: Mutex::default(),
            undoable: Mutex::default(),
            undone_item: Mutex::default(),
            undone: Mutex::default(),
            undo_last_calls: Mutex::default(),
            syncs: Mutex::default(),
            finished: Mutex::default(),
            moved: Mutex::default(),
            moves_fail: Mutex::default(),
            ids: Mutex::default(),
            events: Mutex::default(),
        }
    }

    /// From now on `subscribe` gives the events of `hub`.
    pub(super) fn say_events_through(&self, hub: Arc<Hub>) {
        *lock(&self.events) = Some(hub);
    }

    /// A new entry of the undo list, which `can_undo` says is there: the id
    /// that the toast of a command would carry.
    pub fn entry(&self, kind: UndoKind) -> UndoId {
        let id = lock(&self.ids).push(kind, Step::Disconnect).id;
        lock(&self.undoable).push((id, kind));
        id
    }

    /// The entry leaves the list, as when it was undone, or the list was full.
    pub fn forget(&self, id: UndoId) {
        lock(&self.undoable).retain(|(entry, _)| *entry != id);
    }
}

/// The door.
pub struct ScriptedDoor {
    inner: AppCore,
    pub script: Arc<Script>,
}

impl ScriptedDoor {
    /// The door in front of `inner`, and the core that a screen holds, which is
    /// this door. `runtime` is where an answer that is held back waits: the
    /// fixture's.
    pub fn in_front_of(inner: AppCore, runtime: &Handle) -> (AppCore, Arc<Script>) {
        let script = Arc::new(Script::new(runtime));
        let door = Self {
            inner,
            script: Arc::clone(&script),
        };
        // The reader's door is the real one: the pages of the articles come from
        // the library that the script stands in front of.
        let reader: Arc<dyn lectern_core::facade::ReaderDoor> = Arc::new(door.inner.clone());
        (AppCore::from_doors(Arc::new(door), reader), script)
    }

    /// The same, with the door as the object that `AppCore::from_doors` takes.
    pub(super) fn shared_in_front_of(
        inner: AppCore,
        runtime: &Handle,
    ) -> (Arc<dyn Door>, Arc<Script>) {
        let script = Arc::new(Script::new(runtime));
        let door = Self {
            inner,
            script: Arc::clone(&script),
        };
        (Arc::new(door), script)
    }

    fn undone(&self, id: UndoId, kind: UndoKind) -> Undone {
        Undone {
            id,
            kind,
            outcome: lectern_core::facade::undo::UndoOutcome::Reverted,
            item: *lock(&self.script.undone_item),
            place: None,
        }
    }
}

fn not_found<T>() -> Result<T, FacadeError> {
    Err(FacadeError::Library(
        lectern_core::library::LibraryError::NotFound,
    ))
}

impl Door for ScriptedDoor {
    fn close(&self) -> Task<()> {
        self.script.on.close.reply((), || self.inner.close())
    }

    fn set_network(&self, network: Network) {
        self.script.on.set_network.note(network);
        self.inner.set_network(network);
    }

    fn subscribe(&self) -> Events {
        self.script.on.subscribe.note(());
        match lock(&self.script.events).as_ref() {
            Some(hub) => hub.subscribe(),
            None => self.inner.subscribe(),
        }
    }

    fn status(&self) -> Status {
        self.script.on.status.reply((), || {
            lock(&self.script.status)
                .clone()
                .unwrap_or_else(|| self.inner.status())
        })
    }

    fn last_undo(&self) -> Option<UndoKind> {
        self.script.on.last_undo.reply((), || {
            lock(&self.script.undoable).last().map(|(_, kind)| *kind)
        })
    }

    fn can_undo(&self, id: UndoId) -> bool {
        self.script.on.can_undo.reply(id, || {
            lock(&self.script.undoable)
                .iter()
                .any(|(entry, _)| *entry == id)
        })
    }

    fn sidebar(&self, top_tags: usize, open_tag: Option<TagId>) -> Attempt<Sidebar> {
        self.script.on.sidebar.reply((top_tags, open_tag), || {
            self.inner.sidebar(top_tags, open_tag)
        })
    }

    fn folders(&self) -> Attempt<Vec<Folder>> {
        self.script.on.folders.reply((), || self.inner.folders())
    }

    fn folder_entries(&self) -> Attempt<Vec<FolderEntry>> {
        self.script
            .on
            .folder_entries
            .reply((), || self.inner.folder_entries())
    }

    fn tags(&self, prefix: String, limit: usize) -> Attempt<Vec<TagCount>> {
        self.script
            .on
            .tags
            .reply((prefix.clone(), limit), || self.inner.tags(prefix, limit))
    }

    fn move_choices(&self, item: ItemId) -> Attempt<MoveChoices> {
        self.script
            .on
            .move_choices
            .reply(item, || self.inner.move_choices(item))
    }

    fn item_for_address(&self, address: &Address) -> Attempt<Option<Item>> {
        self.script
            .on
            .item_for_address
            .reply(address.clone(), || self.inner.item_for_address(address))
    }

    fn settings(&self) -> Attempt<Settings> {
        self.script.on.settings.reply((), || self.inner.settings())
    }

    fn list(&self, view: View, after: Option<Cursor>, limit: u32) -> Attempt<Page> {
        self.script
            .on
            .list
            .reply((view, after, limit), || match &*lock(&self.script.list) {
                Some(hook) => Attempt::ready(hook(view, after, limit)),
                None => Attempt::ready(Ok(serve(&lock(&self.script.world), view, after, limit))),
            })
    }

    fn rows(&self, items: Vec<ItemId>) -> Attempt<Vec<Row>> {
        self.script
            .on
            .rows
            .reply(items.clone(), || match &*lock(&self.script.rows) {
                Some(hook) => Attempt::ready(hook(items)),
                None => Attempt::ready(Ok(lock(&self.script.world)
                    .iter()
                    .filter(|row| items.contains(&row.item.id))
                    .cloned()
                    .collect())),
            })
    }

    fn item(&self, item: ItemId) -> Attempt<Row> {
        self.script.on.item.reply(item, || {
            let found = lock(&self.script.world)
                .iter()
                .find(|row| row.item.id == item)
                .cloned();
            Attempt::ready(found.map_or_else(not_found, Ok))
        })
    }

    fn search(&self, scope: Scope, typed: String) -> Attempt<Option<Search>> {
        self.script.on.search.reply((scope, typed.clone()), || {
            match &*lock(&self.script.search) {
                Some(hook) => Attempt::ready(hook(scope, typed)),
                None => self.inner.search(scope, typed),
            }
        })
    }

    fn search_page(&self, search: Search, start: usize, limit: usize) -> Attempt<Vec<Row>> {
        self.script
            .on
            .search_page
            .reply((search.clone(), start, limit), || {
                self.inner.search_page(search, start, limit)
            })
    }

    fn text(&self, item: ItemId) -> Attempt<ArticleText> {
        self.script.on.text.reply(item, || self.inner.text(item))
    }

    fn image(&self, address: String) -> Attempt<Option<CachedImage>> {
        self.script
            .on
            .image
            .reply(address.clone(), || self.inner.image(address))
    }

    fn download_again(&self, item: ItemId) -> Task<()> {
        self.script
            .on
            .download_again
            .reply(item, || self.inner.download_again(item))
    }

    fn save_url(&self, address: Address, to: SaveTo) -> Task<Saved> {
        self.script
            .on
            .save_url
            .reply((address.clone(), to), || self.inner.save_url(address, to))
    }

    fn upload(&self, document: Document) -> Task<Saved> {
        self.script
            .on
            .upload
            .reply(document.clone(), || self.inner.upload(document))
    }

    fn move_to(&self, item: ItemId, to: Destination) -> Task<Option<UndoId>> {
        lock(&self.script.moved).push((item, to));
        self.script.on.move_to.reply((item, to), || {
            if let Some(error) = lock(&self.script.moves_fail).clone() {
                return Task::ready(Err(error));
            }
            Task::ready(Ok(Some(self.script.entry(UndoKind::Move(to)))))
        })
    }

    fn set_liked(&self, item: ItemId, liked: bool) -> Task<Option<UndoId>> {
        self.script
            .on
            .set_liked
            .reply((item, liked), || self.inner.set_liked(item, liked))
    }

    fn add_tag(&self, item: ItemId, name: Name) -> Task<Option<UndoId>> {
        self.script
            .on
            .add_tag
            .reply((item, name.clone()), || self.inner.add_tag(item, name))
    }

    fn remove_tag(&self, item: ItemId, tag: TagId) -> Task<Option<UndoId>> {
        self.script
            .on
            .remove_tag
            .reply((item, tag), || self.inner.remove_tag(item, tag))
    }

    fn delete(&self, item: ItemId) -> Task<UndoId> {
        self.script
            .on
            .delete
            .reply(item, || self.inner.delete(item))
    }

    fn record_progress(&self, item: ItemId, place: Fraction, seen: Fraction) -> Task<()> {
        self.script
            .on
            .record_progress
            .reply((item, place, seen), || {
                self.inner.record_progress(item, place, seen)
            })
    }

    fn create_folder(&self, name: Name) -> Task<Folder> {
        self.script
            .on
            .create_folder
            .reply(name.clone(), || self.inner.create_folder(name))
    }

    fn rename_folder(&self, folder: FolderId, name: Name) -> Task<UndoId> {
        self.script
            .on
            .rename_folder
            .reply((folder, name.clone()), || {
                self.inner.rename_folder(folder, name)
            })
    }

    fn delete_folder(&self, folder: FolderId) -> Task<UndoId> {
        self.script
            .on
            .delete_folder
            .reply(folder, || self.inner.delete_folder(folder))
    }

    fn reorder_folders(&self, order: Vec<FolderId>) -> Task<UndoId> {
        self.script
            .on
            .reorder_folders
            .reply(order.clone(), || self.inner.reorder_folders(order))
    }

    fn create_tag(&self, name: Name) -> Task<Tag> {
        self.script
            .on
            .create_tag
            .reply(name.clone(), || self.inner.create_tag(name))
    }

    fn rename_tag(&self, tag: TagId, name: Name) -> Task<Option<UndoId>> {
        self.script
            .on
            .rename_tag
            .reply((tag, name.clone()), || self.inner.rename_tag(tag, name))
    }

    fn undo(&self, id: UndoId) -> Task<Undone> {
        lock(&self.script.undone).push(id);
        self.script.on.undo.reply(id, || {
            let kind = lock(&self.script.undoable)
                .iter()
                .find(|(entry, _)| *entry == id)
                .map(|(_, kind)| *kind);
            self.script.forget(id);
            Task::ready(match kind {
                Some(kind) => Ok(self.undone(id, kind)),
                None => not_found(),
            })
        })
    }

    fn undo_last(&self) -> Task<Option<Undone>> {
        *lock(&self.script.undo_last_calls) += 1;
        self.script.on.undo_last.reply((), || {
            let last = lock(&self.script.undoable).last().copied();
            match last {
                Some((id, kind)) => {
                    self.script.forget(id);
                    Task::ready(Ok(Some(self.undone(id, kind))))
                }
                None => Task::ready(Ok(None)),
            }
        })
    }

    fn connect(&self, token: Secret) -> Attempt<Connection> {
        self.script
            .on
            .connect
            .reply(token.clone(), || self.inner.connect(token))
    }

    fn replace_account(&self, question: Question) -> Attempt<Connection> {
        self.script
            .on
            .replace_account
            .reply(QuestionAsked::of(&question), || {
                self.inner.replace_account(question)
            })
    }

    fn disconnect(&self) -> Task<Disconnected> {
        self.script
            .on
            .disconnect
            .reply((), || self.inner.disconnect())
    }

    fn finish_disconnect(&self, undo: UndoId) -> Task<()> {
        lock(&self.script.finished).push(undo);
        self.script
            .on
            .finish_disconnect
            .reply(undo, || Task::ready(Ok(())))
    }

    fn set_sync(&self, on: bool) -> Task<Option<Unsynced>> {
        self.script
            .on
            .set_sync
            .reply(on, || self.inner.set_sync(on))
    }

    fn answer_unsynced(&self, unsynced: Unsynced, send: bool) -> Task<()> {
        self.script
            .on
            .answer_unsynced
            .reply((unsynced.clone(), send), || {
                self.inner.answer_unsynced(unsynced, send)
            })
    }

    fn set_sync_interval(&self, interval: SyncInterval) -> Task<()> {
        self.script
            .on
            .set_sync_interval
            .reply(interval, || self.inner.set_sync_interval(interval))
    }

    fn sync_now(&self) -> Task<()> {
        *lock(&self.script.syncs) += 1;
        self.script.on.sync_now.reply((), || Task::ready(Ok(())))
    }
}
