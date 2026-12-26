//! The Scan screen: one field for a barcode, typed or from a USB scanner, and whether the library has
//! it. A scanner is a keyboard that types the code and presses Enter, so the field keeps the focus
//! after every answer, and nothing listens for a scan anywhere else in the window.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants},
    h_flex,
    input::{self, Input, InputEvent, InputState},
    label::Label,
    scroll::ScrollableElement as _,
    switch::Switch,
    table::TableState,
    v_flex,
};
use gpui_kit::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement, Render, Role, StatefulInteractiveElement as _, Styled,
    Subscription, Task, Window, div, prelude::FluentBuilder as _, rems,
};
use scanner_domain::{
    barcode,
    catalogue::MediaType,
    lookup::{self, Candidate, Found, Source, Trouble},
};
use scanner_integrations::Services;
use scanner_storage::BarcodeMatch;

use crate::batch::Batch;
use crate::collection_table::CollectionRows;
use crate::item_form::choice;
use crate::missing_covers::{MissingCovers, TurnLookups};

/// How soon the same code again is the scanner repeating itself, as in MyMediaScanner.
const REPEAT: Duration = Duration::from_millis(300);
/// The fewest digits that are a scan even in the title's field. "1984" and "90210" are titles.
const FEWEST_DIGITS: usize = 6;
/// How much of what isn't a barcode is shown again.
const SHOWN: usize = 60;

/// Says which program asks, as the services want. Whether to add an address to reach its owner at is
/// the owner's to decide (record 0006, question 2).
#[cfg(not(test))]
const USER_AGENT: &str = concat!("RustyMediaScanner/", env!("CARGO_PKG_VERSION"));

/// The user turned looking barcodes up on or off.
pub struct TurnedLookups(pub bool);

/// The user wants to add an item with this barcode.
#[derive(Clone, Debug)]
pub struct Scanned {
    pub barcode: String,
    /// What a service knows of it, to be checked. Without it, the item is filled in by hand.
    pub found: Option<Box<Found>>,
    /// To the wishlist, not the collection.
    pub wishlist: bool,
    /// The user has seen that the library has this barcode, and wants another.
    pub anyway: bool,
}

enum Answer {
    NotABarcode(String),
    Looked {
        barcode: String,
        found: Vec<BarcodeMatch>,
    },
    Failed(String),
    /// It is in the batch now, and may have been before.
    Batched {
        barcode: String,
        was_there: bool,
    },
}

impl Answer {
    fn said(&self) -> String {
        match self {
            Answer::NotABarcode(text) => {
                let more = if text.chars().nth(SHOWN).is_some() {
                    "…"
                } else {
                    ""
                };
                let shown: String = text.chars().take(SHOWN).collect();
                format!("“{shown}{more}” isn't a barcode, an ISBN or an IMDb ID.")
            }
            Answer::Looked { barcode, found } if found.is_empty() => {
                format!("{barcode} isn't in your collection.")
            }
            Answer::Looked { barcode, found } if found.iter().all(|item| item.wishlist) => {
                format!("{barcode} is on your wishlist.")
            }
            Answer::Looked { barcode, .. } => format!("{barcode} is in your collection."),
            Answer::Failed(message) => message.clone(),
            Answer::Batched { barcode, was_there } => {
                let there = if *was_there {
                    ", which has it already"
                } else {
                    ""
                };
                format!("{barcode} was added to the batch{there}.")
            }
        }
    }
}

pub type Looked = Result<lookup::Answer, Trouble>;

/// What the services that know barcodes say of one that the library doesn't have.
struct Online {
    source: Source,
    barcode: String,
    /// Whether it was asked for a title, because nobody knew the barcode.
    by_title: bool,
    /// `None` until the answer comes.
    answer: Option<Looked>,
    /// Which of several releases was chosen, and what the service sent for it, once that has come.
    chosen: Option<(usize, Option<Looked>)>,
}

impl Online {
    /// What can be checked and saved.
    fn found(&self) -> Option<&Found> {
        match &self.chosen.as_ref().map_or(&self.answer, |(_, sent)| sent) {
            Some(Ok(lookup::Answer::One(found))) => Some(found),
            _ => None,
        }
    }

    /// Whether there is a title to search for: nobody knows the barcode.
    fn takes_title(&self) -> bool {
        let nobody_knows = match &self.answer {
            Some(Ok(lookup::Answer::Nothing)) => true,
            // The one before didn't know it.
            Some(Err(_)) => Some(self.source) != first_asked(&self.barcode),
            _ => false,
        };
        self.by_title || nobody_knows
    }

    fn failed(&self) -> bool {
        let last = self.chosen.as_ref().map_or(&self.answer, |(_, sent)| sent);
        matches!(last, Some(Err(_)))
    }

    fn said(&self) -> String {
        let service = self.source.label();
        let one = match self.source {
            Source::MusicBrainz => "release",
            Source::OpenLibrary => "book",
            Source::Upcitemdb => "item",
        };
        if let Some((_, sent)) = &self.chosen {
            return match sent {
                None => format!("Asking {service} for that {one}…"),
                Some(Ok(lookup::Answer::One(_))) => format!("{service} sent that {one}."),
                Some(Ok(_)) => {
                    format!("{service} doesn't have that {one} any more. Choose another.")
                }
                Some(Err(trouble)) => went_wrong(service, trouble, "choose it"),
            };
        }
        match &self.answer {
            None => format!("Asking {service}…"),
            Some(Ok(lookup::Answer::Nothing)) if self.by_title => {
                format!("{service} has nothing with that title.")
            }
            Some(Ok(lookup::Answer::One(_))) if self.by_title => {
                format!("{service} offers one {one}. Check that it is yours.")
            }
            Some(Ok(lookup::Answer::Several(found))) if self.by_title => format!(
                "{service} offers {} {one}s. Choose yours, or change the title.",
                found.len()
            ),
            Some(Err(trouble)) if self.by_title => went_wrong(service, trouble, "search for it"),
            Some(Ok(lookup::Answer::Nothing)) => {
                format!("{}.", unknown_to(&self.barcode, self.source))
            }
            Some(Ok(lookup::Answer::One(_))) => format!("{service} has it."),
            Some(Ok(lookup::Answer::Several(releases))) => format!(
                "{service} has {} releases with this barcode. Choose yours.",
                releases.len()
            ),
            Some(Err(trouble)) => wrong_at(&self.barcode, self.source, trouble, "scan it"),
        }
    }

    /// Each release: whose it is and what it is called, and then what tells it from the others.
    fn releases(&self) -> Vec<(String, String)> {
        match &self.answer {
            Some(Ok(lookup::Answer::One(found))) => vec![(found_line(found), String::new())],
            Some(Ok(lookup::Answer::Several(releases))) => {
                releases.iter().map(candidate_line).collect()
            }
            _ => Vec::new(),
        }
    }
}

pub fn first_asked(barcode: &str) -> Option<Source> {
    Source::order(barcode::detect(barcode)).first().copied()
}

/// Says that nobody knows a barcode, up to the service that was asked last.
pub fn unknown_to(barcode: &str, last: Source) -> String {
    let order = Source::order(barcode::detect(barcode));
    let asked = order.iter().position(|source| *source == last);
    match &order[..asked.map_or(0, |ix| ix + 1)] {
        [before @ .., _] if !before.is_empty() => {
            let before: Vec<_> = before.iter().map(|source| source.label()).collect();
            format!("{} and {} don't know it", before.join(", "), last.label())
        }
        _ => format!("{} doesn't know it", last.label()),
    }
}

/// Says what went wrong at a service, and that the ones before it don't know the barcode.
pub fn wrong_at(barcode: &str, source: Source, trouble: &Trouble, again: &str) -> String {
    let order = Source::order(barcode::detect(barcode)).iter().copied();
    let before = order.take_while(|before| *before != source).last();
    let before = before.map(|before| format!("{}. ", unknown_to(barcode, before)));
    let wrong = went_wrong(source.label(), trouble, again);
    format!("{}{wrong}", before.unwrap_or_default())
}

/// What was found, in one line.
pub fn found_line(found: &Found) -> String {
    line([
        found.title.clone(),
        found.subtitle.clone(),
        found.year.map(|year| year.to_string()),
        found.format.clone(),
        found.publisher.clone(),
    ])
}

/// What one of several is called, and then what tells it from the others.
pub fn candidate_line(candidate: &Candidate) -> (String, String) {
    (
        line([Some(candidate.title.clone()), candidate.subtitle.clone()]),
        line([
            candidate.year.map(|year| year.to_string()),
            candidate.format.clone(),
            candidate.country.clone(),
            candidate.label.clone(),
            candidate.catalogue_number.clone(),
        ]),
    )
}

/// What there is of the parts, in one line.
pub fn line<const N: usize>(parts: [Option<String>; N]) -> String {
    let parts = parts.into_iter().flatten().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(" · ")
}

/// Why there is no answer, and what to do `again`, such as "scan it".
pub fn went_wrong(service: &str, trouble: &Trouble, again: &str) -> String {
    match trouble {
        Trouble::Unreachable => format!(
            "{service} couldn't be reached. Check the internet connection, then {again} again."
        ),
        Trouble::Busy { again_in } => {
            // Rounded up, so that it isn't too soon.
            let seconds = again_in.as_millis().div_ceil(1000);
            let (count, unit) = match seconds {
                ..=60 => (seconds, "second"),
                61..=3600 => (seconds.div_ceil(60), "minute"),
                _ => (seconds.div_ceil(3600), "hour"),
            };
            let s = if count == 1 { "" } else { "s" };
            let first = again[..1].to_uppercase();
            let rest = &again[1..];
            format!("{service} is busy. {first}{rest} again in {count} {unit}{s}.")
        }
        Trouble::Refused => format!("{service} refused to answer."),
        Trouble::Unreadable => format!("{service} sent an answer that can't be read."),
    }
}

/// Logs how a lookup went, and never of what.
pub fn log_answer(
    source: Source,
    answer: &Looked,
    was_kept: bool,
    took: Duration,
    what: &'static str,
) {
    let (source, ms) = (source.name(), took.as_millis() as u64);
    match answer {
        Ok(answer) => {
            let answer = match answer {
                lookup::Answer::Nothing => "nothing",
                lookup::Answer::One(_) => "one",
                lookup::Answer::Several(_) => "several",
            };
            tracing::info!(source, answer, was_kept, ms, "{what} was looked up");
        }
        Err(trouble) => tracing::warn!(source, ?trouble, ms, "{what} couldn't be looked up"),
    }
}

/// A lookup under way. Letting go of it stops it before its next request; one that has been sent
/// can't be stopped, and only its answer is dropped.
pub struct Asking {
    pub stop: Arc<AtomicBool>,
    pub _task: Task<()>,
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

pub fn describe(item: &BarcodeMatch) -> String {
    let mut parts = vec![
        item.title.clone(),
        MediaType::from_stored(&item.media_type).label().into(),
    ];
    parts.extend(item.year.map(|year| year.to_string()));
    parts.extend(item.wishlist.then(|| "Wishlist".into()));
    parts.join(" · ")
}

pub struct Scan {
    pub input: Entity<InputState>,
    /// A title to search for, and who is asked for it.
    title: Entity<InputState>,
    title_source: Source,
    table: Entity<TableState<CollectionRows>>,
    answer: Option<Answer>,
    /// The last code sent, and when.
    last: Option<(String, Instant)>,
    /// The code looked for, and which read of the library it was looked for in.
    looked_for: Option<(String, u64)>,
    /// Looking for it. A newer scan replaces this one, and so drops its answer.
    looking: Option<Task<()>>,
    /// Whether the user has turned looking barcodes up on.
    is_online: bool,
    /// Whether what is saved from here goes to the wishlist.
    wishlist: bool,
    services: Arc<Services>,
    online: Option<Online>,
    /// The code just scanned, while it is looked for: it may be asked about, once. Nothing else is,
    /// such as one that is looked for again because the library was read again.
    may_ask: bool,
    asking: Option<Asking>,
    /// Where scans go while it is on, in place of being answered one at a time.
    pub batch: Entity<Batch>,
    /// The items without a cover, which are looked for with the same services and the same switch.
    pub missing: Entity<MissingCovers>,
    _subscriptions: [Subscription; 5],
}

impl EventEmitter<Scanned> for Scan {}
impl EventEmitter<TurnedLookups> for Scan {}

impl Focusable for Scan {
    fn focus_handle(&self, cx: &gpui_kit::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Scan {
    pub fn new(
        table: Entity<TableState<CollectionRows>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Barcode / ISBN / IMDb ID")
                .clean_on_escape()
        });
        let entered = cx.subscribe_in(&input, window, |scan, input, event, window, cx| {
            // While an input method is composing, Enter belongs to it.
            if matches!(event, InputEvent::PressEnter { .. }) && !input.read(cx).is_composing() {
                let text = input.read(cx).value().to_string();
                scan.scanned(&text, window, cx);
            }
        });
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Title"));
        let title_entered = cx.subscribe_in(&title, window, |scan, title, event, window, cx| {
            if !matches!(event, InputEvent::PressEnter { .. }) || title.read(cx).is_composing() {
                return;
            }
            // A scanner types wherever the focus is.
            let text = title.read(cx).value().to_string();
            if barcode::read(&text).is_some_and(|code| code.len() >= FEWEST_DIGITS) {
                window.focus(&scan.focus_handle(cx), cx);
                scan.scanned(&text, window, cx);
            } else {
                scan.search_title(window, cx);
            }
        });
        // The library was read again: something was saved, or it is another library.
        let reads = cx.observe(&table, |scan, table, cx| {
            let loads = table.read(cx).delegate().loads();
            if let Some((barcode, looked)) = scan.looked_for.clone()
                && looked != loads
            {
                scan.look_for(barcode, cx);
            }
        });
        #[cfg(not(test))]
        let ask = scanner_integrations::net::ask(USER_AGENT);
        #[cfg(test)]
        let ask: scanner_integrations::service::Ask =
            Arc::new(|_| panic!("a test asked the network"));
        let services = Arc::new(Services::new(ask, Default::default()));
        let field = input.focus_handle(cx);
        let batch = cx.new(|cx| Batch::new(table.clone(), field, services.clone(), cx));
        let batch_changes = cx.observe(&batch, |_, _, cx| cx.notify());
        let missing = cx.new(|cx| MissingCovers::new(table.clone(), services.clone(), cx));
        let turned = cx.subscribe(&missing, |scan, _, turn: &TurnLookups, cx| {
            scan.set_online(turn.0, cx);
            cx.emit(TurnedLookups(turn.0));
            cx.notify();
        });
        Self {
            input,
            title,
            title_source: Source::MusicBrainz,
            table,
            answer: None,
            last: None,
            looked_for: None,
            looking: None,
            is_online: false,
            wishlist: false,
            services,
            online: None,
            may_ask: false,
            asking: None,
            batch,
            missing,
            _subscriptions: [entered, title_entered, reads, batch_changes, turned],
        }
    }

    /// Forgets the last answer, and takes the keys.
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.answer = None;
        self.forget_search();
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    /// Looks for nothing more, and answers nothing that is still being looked for.
    pub fn forget_search(&mut self) {
        self.looked_for = None;
        self.looking = None;
        self.stop_asking();
    }

    fn stop_asking(&mut self) {
        self.online = None;
        self.may_ask = false;
        self.asking = None;
    }

    /// Whether barcodes are looked up. Turning it on asks nothing before the next scan.
    pub fn set_online(&mut self, on: bool, cx: &mut Context<Self>) {
        self.is_online = on;
        self.stop_asking();
        self.batch.update(cx, |batch, _| batch.set_online(on));
        self.missing
            .update(cx, |missing, cx| missing.set_online(on, cx));
    }

    /// Whether scans go into the batch. What is in it stays there while they don't.
    fn turn_batch(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.batch.update(cx, |batch, cx| {
            batch.is_on = on;
            cx.notify();
        });
        self.start(window, cx);
    }

    #[cfg(all(test, feature = "ui-tests"))]
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Puts `ask` in the place of the network, with a clock that nobody waits for.
    #[cfg(all(test, feature = "ui-tests"))]
    pub fn answer_with(&mut self, ask: scanner_integrations::service::Ask, cx: &mut Context<Self>) {
        let start = Instant::now();
        let passed = Arc::new(std::sync::Mutex::new(Duration::ZERO));
        let read = passed.clone();
        let clock = scanner_integrations::service::Clock {
            now: Arc::new(move || start + *read.lock().unwrap()),
            wait: Arc::new(move |time| *passed.lock().unwrap() += time),
        };
        self.services = Arc::new(Services::new(ask, clock));
        let services = self.services.clone();
        let ours = services.clone();
        self.missing
            .update(cx, |missing, _| missing.services = ours);
        self.batch.update(cx, |batch, _| batch.services = services);
    }

    /// Takes what was scanned or typed, and empties both fields for the next.
    fn scanned(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        for field in [&self.input, &self.title] {
            field.update(cx, |field, cx| field.set_value("", window, cx));
        }
        self.submit(text, cx);
    }

    fn submit(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let Some(code) = barcode::read(text) else {
            self.forget_search();
            self.answer = Some(Answer::NotABarcode(text.into()));
            cx.notify();
            return;
        };
        let now = cx.background_executor().now();
        if let Some((last, at)) = &self.last
            && *last == code
            && now.duration_since(*at) < REPEAT
        {
            return;
        }
        self.last = Some((code.clone(), now));
        if self.batch.read(cx).is_on {
            let was_there = self.batch.read(cx).has(&code);
            let is_added = self.batch.update(cx, |batch, cx| batch.scan(&code, cx));
            self.answer = Some(if is_added {
                Answer::Batched {
                    barcode: code,
                    was_there,
                }
            } else {
                Answer::Failed(format!(
                    "{code} wasn't added to the batch, which couldn't be read."
                ))
            });
            cx.notify();
            return;
        }
        // A scan asks again, even about the same code.
        self.stop_asking();
        self.may_ask = true;
        self.look_for(code, cx);
    }

    /// The answer before this one stays until this one comes.
    fn look_for(&mut self, barcode: String, cx: &mut Context<Self>) {
        let table = self.table.read(cx).delegate();
        // While a library is being swapped in there is none to ask; the next read of it asks again.
        let Some(search) = table.with_barcode(barcode.clone(), cx) else {
            return;
        };
        self.looked_for = Some((barcode.clone(), table.loads()));
        self.looking = Some(cx.spawn(async move |this, cx| {
            let found = search.await;
            let _ = this.update(cx, |scan, cx| {
                match &found {
                    Ok(found) if found.is_empty() => scan.ask_about(&barcode, cx),
                    // It is there now, or that isn't known.
                    _ => scan.stop_asking(),
                }
                scan.answer = Some(match found {
                    Ok(found) => Answer::Looked { barcode, found },
                    Err(message) => Answer::Failed(message),
                });
                cx.notify();
            });
        }));
    }

    /// Asks the service for its kind what a barcode that was just scanned is of, unless its answer was kept.
    fn ask_about(&mut self, barcode: &str, cx: &mut Context<Self>) {
        let may_ask = std::mem::take(&mut self.may_ask);
        let Some(source) = first_asked(barcode).filter(|_| may_ask) else {
            return;
        };
        self.title_source = source;
        self.ask(source, barcode, cx);
    }

    /// Asks one service about a barcode, and then the next one if it doesn't know it. Trouble isn't
    /// that: a better answer may come from the same service later.
    fn ask(&mut self, source: Source, barcode: &str, cx: &mut Context<Self>) {
        let table = self.table.read(cx).delegate();
        let kept = table.kept_answer(barcode.into(), cx);
        let Some(kept) = kept.filter(|_| self.is_online) else {
            return;
        };
        self.online = Some(Online {
            source,
            barcode: barcode.into(),
            by_title: false,
            answer: None,
            chosen: None,
        });
        let stop = Arc::new(AtomicBool::new(false));
        let (services, stopping, barcode) =
            (self.services.clone(), stop.clone(), barcode.to_owned());
        let task = cx.spawn(async move |this, cx| {
            let started = cx.background_executor().now();
            let kept = kept.await;
            let was_kept = kept.is_some();
            let (source, answer) = match kept {
                Some((of, found)) => (of, Ok((lookup::Answer::One(Box::new(found)), None))),
                None => {
                    let barcode = barcode.clone();
                    let asked = cx
                        .background_executor()
                        .spawn(async move { services.by_barcode(source, &barcode, &stopping) });
                    (source, asked.await)
                }
            };
            let took = cx.background_executor().now().duration_since(started);
            let _ = this.update(cx, |scan, cx| {
                let answer = answer.map(|(answer, keep)| {
                    if let Some(json) = keep {
                        let table = scan.table.read(cx).delegate();
                        table.keep_answer(source, barcode.clone(), json, cx);
                    }
                    answer
                });
                log_answer(source, &answer, was_kept, took, "a barcode");
                let next = source.after(barcode::detect(&barcode));
                let is_unknown = answer == Ok(lookup::Answer::Nothing);
                if let Some(online) = &mut scan.online {
                    online.source = source;
                    online.answer = Some(answer);
                }
                scan.asking = None;
                if let Some(next) = next.filter(|_| is_unknown) {
                    scan.ask(next, &barcode, cx);
                }
                cx.notify();
            });
        });
        self.asking = Some(Asking { stop, _task: task });
    }

    /// Asks for the title, for the barcode that nobody knows. The answer isn't kept for the next time,
    /// because a title is only a guess at what the barcode is of.
    fn search_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.title.read(cx).value().trim().to_string();
        let barcode = self.online.as_ref().filter(|online| online.takes_title());
        let Some(barcode) = barcode.map(|online| online.barcode.clone()) else {
            return;
        };
        // The next scan must not be typed into the title.
        window.focus(&self.focus_handle(cx), cx);
        if title.is_empty() {
            return;
        }
        let source = self.title_source;
        self.online = Some(Online {
            source,
            barcode,
            by_title: true,
            answer: None,
            chosen: None,
        });
        let stop = Arc::new(AtomicBool::new(false));
        let (services, stopping) = (self.services.clone(), stop.clone());
        let task = cx.spawn(async move |this, cx| {
            let started = cx.background_executor().now();
            let asked = cx
                .background_executor()
                .spawn(async move { services.by_title(source, &title, &stopping) });
            let answer = asked.await;
            let took = cx.background_executor().now().duration_since(started);
            let _ = this.update(cx, |scan, cx| {
                log_answer(source, &answer, false, took, "a title");
                if let Some(online) = &mut scan.online {
                    online.answer = Some(answer);
                }
                scan.asking = None;
                cx.notify();
            });
        });
        self.asking = Some(Asking { stop, _task: task });
        cx.notify();
    }

    /// Undo and Redo, by their keys or from the menu bar. Of what is being typed they are the field's own.
    /// An empty field would bring an old barcode back, for the next scan to be added to.
    fn step(
        &mut self,
        step: impl FnOnce(&mut Batch, &mut Window, &mut Context<Batch>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.input.read(cx).value().is_empty() {
            return;
        }
        cx.stop_propagation();
        self.batch.update(cx, |batch, cx| {
            if batch.is_on {
                step(batch, window, cx);
            }
        });
    }

    fn search_in(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        self.title_source = source;
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    /// Asks for all of one of the releases on offer. The answer isn't kept for the next time, because it
    /// may be the wrong one. It opens nothing when it comes: the next scan may be half typed by then.
    fn choose(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        // The next scan must not choose it again.
        window.focus(&self.focus_handle(cx), cx);
        let Some(online) = &mut self.online else {
            return;
        };
        let Some(Ok(lookup::Answer::Several(releases))) = &online.answer else {
            return;
        };
        let under_way_or_here = matches!(
            &online.chosen,
            Some((chosen, None | Some(Ok(lookup::Answer::One(_))))) if *chosen == ix
        );
        let Some(release) = releases.get(ix).filter(|_| !under_way_or_here) else {
            return;
        };
        if let Some(found) = release.found.clone() {
            online.chosen = Some((ix, Some(Ok(lookup::Answer::One(found)))));
            cx.notify();
            return;
        }
        let (source, id) = (online.source, release.source_id.clone());
        online.chosen = Some((ix, None));
        let stop = Arc::new(AtomicBool::new(false));
        let (services, stopping) = (self.services.clone(), stop.clone());
        let task = cx.spawn(async move |this, cx| {
            let started = cx.background_executor().now();
            let asked = cx
                .background_executor()
                .spawn(async move { services.release(&id, &stopping) });
            let answer = asked.await;
            let took = cx.background_executor().now().duration_since(started);
            let _ = this.update(cx, |scan, cx| {
                log_answer(source, &answer, false, took, "a release");
                if let Some(online) = &mut scan.online {
                    online.chosen = Some((ix, Some(answer)));
                }
                scan.asking = None;
                cx.notify();
            });
        });
        self.asking = Some(Asking { stop, _task: task });
        cx.notify();
    }

    /// Opens the form for an item. The form gives the focus back to what had it, and that must be the
    /// field: a scan that finds a button focused would press it.
    fn add(&self, scanned: Scanned, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle(cx), cx);
        cx.emit(scanned);
    }

    fn save_to(&mut self, wishlist: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.wishlist = wishlist;
        self.batch.update(cx, |batch, _| batch.wishlist = wishlist);
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    fn turn_lookups(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.set_online(on, cx);
        cx.emit(TurnedLookups(on));
        // The next scan must not press the switch again.
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    fn online(&self, online: &Online, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let said = online.said();
        let wrong = online.failed();
        let several = matches!(online.answer, Some(Ok(lookup::Answer::Several(_))));
        let chosen = online.chosen.as_ref().map(|(ix, _)| *ix);
        let use_it = online.found().map(|found| Scanned {
            barcode: online.barcode.clone(),
            found: Some(Box::new(found.clone())),
            wishlist: self.wishlist,
            anyway: false,
        });
        let releases = online.releases().into_iter().enumerate();
        v_flex()
            .w_full()
            .gap_1()
            .items_center()
            .child(
                div()
                    .id("scan-online")
                    .role(if wrong { Role::Alert } else { Role::Status })
                    .test_support()
                    .aria_label(said.clone())
                    .max_w_full()
                    .child(Label::new(said).when(wrong, |said| said.text_color(cx.theme().danger))),
            )
            .children(releases.map(|(ix, (title, details))| {
                let release = line([Some(title.clone()), Some(details.clone())]);
                if several {
                    // The title may be cut off, but not the details: they are what there is to choose by.
                    let lines = v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .id(("scan-release-title", ix))
                                .test_support()
                                .truncate()
                                .child(title),
                        )
                        .when(!details.is_empty(), |lines| {
                            lines.child(
                                div()
                                    .id(("scan-release-details", ix))
                                    .test_support()
                                    .whitespace_normal()
                                    .child(details),
                            )
                        });
                    let chosen = chosen == Some(ix);
                    return Button::new(("scan-release", ix))
                        .accessibility_label(release)
                        .selected(chosen)
                        .toggled(chosen)
                        .h_auto()
                        .py_1()
                        .child(lines)
                        .max_w_full()
                        .on_click(cx.listener(move |scan, _, window, cx| {
                            scan.choose(ix, window, cx);
                        }))
                        .into_any_element();
                }
                div()
                    .id(("scan-release", ix))
                    .test_support()
                    .aria_label(release.clone())
                    .max_w_full()
                    .text_sm()
                    .child(Label::new(release))
                    .into_any_element()
            }))
            .children(use_it.map(|scanned| {
                Button::new("scan-use")
                    .primary()
                    .label("Check and save")
                    .on_click(cx.listener(move |scan, _, window, cx| {
                        scan.add(scanned.clone(), window, cx);
                    }))
            }))
            .when(online.takes_title(), |shown| {
                shown.child(self.title_search(cx))
            })
    }

    fn title_search(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let kinds = [Source::MusicBrainz, Source::OpenLibrary];
        v_flex()
            .w_full()
            .max_w(rems(25.))
            .pt_3()
            .gap_1()
            .items_center()
            .child(Label::new("Search by title").text_sm())
            .child(
                h_flex().w_full().child(
                    Input::new(&self.title)
                        .id("scan-title")
                        .aria_label("Title to search for"),
                ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .children(kinds.into_iter().enumerate().map(|(ix, source)| {
                        let label = source.media_type().unwrap_or(MediaType::Unknown).label();
                        choice(("title-kind", ix), label, self.title_source == source).on_click(
                            cx.listener(move |scan, _, window, cx| {
                                scan.search_in(source, window, cx);
                            }),
                        )
                    }))
                    .child(
                        Button::new("scan-title-search")
                            .label("Search")
                            .small()
                            .on_click(cx.listener(|scan, _, window, cx| {
                                scan.search_title(window, cx);
                            })),
                    ),
            )
    }

    fn answer(&self, answer: &Answer, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let said = answer.said();
        let wrong = matches!(answer, Answer::NotABarcode(_) | Answer::Failed(_));
        let looked = match answer {
            Answer::Looked { barcode, found } => Some((barcode.clone(), found)),
            _ => None,
        };
        let card = v_flex().w_full().gap_3().items_center().child(
            div()
                .id("scan-answer")
                .role(if wrong { Role::Alert } else { Role::Status })
                .test_support()
                .aria_label(said.clone())
                .max_w_full()
                .child(Label::new(said).when(wrong, |said| said.text_color(cx.theme().danger))),
        );
        let Some((barcode, found)) = looked else {
            return card;
        };
        let add = if found.is_empty() {
            "Add by hand"
        } else {
            "Add anyway"
        };
        let has_details = self.online.as_ref().is_some_and(|o| o.found().is_some());
        let scanned = Scanned {
            barcode: barcode.clone(),
            found: None,
            wishlist: self.wishlist,
            anyway: !found.is_empty(),
        };
        card.children(found.iter().enumerate().map(|(ix, item)| {
            let item = describe(item);
            div()
                .id(("scan-match", ix))
                .test_support()
                .aria_label(item.clone())
                .max_w_full()
                .text_sm()
                .child(Label::new(item))
        }))
        .when(!barcode::check_digit_fits(&barcode), |card| {
            card.child(
                Label::new("Its last digit doesn't fit the others. If you typed it, check it.")
                    .id("scan-warning")
                    .text_sm(),
            )
        })
        .child(
            Button::new("scan-add")
                .label(add)
                .when(found.is_empty() && !has_details, |button| button.primary())
                .on_click(cx.listener(move |scan, _, window, cx| {
                    scan.add(scanned.clone(), window, cx);
                })),
        )
    }
}

impl Render for Scan {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let answer = self.answer.as_ref().map(|answer| self.answer(answer, cx));
        let online = self.online.as_ref().map(|online| self.online(online, cx));
        let is_batch = self.batch.read(cx).is_on;
        let waiting = Some(self.batch.read(cx).len()).filter(|count| !is_batch && *count > 0);
        let waiting = waiting.map(|count| match count {
            1 => "1 item waits in the batch.".to_string(),
            count => format!("{count} items wait in the batch."),
        });
        div().id("scan").size_full().overflow_y_scrollbar().child(
            v_flex()
                .px_5()
                .pb_5()
                .gap_3()
                .items_center()
                .text_center()
                .child(
                    Label::new("Scan with a USB scanner, or type a barcode and press Enter.")
                        .text_sm(),
                )
                .child(
                    h_flex()
                        .w_full()
                        .max_w(rems(25.))
                        .capture_action(cx.listener(|scan, _: &input::Undo, window, cx| {
                            scan.step(Batch::undo, window, cx);
                        }))
                        .capture_action(cx.listener(|scan, _: &input::Redo, window, cx| {
                            scan.step(Batch::redo, window, cx);
                        }))
                        .child(
                            Input::new(&self.input)
                                .id("scan-field")
                                .aria_label("Barcode, ISBN or IMDb ID"),
                        ),
                )
                .children(answer)
                .children(online)
                .child(
                    h_flex()
                        .gap_1()
                        .child(Label::new("Save to").text_sm())
                        .children([(0usize, "Collection"), (1, "Wishlist")].map(|(ix, label)| {
                            let wishlist = ix == 1;
                            choice(("save-to", ix), label, self.wishlist == wishlist).on_click(
                                cx.listener(move |scan, _, window, cx| {
                                    scan.save_to(wishlist, window, cx);
                                }),
                            )
                        })),
                )
                .child(
                    v_flex()
                        .w_full()
                        .max_w(rems(25.))
                        .pt_3()
                        .gap_1()
                        .items_center()
                        .child(
                            Switch::new("look-up-online")
                                .label("Look up barcodes online")
                                .checked(self.is_online)
                                .on_change(cx.listener(|scan, on: &bool, window, cx| {
                                    scan.turn_lookups(*on, window, cx);
                                })),
                        )
                        .child(
                            Label::new(
                                "While this is on, each barcode you scan that isn't in your library, or that you keep in a batch, is sent to a service: an ISBN to Open Library, and any other but an IMDb ID to MusicBrainz. If that one doesn't know it, it is sent to UPCitemdb, which knows what shops sell. The Cover Art Archive is asked for the cover of the music that is found. A title you search for is sent to MusicBrainz or Open Library. Missing covers are looked for there too, but only when you ask for them.",
                            )
                            .text_sm()
                            .text_color(cx.theme().muted_foreground),
                        ),
                )
                .child(
                    v_flex()
                        .w_full()
                        .pt_3()
                        .gap_1()
                        .items_center()
                        .child(
                            Switch::new("batch-mode")
                                .label("Scan several into a batch")
                                .checked(is_batch)
                                .on_change(cx.listener(|scan, on: &bool, window, cx| {
                                    scan.turn_batch(*on, window, cx);
                                })),
                        )
                        .children(
                            waiting.map(|waiting| Label::new(waiting).id("batch-waiting").text_sm()),
                        ),
                )
                .when(is_batch, |screen| screen.child(self.batch.clone())),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letting_go_of_a_lookup_stops_it() {
        let stop = Arc::new(AtomicBool::new(false));
        let asking = Asking {
            stop: stop.clone(),
            _task: Task::ready(()),
        };
        assert!(!stop.load(Ordering::SeqCst));
        drop(asking);
        assert!(stop.load(Ordering::SeqCst));
    }
}
