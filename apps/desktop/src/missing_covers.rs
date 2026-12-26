//! Looking for the covers that items don't have, for one of them or for all. It is asked for, never done
//! by itself, and only while lookups are on. What is asked is in `scanner_domain::lookup::Coverless`; a
//! cover is written only where there still is none (`media_items::set_missing_cover`).

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Weak};

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, Sizable as _, button::Button, h_flex, label::Label, switch::Switch,
    table::TableState, v_flex,
};
use gpui_kit::{
    Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement, Render,
    Role, StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _,
};
use scanner_domain::lookup::{Coverless, Source, Trouble};
use scanner_integrations::Services;
use scanner_storage::Database;

use crate::collection_table::CollectionRows;
use crate::scan::{Asking, went_wrong};

/// The user turned lookups on or off here. It is the switch of the Scan screen.
pub struct TurnLookups(pub bool);

struct Run {
    /// The one item it is for, if not for all.
    only: Option<String>,
    left: VecDeque<Coverless>,
    total: usize,
    /// How many have been asked about, and what came of them. A cover that came from elsewhere meanwhile
    /// is only in the first.
    done: usize,
    found: usize,
    none: usize,
    unreadable: usize,
    asking: Option<Asking>,
}

/// What came of the last run.
struct Said {
    only: Option<String>,
    text: String,
    is_wrong: bool,
}

pub struct MissingCovers {
    table: Entity<TableState<CollectionRows>>,
    pub services: Arc<Services>,
    is_online: bool,
    /// The library that all this is of.
    library: Option<Weak<Database>>,
    /// How many items have no cover and can be looked for, and how many can't.
    counted: Option<Result<(usize, usize), String>>,
    run: Option<Run>,
    said: Option<Said>,
    /// The items that were asked about in vain. The others come first the next time.
    asked: HashSet<String>,
    _reads: Subscription,
}

impl EventEmitter<TurnLookups> for MissingCovers {}

fn count(count: usize, one: &str, more: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { more })
}

impl Run {
    /// What came of it. `stopped` says why it didn't come to its end, if it didn't.
    fn said(&self, stopped: Option<&str>) -> String {
        if self.only.is_some() {
            return match stopped {
                Some(why) => why.into(),
                None if self.found > 0 => "A cover was found.".into(),
                None if self.unreadable > 0 => "The answer couldn't be read.".into(),
                None => "No cover that is certainly of this item was found.".into(),
            };
        }
        let mut said: Vec<String> = stopped.map(Into::into).into_iter().collect();
        said.push(match self.found {
            0 => "No cover was found.".into(),
            found => format!("{} found.", count(found, "cover was", "covers were")),
        });
        if self.none > 0 {
            said.push(format!(
                "For {} there was none.",
                count(self.none, "item", "items")
            ));
        }
        if self.unreadable > 0 {
            let items = count(self.unreadable, "item", "items");
            said.push(format!("For {items} the answer couldn't be read."));
        }
        let left = self.total - self.done;
        if left > 0 {
            said.push(format!(
                "{} asked about.",
                count(left, "item wasn't", "items weren't")
            ));
        }
        said.join(" ")
    }
}

impl MissingCovers {
    pub fn new(
        table: Entity<TableState<CollectionRows>>,
        services: Arc<Services>,
        cx: &mut Context<Self>,
    ) -> Self {
        let reads = cx.observe(&table, |missing, _, cx| missing.follow_library(cx));
        Self {
            table,
            services,
            is_online: false,
            library: None,
            counted: None,
            run: None,
            said: None,
            asked: HashSet::new(),
            _reads: reads,
        }
    }

    /// Lets go of everything if another library was opened, so that nothing is written to that one.
    fn follow_library(&mut self, cx: &mut Context<Self>) {
        let library = self.table.read(cx).delegate().library();
        let is_same = match (&library, &self.library) {
            (Some(now), Some(before)) => now.ptr_eq(before),
            (None, None) => true,
            _ => false,
        };
        if !is_same {
            self.library = library;
            (self.counted, self.run, self.said) = (None, None, None);
            cx.notify();
        }
    }

    pub fn set_online(&mut self, on: bool, cx: &mut Context<Self>) {
        self.is_online = on;
        if !on {
            self.stop(cx);
        }
        cx.notify();
    }

    pub fn is_online(&self) -> bool {
        self.is_online
    }

    pub fn is_looking(&self) -> bool {
        self.run.is_some()
    }

    /// What is to be said of looking for this one item's cover, and whether it went wrong.
    pub fn said_of(&self, id: &str) -> Option<(&str, bool)> {
        let is_it = |only: &Option<String>| only.as_deref() == Some(id);
        if self.run.as_ref().is_some_and(|run| is_it(&run.only)) {
            return Some(("Looking for a cover…", false));
        }
        let said = self.said.as_ref().filter(|said| is_it(&said.only))?;
        Some((&said.text, said.is_wrong))
    }

    /// Counts the items without a cover. It asks nobody.
    pub fn count(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = self.table.read(cx).delegate().without_cover(cx) else {
            return;
        };
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let missing = reading.await;
            let _ = this.update(cx, |this, cx| {
                let is_same = match (&library, &this.library) {
                    (Some(then), Some(now)) => then.ptr_eq(now),
                    _ => false,
                };
                if is_same {
                    this.counted = Some(missing.map(|m| (m.items.len(), m.others)));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Looks for the cover of one item, or of all that have none.
    pub fn look(&mut self, only: Option<String>, cx: &mut Context<Self>) {
        if !self.is_online || self.run.is_some() {
            return;
        }
        let Some(reading) = self.table.read(cx).delegate().without_cover(cx) else {
            return;
        };
        self.said = None;
        let task = cx.spawn(async move |this, cx| {
            let missing = reading.await;
            let _ = this.update(cx, |this, cx| {
                let Some(run) = &mut this.run else {
                    return;
                };
                let mut items = match missing {
                    Ok(missing) => missing.items,
                    Err(message) => return this.end(Some(message), true, cx),
                };
                items.retain(|item| run.only.as_ref().is_none_or(|only| *only == item.id));
                items.sort_by_key(|item| this.asked.contains(&item.id));
                run.total = items.len();
                run.left = items.into();
                this.next(cx);
            });
        });
        self.run = Some(Run {
            only,
            left: VecDeque::new(),
            total: 0,
            done: 0,
            found: 0,
            none: 0,
            unreadable: 0,
            asking: Some(Asking {
                stop: Default::default(),
                _task: task,
            }),
        });
        cx.notify();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.end(Some("Stopped.".into()), false, cx);
    }

    /// Asks about the next item. Every request passes here.
    fn next(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        let Some(item) = run.left.pop_front() else {
            return self.end(None, false, cx);
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (services, stopping) = (self.services.clone(), stop.clone());
        let task = cx.spawn(async move |this, cx| {
            let (id, source) = (item.id.clone(), item.source);
            let asked = cx
                .background_executor()
                .spawn(async move { services.cover(&item, &stopping) });
            let answer = asked.await;
            let saving = this.update(cx, |this, cx| {
                let address = answer.as_ref().ok()?.clone()?;
                let table = this.table.read(cx).delegate();
                table.set_missing_cover(id.clone(), address, cx)
            });
            let saved = match saving {
                Ok(Some(saving)) => Some(saving.await),
                _ => None,
            };
            let _ = this.update(cx, |this, cx| this.answered(id, source, answer, saved, cx));
        });
        run.asking = Some(Asking { stop, _task: task });
        cx.notify();
    }

    fn answered(
        &mut self,
        id: String,
        source: Source,
        answer: Result<Option<String>, Trouble>,
        saved: Option<Result<bool, String>>,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = &mut self.run else {
            return;
        };
        match (answer, saved) {
            (_, Some(Ok(true))) => run.found += 1,
            (_, Some(Err(message))) => {
                let why = format!("A cover couldn't be saved: {message}.");
                return self.end(Some(why), true, cx);
            }
            // It has one by now, or has gone.
            (Ok(Some(_)), _) => {}
            (Ok(None), _) => {
                tracing::info!(item = %id, "no cover was found");
                run.none += 1;
                self.asked.insert(id);
            }
            (Err(Trouble::Unreadable), _) => {
                tracing::warn!(item = %id, "the answer about a cover couldn't be read");
                run.unreadable += 1;
                self.asked.insert(id);
            }
            (Err(trouble), _) => {
                tracing::warn!(
                    source = source.name(),
                    ?trouble,
                    "no cover could be asked for"
                );
                let service = match source {
                    Source::MusicBrainz => "MusicBrainz or the Cover Art Archive",
                    Source::OpenLibrary => source.label(),
                };
                let why = went_wrong(service, &trouble, "look for covers");
                return self.end(Some(why), true, cx);
            }
        }
        run.done += 1;
        self.next(cx);
    }

    /// Ends the run, and shows the covers that were found.
    fn end(&mut self, why: Option<String>, is_wrong: bool, cx: &mut Context<Self>) {
        let Some(run) = self.run.take() else {
            return;
        };
        self.said = Some(Said {
            text: run.said(why.as_deref()),
            is_wrong,
            only: run.only,
        });
        if run.found > 0 {
            self.table
                .update(cx, |table, cx| table.delegate_mut().read_again(cx));
        }
        self.count(cx);
        cx.notify();
    }
}

impl Render for MissingCovers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (counted, can_look) = match &self.counted {
            None => ("Counting the items without a cover…".into(), 0),
            Some(Err(message)) => (message.clone(), 0),
            Some(Ok((0, 0))) => (
                "Every item in your collection and wishlist has a cover.".into(),
                0,
            ),
            Some(Ok((items, others))) => {
                let mut said = count(
                    items + others,
                    "item in your collection and wishlist has no cover.",
                    "items in your collection and wishlist have no cover.",
                );
                if *others > 0 {
                    let which = match items {
                        0 => "None of them can".into(),
                        _ => format!("{others} of them can't"),
                    };
                    said += &format!(" {which} be looked for yet: only music and books can.");
                }
                (said, *items)
            }
        };
        let progress = self.run.as_ref().map(|run| match run.total {
            0 => "Looking…".to_string(),
            total => format!(
                "Looking for {} of {total}… {} found.",
                (run.done + 1).min(total),
                run.found
            ),
        });
        let said = self.said.as_ref().filter(|said| said.only.is_none());
        let line = |id: &'static str, text: String| {
            div()
                .id(id)
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .child(Label::new(text).text_sm())
        };
        v_flex()
            .w_full()
            .gap_2()
            .items_start()
            .child(Label::new("Missing covers"))
            .child(line("missing-covers", counted))
            .child(
                Switch::new("missing-online")
                    .label("Look up barcodes online")
                    .checked(self.is_online)
                    .on_change(cx.listener(|_, on: &bool, _, cx| cx.emit(TurnLookups(*on)))),
            )
            .when(self.is_online && self.run.is_none() && can_look > 0, |view| {
                view.child(
                    Button::new("missing-look")
                        .small()
                        .label(format!("Look for {}", count(can_look, "cover", "covers")))
                        .on_click(cx.listener(|missing, _, _, cx| missing.look(None, cx))),
                )
            })
            .children(progress.map(|progress| {
                h_flex()
                    .gap_2()
                    .child(line("missing-progress", progress))
                    .child(
                        Button::new("missing-stop")
                            .small()
                            .label("Stop")
                            .on_click(cx.listener(|missing, _, _, cx| missing.stop(cx))),
                    )
            }))
            .children(said.map(|said| {
                div()
                    .id("missing-said")
                    .role(if said.is_wrong { Role::Alert } else { Role::Status })
                    .test_support()
                    .aria_label(said.text.clone())
                    .child(
                        Label::new(said.text.clone())
                            .text_sm()
                            .when(said.is_wrong, |text| text.text_color(cx.theme().danger)),
                    )
            }))
            // After what comes of it, so that it doesn't push that out of sight.
            .child(
                Label::new(
                    "To look for a cover, the app sends the item's MusicBrainz ID, its barcode or its title: to MusicBrainz and the Cover Art Archive for music, and to Open Library for a book. It takes a cover only if it is certainly of that item, and never replaces one.",
                )
                .text_sm(),
            )
    }
}
