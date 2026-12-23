//! The collection as a grid of cards: a second view over the table's rows, query and selection.

use std::{cell::Cell, ops::Range, rc::Rc};

use gpui_kit::base::{
    TestSupportExt,
    actions::{
        Cancel, SelectDown, SelectFirst, SelectLast, SelectLeft, SelectPageDown, SelectPageUp,
        SelectRight, SelectUp,
    },
};
use gpui_kit::component::{
    ActiveTheme, h_flex, scroll::ScrollableElement as _, table::TableState, v_flex,
};
use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, FontWeight, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement, Render, Rgba, Role, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, UniformListScrollHandle, Window, canvas,
    div, prelude::FluentBuilder as _, px, rems, rgb, uniform_list, white,
};
use scanner_domain::catalogue::{self, MediaSummary, MediaType};

use crate::collection_table::CollectionRows;
use crate::covers::{self, Covers, Viewer, Wanted};

/// The key context of the grid's shortcuts (`app::bind_keys`).
pub const CONTEXT: &str = "CollectionGrid";

// MyMediaScanner's `SliverGridDelegateWithMaxCrossAxisExtent` (`collection_screen.dart`).
const MAX_CARD_WIDTH: f32 = 200.;
const CARD_RATIO: f32 = 0.65;
const GAP: f32 = 12.;
const PADDING: f32 = 16.;

/// How the cards fill the space, as Flutter's `SliverGridDelegateWithMaxCrossAxisExtent.getLayout`
/// works it out: as many columns as it takes to keep cards within the maximum width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Layout {
    /// The space the cards were laid out for.
    space: (f32, f32),
    columns: usize,
    card_width: f32,
    card_height: f32,
    /// Whole rows in view, at least one: how far Page Up and Page Down go.
    page_rows: usize,
    /// Whether a whole row is no taller than the view.
    card_fits: bool,
}

impl Layout {
    fn new(width: f32, height: f32) -> Self {
        let space = (width, height);
        let width = (width - 2. * PADDING).max(0.);
        let columns = (width / (MAX_CARD_WIDTH + GAP)).ceil().max(1.);
        let card_width = (width - GAP * (columns - 1.)).max(0.) / columns;
        let card_height = card_width / CARD_RATIO;
        let rows = (height - 2. * PADDING) / (card_height + GAP);
        Self {
            space,
            columns: columns as usize,
            card_width,
            card_height,
            page_rows: rows.max(1.) as usize,
            card_fits: rows >= 1.,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Move {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

/// The card a key moves to from `current`. It stops at the ends; Down from above a short last row
/// goes to the last card.
fn step(current: Option<usize>, count: usize, layout: Layout, to: Move) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let Some(ix) = current else {
        return Some(if matches!(to, Move::Last) { last } else { 0 });
    };
    let columns = layout.columns.max(1);
    let page = columns * layout.page_rows.max(1);
    Some(match to {
        Move::Left => ix.saturating_sub(1),
        Move::Right => (ix + 1).min(last),
        Move::Up => ix.checked_sub(columns).unwrap_or(ix),
        Move::Down if ix / columns == last / columns => ix,
        Move::Down => (ix + columns).min(last),
        Move::PageUp => ix.saturating_sub(page),
        Move::PageDown => (ix + page).min(last),
        Move::First => 0,
        Move::Last => last,
    })
}

/// MyMediaScanner's `MediaItemCard._semanticLabel`: the whole card read as one thing.
fn card_label(item: &MediaSummary) -> String {
    let mut parts = vec![item.title.clone(), item.media_type.label().to_string()];
    parts.extend(item.year.map(|year| year.to_string()));
    parts.extend(
        item.user_rating
            .map(|rating| format!("Rated {}", catalogue::one_decimal(rating))),
    );
    parts.join(", ")
}

/// MyMediaScanner's Classic media colours (`app_colors.dart`).
fn media_colour(kind: MediaType) -> Rgba {
    rgb(match kind {
        MediaType::Film => 0xE53935,
        MediaType::Tv => 0xFF7043,
        MediaType::Music => 0x7E57C2,
        MediaType::Book => 0x43A047,
        MediaType::Game => 0x1E88E5,
        MediaType::Unknown => 0x757575,
    })
}

pub struct CollectionGrid {
    table: Entity<TableState<CollectionRows>>,
    covers: Entity<Covers>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// As last drawn; the keys move by it.
    layout: Rc<Cell<Layout>>,
    /// A card to bring into view at the next draw, once the columns are known.
    reveal: Rc<Cell<Option<usize>>>,
    /// The last query result shown, to notice a new one.
    finished: u64,
    _updates: [Subscription; 2],
}

impl CollectionGrid {
    pub fn new(
        table: Entity<TableState<CollectionRows>>,
        covers: Entity<Covers>,
        cx: &mut Context<Self>,
    ) -> Self {
        let updates = cx.observe(&table, |this, table, cx| {
            let finished = table.read(cx).delegate().finished;
            if this.finished != finished {
                this.finished = finished;
                this.reveal_selection(cx);
            }
            cx.notify();
        });
        let cover_updates = cx.observe(&covers, |_, _, cx| cx.notify());
        Self {
            table,
            covers,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            layout: Rc::default(),
            reveal: Rc::default(),
            finished: 0,
            _updates: [updates, cover_updates],
        }
    }

    /// How far the grid is scrolled, in pixels.
    #[cfg(feature = "measure")]
    pub fn scrolled(&self) -> f32 {
        self.scroll.0.borrow().base_handle.offset().y.into()
    }

    /// Brings the selected card into view, or the first one, as the table does with its rows.
    pub fn reveal_selection(&mut self, cx: &mut Context<Self>) {
        self.reveal
            .set(Some(self.table.read(cx).selected_row().unwrap_or(0)));
        cx.notify();
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.table
            .update(cx, |table, cx| table.set_selected_row(ix, cx));
        self.reveal_selection(cx);
    }

    fn go(&mut self, to: Move, cx: &mut Context<Self>) {
        let table = self.table.read(cx);
        let count = table.delegate().rows.len();
        if let Some(ix) = step(table.selected_row(), count, self.layout.get(), to) {
            self.select(ix, cx);
        }
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        if self.table.read(cx).selected_row().is_none() {
            cx.propagate();
            return;
        }
        self.table.update(cx, |table, cx| table.clear_selection(cx));
    }

    fn card(
        view: &Entity<Self>,
        ix: usize,
        layout: Layout,
        count: usize,
        cx: &App,
    ) -> impl IntoElement {
        let table = view.read(cx).table.read(cx);
        let item = &table.delegate().items[table.delegate().rows[ix]];
        let selected = table.selected_row() == Some(ix);
        let cover = item
            .cover_url
            .as_ref()
            .and_then(|address| view.read(cx).covers.read(cx).get(address));
        let theme = cx.theme();
        let badges = h_flex()
            .justify_between()
            .child(
                div()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(media_colour(item.media_type))
                    .text_color(white())
                    .text_size(rems(0.625))
                    .child(item.media_type.label()),
            )
            .when_some(item.user_rating, |row, rating| {
                row.child(
                    h_flex()
                        .gap(px(2.))
                        .text_xs()
                        .child(div().text_color(rgb(0xFFA000)).child("★"))
                        .child(catalogue::one_decimal(rating)),
                )
            });
        v_flex()
            .id(("card", ix))
            .role(Role::ListBoxOption)
            .test_support()
            .aria_label(card_label(item))
            .aria_selected(selected)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(count)
            .when(selected, |card| card.aria_active_descendant())
            .w(px(layout.card_width))
            .h(px(layout.card_height))
            .flex_shrink_0()
            .overflow_hidden()
            .rounded(theme.radius_lg)
            .border_2()
            .border_color(if selected {
                theme.primary
            } else {
                theme.border
            })
            .bg(theme.background)
            .hover(|card| card.bg(theme.secondary))
            .child({
                // Inside the card's 2 px border, so its corners don't show past the card's.
                let corners = theme.radius_lg - px(2.);
                let shown = cover.is_some();
                let picture = covers::picture(cover, ObjectFit::Cover, corners, cx)
                    .flex_1()
                    .min_h_0();
                if shown {
                    picture.id(("cover", ix)).test_support().into_any_element()
                } else {
                    picture.into_any_element()
                }
            })
            .child(
                v_flex()
                    .flex_shrink_0()
                    .p(px(10.))
                    .child(badges)
                    .child(
                        div()
                            .mt(px(6.))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(SharedString::from(item.title.clone())),
                    )
                    .when_some(item.year, |text, year| {
                        text.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(year.to_string()),
                        )
                    }),
            )
            .on_click({
                let view = view.clone();
                move |_, _, cx| view.update(cx, |grid, cx| grid.select(ix, cx))
            })
    }

    /// Asks for the covers of the cards being drawn.
    fn want_covers(
        view: &Entity<Self>,
        cards: Range<usize>,
        layout: Layout,
        window: &Window,
        cx: &mut App,
    ) {
        let grid = view.read(cx);
        let covers = grid.covers.clone();
        if !covers.read(cx).is_on() {
            return;
        }
        let data = grid.table.read(cx).delegate();
        // The whole card's height, so that a cover fills the space above the text without being
        // enlarged: a card is about as much taller than wide as a cover is.
        let height = (layout.card_height * window.scale_factor()) as u32;
        let wanted = data.rows[cards]
            .iter()
            .filter_map(|&row| data.items[row].cover_url.clone())
            .map(|address| Wanted { address, height })
            .collect();
        covers.update(cx, |covers, cx| covers.want(Viewer::Grid, wanted, cx));
    }

    /// The cards, laid out for the space they get: the columns depend on it, so the list is built
    /// once the space is known. Only the rows in view are drawn.
    fn cards(&self, count: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let selected = self.table.read(cx).selected_row();
        let (scroll, layout, reveal) = (
            self.scroll.clone(),
            self.layout.clone(),
            self.reveal.clone(),
        );
        canvas(
            move |bounds, window, cx| {
                let now = Layout::new(bounds.size.width.into(), bounds.size.height.into());
                let before = layout.replace(now);
                // Any change of space can move the selected card out of view, so bring it back.
                let moved = selected.filter(|_| before != now);
                if let Some(ix) = reveal.take().or(moved) {
                    let row = ix / now.columns;
                    if selected.is_some() && !now.card_fits {
                        // Only part of a card fits: show its lower end, where the title is.
                        scroll.scroll_to_item_strict(row, ScrollStrategy::Bottom);
                    } else {
                        scroll.scroll_to_item(row, ScrollStrategy::Nearest);
                    }
                }
                let mut list = uniform_list(
                    "cards",
                    count.div_ceil(now.columns),
                    move |rows, window, cx| {
                        let cards = rows.start * now.columns..(rows.end * now.columns).min(count);
                        Self::want_covers(&view, cards, now, window, cx);
                        rows.map(|row| {
                            let first = row * now.columns;
                            let cards = (first..(first + now.columns).min(count))
                                .map(|ix| Self::card(&view, ix, now, count, cx))
                                .collect::<Vec<_>>();
                            h_flex()
                                .h(px(now.card_height + GAP))
                                .items_start()
                                .gap(px(GAP))
                                .children(cards)
                        })
                        .collect()
                    },
                )
                .size_full()
                .p(px(PADDING))
                .track_scroll(&scroll)
                .into_any_element();
                list.prepaint_as_root(bounds.origin, bounds.size.map(Into::into), window, cx);
                list
            },
            |_, mut list, window, cx| list.paint(window, cx),
        )
        .size_full()
    }
}

impl Focusable for CollectionGrid {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CollectionGrid {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = self.table.read(cx).delegate();
        let count = data.rows.len();
        let empty = (count == 0).then(|| data.empty_state(cx).into_any_element());
        let ring = cx.theme().ring;
        div()
            .id("grid")
            .role(Role::ListBox)
            .test_support()
            .aria_label("Collection")
            .size_full()
            .relative()
            .border_1()
            .border_color(cx.theme().background)
            .focus_visible(move |grid| grid.border_color(ring))
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(cx.listener(|grid, _: &SelectLeft, _, cx| grid.go(Move::Left, cx)))
            .on_action(cx.listener(|grid, _: &SelectRight, _, cx| grid.go(Move::Right, cx)))
            .on_action(cx.listener(|grid, _: &SelectUp, _, cx| grid.go(Move::Up, cx)))
            .on_action(cx.listener(|grid, _: &SelectDown, _, cx| grid.go(Move::Down, cx)))
            .on_action(cx.listener(|grid, _: &SelectPageUp, _, cx| grid.go(Move::PageUp, cx)))
            .on_action(cx.listener(|grid, _: &SelectPageDown, _, cx| grid.go(Move::PageDown, cx)))
            .on_action(cx.listener(|grid, _: &SelectFirst, _, cx| grid.go(Move::First, cx)))
            .on_action(cx.listener(|grid, _: &SelectLast, _, cx| grid.go(Move::Last, cx)))
            .on_action(cx.listener(Self::cancel))
            .when(count > 0, |grid| grid.child(self.cards(count, cx)))
            .children(empty)
            .vertical_scrollbar(&self.scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::{Layout, Move, card_label, step};
    use scanner_domain::catalogue::{MediaSummary, MediaType};

    fn columns_and_width(width: f32) -> (usize, f32) {
        let layout = Layout::new(width + 32., 1000.);
        (layout.columns, layout.card_width)
    }

    #[test]
    fn cards_are_laid_out_as_flutters_grid_lays_them_out() {
        // Worked out by hand from `getLayout`: ceil(width / 212) columns, at least one, sharing
        // what the 12 px gaps leave.
        assert_eq!(columns_and_width(600.), (3, 192.));
        assert_eq!(columns_and_width(424.), (2, 206.), "an exact multiple");
        assert_eq!(columns_and_width(425.), (3, 401. / 3.));
        assert_eq!(columns_and_width(200.), (1, 200.));
        assert_eq!(columns_and_width(0.), (1, 0.));
        let layout = Layout::new(632., 1000.);
        assert_eq!(layout.card_height, 192. / 0.65);
        assert_eq!(
            layout.page_rows, 3,
            "968 px holds three rows of about 307 px"
        );
        assert!(layout.card_fits);
        let short = Layout::new(632., 300.);
        assert_eq!(short.page_rows, 1, "never less than one");
        assert!(!short.card_fits, "a 307 px row in 268 px");
        assert_eq!(Layout::new(0., 0.).columns, 1);
    }

    #[test]
    fn keys_move_by_card_row_and_page_and_stop_at_the_ends() {
        let layout = Layout {
            columns: 3,
            page_rows: 2,
            ..Layout::default()
        };
        // Eight cards: 0 1 2 / 3 4 5 / 6 7.
        for (from, to, expected) in [
            (4, Move::Left, 3),
            (3, Move::Left, 2),
            (0, Move::Left, 0),
            (2, Move::Right, 3),
            (7, Move::Right, 7),
            (4, Move::Up, 1),
            (1, Move::Up, 1),
            (1, Move::Down, 4),
            (5, Move::Down, 7),
            (6, Move::Down, 6),
            (7, Move::PageUp, 1),
            (1, Move::PageUp, 0),
            (1, Move::PageDown, 7),
            (0, Move::PageDown, 6),
            (4, Move::First, 0),
            (4, Move::Last, 7),
        ] {
            assert_eq!(
                step(Some(from), 8, layout, to),
                Some(expected),
                "{to:?} from {from}"
            );
        }
        assert_eq!(step(None, 8, layout, Move::Down), Some(0));
        assert_eq!(step(None, 8, layout, Move::Last), Some(7));
        assert_eq!(step(None, 0, layout, Move::Down), None);
    }

    #[test]
    fn a_card_reads_as_mymediascanners_does() {
        let mut item = MediaSummary::new("a".into(), "Arrival".into(), "x".into(), MediaType::Film);
        assert_eq!(card_label(&item), "Arrival, Film");
        item.year = Some(2016);
        item.user_rating = Some(2.25);
        assert_eq!(
            card_label(&item),
            "Arrival, Film, 2016, Rated 2.3",
            "rounded as Dart rounds"
        );
    }
}
