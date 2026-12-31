//! The Shelves screen, in the collection's place: every shelf, and the items of the open one in order.
//! Shelves are made, renamed and deleted here, and items are moved. See record 0007.

use std::{cmp::Ordering, collections::VecDeque};

use gpui_kit::base::{
    TestSupportExt,
    actions::{SelectDown, SelectFirst, SelectLast, SelectPageDown, SelectPageUp, SelectUp},
};
use gpui_kit::component::{
    ActiveTheme, Disableable, IconName, Selectable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputState},
    label::Label,
    scroll::ScrollableElement as _,
    table::TableState,
    v_flex,
};
use gpui_kit::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement, Rems, Render, Role, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled, Task, UniformListScrollHandle, Window,
    actions, div, prelude::FluentBuilder as _, uniform_list,
};
use scanner_storage::shelves::{OnShelf, Shelf};

use crate::app::DIALOG_BUTTONS;
use crate::collection_table::{CollectionRows, ShelfChange};
use crate::scan::describe;
use crate::tags::count;

/// The key context of the shelf's items (`app::bind_keys`).
pub const CONTEXT: &str = "ShelfItems";
/// One item; it grows with the text.
const ROW: Rems = Rems(2.);

actions!(shelves, [MoveUp, MoveDown]);

/// The item with this ID is to be shown in the collection.
pub struct ShowItem(pub String);

/// What was moved or taken off is saved, or it couldn't be, for this reason.
pub struct Saved {
    pub failure: Option<SharedString>,
}

/// An item on its way to another place on its shelf. It is drawn beside the pointer.
#[derive(Clone)]
struct Dragged {
    item: String,
    from: usize,
    said: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .text_sm()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.said.clone())
    }
}

/// The dialog that makes a shelf or renames one.
struct Form {
    /// The shelf to rename, or `None` for a new one.
    shelf: Option<String>,
    name: Entity<InputState>,
    description: Entity<InputState>,
    saving: bool,
    error: Option<SharedString>,
}

pub struct ShelvesScreen {
    table: Entity<TableState<CollectionRows>>,
    /// `None` until they are read.
    shelves: Option<Vec<Shelf>>,
    /// The shelf that is wanted open. If it is gone, the first one is.
    open: Option<String>,
    /// The items of the shelf with this ID.
    contents: Option<(String, Vec<OnShelf>)>,
    /// The chosen item, by ID, so that it stays chosen when it moves.
    chosen: Option<String>,
    /// What `contents` were read after.
    version: Option<(u64, u64)>,
    reading: Option<Task<()>>,
    /// What was moved or taken off is shown at once, and saved in turn: each depends on the one before.
    queue: VecDeque<ShelfChange>,
    is_saving: bool,
    form: Option<Form>,
    error: Option<SharedString>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<ShowItem> for ShelvesScreen {}
impl EventEmitter<Saved> for ShelvesScreen {}

impl ShelvesScreen {
    pub fn new(table: Entity<TableState<CollectionRows>>, cx: &mut Context<Self>) -> Self {
        Self {
            table,
            shelves: None,
            open: None,
            contents: None,
            chosen: None,
            version: None,
            reading: None,
            queue: VecDeque::new(),
            is_saving: false,
            form: None,
            error: None,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// The screen is shown: takes the keys, and forgets what went wrong the last time.
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        window.focus(&self.focus, cx);
        self.read(cx);
    }

    /// Reads the shelves again if the library has changed since. Call it while the screen is shown.
    pub fn follow(&mut self, cx: &mut Context<Self>) {
        if self.version != Some(self.table.read(cx).delegate().details_version()) {
            self.read(cx);
        }
    }

    /// The latest read wins, and none while the queue is being saved: it might miss the last change.
    fn read(&mut self, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        let open = self.open.clone();
        let (version, read) = self.table.update(cx, |table, cx| {
            let data = table.delegate();
            (data.details_version(), data.shelves_and_items(open, cx))
        });
        self.version = Some(version);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok((shelves, contents)) => {
                        this.open = contents.as_ref().map(|(shelf, _)| shelf.clone());
                        this.shelves = Some(shelves);
                        this.contents = contents;
                    }
                    Err(message) => this.error = Some(message.into()),
                }
                cx.notify();
            });
        }));
    }

    fn open_shelf(&mut self, shelf: String, cx: &mut Context<Self>) {
        if self.open.as_ref() != Some(&shelf) {
            self.open = Some(shelf);
            (self.chosen, self.error) = (None, None);
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        // Not only when another is opened: what is being saved may have kept it from being read.
        self.read(cx);
        cx.notify();
    }

    /// The items of the open shelf, once they are read.
    fn items(&self) -> &[OnShelf] {
        match &self.contents {
            Some((shelf, items)) if self.open.as_ref() == Some(shelf) => items,
            _ => &[],
        }
    }

    /// Where the chosen item is.
    fn place(&self) -> Option<usize> {
        let chosen = self.chosen.as_ref()?;
        self.items().iter().position(|item| item.id == *chosen)
    }

    fn choose(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.chosen = self.items().get(ix).map(|item| item.id.clone());
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Chooses the item that a key leads to, given the chosen one's place and the last place.
    fn go(&mut self, to: impl FnOnce(usize, usize) -> usize, cx: &mut Context<Self>) {
        if let Some(last) = self.items().len().checked_sub(1) {
            // With none chosen, every key but End starts at the top.
            let ix = match self.place() {
                Some(ix) => to(ix, last),
                None if to(0, last) == last => last,
                None => 0,
            };
            self.choose(ix.min(last), cx);
        }
    }

    /// How many whole items are in view, at least one.
    fn page(&self, window: &Window) -> usize {
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        ((height / ROW.to_pixels(window.rem_size())) as usize).max(1)
    }

    /// Moves the chosen item by one place.
    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(ix) = self.place() else {
            return;
        };
        if down {
            self.move_item(ix, ix + 1, cx);
        } else if ix > 0 {
            self.move_item(ix, ix - 1, cx);
        }
    }

    /// Moves an item to another's place. It is shown there at once, and saved in its turn.
    fn move_item(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let count = self.items().len();
        let Some((shelf, items)) = &mut self.contents else {
            return;
        };
        if from == to || from >= count || to >= count {
            return;
        }
        let moved = items.remove(from);
        let item = moved.id.clone();
        items.insert(to, moved);
        let before = items.get(to + 1).map(|item| item.id.clone());
        let change = ShelfChange::Move {
            shelf: shelf.clone(),
            item: item.clone(),
            before,
        };
        self.chosen = Some(item);
        self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
        self.save_in_turn(change, cx);
    }

    /// Takes the chosen item off the shelf, and chooses the next one, or the last.
    fn take_off(&mut self, cx: &mut Context<Self>) {
        let (Some(ix), Some((shelf, items))) = (self.place(), &mut self.contents) else {
            return;
        };
        let change = ShelfChange::TakeOff {
            shelf: shelf.clone(),
            item: items.remove(ix).id,
        };
        let next = items.get(ix).or(items.last());
        self.chosen = next.map(|item| item.id.clone());
        self.save_in_turn(change, cx);
    }

    /// If one fails the rest are dropped, because they were made from an order that isn't there. The
    /// shelf is read again at the end.
    fn save_in_turn(&mut self, change: ShelfChange, cx: &mut Context<Self>) {
        self.queue.push_back(change);
        self.error = None;
        // What is being read is older than this change.
        self.reading = None;
        cx.notify();
        if self.is_saving {
            return;
        }
        self.is_saving = true;
        cx.spawn(async move |this, cx| {
            let mut failure = None;
            while let Ok(Some(saving)) = this.update(cx, |this, cx| {
                let next = this.queue.pop_front()?;
                Some(this.save(next, cx))
            }) {
                if let Err(message) = saving.await {
                    let _ = this.update(cx, |this, _| this.queue.clear());
                    failure = Some(SharedString::from(message));
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.is_saving = false;
                this.error = failure.clone();
                this.read(cx);
                cx.emit(Saved { failure });
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether something is shown that isn't saved yet.
    pub fn is_saving(&self) -> bool {
        self.is_saving
    }

    fn save(
        &self,
        change: ShelfChange,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<String>, String>> {
        let table = self.table.clone();
        table.update(cx, |table, cx| {
            table.delegate_mut().change_shelf(change, cx)
        })
    }

    /// The IDs of the items that are shown, in order.
    #[cfg(all(test, feature = "ui-tests"))]
    pub fn order(&self) -> Vec<&str> {
        self.items().iter().map(|item| item.id.as_str()).collect()
    }

    /// The name field of the dialog.
    #[cfg(all(test, feature = "ui-tests"))]
    pub fn name_field(&self) -> Option<Entity<InputState>> {
        Some(self.form.as_ref()?.name.clone())
    }

    /// MyMediaScanner's dialogs for a new shelf and, with the `shelf` to rename, for another name.
    fn open_form(&mut self, shelf: Option<Shelf>, window: &mut Window, cx: &mut Context<Self>) {
        let is_new = shelf.is_none();
        let name = cx.new(|cx| InputState::new(window, cx));
        if let Some(shelf) = &shelf {
            name.update(cx, |name, cx| {
                name.set_value(shelf.name.clone(), window, cx)
            });
        }
        self.form = Some(Form {
            shelf: shelf.map(|shelf| shelf.id),
            name: name.clone(),
            description: cx.new(|cx| InputState::new(window, cx)),
            saving: false,
            error: None,
        });
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (save, enter) = (view.clone(), view.clone());
            let (cancel, escape) = (view.clone(), view.clone());
            let title = if is_new { "New shelf" } else { "Rename shelf" };
            let dialog = dialog
                // A click beside it would lose what you typed.
                .overlay_closable(false)
                .title(Label::new(title).id("shelf-dialog-title"));
            let Some(form) = &view.read(cx).form else {
                return dialog;
            };
            let field = |label: &'static str, input: Input| {
                v_flex()
                    .gap_1()
                    .child(Label::new(label).text_sm())
                    .child(input.aria_label(label))
            };
            dialog
                .child(
                    v_flex()
                        .gap_3()
                        .child(field("Name", Input::new(&form.name).id("shelf-name")))
                        .when(is_new, |fields| {
                            fields.child(field(
                                "Description (optional)",
                                Input::new(&form.description).id("shelf-description"),
                            ))
                        })
                        .children(
                            form.error
                                .clone()
                                .map(|message| alert("shelf-error", message, cx)),
                        ),
                )
                .footer(
                    h_flex()
                        .key_context(DIALOG_BUTTONS)
                        .gap_2()
                        .justify_end()
                        .child(Button::new("shelf-cancel").label("Cancel").on_click(
                            move |_, window, cx| {
                                if !cancel.read(cx).is_form_saving() {
                                    window.close_dialog(cx);
                                }
                            },
                        ))
                        .child(
                            Button::new("shelf-save")
                                .primary()
                                .label(if is_new { "Create" } else { "Rename" })
                                .on_click(move |_, window, cx| {
                                    save.update(cx, |this, cx| this.save_form(window, cx));
                                }),
                        ),
                )
                // Enter saves, and the dialog closes itself once that has worked.
                .on_ok(move |_, window, cx| {
                    enter.update(cx, |this, cx| {
                        let is_composing = this.form.as_ref().is_some_and(|form| {
                            [&form.name, &form.description]
                                .iter()
                                .any(|field| field.update(cx, |field, _| field.is_composing()))
                        });
                        if !is_composing {
                            this.save_form(window, cx);
                        }
                    });
                    false
                })
                // While it is saving the dialog stays, so there is somewhere to say if that fails.
                .on_cancel(move |_, _, cx| !escape.read(cx).is_form_saving())
        });
        window.focus(&name.focus_handle(cx), cx);
    }

    fn is_form_saving(&self) -> bool {
        self.form.as_ref().is_some_and(|form| form.saving)
    }

    fn save_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|form| !form.saving) else {
            return;
        };
        // The dialog isn't drawn with this view.
        window.refresh();
        let name = form.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            form.error = Some("Enter a name for the shelf.".into());
            return;
        }
        (form.saving, form.error) = (true, None);
        let change = match form.shelf.clone() {
            Some(shelf) => ShelfChange::Rename { shelf, name },
            None => ShelfChange::Make {
                name,
                description: form.description.read(cx).value().to_string(),
            },
        };
        let saving = self.save(change, cx);
        cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match saved {
                    Ok(made) => {
                        this.form = None;
                        window.close_dialog(cx);
                        window.focus(&this.focus, cx);
                        if let Some(shelf) = made {
                            this.open_shelf(shelf, cx);
                        }
                    }
                    Err(message) => {
                        if let Some(form) = &mut this.form {
                            (form.saving, form.error) = (false, Some(message.into()));
                        }
                    }
                }
                window.refresh();
            });
        })
        .detach();
    }

    /// MyMediaScanner's question.
    fn confirm_delete(&mut self, shelf: &Shelf, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (shelf.id.clone(), shelf.name.clone());
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (view, id) = (view.clone(), id.clone());
            dialog
                .title(Label::new("Delete shelf?").id("delete-shelf-title"))
                .child(
                    Label::new(format!(
                        "“{name}” will be removed. The items on it will not be deleted."
                    ))
                    .id("delete-shelf-text")
                    .text_sm(),
                )
                .footer(
                    h_flex()
                        .key_context(DIALOG_BUTTONS)
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("delete-shelf-cancel")
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("delete-shelf-confirm")
                                .danger()
                                .label("Delete")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    view.update(cx, |this, cx| {
                                        this.save_in_turn(ShelfChange::Delete(id.clone()), cx);
                                        window.focus(&this.focus, cx);
                                    });
                                }),
                        ),
                )
        });
    }

    fn list(&self, shelves: &[Shelf], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let rows = shelves.iter().map(|shelf| {
            let is_open = self.open.as_ref() == Some(&shelf.id);
            let id = shelf.id.clone();
            Button::new(SharedString::from(format!("shelf-{}", shelf.id)))
                .ghost()
                .w_full()
                .label(shelf.name.clone())
                .accessibility_label(format!("{}, {}", shelf.name, count(shelf.items)))
                .selected(is_open)
                .toggled(is_open)
                .on_click(cx.listener(move |this, _, _, cx| this.open_shelf(id.clone(), cx)))
        });
        v_flex()
            .id("shelves")
            .w(gpui_kit::rems(12.))
            // At large text sizes the items need the room more.
            .max_w(gpui_kit::relative(0.35))
            .flex_none()
            .h_full()
            .gap_2()
            .child(
                Button::new("make-shelf")
                    .small()
                    .label("New shelf")
                    .on_click(cx.listener(|this, _, window, cx| this.open_form(None, window, cx))),
            )
            .child(
                v_flex()
                    .id("shelves-list")
                    .flex_1()
                    .min_h_0()
                    .gap_1()
                    .children(rows)
                    .overflow_y_scrollbar(),
            )
    }

    /// The open shelf's name, and what can be done with it and with the chosen item.
    fn heading(
        &self,
        shelf: &Shelf,
        is_roomy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (renamed, deleted) = (shelf.clone(), shelf.clone());
        let chosen = self.place().map(|ix| &self.items()[ix]);
        let none = chosen.is_none();
        // The collection doesn't show the wishlist.
        let is_listed = chosen.is_some_and(|item| !item.item.wishlist);
        let of_shelf = h_flex()
            .gap_1()
            .child(
                Button::new("rename-shelf")
                    .small()
                    .label("Rename")
                    .accessibility_label("Rename this shelf")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_form(Some(renamed.clone()), window, cx)
                    })),
            )
            .child(
                Button::new("delete-shelf")
                    .small()
                    .label("Delete")
                    .accessibility_label("Delete this shelf")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.confirm_delete(&deleted, window, cx)
                    })),
            );
        let of_item = h_flex()
            .flex_wrap()
            .gap_1()
            .child(
                Button::new("item-up")
                    .small()
                    .icon(IconName::ArrowUp)
                    .tooltip("Move the item up")
                    .disabled(none)
                    .on_click(cx.listener(|this, _, _, cx| this.step(false, cx))),
            )
            .child(
                Button::new("item-down")
                    .small()
                    .icon(IconName::ArrowDown)
                    .tooltip("Move the item down")
                    .disabled(none)
                    .on_click(cx.listener(|this, _, _, cx| this.step(true, cx))),
            )
            .child(
                Button::new("item-off")
                    .small()
                    .label("Take off")
                    .accessibility_label("Take the item off this shelf")
                    .disabled(none)
                    .on_click(cx.listener(|this, _, window, cx| {
                        // With the last item, the button can no longer be pressed.
                        window.focus(&this.focus, cx);
                        this.take_off(cx)
                    })),
            )
            .child(
                Button::new("item-show")
                    .small()
                    .label("Show in collection")
                    .disabled(!is_listed)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(item) = this.chosen.clone() {
                            cx.emit(ShowItem(item));
                        }
                    })),
            );
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    // In a small window at large text sizes these would leave no room for the items,
                    // and the list says which shelf is open.
                    .when(is_roomy, |heading| {
                        heading.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Label::new(shelf.name.clone()).id("shelf-title").text_lg()),
                        )
                    })
                    .child(of_shelf),
            )
            .children(
                (shelf.description.clone())
                    .filter(|_| is_roomy)
                    .map(|text| {
                        Label::new(text)
                            .id("shelf-about")
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                    }),
            )
            .child(of_item)
    }

    fn row(view: &Entity<Self>, ix: usize, cx: &App) -> impl IntoElement + use<> {
        let this = view.read(cx);
        let items = this.items();
        let item = &items[ix];
        let is_chosen = this.chosen.as_ref() == Some(&item.id);
        let (theme, said) = (cx.theme(), SharedString::from(describe(&item.item)));
        let (view, dropped) = (view.clone(), view.clone());
        let dragged = Dragged {
            item: item.id.clone(),
            from: ix,
            said: said.clone(),
        };
        let line = theme.primary;
        h_flex()
            .id(("shelf-item", ix))
            .role(Role::ListBoxOption)
            .test_support()
            .aria_label(said.clone())
            .aria_selected(is_chosen)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(items.len())
            .when(is_chosen, |row| {
                row.aria_active_descendant().bg(theme.list_active)
            })
            .w_full()
            .h(ROW)
            .px_2()
            .gap_3()
            .child(
                div()
                    .flex_none()
                    .w(gpui_kit::rems(2.5))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child((ix + 1).to_string()),
            )
            .child(div().flex_1().min_w_0().truncate().text_sm().child(said))
            .on_click(move |_, _, cx| view.update(cx, |this, cx| this.choose(ix, cx)))
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            // The line is where it will go: it takes this place, and the others move along.
            .drag_over::<Dragged>(move |row, dragged, _, _| match dragged.from.cmp(&ix) {
                Ordering::Less => row.border_b_2().border_color(line),
                Ordering::Equal => row,
                Ordering::Greater => row.border_t_2().border_color(line),
            })
            .on_drop(move |dragged: &Dragged, _, cx| {
                dropped.update(cx, |this, cx| {
                    // By its ID: the list may have been read again meanwhile.
                    let from = this.items().iter().position(|item| item.id == dragged.item);
                    if let Some(from) = from {
                        this.move_item(from, ix, cx);
                    }
                })
            })
    }
}

pub fn alert(id: &'static str, message: SharedString, cx: &App) -> impl IntoElement + use<> {
    div()
        .id(id)
        .role(Role::Alert)
        .test_support()
        .aria_label(message.clone())
        .child(Label::new(message).text_sm().text_color(cx.theme().danger))
}

impl Focusable for ShelvesScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ShelvesScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_roomy = window.viewport_size().height > window.rem_size() * 25.;
        let shelves = self.shelves.clone().unwrap_or_default();
        let shelf = shelves
            .iter()
            .find(|shelf| self.open.as_ref() == Some(&shelf.id));
        let read = self.contents.as_ref().map(|(shelf, _)| shelf);
        let (is_read, count) = (
            read.is_some() && read == self.open.as_ref(),
            self.items().len(),
        );
        let (view, ring) = (cx.entity(), cx.theme().ring);
        let items = div()
            .id("shelf-items")
            .role(Role::ListBox)
            .test_support()
            .aria_label("Items on this shelf")
            .flex_1()
            .min_h_0()
            .relative()
            .border_1()
            .border_color(cx.theme().border)
            .focus_visible(move |list| list.border_color(ring))
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| {
                this.go(|ix, _| ix.saturating_sub(1), cx)
            }))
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
            .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(true, cx)))
            .when(count > 0, |list| {
                list.child(
                    uniform_list("shelf-rows", count, move |range, _, cx| {
                        range.map(|ix| Self::row(&view, ix, cx)).collect()
                    })
                    .size_full()
                    .track_scroll(&self.scroll),
                )
            })
            .when(count == 0 && is_read, |list| {
                list.child(
                    Label::new("No items on this shelf yet. To put one here, choose it in your collection and press Shelves in its details.")
                        .id("shelf-empty")
                        .p_3()
                        .text_sm(),
                )
            })
            .vertical_scrollbar(&self.scroll);
        let is_empty = self.shelves.is_some() && shelves.is_empty();
        h_flex()
            .size_full()
            .items_start()
            .px_5()
            .pb_4()
            .gap_4()
            .child(self.list(&shelves, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .children(
                        self.error
                            .clone()
                            .map(|message| alert("shelves-failed", message, cx)),
                    )
                    .when(is_empty, |main| {
                        main.child(
                            Label::new("No shelves yet. Create one to organise your collection!")
                                .id("shelves-empty")
                                .text_sm(),
                        )
                    })
                    .children(shelf.map(|shelf| self.heading(shelf, is_roomy, cx)))
                    .child(items),
            )
    }
}
