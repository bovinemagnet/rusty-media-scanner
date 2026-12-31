//! The Tags dialog: which tags an item has, and making, renaming and deleting tags. A change is saved
//! at once, through `CollectionRows::change_tag`. See record 0007.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, IconName, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputState},
    label::Label,
    table::TableState,
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled, Task, Window, div, prelude::FluentBuilder as _,
};
use scanner_storage::tags::Tag;

use crate::app::DIALOG_BUTTONS;
use crate::collection_table::{CollectionRows, TagChange};

pub struct Tags {
    table: Entity<TableState<CollectionRows>>,
    item: String,
    /// `None` until they are read.
    tags: Option<Vec<Tag>>,
    /// The field for a new tag.
    pub name: Entity<InputState>,
    /// The tag that is being renamed, or that the question is about.
    pub open: Option<Open>,
    error: Option<SharedString>,
    task: Option<Task<()>>,
}

pub enum Open {
    Rename(String, Entity<InputState>),
    /// Takes the focus with the question, so that no key that was on its way answers it.
    Delete(String, FocusHandle),
}

impl Tags {
    pub fn new(
        table: Entity<TableState<CollectionRows>>,
        item: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut tags = Self {
            table,
            item,
            tags: None,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("New tag")),
            open: None,
            error: None,
            task: None,
        };
        tags.read(cx);
        tags
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.name.focus_handle(cx), cx);
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let item = self.item.clone();
        let read = (self.table).update(cx, |table, cx| table.delegate().tags(item, cx));
        self.task = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(tags) => this.tags = Some(tags),
                    Err(message) => this.error = Some(message.into()),
                }
                cx.notify();
            });
        }));
    }

    /// Enter in a field: saves the new name, or adds the new tag.
    pub fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Open::Rename(_, name)) = &self.open
            && name.focus_handle(cx).is_focused(window)
        {
            if !name.update(cx, |name, _| name.is_composing()) {
                self.rename(window, cx);
            }
        } else if self.name.focus_handle(cx).is_focused(window)
            && !self.name.update(cx, |name, _| name.is_composing())
        {
            self.add(window, cx);
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        self.focus(window, cx);
        if !name.is_empty() {
            let item = self.item.clone();
            self.change(TagChange::Add { name, item }, window, cx);
        }
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Open::Rename(tag, name)) = &self.open else {
            return;
        };
        let (tag, name) = (tag.clone(), name.read(cx).value().trim().to_string());
        if name.is_empty() {
            self.error = Some("Enter a name for the tag.".into());
            return cx.notify();
        }
        self.change(TagChange::Rename { tag, name }, window, cx);
    }

    /// Doing the same again changes nothing, so a second press needs no guard.
    fn change(&mut self, change: TagChange, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let added = match &change {
            TagChange::Add { name, .. } => Some(name.clone()),
            _ => None,
        };
        let closes = matches!(change, TagChange::Rename { .. } | TagChange::Delete(_));
        let table = self.table.clone();
        let saving = table.update(cx, |table, cx| table.delegate_mut().change_tag(change, cx));
        cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            let failure = saved.as_ref().err().cloned();
            let shown = this.update_in(cx, |this, window, cx| {
                match saved {
                    Ok(()) => {
                        // Unless the next name is being typed already.
                        if added.is_some_and(|name| this.name.read(cx).value().trim() == name) {
                            (this.name).update(cx, |name, cx| name.set_value("", window, cx));
                        }
                        if closes {
                            this.close(window, cx);
                        }
                    }
                    Err(message) => this.error = Some(message.into()),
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

    /// Closes the field or the question of one tag. What had the focus goes with it.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        self.error = None;
        self.focus(window, cx);
        cx.notify();
    }

    fn row(&self, tag: &Tag, cx: &mut Context<Self>) -> AnyElement {
        match &self.open {
            Some(Open::Rename(id, name)) if *id == tag.id => {
                h_flex()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(name)
                                .id("tag-name")
                                .aria_label(format!("New name for {}", tag.name)),
                        ),
                    )
                    .child(
                        h_flex()
                            .key_context(DIALOG_BUTTONS)
                            .gap_1()
                            .child(Button::new("tag-cancel").small().label("Cancel").on_click(
                                cx.listener(|this, _, window, cx| this.close(window, cx)),
                            ))
                            .child(
                                Button::new("tag-save")
                                    .small()
                                    .primary()
                                    .label("Save")
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.rename(window, cx)),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            Some(Open::Delete(id, focus)) if *id == tag.id => {
                let said = match tag.items {
                    0 => format!("Delete “{}”? No item has it.", tag.name),
                    items => format!("Delete “{}”? It is taken off {}.", tag.name, count(items)),
                };
                let id = id.clone();
                h_flex()
                    .key_context(DIALOG_BUTTONS)
                    .flex_wrap()
                    .gap_2()
                    .justify_between()
                    .child(
                        div()
                            .id("tag-question")
                            .role(Role::Alert)
                            .test_support()
                            .track_focus(focus)
                            .aria_label(said.clone())
                            .child(Label::new(said).text_sm()),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(Button::new("tag-keep").small().label("Keep").on_click(
                                cx.listener(|this, _, window, cx| this.close(window, cx)),
                            ))
                            .child(
                                Button::new("tag-delete-yes")
                                    .small()
                                    .danger()
                                    .label("Delete")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.change(TagChange::Delete(id.clone()), window, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            _ => self.closed_row(tag, cx).into_any_element(),
        }
    }

    fn closed_row(&self, tag: &Tag, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // By the tag, not by its place, so that a button keeps the focus when the order changes.
        let id = |what: &str| SharedString::from(format!("tag-{what}-{}", tag.id));
        let (on, renamed, deleted) = (tag.clone(), tag.clone(), tag.id.clone());
        h_flex()
            .key_context(DIALOG_BUTTONS)
            .gap_1()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        Button::new(id("on"))
                            .small()
                            .max_w_full()
                            // The shade of a chosen button alone is hard to see.
                            .when(tag.on_item, |button| button.icon(IconName::Check))
                            .label(tag.name.clone())
                            .accessibility_label(format!("{}, on {}", tag.name, count(tag.items)))
                            .selected(tag.on_item)
                            .toggled(tag.on_item)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let (tag, item) = (on.id.clone(), this.item.clone());
                                let change = if on.on_item {
                                    TagChange::Remove { tag, item }
                                } else {
                                    TagChange::Assign { tag, item }
                                };
                                this.change(change, window, cx);
                            })),
                    )
                    .child(
                        Label::new(tag.items.to_string())
                            .text_sm()
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
            .child(
                Button::new(id("rename"))
                    .ghost()
                    .small()
                    .label("Rename")
                    .accessibility_label(format!("Rename {}", tag.name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let name = cx.new(|cx| {
                            let mut name = InputState::new(window, cx);
                            name.set_value(renamed.name.clone(), window, cx);
                            name
                        });
                        window.focus(&name.focus_handle(cx), cx);
                        this.error = None;
                        this.open = Some(Open::Rename(renamed.id.clone(), name));
                        cx.notify();
                    })),
            )
            .child(
                Button::new(id("delete"))
                    .ghost()
                    .small()
                    .label("Delete")
                    .accessibility_label(format!("Delete {}", tag.name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let focus = cx.focus_handle();
                        window.focus(&focus, cx);
                        this.error = None;
                        this.open = Some(Open::Delete(deleted.clone(), focus));
                        cx.notify();
                    })),
            )
    }
}

pub fn count(items: usize) -> String {
    match items {
        1 => "1 item".into(),
        items => format!("{items} items"),
    }
}

impl Render for Tags {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tags = self.tags.as_deref().unwrap_or_default();
        let rows: Vec<_> = tags.iter().map(|tag| self.row(tag, cx)).collect();
        let is_empty = self.tags.as_ref().is_some_and(Vec::is_empty);
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.name)
                                .id("new-tag")
                                .aria_label("Name of a new tag"),
                        ),
                    )
                    .child(
                        div().key_context(DIALOG_BUTTONS).child(
                            Button::new("add-tag")
                                .label("Add")
                                .accessibility_label("Add the new tag to this item")
                                .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                        ),
                    ),
            )
            .children(self.error.clone().map(|message| {
                div()
                    .id("tags-error")
                    .role(Role::Alert)
                    .test_support()
                    .aria_label(message.clone())
                    .child(Label::new(message).text_sm().text_color(cx.theme().danger))
            }))
            .when(is_empty, |dialog| {
                dialog.child(Label::new("You have no tags yet.").id("no-tags").text_sm())
            })
            .child(v_flex().gap_1().children(rows))
    }
}
