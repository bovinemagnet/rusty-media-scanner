//! The batch on the Scan screen: barcodes scanned one after another, to be gone through afterwards. A
//! scan is stored as soon as it is read, and what the library and a service say of it is filled in when
//! that comes. The rules are in `scanner_domain::batch`, the rows in `scanner_storage::batches`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Weak};

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Selectable as _, Sizable as _, button::Button, h_flex,
    label::Label, table::TableState, v_flex,
};
use gpui_kit::{
    Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement, Render, Role, StatefulInteractiveElement as _, Styled, Subscription, Task,
    Window, div, prelude::FluentBuilder as _,
};
use jiff::Timestamp;
use scanner_domain::{
    barcode,
    batch::{Item, Queue, Status},
    lookup::{self, Answer, Candidate, Source, Trouble},
};
use scanner_integrations::Services;
use scanner_storage::{Database, batches};

use crate::collection_table::CollectionRows;
use crate::scan::{Asking, candidate_line, found_line, line, log_answer, went_wrong};

/// How many of the newest items are drawn, and how many more each time. Every one takes time in each
/// frame: 500 take about 17 ms, and 50 about 2.
const AT_ONCE: usize = 50;

/// The batch isn't being written any more: it is stored, or it couldn't be.
pub struct Settled {
    pub failed: bool,
}

/// What is known of asking about an item. None of it is stored.
#[derive(Clone)]
enum Lookup {
    Waiting,
    Asking(Source),
    /// The service doesn't know the barcode.
    Unknown(Source),
    /// The release that was chosen has gone.
    Gone(Source),
    Failed(Source, Trouble),
}

/// What to ask about an item.
enum Wanted {
    Barcode,
    /// One of several releases, by the service's ID for it.
    Release(String),
}

/// An item as it is shown, worked out when the batch changes.
struct Shown {
    id: String,
    barcode: String,
    status: Status,
    /// What was found, in one line.
    found: Option<String>,
    is_twice: bool,
    offered: Option<(String, Vec<Candidate>)>,
}

pub struct Batch {
    table: Entity<TableState<CollectionRows>>,
    /// The field that waits for the next scan. It has the focus back after every button here, because a
    /// scan ends with Enter, and that would press the button again.
    field: FocusHandle,
    pub services: Arc<Services>,
    is_online: bool,
    /// Whether scans go here.
    pub is_on: bool,
    /// The library that the batch is of.
    library: Option<Weak<Database>>,
    /// `None` until the stored batch was read. Nothing is written before that.
    queue: Option<Queue>,
    /// What was scanned before that.
    early: Vec<String>,
    shown: Rc<Vec<Shown>>,
    reading: Option<Task<()>>,
    /// Under way, and whether the batch has changed since it began.
    storing: Option<Task<()>>,
    is_changed: bool,
    failure: Option<String>,
    /// Looking in the library for the items with these IDs.
    looking: HashMap<String, Task<()>>,
    lookups: HashMap<String, Lookup>,
    /// The duplicates that the user wants all the same.
    kept: HashSet<String>,
    /// What is asked next: one at a time, because a service wants time between two requests.
    turns: VecDeque<(String, Wanted)>,
    asking: Option<(String, Asking)>,
    /// The item whose matches are shown.
    choosing: Option<String>,
    /// How many items are drawn at most.
    at_most: usize,
    _reads: Subscription,
}

impl EventEmitter<Settled> for Batch {}

impl Batch {
    pub fn new(
        table: Entity<TableState<CollectionRows>>,
        field: FocusHandle,
        services: Arc<Services>,
        cx: &mut Context<Self>,
    ) -> Self {
        let reads = cx.observe(&table, |batch, _, cx| batch.follow_library(cx));
        Self {
            table,
            field,
            services,
            is_online: false,
            is_on: false,
            library: None,
            queue: None,
            early: Vec::new(),
            shown: Default::default(),
            reading: None,
            storing: None,
            is_changed: false,
            failure: None,
            looking: HashMap::new(),
            lookups: HashMap::new(),
            kept: HashSet::new(),
            turns: VecDeque::new(),
            asking: None,
            choosing: None,
            at_most: AT_ONCE,
            _reads: reads,
        }
    }

    /// Reads the batch of a library that has just been opened, in place of the last one's.
    fn follow_library(&mut self, cx: &mut Context<Self>) {
        let library = self.table.read(cx).delegate().library();
        let is_same = match (&library, &self.library) {
            (Some(now), Some(before)) => now.ptr_eq(before),
            (None, None) => true,
            _ => false,
        };
        if is_same {
            return;
        }
        self.library = library;
        self.is_on = false;
        self.queue = None;
        self.early.clear();
        self.is_changed = false;
        self.failure = None;
        (self.reading, self.storing) = (None, None);
        self.choosing = None;
        self.at_most = AT_ONCE;
        self.looking.clear();
        self.lookups.clear();
        self.kept.clear();
        self.stop_asking();
        self.show();
        cx.notify();
        let Some(reading) = self.table.read(cx).delegate().batch(cx) else {
            return;
        };
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |batch, cx| {
                batch.reading = None;
                match read {
                    Ok(items) => {
                        // Work that was left is shown.
                        batch.is_on |= !items.is_empty();
                        batch.queue = Some(Queue::new(items));
                        batch.show();
                        for barcode in std::mem::take(&mut batch.early) {
                            batch.scan(&barcode, cx);
                        }
                    }
                    Err(message) => batch.failure = Some(message),
                }
                cx.notify();
            });
        }));
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_storing(&self) -> bool {
        self.storing.is_some()
    }

    /// Whether the batch has this barcode, to be saved yet.
    pub fn has(&self, barcode: &str) -> bool {
        self.queue.as_ref().is_some_and(|queue| queue.has(barcode))
    }

    /// Turning it off drops what wasn't asked yet; turning it on asks nothing by itself.
    pub fn set_online(&mut self, on: bool) {
        self.is_online = on;
        if !on {
            self.stop_asking();
        }
    }

    fn stop_asking(&mut self) {
        self.asking = None;
        self.turns.clear();
        self.lookups
            .retain(|_, lookup| !matches!(lookup, Lookup::Waiting | Lookup::Asking(_)));
    }

    /// Adds a barcode, and stores it before anything is known of it. Returns false if it can't, because
    /// the stored batch couldn't be read.
    pub fn scan(&mut self, barcode: &str, cx: &mut Context<Self>) -> bool {
        let Some(queue) = &mut self.queue else {
            let is_reading = self.reading.is_some();
            self.early.extend(is_reading.then(|| barcode.into()));
            return is_reading;
        };
        let is_there = queue.has(barcode);
        let item = batches::scanned(barcode, is_there, Timestamp::now().as_millisecond());
        let (id, barcode) = (item.id.clone(), item.barcode.clone());
        queue.add(item);
        self.changed(cx);
        if !is_there {
            self.look_for(id, barcode, cx);
        }
        true
    }

    /// Looks for a new item in the library, and asks a service about it if it isn't there.
    fn look_for(&mut self, id: String, barcode: String, cx: &mut Context<Self>) {
        let table = self.table.read(cx).delegate();
        let Some(search) = table.with_barcode(barcode, cx) else {
            return;
        };
        let looked_for = id.clone();
        let task = cx.spawn(async move |this, cx| {
            let found = search.await;
            let _ = this.update(cx, |batch, cx| {
                batch.looking.remove(&id);
                match found {
                    Ok(found) if found.is_empty() => batch.ask([id], cx),
                    Ok(_) => {
                        if let Some(item) = batch.item(&id).cloned() {
                            batch.answer(
                                Item {
                                    status: Status::Duplicate,
                                    ..item
                                },
                                cx,
                            );
                        }
                    }
                    Err(message) => batch.failure = Some(message),
                }
                cx.notify();
            });
        });
        self.looking.insert(looked_for, task);
    }

    fn item(&self, id: &str) -> Option<&Item> {
        let mut items = self.queue.iter().flat_map(Queue::items);
        items.find(|item| item.id == id)
    }

    /// Who can be asked about an item that has no details.
    fn source(item: &Item) -> Option<Source> {
        let source = Source::for_barcode(barcode::detect(&item.barcode));
        source.filter(|_| item.status == Status::NotFound)
    }

    /// Asks about the items that nobody was asked about yet, or in vain. The library is looked in first, as
    /// for a new scan: they may have been saved since, or it couldn't be read. The user has seen that it
    /// has the ones that were kept.
    fn look_up(&mut self, cx: &mut Context<Self>) {
        for id in self.unasked() {
            let Some(barcode) = self.item(&id).map(|item| item.barcode.clone()) else {
                continue;
            };
            if self.kept.contains(&id) {
                self.ask([id], cx);
            } else {
                self.look_for(id, barcode, cx);
            }
        }
    }

    /// Asks about these items, each in its turn, if looking up is on.
    fn ask(&mut self, ids: impl IntoIterator<Item = String>, cx: &mut Context<Self>) {
        for id in ids {
            let source = self.item(&id).and_then(Self::source);
            if source.is_some() {
                self.lookups.insert(id.clone(), Lookup::Waiting);
                self.turns.push_back((id, Wanted::Barcode));
            }
        }
        self.ask_next(cx);
    }

    fn ask_next(&mut self, cx: &mut Context<Self>) {
        while self.asking.is_none()
            && let Some((id, wanted)) = self.turns.pop_front()
        {
            // What was undone or removed isn't asked about.
            let item = self.item(&id).cloned();
            let asked = item.and_then(|item| self.ask_about(&item, wanted, cx));
            match asked {
                Some((source, asking)) => {
                    self.lookups.insert(id.clone(), Lookup::Asking(source));
                    self.asking = Some((id, asking));
                }
                None => _ = self.lookups.remove(&id),
            }
        }
        cx.notify();
    }

    fn ask_about(
        &self,
        item: &Item,
        wanted: Wanted,
        cx: &mut Context<Self>,
    ) -> Option<(Source, Asking)> {
        // Every request passes here.
        if !self.is_online {
            return None;
        }
        let source = match wanted {
            Wanted::Barcode => Self::source(item)?,
            Wanted::Release(_) if item.status == Status::Conflict => Source::MusicBrainz,
            Wanted::Release(_) => return None,
        };
        let table = self.table.read(cx).delegate();
        let kept = table.kept_answer(source, item.barcode.clone(), cx)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (services, stopping) = (self.services.clone(), stop.clone());
        let (id, barcode) = (item.id.clone(), item.barcode.clone());
        let task = cx.spawn(async move |this, cx| {
            let started = cx.background_executor().now();
            let (is_choice, what) = match &wanted {
                Wanted::Barcode => (false, "a barcode"),
                Wanted::Release(_) => (true, "a release"),
            };
            let kept = if is_choice { None } else { kept.await };
            let was_kept = kept.is_some();
            let answer = match kept {
                Some(found) => Ok((Answer::One(Box::new(found)), None)),
                None => {
                    let barcode = barcode.clone();
                    let asked = cx.background_executor().spawn(async move {
                        match wanted {
                            Wanted::Barcode => services.by_barcode(source, &barcode, &stopping),
                            Wanted::Release(release) => services
                                .release(&release, &stopping)
                                .map(|answer| (answer, None)),
                        }
                    });
                    asked.await
                }
            };
            let took = cx.background_executor().now().duration_since(started);
            let _ = this.update(cx, |batch, cx| {
                let answer = answer.map(|(answer, keep)| {
                    if let Some(json) = keep {
                        let table = batch.table.read(cx).delegate();
                        table.keep_answer(source, barcode, json, cx);
                    }
                    answer
                });
                log_answer(source, &answer, was_kept, took, what);
                batch.asking = None;
                batch.answered(&id, source, is_choice, answer, cx);
                batch.ask_next(cx);
            });
        });
        Some((source, Asking { stop, _task: task }))
    }

    fn answered(
        &mut self,
        id: &str,
        source: Source,
        is_choice: bool,
        answer: Result<Answer, Trouble>,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.item(id).cloned() else {
            return;
        };
        self.lookups.remove(id);
        match answer {
            Ok(Answer::One(found)) if is_choice => {
                self.choosing = None;
                if let Some(queue) = &mut self.queue {
                    queue.change(batches::chosen(&item, &found));
                }
                self.changed(cx);
            }
            Ok(_) if is_choice => _ = self.lookups.insert(id.into(), Lookup::Gone(source)),
            Ok(answer) => {
                if answer == Answer::Nothing {
                    self.lookups.insert(id.into(), Lookup::Unknown(source));
                }
                self.answer(batches::answered(&item, source, &answer), cx);
            }
            Err(trouble) => {
                self.lookups
                    .insert(id.into(), Lookup::Failed(source, trouble));
                if trouble != Trouble::Unreadable {
                    self.give_up(source, trouble);
                }
            }
        }
    }

    /// The service can't be reached, or won't answer: the others that wait for it aren't asked about
    /// until the user says so.
    fn give_up(&mut self, source: Source, trouble: Trouble) {
        for (id, wanted) in std::mem::take(&mut self.turns) {
            let of = match wanted {
                Wanted::Barcode => self.item(&id).and_then(Self::source),
                Wanted::Release(_) => Some(Source::MusicBrainz),
            };
            if of == Some(source) {
                self.lookups.insert(id, Lookup::Failed(source, trouble));
            } else {
                self.turns.push_back((id, wanted));
            }
        }
    }

    /// Puts in what was found out about an item, which can't be undone.
    fn answer(&mut self, item: Item, cx: &mut Context<Self>) {
        if self.queue.as_mut().is_some_and(|queue| queue.answer(item)) {
            self.changed(cx);
        }
    }

    /// Something the user does to the batch, with a button.
    fn act(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Queue) -> bool,
    ) {
        window.focus(&self.field, cx);
        if !self.queue.as_mut().is_some_and(act) {
            return;
        }
        // An item may have gone, or have been taken back to before it was asked about.
        let gone = |batch: &Self, id: &str| {
            !batch
                .item(id)
                .is_some_and(|item| matches!(item.status, Status::NotFound | Status::Conflict))
        };
        let lookups = std::mem::take(&mut self.lookups);
        let left = lookups.into_iter().filter(|(id, _)| !gone(self, id));
        self.lookups = left.collect();
        if self.asking.as_ref().is_some_and(|(id, _)| gone(self, id)) {
            self.asking = None;
        }
        self.changed(cx);
        self.ask_next(cx);
    }

    fn keep(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kept) = self.item(id).map(batches::kept) else {
            return;
        };
        self.kept.insert(id.into());
        self.act(window, cx, |queue| queue.change(kept));
        self.ask([id.to_string()], cx);
    }

    pub fn choose(&mut self, id: &str, release: &str, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.field, cx);
        self.lookups.insert(id.into(), Lookup::Waiting);
        self.turns
            .push_front((id.into(), Wanted::Release(release.into())));
        self.ask_next(cx);
    }

    fn show_matches(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.field, cx);
        let is_shown = self.choosing.as_deref() == Some(id);
        self.choosing = (!is_shown).then(|| id.into());
        cx.notify();
    }

    /// The items to ask about that nobody was asked about yet, or in vain.
    fn unasked(&self) -> Vec<String> {
        let items = self.queue.iter().flat_map(Queue::items);
        let unasked = items.filter(|item| {
            Self::source(item).is_some()
                && !self.looking.contains_key(&item.id)
                && matches!(
                    self.lookups.get(&item.id),
                    None | Some(Lookup::Failed(..) | Lookup::Gone(_))
                )
        });
        unasked.map(|item| item.id.clone()).collect()
    }

    fn is_pending(&self, id: &str) -> bool {
        matches!(
            self.lookups.get(id),
            Some(Lookup::Waiting | Lookup::Asking(_))
        )
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.show();
        self.is_changed = true;
        if self.storing.is_none() {
            self.store(cx);
        }
        cx.notify();
    }

    /// Stores the batch as it is now. One write at a time, so that an older one can't come last.
    fn store(&mut self, cx: &mut Context<Self>) {
        let Some(queue) = &self.queue else {
            return;
        };
        let table = self.table.read(cx).delegate();
        let Some(storing) = table.store_batch(queue.items().to_vec(), cx) else {
            return;
        };
        self.is_changed = false;
        self.storing = Some(cx.spawn(async move |this, cx| {
            let stored = storing.await;
            let _ = this.update(cx, |batch, cx| {
                batch.storing = None;
                batch.failure = stored.err();
                if batch.is_changed {
                    batch.store(cx);
                }
                if batch.storing.is_none() {
                    cx.emit(Settled {
                        failed: batch.failure.is_some(),
                    });
                }
                cx.notify();
            });
        }));
    }

    fn show(&mut self) {
        let items = self.queue.as_ref().map_or(&[][..], Queue::items);
        let shown = items.iter().enumerate().map(|(ix, item)| Shown {
            id: item.id.clone(),
            barcode: item.barcode.clone(),
            status: item.status,
            found: batches::found(item).map(|found| found_line(&found)),
            is_twice: item.status == Status::Duplicate
                && items[..ix].iter().any(|before| {
                    before.status != Status::Saved
                        && barcode::is_same(&before.barcode, &item.barcode)
                }),
            offered: batches::offered(item),
        });
        self.shown = Rc::new(shown.collect());
    }

    fn said(&self, item: &Shown) -> String {
        let lookup = self.lookups.get(&item.id);
        match (item.status, lookup) {
            (Status::NotFound | Status::Conflict, Some(lookup)) => match lookup {
                Lookup::Waiting => "Waiting to be looked up…".into(),
                Lookup::Asking(source) => format!("Asking {}…", source.label()),
                Lookup::Unknown(source) => format!("{} doesn't know it", source.label()),
                Lookup::Gone(source) => format!(
                    "{} doesn't have that release any more. Choose another.",
                    source.label()
                ),
                Lookup::Failed(source, trouble) => {
                    let again = if item.status == Status::Conflict {
                        "choose it"
                    } else {
                        "look it up"
                    };
                    went_wrong(source.label(), trouble, again)
                }
            },
            (Status::Confirmed, _) => "Ready to save".into(),
            (Status::Conflict, _) => match &item.offered {
                Some((source, offered)) => {
                    let (count, es) = match offered.len() {
                        1 => (1, ""),
                        count => (count, "es"),
                    };
                    if source == Source::MusicBrainz.name() {
                        format!("{count} possible match{es}. Choose yours.")
                    } else {
                        let source = lookup::service_label(std::slice::from_ref(source));
                        format!(
                            "{count} possible match{es}, but this app can't ask {source} for them"
                        )
                    }
                }
                None => "Its possible matches can't be read".into(),
            },
            (Status::NotFound, _) => "Not looked up".into(),
            (Status::Duplicate, _) if item.is_twice => "Already in the batch".into(),
            (Status::Duplicate, _) => "Already in your library, or scanned twice".into(),
            (Status::Saved, _) => "Saved".into(),
        }
    }

    /// How many there are, and of what.
    fn summary(&self) -> String {
        let of = |status| self.shown.iter().filter(|i| i.status == status).count();
        let duplicates = of(Status::Duplicate);
        let parts = [
            (of(Status::Confirmed), "ready to save"),
            (of(Status::Conflict), "to choose"),
            (
                duplicates,
                if duplicates == 1 {
                    "duplicate"
                } else {
                    "duplicates"
                },
            ),
            (of(Status::NotFound), "without details"),
            (of(Status::Saved), "saved"),
        ];
        let parts = parts.iter().filter(|(count, _)| *count > 0);
        let parts: Vec<_> = parts
            .map(|(count, what)| format!("{count} {what}"))
            .collect();
        match parts.is_empty() {
            true => "Nothing is in the batch yet.".into(),
            false => format!("{} in the batch: {}.", self.shown.len(), parts.join(", ")),
        }
    }

    fn row(&self, ix: usize, item: &Shown, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let said = self.said(item);
        let name = item.found.clone().unwrap_or(item.barcode.clone());
        let details = line([
            item.found.is_some().then(|| item.barcode.clone()),
            Some(said),
        ]);
        let can_choose = item.status == Status::Conflict
            && (item.offered.as_ref()).is_some_and(|(of, _)| of == Source::MusicBrainz.name());
        let is_choosing = can_choose && self.choosing.as_ref() == Some(&item.id);
        let button = |id: &'static str, label: &'static str| {
            Button::new((id, ix))
                .small()
                .label(label)
                .accessibility_label(format!("{label}: {name}"))
        };
        let id = item.id.clone();
        let buttons = h_flex()
            .gap_1()
            .when(can_choose, |buttons| {
                let id = id.clone();
                buttons.child(
                    button("batch-choose", "Choose")
                        .selected(is_choosing)
                        .toggled(is_choosing)
                        .on_click(cx.listener(move |batch, _, window, cx| {
                            batch.show_matches(&id, window, cx);
                        })),
                )
            })
            .when(item.status == Status::Duplicate, |buttons| {
                let id = id.clone();
                buttons.child(button("batch-keep", "Keep").on_click(cx.listener(
                    move |batch, _, window, cx| {
                        batch.keep(&id, window, cx);
                    },
                )))
            })
            .when(item.status != Status::Saved, |buttons| {
                buttons.child(button("batch-remove", "Remove").on_click(cx.listener(
                    move |batch, _, window, cx| {
                        batch.act(window, cx, |queue| queue.remove(&id));
                    },
                )))
            });
        let matches = is_choosing.then(|| self.matches(item, cx));
        v_flex()
            .w_full()
            .py_2()
            .gap_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_between()
                    .child(
                        div()
                            .id(("batch-item", ix))
                            .test_support()
                            .aria_label(line([Some(name.clone()), Some(details.clone())]))
                            .flex_1()
                            .min_w_0()
                            .text_left()
                            .child(div().truncate().child(name.clone()))
                            .child(
                                div()
                                    .whitespace_normal()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(details),
                            ),
                    )
                    .child(buttons),
            )
            .children(matches)
    }

    fn matches(&self, item: &Shown, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let offered = item.offered.iter().flat_map(|(_, offered)| offered);
        let is_disabled = !self.is_online || self.is_pending(&item.id);
        v_flex()
            .w_full()
            .gap_1()
            .items_start()
            .when(!self.is_online, |matches| {
                matches.child(
                    Label::new(
                        "Turn on “Look up barcodes online” to choose: MusicBrainz is asked for the one you choose.",
                    )
                    .text_sm(),
                )
            })
            .children(offered.enumerate().map(|(ix, candidate)| {
                let (id, release) = (item.id.clone(), candidate.source_id.clone());
                let (title, details) = candidate_line(candidate);
                let name = line([Some(title), Some(details)]);
                Button::new(("batch-match", ix))
                    .accessibility_label(name.clone())
                    .disabled(is_disabled)
                    .h_auto()
                    .py_1()
                    .max_w_full()
                    .child(div().min_w_0().whitespace_normal().text_left().child(name))
                    .on_click(cx.listener(move |batch, _, window, cx| {
                        batch.choose(&id, &release, window, cx);
                    }))
            }))
    }
}

impl Render for Batch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let summary = self.summary();
        let can = |can: fn(&Queue) -> bool| self.queue.as_ref().is_some_and(can);
        let (can_undo, can_redo) = (can(Queue::can_undo), can(Queue::can_redo));
        let unasked = if self.is_online {
            self.unasked()
        } else {
            Vec::new()
        };
        let shown = self.shown.clone();
        let rows = shown.iter().enumerate().rev().take(self.at_most);
        let older = shown.len().saturating_sub(self.at_most);
        let rows: Vec<_> = rows.map(|(ix, item)| self.row(ix, item, cx)).collect();
        v_flex()
            .w_full()
            .gap_2()
            .items_center()
            .children(self.failure.clone().map(|failure| {
                div()
                    .id("batch-error")
                    .role(Role::Alert)
                    .test_support()
                    .aria_label(failure.clone())
                    .max_w_full()
                    .child(Label::new(failure).text_color(cx.theme().danger))
            }))
            .child(
                div()
                    .id("batch-status")
                    .role(Role::Status)
                    .test_support()
                    .aria_label(summary.clone())
                    .child(Label::new(summary)),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("batch-undo")
                            .small()
                            .label("Undo")
                            .disabled(!can_undo)
                            .on_click(cx.listener(|batch, _, window, cx| {
                                batch.act(window, cx, Queue::undo);
                            })),
                    )
                    .child(
                        Button::new("batch-redo")
                            .small()
                            .label("Redo")
                            .disabled(!can_redo)
                            .on_click(cx.listener(|batch, _, window, cx| {
                                batch.act(window, cx, Queue::redo);
                            })),
                    )
                    .when(!unasked.is_empty(), |buttons| {
                        buttons.child(
                            Button::new("batch-look-up")
                                .small()
                                .label(match unasked.len() {
                                    1 => "Look up 1 item".to_string(),
                                    count => format!("Look up {count} items"),
                                })
                                .on_click(cx.listener(|batch, _, window, cx| {
                                    window.focus(&batch.field, cx);
                                    batch.look_up(cx);
                                })),
                        )
                    }),
            )
            .child(v_flex().w_full().children(rows))
            .when(older > 0, |batch| {
                batch.child(
                    Button::new("batch-more")
                        .small()
                        .label(format!("Show {} more", older.min(AT_ONCE)))
                        .on_click(cx.listener(|batch, _, window, cx| {
                            window.focus(&batch.field, cx);
                            batch.at_most += AT_ONCE;
                            cx.notify();
                        })),
                )
            })
            .child(
                Label::new("A batch can't be saved to your library yet.")
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            )
    }
}
