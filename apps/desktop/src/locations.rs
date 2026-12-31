//! Locations: the screen with their tree, in the collection's place, and the dialogs that make,
//! rename, move and delete one, or put an item in one. See record 0007.
//!
//! A dialog saves one change, through `CollectionRows::change_location`, and stays until that is done.

use gpui_kit::base::{
    TestSupportExt,
    actions::{SelectDown, SelectFirst, SelectLast, SelectPageDown, SelectPageUp, SelectUp},
};
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputState},
    label::Label,
    scroll::ScrollableElement as _,
    table::TableState,
    v_flex,
};
use gpui_kit::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement, Rems, Render, Role, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Task, UniformListScrollHandle, Window,
    div, prelude::FluentBuilder as _, uniform_list,
};
use scanner_storage::locations::Location;

use crate::app::DIALOG_BUTTONS;
use crate::collection_table::{CollectionRows, LocationChange};
use crate::shelves_screen::alert;
use crate::tags::count;

/// The key context of a list of places (`app::bind_keys`).
pub const CONTEXT: &str = "Places";
/// One place; it grows with the text.
const ROW: Rems = Rems(2.);
/// Places deeper than this are drawn no further in, so that there is room for their names.
const DEEPEST: usize = 8;

/// The element IDs of a list, its rows, their names and their numbers of items. One can be shown behind another.
type Ids = [&'static str; 4];

struct Line {
    /// `None` for the line above the tree.
    id: Option<String>,
    name: SharedString,
    said: SharedString,
    depth: usize,
    items: usize,
}

/// A tree of places to choose one from, by keys or by pointer.
struct Places {
    ids: Ids,
    /// A line above the tree, which stands for no place.
    none: Option<&'static str>,
    /// `None` until they are read.
    lines: Option<Vec<Line>>,
    /// Kept by ID, so that it stays chosen wherever it goes.
    chosen: Option<Option<String>>,
    /// Where the chosen one was, for when it is gone.
    at: usize,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl Places {
    fn new(ids: Ids, none: Option<&'static str>, cx: &mut Context<Self>) -> Self {
        Self {
            ids,
            none,
            lines: None,
            chosen: None,
            at: 0,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// If the chosen one isn't there any more, the one in its place is chosen.
    fn show(&mut self, places: &[Location], cx: &mut Context<Self>) {
        let names: std::collections::HashMap<_, _> =
            places.iter().map(|p| (&p.id, &p.name)).collect();
        let none = self.none.map(|name| Line {
            id: None,
            name: name.into(),
            said: name.into(),
            depth: 0,
            items: 0,
        });
        let lines = places.iter().map(|place| {
            let parent = place.parent.as_ref().and_then(|id| names.get(id));
            let parent = parent.map_or(String::new(), |name| format!(", in {name}"));
            Line {
                id: Some(place.id.clone()),
                name: place.name.clone().into(),
                said: format!("{}{parent}, {}", place.name, count(place.items)).into(),
                depth: place.depth,
                items: place.items,
            }
        });
        let lines: Vec<_> = none.into_iter().chain(lines).collect();
        let last = lines.len().checked_sub(1);
        self.lines = Some(lines);
        if self.chosen.is_some() {
            match (self.place(), last) {
                (Some(ix), _) => self.choose(ix, cx),
                (None, Some(last)) => self.choose(self.at.min(last), cx),
                (None, None) => self.chosen = None,
            }
        }
        cx.notify();
    }

    fn lines(&self) -> &[Line] {
        self.lines.as_deref().unwrap_or_default()
    }

    fn place(&self) -> Option<usize> {
        let chosen = self.chosen.as_ref()?;
        self.lines().iter().position(|line| line.id == *chosen)
    }

    /// Chooses the place with this ID, if it is there.
    fn choose_id(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if let Some(ix) = self.lines().iter().position(|line| line.id == id) {
            self.choose(ix, cx);
        }
    }

    fn choose(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.chosen = self.lines().get(ix).map(|line| line.id.clone());
        self.at = ix;
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Chooses the place that a key leads to, given the chosen one's place and the last place.
    fn go(&mut self, to: impl FnOnce(usize, usize) -> usize, cx: &mut Context<Self>) {
        if let Some(last) = self.lines().len().checked_sub(1) {
            // With none chosen, every key but End starts at the top.
            let ix = match self.place() {
                Some(ix) => to(ix, last),
                None if to(0, last) == last => last,
                None => 0,
            };
            self.choose(ix.min(last), cx);
        }
    }

    /// How many whole places are in view, at least one.
    fn page(&self, window: &Window) -> usize {
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        ((height / ROW.to_pixels(window.rem_size())) as usize).max(1)
    }

    fn row(view: &Entity<Self>, ix: usize, cx: &App) -> impl IntoElement + use<> {
        let this = view.read(cx);
        let line = &this.lines()[ix];
        let is_chosen = this.chosen.as_ref() == Some(&line.id);
        let [_, row, name, items] = this.ids;
        let view = view.clone();
        h_flex()
            .id((row, ix))
            .role(Role::TreeItem)
            .test_support()
            .aria_label(line.said.clone())
            .aria_level(line.depth + 1)
            .aria_selected(is_chosen)
            .when(is_chosen, |row| {
                row.aria_active_descendant().bg(cx.theme().list_active)
            })
            .w_full()
            .h(ROW)
            .pr_2()
            .pl(gpui_kit::rems(0.5 + line.depth.min(DEEPEST) as f32))
            .child(
                div()
                    .id((name, ix))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(line.name.clone()),
            )
            .when(line.items > 0, |row| {
                row.child(
                    Label::new(line.items.to_string())
                        .id((items, ix))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .on_click(move |_, _, cx| view.update(cx, |this, cx| this.choose(ix, cx)))
    }
}

impl Render for Places {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (view, ring) = (cx.entity(), cx.theme().ring);
        let count = self.lines().len();
        div()
            .id(self.ids[0])
            .role(Role::Tree)
            .test_support()
            .aria_label("Locations")
            .size_full()
            .relative()
            .border_1()
            .border_color(cx.theme().border)
            .focus_visible(move |list| list.border_color(ring))
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(
                cx.listener(|this, _: &SelectUp, _, cx| this.go(|ix, _| ix.saturating_sub(1), cx)),
            )
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.go(|ix, _| ix + 1, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.go(|_, _| 0, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.go(|_, last| last, cx)))
            .on_action(cx.listener(|this, _: &SelectPageUp, window, cx| {
                let page = this.page(window);
                this.go(|ix, _| ix.saturating_sub(page), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageDown, window, cx| {
                let page = this.page(window);
                this.go(|ix, _| ix + page, cx)
            }))
            .when(count > 0, |list| {
                list.child(
                    uniform_list("rows", count, move |range, _, cx| {
                        range.map(|ix| Self::row(&view, ix, cx)).collect()
                    })
                    .size_full()
                    .track_scroll(&self.scroll),
                )
            })
            .vertical_scrollbar(&self.scroll)
    }
}

/// What a dialog is about.
#[derive(Clone)]
enum What {
    /// A new place, in this one or at the top.
    Make(Option<String>),
    Rename(String),
    Move(String),
    Delete(String),
    /// Where the item with this ID is.
    Put(String),
}

/// The dialog that is open, or was the last.
struct Ask {
    what: What,
    title: SharedString,
    text: Option<SharedString>,
    name: Option<Entity<InputState>>,
    choices: Option<Entity<Places>>,
    saving: bool,
    error: Option<SharedString>,
}

pub struct LocationsScreen {
    table: Entity<TableState<CollectionRows>>,
    /// `None` until they are read.
    tree: Option<Vec<Location>>,
    places: Entity<Places>,
    /// What the tree was read after.
    version: Option<(u64, u64)>,
    reading: Option<Task<()>>,
    ask: Option<Ask>,
    error: Option<SharedString>,
    _chosen: Subscription,
}

impl LocationsScreen {
    pub fn new(table: Entity<TableState<CollectionRows>>, cx: &mut Context<Self>) -> Self {
        let places =
            cx.new(|cx| Places::new(["places", "place", "place-label", "place-count"], None, cx));
        Self {
            table,
            tree: None,
            _chosen: cx.observe(&places, |_, _, cx| cx.notify()),
            places,
            version: None,
            reading: None,
            ask: None,
            error: None,
        }
    }

    /// The screen is shown: takes the keys, and forgets what went wrong the last time.
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        window.focus(&self.focus_handle(cx), cx);
        self.read(cx);
    }

    /// Reads the tree again if the library has changed since. Call it while the screen is shown.
    pub fn follow(&mut self, cx: &mut Context<Self>) {
        if self.version != Some(self.table.read(cx).delegate().details_version()) {
            self.read(cx);
        }
    }

    /// The latest read wins.
    fn read(&mut self, cx: &mut Context<Self>) {
        let (version, read) = self.table.update(cx, |table, cx| {
            let data = table.delegate();
            (data.details_version(), data.locations(None, cx))
        });
        self.version = Some(version);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok((tree, _)) => {
                        this.places.update(cx, |places, cx| places.show(&tree, cx));
                        this.tree = Some(tree);
                    }
                    Err(message) => this.error = Some(message.into()),
                }
                cx.notify();
            });
        }));
    }

    fn tree(&self) -> &[Location] {
        self.tree.as_deref().unwrap_or_default()
    }

    fn chosen(&self, cx: &App) -> Option<&Location> {
        let id = self.places.read(cx).chosen.as_ref()?.as_ref()?;
        self.tree().iter().find(|place| place.id == *id)
    }

    /// The name field of the dialog.
    #[cfg(all(test, feature = "ui-tests"))]
    pub fn name_field(&self) -> Option<Entity<InputState>> {
        self.ask.as_ref()?.name.clone()
    }

    fn make(&mut self, parent: Option<Location>, window: &mut Window, cx: &mut Context<Self>) {
        let title = match &parent {
            Some(parent) => format!("New location in “{}”", parent.name),
            None => "New location".into(),
        };
        let name = cx.new(|cx| InputState::new(window, cx));
        let what = What::Make(parent.map(|parent| parent.id));
        self.open(what, title, None, Some(name), None, window, cx);
    }

    fn rename(&mut self, place: Location, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx));
        name.update(cx, |name, cx| name.set_value(place.name, window, cx));
        let title = "Rename location".into();
        self.open(
            What::Rename(place.id),
            title,
            None,
            Some(name),
            None,
            window,
            cx,
        );
    }

    /// Asks where a place is to go. Itself and what is in it aren't offered.
    fn move_place(&mut self, place: Location, window: &mut Window, cx: &mut Context<Self>) {
        let (mut offered, mut inside) = (Vec::new(), false);
        for other in self.tree() {
            // What is in a place follows it, and is deeper.
            inside = other.id == place.id || inside && other.depth > place.depth;
            if !inside {
                offered.push(other.clone());
            }
        }
        let choices = Self::choices("Top level", cx);
        choices.update(cx, |choices, cx| {
            choices.show(&offered, cx);
            choices.choose_id(place.parent, cx);
        });
        let title = format!("Move “{}” to", place.name);
        self.open(
            What::Move(place.id),
            title,
            None,
            None,
            Some(choices),
            window,
            cx,
        );
    }

    fn delete(&mut self, place: Location, window: &mut Window, cx: &mut Context<Self>) {
        let is_inside = |other: &&Location| other.parent.as_ref() == Some(&place.id);
        let inside = self.tree().iter().filter(is_inside).count();
        let up = (self.tree().iter())
            .find(|other| place.parent.as_ref() == Some(&other.id))
            .map(|up| up.name.as_str());
        let text = Some(deletion(&place.name, inside, place.items, up).into());
        let title = "Delete location?".into();
        self.open(What::Delete(place.id), title, text, None, None, window, cx);
    }

    /// Asks where an item is.
    pub fn put(&mut self, item: String, window: &mut Window, cx: &mut Context<Self>) {
        let choices = Self::choices("No location", cx);
        let read = (self.table).update(cx, |table, cx| {
            table.delegate().locations(Some(item.clone()), cx)
        });
        let shown = choices.clone();
        let title = "Location".into();
        self.open(
            What::Put(item),
            title,
            None,
            None,
            Some(choices),
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Only for the dialog that asked.
                let ask = this.ask.as_mut();
                let Some(ask) = ask.filter(|ask| ask.choices.as_ref() == Some(&shown)) else {
                    return;
                };
                match read {
                    Ok((tree, location)) => {
                        if tree.is_empty() {
                            let said = "You have no locations yet. Make one with Locations, in the sidebar.";
                            ask.text = Some(said.into());
                        }
                        shown.update(cx, |choices, cx| {
                            choices.show(&tree, cx);
                            choices.choose_id(location, cx);
                        });
                    }
                    Err(message) => ask.error = Some(message.into()),
                }
                window.refresh();
            });
        })
        .detach();
    }

    fn choices(none: &'static str, cx: &mut Context<Self>) -> Entity<Places> {
        let ids = ["place-choices", "choice", "choice-label", "choice-count"];
        cx.new(|cx| Places::new(ids, Some(none), cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn open(
        &mut self,
        what: What,
        title: String,
        text: Option<SharedString>,
        name: Option<Entity<InputState>>,
        choices: Option<Entity<Places>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_delete = matches!(what, What::Delete(_));
        let label = match what {
            What::Make(_) => "Create",
            What::Rename(_) => "Rename",
            What::Move(_) => "Move",
            What::Delete(_) => "Delete",
            What::Put(_) => "Save",
        };
        let focus = name.as_ref().map(|name| name.focus_handle(cx)).or(choices
            .as_ref()
            .map(|choices| choices.read(cx).focus.clone()));
        self.ask = Some(Ask {
            what,
            title: title.into(),
            text,
            name,
            choices,
            saving: false,
            error: None,
        });
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let (save, enter) = (view.clone(), view.clone());
            let (cancel, escape) = (view.clone(), view.clone());
            // A click beside it would lose what you typed.
            let dialog = dialog.overlay_closable(false);
            let Some(ask) = &view.read(cx).ask else {
                return dialog;
            };
            // A small window at a large text size has room for a few.
            let height =
                (ROW.to_pixels(window.rem_size()) * 8.).min(window.viewport_size().height * 0.4);
            dialog
                .title(Label::new(ask.title.clone()).id("place-dialog-title"))
                .child(
                    v_flex()
                        .gap_3()
                        .children(
                            (ask.text.clone())
                                .map(|text| Label::new(text).id("place-text").text_sm()),
                        )
                        .children(ask.name.as_ref().map(|name| {
                            v_flex()
                                .gap_1()
                                .child(Label::new("Name").text_sm())
                                .child(Input::new(name).id("place-name").aria_label("Name"))
                        }))
                        .children(
                            (ask.choices.clone()).map(|choices| div().h(height).child(choices)),
                        )
                        .children(
                            (ask.error.clone()).map(|message| alert("place-error", message, cx)),
                        ),
                )
                .footer(
                    h_flex()
                        .key_context(DIALOG_BUTTONS)
                        .gap_2()
                        .justify_end()
                        .child(Button::new("place-cancel").label("Cancel").on_click(
                            move |_, window, cx| {
                                if !cancel.read(cx).is_saving() {
                                    window.close_dialog(cx);
                                }
                            },
                        ))
                        .child(
                            Button::new("place-save")
                                .when(is_delete, |button| button.danger())
                                .when(!is_delete, |button| button.primary())
                                .label(label)
                                .on_click(move |_, window, cx| {
                                    save.update(cx, |this, cx| this.save(window, cx));
                                }),
                        ),
                )
                // Enter saves, but deletes nothing. The dialog closes itself once that has worked.
                .on_ok(move |_, window, cx| {
                    enter.update(cx, |this, cx| {
                        let name = this.ask.as_ref().and_then(|ask| ask.name.clone());
                        let is_composing =
                            name.is_some_and(|name| name.update(cx, |name, _| name.is_composing()));
                        if !is_delete && !is_composing {
                            this.save(window, cx);
                        }
                    });
                    false
                })
                // While it is saving the dialog stays, so there is somewhere to say if that fails.
                .on_cancel(move |_, _, cx| !escape.read(cx).is_saving())
        });
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
    }

    fn is_saving(&self) -> bool {
        self.ask.as_ref().is_some_and(|ask| ask.saving)
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.ask.as_mut().filter(|ask| !ask.saving) else {
            return;
        };
        // The dialog isn't drawn with this view.
        window.refresh();
        let name = ask.name.as_ref().map(|name| name.read(cx).value());
        let name = name.unwrap_or_default().trim().to_string();
        if ask.name.is_some() && name.is_empty() {
            ask.error = Some("Enter a name for the location.".into());
            return;
        }
        let chosen = ask
            .choices
            .as_ref()
            .map(|list| list.read(cx).chosen.clone());
        let change = match (ask.what.clone(), chosen.flatten()) {
            (What::Make(parent), _) => LocationChange::Make { name, parent },
            (What::Rename(location), _) => LocationChange::Rename { location, name },
            (What::Delete(location), _) => LocationChange::Delete(location),
            (What::Move(location), Some(parent)) => LocationChange::Move { location, parent },
            (What::Put(item), Some(location)) => LocationChange::Put { item, location },
            // Nothing is chosen, as when the item's own place is gone.
            (What::Move(_) | What::Put(_), None) => return,
        };
        (ask.saving, ask.error) = (true, None);
        let saving = (self.table).update(cx, |table, cx| {
            table.delegate_mut().change_location(change, cx)
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match saved {
                    Ok(made) => {
                        // `ask` stays, saving, or the dialog would be empty while it fades out.
                        window.close_dialog(cx);
                        if made.is_some() {
                            // It is in the tree once that is read.
                            this.places
                                .update(cx, |places, _| places.chosen = Some(made));
                        }
                        this.read(cx);
                    }
                    Err(message) => {
                        if let Some(ask) = &mut this.ask {
                            (ask.saving, ask.error) = (false, Some(message.into()));
                        }
                    }
                }
                window.refresh();
            });
        })
        .detach();
    }

    /// A button for the chosen place.
    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        said: &'static str,
        ask: impl Fn(&mut Self, Location, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .small()
            .label(label)
            .accessibility_label(said)
            .disabled(self.chosen(cx).is_none())
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(place) = this.chosen(cx).cloned() {
                    ask(this, place, window, cx);
                }
            }))
    }
}

/// The question before a place is deleted, and what becomes of what is in it.
fn deletion(name: &str, inside: usize, items: usize, up: Option<&str>) -> String {
    let up = up.map_or("the top level".into(), |name| format!("“{name}”"));
    let inside = match inside {
        0 => String::new(),
        1 => format!(" The location in it will move to {up}."),
        n => format!(" The {n} locations in it will move to {up}."),
    };
    let items = match items {
        0 => String::new(),
        1 => " The item in it will have no location, but it will not be deleted.".into(),
        n => format!(" The {n} items in it will have no location, but they will not be deleted."),
    };
    format!("“{name}” will be deleted.{inside}{items}")
}

impl Focusable for LocationsScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.places.read(cx).focus.clone()
    }
}

impl Render for LocationsScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = h_flex()
            .flex_wrap()
            .gap_1()
            .child(
                Button::new("make-place")
                    .small()
                    .label("New location")
                    .on_click(cx.listener(|this, _, window, cx| this.make(None, window, cx))),
            )
            .child(self.button(
                "place-inside",
                "Add inside",
                "Make a location in this one",
                |this, place, window, cx| this.make(Some(place), window, cx),
                cx,
            ))
            .child(self.button(
                "place-rename",
                "Rename",
                "Rename this location",
                Self::rename,
                cx,
            ))
            .child(self.button(
                "place-move",
                "Move…",
                "Move this location",
                Self::move_place,
                cx,
            ))
            .child(self.button(
                "place-delete",
                "Delete",
                "Delete this location",
                Self::delete,
                cx,
            ));
        let is_empty = self.tree.as_ref().is_some_and(Vec::is_empty);
        v_flex()
            .size_full()
            .px_5()
            .pb_4()
            .gap_2()
            .child(buttons)
            .children((self.error.clone()).map(|message| alert("places-failed", message, cx)))
            .when(is_empty, |screen| {
                let said = "No locations yet. Make one for a room, a shelf, a box or a slot.";
                screen.child(Label::new(said).id("places-empty").text_sm())
            })
            .child(div().flex_1().min_h_0().child(self.places.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::deletion;

    #[test]
    fn the_question_says_what_becomes_of_what_is_in_it() {
        assert_eq!(
            deletion("Box", 0, 0, Some("Attic")),
            "“Box” will be deleted."
        );
        assert_eq!(
            deletion("Box", 1, 2, Some("Attic")),
            "“Box” will be deleted. The location in it will move to “Attic”. The 2 items in it will have no location, but they will not be deleted."
        );
        assert_eq!(
            deletion("Box", 3, 1, None),
            "“Box” will be deleted. The 3 locations in it will move to the top level. The item in it will have no location, but it will not be deleted."
        );
    }
}
