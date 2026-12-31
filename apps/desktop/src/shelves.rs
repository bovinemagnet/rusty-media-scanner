//! The Shelves dialog of an item: which shelves it is on, and making a new one for it. A change is
//! saved at once, through `CollectionRows::change_shelf`. See record 0007.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, IconName, Selectable, Sizable,
    button::Button,
    h_flex,
    input::{Input, InputState},
    label::Label,
    table::TableState,
    v_flex,
};
use gpui_kit::{
    AppContext, Context, Entity, Focusable, InteractiveElement as _, IntoElement, ParentElement,
    Render, Role, SharedString, StatefulInteractiveElement as _, Styled, Task, Window, div,
    prelude::FluentBuilder as _,
};
use scanner_storage::shelves::Shelf;

use crate::app::DIALOG_BUTTONS;
use crate::collection_table::{CollectionRows, ShelfChange};
use crate::tags::count;

pub struct ItemShelves {
    table: Entity<TableState<CollectionRows>>,
    item: String,
    /// `None` until they are read.
    shelves: Option<Vec<Shelf>>,
    /// The field for a new shelf.
    pub name: Entity<InputState>,
    error: Option<SharedString>,
    task: Option<Task<()>>,
}

impl ItemShelves {
    pub fn new(
        table: Entity<TableState<CollectionRows>>,
        item: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut shelves = Self {
            table,
            item,
            shelves: None,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("New shelf")),
            error: None,
            task: None,
        };
        shelves.read(cx);
        shelves
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.name.focus_handle(cx), cx);
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let item = self.item.clone();
        let read = (self.table).update(cx, |table, cx| table.delegate().shelves_of(item, cx));
        self.task = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(shelves) => this.shelves = Some(shelves),
                    Err(message) => this.error = Some(message.into()),
                }
                cx.notify();
            });
        }));
    }

    /// Enter in the field makes the shelf.
    pub fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.name.focus_handle(cx).is_focused(window)
            && !self.name.update(cx, |name, _| name.is_composing())
        {
            self.add(window, cx);
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        self.focus(window, cx);
        if name.is_empty() {
            return;
        }
        // At once, because a second Enter would make a second shelf of the same name.
        (self.name).update(cx, |field, cx| field.set_value("", window, cx));
        let item = self.item.clone();
        self.change(ShelfChange::Create { name, item }, window, cx);
    }

    fn change(&mut self, change: ShelfChange, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let made = match &change {
            ShelfChange::Create { name, .. } => Some(name.clone()),
            _ => None,
        };
        let table = self.table.clone();
        let saving = table.update(cx, |table, cx| {
            table.delegate_mut().change_shelf(change, cx)
        });
        cx.spawn_in(window, async move |this, cx| {
            let failure = saving.await.err();
            let shown = this.update_in(cx, |this, window, cx| {
                if let Some(message) = failure.clone() {
                    this.error = Some(message.into());
                    // To try again, unless the next name is being typed already.
                    if let Some(name) = made
                        && this.name.read(cx).value().is_empty()
                    {
                        (this.name).update(cx, |field, cx| field.set_value(name, window, cx));
                    }
                }
                this.read(cx);
            });
            // The dialog was closed meanwhile: the window says it.
            if let (Err(_), Some(message)) = (shown, failure) {
                table.update(cx, |table, cx| {
                    table.delegate_mut().write_failure = Some(message);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn row(&self, shelf: &Shelf, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = shelf.clone();
        h_flex()
            .key_context(DIALOG_BUTTONS)
            .gap_2()
            .child(
                Button::new(SharedString::from(format!("shelf-on-{}", shelf.id)))
                    .small()
                    .max_w_full()
                    // The shade of a chosen button alone is hard to see.
                    .when(shelf.has_item, |button| button.icon(IconName::Check))
                    .label(shelf.name.clone())
                    .accessibility_label(format!("{}, has {}", shelf.name, count(shelf.items)))
                    .selected(shelf.has_item)
                    .toggled(shelf.has_item)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let (shelf, item) = (on.id.clone(), this.item.clone());
                        let change = if on.has_item {
                            ShelfChange::TakeOff { shelf, item }
                        } else {
                            ShelfChange::Put { shelf, item }
                        };
                        this.change(change, window, cx);
                    })),
            )
            .child(
                Label::new(shelf.items.to_string())
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            )
    }
}

impl Render for ItemShelves {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shelves = self.shelves.as_deref().unwrap_or_default();
        let rows: Vec<_> = shelves.iter().map(|shelf| self.row(shelf, cx)).collect();
        let is_empty = self.shelves.as_ref().is_some_and(Vec::is_empty);
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.name)
                                .id("new-shelf")
                                .aria_label("Name of a new shelf"),
                        ),
                    )
                    .child(
                        div().key_context(DIALOG_BUTTONS).child(
                            Button::new("add-shelf")
                                .label("Add")
                                .accessibility_label("Make the new shelf and put this item on it")
                                .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                        ),
                    ),
            )
            .children(self.error.clone().map(|message| {
                div()
                    .id("shelves-error")
                    .role(Role::Alert)
                    .test_support()
                    .aria_label(message.clone())
                    .child(Label::new(message).text_sm().text_color(cx.theme().danger))
            }))
            .when(is_empty, |dialog| {
                dialog.child(
                    Label::new("You have no shelves yet.")
                        .id("no-shelves")
                        .text_sm(),
                )
            })
            .child(v_flex().gap_1().children(rows))
    }
}
