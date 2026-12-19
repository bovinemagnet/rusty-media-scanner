//! The form that adds and edits an item, as MyMediaScanner's `EditableMetadataForm`. "Search online"
//! comes with the metadata providers (Phase 3).

use gpui_kit::component::{
    Selectable, Sizable,
    button::Button,
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    label::Label,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{
    AppContext, Context, ElementId, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window, actions, div,
};
use scanner_domain::catalogue::{self, MediaType};
use scanner_domain::item_form::{
    format_suggestions, resolutions, subtitle_label, subtitle_suggestions,
};
use scanner_storage::ItemMetadata;

use crate::app::DIALOG_BUTTONS;

actions!(item_form, [NextField, PreviousField]);

pub const CONTEXT: &str = "ItemForm";

pub struct ItemForm {
    /// The item being edited; `None` adds one.
    pub id: Option<String>,
    /// The fields as they were read, or an empty item.
    pub before: ItemMetadata,
    media_type: MediaType,
    title: TextField,
    subtitle: TextField,
    year: TextField,
    format: TextField,
    publisher: TextField,
    pub description: Entity<TextareaState>,
    /// The description as the box first held it.
    first_description: SharedString,
    resolution: Option<String>,
    pub error: Option<SharedString>,
    pub saving: bool,
    scroll: ScrollHandle,
    /// One for each row, to notice when the focus moves into it.
    row_focus: [FocusHandle; ROWS],
    /// The rows drawn, in order: some are only for some types.
    shown: Vec<usize>,
    _subscriptions: Vec<Subscription>,
}

const ROWS: usize = 9;

/// A box and what it first held, which can differ from the stored text: a one-line box drops line
/// breaks. A box nobody changed leaves the stored value alone.
struct TextField {
    input: Entity<InputState>,
    first: SharedString,
}

impl TextField {
    fn new(stored: &str, window: &mut Window, cx: &mut Context<ItemForm>) -> Self {
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(stored.to_string(), window, cx);
            input
        });
        let first = input.read(cx).value();
        Self { input, first }
    }

    /// The text if it was changed.
    fn changed(&self, cx: &Context<ItemForm>) -> Option<SharedString> {
        Some(self.input.read(cx).value()).filter(|text| *text != self.first)
    }

    /// What to store: an emptied box stores nothing, as in MyMediaScanner.
    fn stored(&self, before: &Option<String>, cx: &Context<ItemForm>) -> Option<String> {
        optional(self.changed(cx), before)
    }
}

fn optional(changed: Option<SharedString>, before: &Option<String>) -> Option<String> {
    match changed {
        None => before.clone(),
        Some(text) => Some(text.to_string()).filter(|text| !text.is_empty()),
    }
}

impl ItemForm {
    pub fn new(
        editing: Option<(String, ItemMetadata)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (id, before) = match editing {
            Some((id, before)) => (Some(id), before),
            None => {
                let media_type = MediaType::Unknown.name().to_string();
                let empty = ItemMetadata {
                    media_type,
                    ..ItemMetadata::default()
                };
                (None, empty)
            }
        };
        let text = |stored: &Option<String>| stored.clone().unwrap_or_default();
        let title = TextField::new(&before.title, window, cx);
        let subtitle = TextField::new(&text(&before.subtitle), window, cx);
        let year = before.year.map_or_else(String::new, |y| y.to_string());
        let year = TextField::new(&year, window, cx);
        let format = TextField::new(&text(&before.format), window, cx);
        let publisher = TextField::new(&text(&before.publisher), window, cx);
        let description = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx).rows(4);
            input.set_value(text(&before.description), window, cx);
            input
        });
        // The resolutions on offer follow the format as it is typed.
        let mut subscriptions = vec![cx.observe(&format.input, |_, _, cx| cx.notify())];
        // Tab can reach a row that is out of view in a small window.
        let row_focus = std::array::from_fn(|_| cx.focus_handle());
        for (row, focus) in row_focus.iter().enumerate() {
            subscriptions.push(cx.on_focus_in(focus, window, move |form, _, cx| {
                if let Some(ix) = form.shown.iter().position(|&shown| shown == row) {
                    form.scroll.scroll_to_item(ix);
                    cx.notify();
                }
            }));
        }
        Self {
            media_type: MediaType::from_stored(&before.media_type),
            resolution: before.resolution.clone(),
            first_description: description.read(cx).value(),
            id,
            before,
            title,
            subtitle,
            year,
            format,
            publisher,
            description,
            error: None,
            saving: false,
            scroll: ScrollHandle::new(),
            row_focus,
            shown: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.title
            .input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// The item as the form has it, or what is wrong with it. MyMediaScanner adds an untitled item as
    /// "Unknown", puts an emptied title back, and clears a year it can't read, all without a word.
    pub fn filled(&self, cx: &Context<Self>) -> Result<ItemMetadata, &'static str> {
        let before = &self.before;
        let title = match self.title.changed(cx) {
            Some(text) => text.trim().to_string(),
            None => before.title.clone(),
        };
        if title.trim().is_empty() {
            return Err("Enter a title.");
        }
        let year = match self.year.changed(cx) {
            None => before.year,
            Some(text) if text.trim().is_empty() => None,
            Some(text) => Some(
                catalogue::parse_year(&text)
                    .ok_or("Enter the year as a number, or leave it empty.")?,
            ),
        };
        // A stored type that isn't one of ours reads as Unknown, and stays as stored unless you pick
        // another.
        let media_type = if self.media_type == MediaType::from_stored(&before.media_type) {
            before.media_type.clone()
        } else {
            self.media_type.name().to_string()
        };
        let description =
            Some(self.description.read(cx).value()).filter(|text| *text != self.first_description);
        let offered = self.resolutions(cx);
        Ok(ItemMetadata {
            media_type,
            title,
            subtitle: self.subtitle.stored(&before.subtitle, cx),
            description: optional(description, &before.description),
            year,
            publisher: self.publisher.stored(&before.publisher, cx),
            format: self.format.stored(&before.format, cx),
            // One left over from another type or format isn't saved, as in MyMediaScanner.
            resolution: self
                .resolution
                .clone()
                .filter(|chosen| offered.contains(&chosen.as_str())),
        })
    }

    fn resolutions(&self, cx: &Context<Self>) -> &'static [&'static str] {
        resolutions(self.media_type, &self.format.input.read(cx).value())
    }

    /// A row of buttons that each put their text in a box.
    fn suggestions(
        &self,
        id: &'static str,
        choices: &'static [&'static str],
        input: &Entity<InputState>,
    ) -> Option<impl IntoElement + use<>> {
        (!choices.is_empty()).then(|| {
            button_row().children(choices.iter().enumerate().map(|(ix, choice)| {
                let input = input.clone();
                Button::new((id, ix))
                    .small()
                    .label(*choice)
                    .on_click(move |_, window, cx| {
                        input.update(cx, |input, cx| input.set_value(*choice, window, cx))
                    })
            }))
        })
    }
}

/// Buttons where Enter presses the one that has the focus, instead of saving.
fn button_row() -> gpui_kit::Div {
    h_flex().key_context(DIALOG_BUTTONS).flex_wrap().gap_1()
}

fn choice(id: impl Into<ElementId>, label: &'static str, chosen: bool) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .selected(chosen)
        .toggled(chosen)
}

fn labelled(label: &'static str, child: impl IntoElement) -> gpui_kit::Div {
    v_flex()
        .gap_1()
        .child(Label::new(label).text_sm())
        .child(child)
}

fn field(label: &'static str, id: &'static str, field: &TextField) -> gpui_kit::Div {
    labelled(label, Input::new(&field.input).id(id).aria_label(label)).flex_1()
}

impl Render for ItemForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let types = MediaType::ALL.into_iter().enumerate().map(|(ix, kind)| {
            choice(("form-type", ix), kind.label(), self.media_type == kind).on_click(cx.listener(
                move |form, _, _, cx| {
                    form.media_type = kind;
                    cx.notify();
                },
            ))
        });
        let resolutions = self.resolutions(cx);
        let resolution_choices = resolutions.iter().enumerate().map(|(ix, resolution)| {
            let chosen = self.resolution.as_deref() == Some(*resolution);
            choice(("form-resolution", ix), resolution, chosen).on_click(cx.listener(
                move |form, _, _, cx| {
                    form.resolution = (!chosen).then(|| resolution.to_string());
                    cx.notify();
                },
            ))
        });
        // Each row is a direct child of the scroll area, so that it can be scrolled to.
        let rows: [Option<gpui_kit::AnyElement>; ROWS] = [
            Some(labelled("Type", button_row().children(types)).into_any_element()),
            Some(field("Title", "form-title", &self.title).into_any_element()),
            Some(
                field(
                    subtitle_label(self.media_type),
                    "form-subtitle",
                    &self.subtitle,
                )
                .into_any_element(),
            ),
            self.suggestions(
                "form-subtitle-choice",
                subtitle_suggestions(self.media_type),
                &self.subtitle.input,
            )
            .map(IntoElement::into_any_element),
            Some(
                h_flex()
                    .gap_3()
                    .child(field("Year", "form-year", &self.year))
                    .child(field("Format", "form-format", &self.format))
                    .into_any_element(),
            ),
            self.suggestions(
                "form-format-choice",
                format_suggestions(self.media_type),
                &self.format.input,
            )
            .map(IntoElement::into_any_element),
            (!resolutions.is_empty()).then(|| {
                labelled("Resolution", button_row().children(resolution_choices)).into_any_element()
            }),
            Some(
                field(
                    "Publisher / Studio / Label",
                    "form-publisher",
                    &self.publisher,
                )
                .into_any_element(),
            ),
            Some(
                labelled(
                    "Description",
                    Textarea::new(&self.description).aria_label("Description"),
                )
                .into_any_element(),
            ),
        ];
        self.shown = (0..ROWS).filter(|&row| rows[row].is_some()).collect();
        let rows = rows
            .into_iter()
            .zip(&self.row_focus)
            .filter_map(|(row, focus)| Some(div().flex_none().track_focus(focus).child(row?)));
        v_flex()
            .key_context(CONTEXT)
            .on_action(|_: &NextField, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousField, window, cx| window.focus_prev(cx))
            .min_h_0()
            .child(
                v_flex()
                    .id("form-rows")
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .gap_3()
                    // Room for the focus rings, and for the scrollbar.
                    .py_1()
                    .px_3()
                    .children(rows),
            )
            .vertical_scrollbar(&self.scroll)
    }
}
