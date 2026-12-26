//! The form that adds and edits an item, as MyMediaScanner's `EditableMetadataForm`. "Search online"
//! comes with the metadata providers (Phase 3).

use gpui_kit::component::{
    Selectable, Sizable,
    button::Button,
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    label::Label,
    v_flex,
};
use gpui_kit::{
    AppContext, Context, ElementId, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement, Render, SharedString, Styled, Subscription, Window, actions,
    prelude::FluentBuilder as _,
};
use scanner_domain::catalogue::{self, MediaType};
use scanner_domain::item_form::{
    format_suggestions, resolutions, subtitle_label, subtitle_suggestions,
};
use scanner_domain::lookup;
use scanner_storage::{BarcodeMatch, ItemMetadata};

use std::time::Instant;

use crate::app::DIALOG_BUTTONS;
use crate::scan::Scanned;

actions!(item_form, [NextField, PreviousField]);

pub const CONTEXT: &str = "ItemForm";

pub struct ItemForm {
    /// The item being edited; `None` adds one.
    pub id: Option<String>,
    /// The scan that a new item is for.
    pub scanned: Option<Scanned>,
    /// The fields as they were read, or an empty item.
    pub before: ItemMetadata,
    media_type: MediaType,
    pub title: TextField,
    subtitle: TextField,
    year: TextField,
    format: TextField,
    publisher: TextField,
    pub description: Entity<TextareaState>,
    /// The description as the box first held it.
    first_description: SharedString,
    /// MyMediaScanner shows a review, but has nowhere to write one.
    pub review: Entity<TextareaState>,
    first_review: SharedString,
    resolution: Option<String>,
    pub error: Option<SharedString>,
    /// What the library already has that may be the same. The user is asked about it.
    pub duplicate: Option<Duplicate>,
    pub saving: bool,
    _format_changed: Subscription,
}

pub struct Duplicate {
    /// The title and year that were looked for.
    pub of: (String, Option<i64>),
    pub items: Vec<BarcodeMatch>,
    pub asked_at: Instant,
    /// Takes the focus with the question, so that no Enter that was on its way answers it.
    pub focus: FocusHandle,
}

/// A box and what it first held, which can differ from the stored text: a one-line box drops line
/// breaks. A box nobody changed leaves the stored value alone.
pub struct TextField {
    pub input: Entity<InputState>,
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
        scanned: Option<Scanned>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (id, before) = match editing {
            Some((id, before)) => (Some(id), before),
            None => {
                let found = scanned.as_ref().and_then(|scanned| scanned.found.as_ref());
                let media_type = found.map_or(MediaType::Unknown, |found| found.media_type);
                let mut before = ItemMetadata {
                    media_type: media_type.name().to_string(),
                    ..ItemMetadata::default()
                };
                if let Some(found) = found {
                    before.title = found.title.clone().unwrap_or_default();
                    before.subtitle = found.subtitle.clone();
                    before.description = found.description.clone();
                    before.year = found.year;
                    before.publisher = found.publisher.clone();
                    before.format = found.format.clone();
                }
                (None, before)
            }
        };
        let text = |stored: &Option<String>| stored.clone().unwrap_or_default();
        let title = TextField::new(&before.title, window, cx);
        let subtitle = TextField::new(&text(&before.subtitle), window, cx);
        let year = before.year.map_or_else(String::new, |y| y.to_string());
        let year = TextField::new(&year, window, cx);
        let format = TextField::new(&text(&before.format), window, cx);
        let publisher = TextField::new(&text(&before.publisher), window, cx);
        let mut text_area = |stored: &Option<String>| {
            cx.new(|cx| {
                let mut input = TextareaState::new(window, cx).rows(4);
                input.set_value(text(stored), window, cx);
                input
            })
        };
        let description = text_area(&before.description);
        let review = text_area(&before.review);
        // The resolutions on offer follow the format as it is typed.
        let format_changed = cx.observe(&format.input, |_, _, cx| cx.notify());
        Self {
            media_type: MediaType::from_stored(&before.media_type),
            resolution: before.resolution.clone(),
            first_description: description.read(cx).value(),
            first_review: review.read(cx).value(),
            review,
            id,
            scanned,
            before,
            title,
            subtitle,
            year,
            format,
            publisher,
            description,
            error: None,
            duplicate: None,
            saving: false,
            _format_changed: format_changed,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.title
            .input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// Whether an input method is still composing text, when Enter belongs to it. Only the one-line
    /// boxes count: a text area keeps Enter for itself.
    pub fn is_composing(&self, cx: &Context<Self>) -> bool {
        [
            &self.title,
            &self.subtitle,
            &self.year,
            &self.format,
            &self.publisher,
        ]
        .iter()
        .any(|field| field.input.read(cx).is_composing())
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
        let review = Some(self.review.read(cx).value()).filter(|text| *text != self.first_review);
        let format = self.format.stored(&before.format, cx);
        let untouched = media_type == before.media_type
            && format == before.format
            && self.resolution == before.resolution;
        let offered = self.resolutions(cx);
        Ok(ItemMetadata {
            media_type,
            title,
            subtitle: self.subtitle.stored(&before.subtitle, cx),
            description: optional(description, &before.description),
            review: optional(review, &before.review),
            year,
            publisher: self.publisher.stored(&before.publisher, cx),
            format,
            // One left over from another type or format isn't saved, as in MyMediaScanner.
            resolution: self
                .resolution
                .clone()
                .filter(|chosen| untouched || offered.contains(&chosen.as_str())),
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

/// One of a few to choose between.
pub fn choice(id: impl Into<ElementId>, label: impl Into<SharedString>, chosen: bool) -> Button {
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
            choice(("form-resolution", ix), *resolution, chosen).on_click(cx.listener(
                move |form, _, _, cx| {
                    form.resolution = (!chosen).then(|| resolution.to_string());
                    cx.notify();
                },
            ))
        });
        v_flex()
            .key_context(CONTEXT)
            .on_action(|_: &NextField, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousField, window, cx| window.focus_prev(cx))
            .gap_3()
            .children(self.scanned.as_ref().map(|scanned| {
                Label::new(format!("Barcode {}", scanned.barcode))
                    .id("form-barcode")
                    .text_sm()
            }))
            .children(
                self.scanned
                    .as_ref()
                    .and_then(|s| s.found.as_ref())
                    .map(|found| {
                        let service = lookup::service_label(&found.sources);
                        Label::new(format!(
                            "{service} gave these details. Change what isn't right."
                        ))
                        .id("form-source")
                        .text_sm()
                    }),
            )
            .child(labelled("Type", button_row().children(types)))
            .child(field("Title", "form-title", &self.title))
            .child(field(
                subtitle_label(self.media_type),
                "form-subtitle",
                &self.subtitle,
            ))
            .children(self.suggestions(
                "form-subtitle-choice",
                subtitle_suggestions(self.media_type),
                &self.subtitle.input,
            ))
            .child(
                h_flex()
                    .gap_3()
                    .child(field("Year", "form-year", &self.year))
                    .child(field("Format", "form-format", &self.format)),
            )
            .children(self.suggestions(
                "form-format-choice",
                format_suggestions(self.media_type),
                &self.format.input,
            ))
            .when(!resolutions.is_empty(), |form| {
                form.child(labelled(
                    "Resolution",
                    button_row().children(resolution_choices),
                ))
            })
            .child(field(
                "Publisher / Studio / Label",
                "form-publisher",
                &self.publisher,
            ))
            .child(labelled(
                "Description",
                Textarea::new(&self.description).aria_label("Description"),
            ))
            .child(labelled(
                "Your review",
                Textarea::new(&self.review).aria_label("Your review"),
            ))
    }
}
