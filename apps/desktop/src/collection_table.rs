use std::{sync::Arc, time::Instant};

use gpui_kit::component::{
    ActiveTheme,
    label::Label,
    table::{Column, ColumnSort, TableDelegate, TableState},
};
use gpui_kit::{App, Context, IntoElement, ParentElement, SharedString, Styled, Task, Window, div};
use scanner_domain::catalogue::{self, CollectionQuery, MediaSummary, SortField};

pub struct CollectionRows {
    pub items: Arc<Vec<MediaSummary>>,
    pub rows: Vec<usize>,
    pub query: CollectionQuery,
    pub desired_count: usize,
    pub busy: bool,
    pub elapsed_ms: u128,
    /// Items added through the demo form. Kept only for this session and appended after the synthetic rows.
    pub session_items: Vec<MediaSummary>,
    /// Selected by ID when the next query result arrives.
    pub pending_select: Option<String>,
    generation: u64,
    task: Option<Task<()>>,
}

impl CollectionRows {
    pub fn new(count: usize) -> Self {
        Self {
            items: Arc::new(Vec::new()),
            rows: Vec::new(),
            query: CollectionQuery::default(),
            desired_count: count,
            busy: true,
            elapsed_ms: 0,
            session_items: Vec::new(),
            pending_select: None,
            generation: 0,
            task: None,
        }
    }

    pub fn request(&mut self, cx: &mut Context<TableState<Self>>) {
        self.generation += 1;
        self.busy = true;
        let generation = self.generation;
        let items = self.items.clone();
        let query = self.query.clone();
        let count = self.desired_count;
        let session_items = self.session_items.clone();
        let work = cx.background_executor().spawn(async move {
            let start = Instant::now();
            let items = if items.len() == count + session_items.len() {
                items
            } else {
                let mut all = crate::demo::catalogue(count);
                all.extend(session_items);
                Arc::new(all)
            };
            let rows = catalogue::query(&items, &query);
            (items, rows, start.elapsed().as_millis())
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let (items, rows, elapsed_ms) = work.await;
            let _ = this.update(cx, |table, cx| {
                if table.delegate().generation != generation {
                    return;
                }
                let pending = table.delegate_mut().pending_select.take();
                let selected_id = pending.or_else(|| {
                    table
                        .selected_row()
                        .and_then(|row| table.delegate().rows.get(row))
                        .map(|&ix| table.delegate().items[ix].id.clone())
                });
                let selected = selected_id
                    .as_ref()
                    .and_then(|id| catalogue::selected_row(&items, &rows, id));
                let data = table.delegate_mut();
                data.items = items;
                data.rows = rows;
                data.elapsed_ms = elapsed_ms;
                data.busy = false;
                if let Some(row) = selected {
                    table.set_selected_row(row, cx);
                    table.scroll_to_row(row, cx);
                } else {
                    table.clear_selection(cx);
                    if !table.delegate().rows.is_empty() {
                        table.scroll_to_row(0, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn text(&self, row: usize, col: usize) -> String {
        let item = &self.items[self.rows[row]];
        match col {
            0 => item.title.clone(),
            1 => item.creator.clone(),
            2 => item.media_type.label().into(),
            3 => item
                .year
                .map(|year| year.to_string())
                .unwrap_or_else(|| "—".into()),
            _ => item.format.clone(),
        }
    }
}

impl TableDelegate for CollectionRows {
    fn columns_count(&self, _: &App) -> usize {
        5
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, col: usize, _: &App) -> Column {
        let (key, label, width) = match col {
            0 => ("title", "Title", 290.),
            1 => ("creator", "Creator", 200.),
            2 => ("type", "Type", 90.),
            3 => ("year", "Year", 70.),
            _ => ("format", "Format", 100.),
        };
        let column = Column::new(key, label).width(width);
        if col < 4 { column.sortable() } else { column }
    }
    fn perform_sort(
        &mut self,
        col: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.query.sort = match col {
            1 => SortField::Creator,
            2 => SortField::MediaType,
            3 => SortField::Year,
            _ => SortField::Title,
        };
        self.query.descending = sort == ColumnSort::Descending;
        self.request(cx);
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div().child(self.text(row, col))
    }
    fn cell_label(&self, row: usize, col: usize, _: &App) -> Option<SharedString> {
        Some(self.text(row, col).into())
    }
    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .child(Label::new(if self.busy {
                "Preparing the demo collection…"
            } else {
                "No matching items. Try another search or category."
            }))
    }
}
