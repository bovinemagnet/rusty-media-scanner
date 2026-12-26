//! The Scan screen: one field for a barcode, typed or from a USB scanner, and whether the library has
//! it. A scanner is a keyboard that types the code and presses Enter, so the field keeps the focus
//! after every answer, and nothing listens for a scan anywhere else in the window.

use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    label::Label,
    scroll::ScrollableElement as _,
    table::TableState,
    v_flex,
};
use gpui_kit::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement, Render, Role, StatefulInteractiveElement as _, Styled,
    Subscription, Task, Window, div, prelude::FluentBuilder as _, rems,
};
use scanner_domain::{barcode, catalogue::MediaType};
use scanner_storage::BarcodeMatch;

use crate::collection_table::CollectionRows;

/// How soon the same code again is the scanner repeating itself, as in MyMediaScanner.
const REPEAT: Duration = Duration::from_millis(300);
/// How much of what isn't a barcode is shown again.
const SHOWN: usize = 60;

/// The user wants to add an item with this barcode by hand.
pub struct AddScanned(pub String);

enum Answer {
    NotABarcode(String),
    Looked {
        barcode: String,
        found: Vec<BarcodeMatch>,
    },
    Failed(String),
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
        }
    }
}

fn describe(item: &BarcodeMatch) -> String {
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
    table: Entity<TableState<CollectionRows>>,
    answer: Option<Answer>,
    /// The last code sent, and when.
    last: Option<(String, Instant)>,
    /// The code looked for, and which read of the library it was looked for in.
    looked_for: Option<(String, u64)>,
    /// Looking for it. A newer scan replaces this one, and so drops its answer.
    looking: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<AddScanned> for Scan {}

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
                input.update(cx, |input, cx| input.set_value("", window, cx));
                scan.submit(&text, cx);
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
        Self {
            input,
            table,
            answer: None,
            last: None,
            looked_for: None,
            looking: None,
            _subscriptions: [entered, reads],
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
                scan.answer = Some(match found {
                    Ok(found) => Answer::Looked { barcode, found },
                    Err(message) => Answer::Failed(message),
                });
                cx.notify();
            });
        }));
    }

    fn answer(&self, answer: &Answer, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let said = answer.said();
        let wrong = !matches!(answer, Answer::Looked { .. });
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
                .when(wrong, |said| said.text_color(cx.theme().danger))
                .child(Label::new(said)),
        );
        let Some((barcode, found)) = looked else {
            return card;
        };
        let add = if found.is_empty() {
            "Add by hand"
        } else {
            "Add anyway"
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
                .when(found.is_empty(), |button| button.primary())
                .on_click(cx.listener(move |scan, _, window, cx| {
                    // The form gives the focus back to what had it, and that must be the field: a
                    // scan that finds this button focused would press it.
                    window.focus(&scan.focus_handle(cx), cx);
                    cx.emit(AddScanned(barcode.clone()));
                })),
        )
    }
}

impl Render for Scan {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let answer = self.answer.as_ref().map(|answer| self.answer(answer, cx));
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
                    h_flex().w_full().max_w(rems(25.)).child(
                        Input::new(&self.input)
                            .id("scan-field")
                            .aria_label("Barcode, ISBN or IMDb ID"),
                    ),
                )
                .children(answer),
        )
    }
}
