use std::{path::PathBuf, sync::Arc, time::Instant};

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme,
    label::Label,
    table::{Column, ColumnSort, TableDelegate, TableState},
};
use gpui_kit::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement as _, Styled, Task, Window, div, prelude::FluentBuilder as _,
};
use scanner_domain::catalogue::{self, CollectionQuery, MediaSummary, SortField};
use scanner_storage::{DataDir, Database, media_items};

/// Where the rows come from. Demo data and a library are never mixed (decision record 0005).
#[derive(Clone, Debug)]
pub enum Source {
    /// Synthetic rows, visibly labelled; `count` changes with the stress toggle.
    Demo { count: usize },
    /// The library in this data folder, opened in the background. Read-only for now.
    Library(PathBuf),
}

impl Source {
    pub fn is_demo(&self) -> bool {
        matches!(self, Source::Demo { .. })
    }
}

/// A table column. The table can reorder its columns, so every lookup goes through
/// `CollectionRows::columns`, never a fixed index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CollectionColumn {
    Title,
    Creator,
    Type,
    Year,
    Format,
}

pub struct CollectionRows {
    pub items: Arc<Vec<MediaSummary>>,
    pub rows: Vec<usize>,
    pub query: CollectionQuery,
    pub source: Source,
    pub busy: bool,
    pub elapsed_ms: u128,
    /// Items added through the demo form. Kept only for this session and appended after the synthetic rows.
    pub session_items: Vec<MediaSummary>,
    /// Selected by ID when the next query result arrives.
    pub pending_select: Option<String>,
    /// Why the library couldn't be read. No rows are shown then, and never demo rows.
    pub failure: Option<String>,
    /// Everything the last load read. `items` changes only with `rows`, when a query finishes, so a
    /// render between a load and its query never pairs old rows with new items.
    loaded_items: Arc<Vec<MediaSummary>>,
    /// The columns in their on-screen order; a drag in the header reorders them.
    columns: Vec<CollectionColumn>,
    database: Option<Arc<Database>>,
    loaded: bool,
    generation: u64,
    load_generation: u64,
    task: Option<Task<()>>,
    load_task: Option<Task<()>>,
}

type Loaded = Result<(Vec<MediaSummary>, Option<Arc<Database>>), String>;

/// Runs on the background executor: `DataDir::open` and `Database::call` block.
fn load(source: Source, extra: Vec<MediaSummary>, database: Option<Arc<Database>>) -> Loaded {
    match source {
        Source::Demo { count } => {
            let mut all = crate::demo::catalogue(count);
            all.extend(extra);
            Ok((all, None))
        }
        Source::Library(dir) => {
            let database = match database {
                Some(database) => database,
                None => Arc::new(
                    DataDir::new(dir)
                        .open()
                        .map_err(|e| format!("The library couldn't be opened: {e}"))?,
                ),
            };
            let items = database
                .call(|conn| media_items::summaries(conn))
                .map_err(|e| format!("The library couldn't be read: {e}"))?;
            Ok((items, Some(database)))
        }
    }
}

impl CollectionRows {
    pub fn new(source: Source) -> Self {
        Self {
            items: Arc::new(Vec::new()),
            rows: Vec::new(),
            query: CollectionQuery::default(),
            source,
            busy: true,
            elapsed_ms: 0,
            session_items: Vec::new(),
            pending_select: None,
            failure: None,
            loaded_items: Arc::new(Vec::new()),
            database: None,
            loaded: false,
            generation: 0,
            load_generation: 0,
            task: None,
            load_task: None,
            columns: vec![
                CollectionColumn::Title,
                CollectionColumn::Creator,
                CollectionColumn::Type,
                CollectionColumn::Year,
                CollectionColumn::Format,
            ],
        }
    }

    /// (Re)loads every item from the source in the background, then runs the current query.
    /// The latest load wins, like the latest query.
    pub fn load(&mut self, cx: &mut Context<TableState<Self>>) {
        self.load_generation += 1;
        self.loaded = false;
        self.busy = true;
        let generation = self.load_generation;
        let (source, extra, database) = (
            self.source.clone(),
            self.session_items.clone(),
            self.database.clone(),
        );
        let work = cx
            .background_executor()
            .spawn(async move { load(source, extra, database) });
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let loaded = work.await;
            let _ = this.update(cx, |table, cx| {
                let data = table.delegate_mut();
                if data.load_generation != generation {
                    return;
                }
                data.loaded = true;
                match loaded {
                    Ok((items, database)) => {
                        data.loaded_items = Arc::new(items);
                        data.database = database.or(data.database.take());
                        data.failure = None;
                    }
                    Err(message) => {
                        data.loaded_items = Arc::new(Vec::new());
                        data.failure = Some(message);
                    }
                }
                data.request(cx);
            });
        }));
        cx.notify();
    }

    /// Runs the current query over the loaded items. Before the first load finishes, the load runs it.
    pub fn request(&mut self, cx: &mut Context<TableState<Self>>) {
        self.generation += 1;
        self.busy = true;
        if !self.loaded {
            cx.notify();
            return;
        }
        let generation = self.generation;
        let items = self.loaded_items.clone();
        let query = self.query.clone();
        let work = cx.background_executor().spawn(async move {
            let start = Instant::now();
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
        match self.columns[col] {
            CollectionColumn::Title => item.title.clone(),
            CollectionColumn::Creator => item.creator.clone(),
            CollectionColumn::Type => item.media_type.label().into(),
            CollectionColumn::Year => item
                .year
                .map(|year| year.to_string())
                .unwrap_or_else(|| "—".into()),
            CollectionColumn::Format => item.format.clone(),
        }
    }
}

impl TableDelegate for CollectionRows {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, col: usize, _: &App) -> Column {
        let (key, label, width) = match self.columns[col] {
            CollectionColumn::Title => ("title", "Title", 290.),
            CollectionColumn::Creator => ("creator", "Creator", 200.),
            CollectionColumn::Type => ("type", "Type", 90.),
            CollectionColumn::Year => ("year", "Year", 70.),
            CollectionColumn::Format => ("format", "Format", 100.),
        };
        let column = Column::new(key, label).width(width);
        if self.columns[col] == CollectionColumn::Format {
            column
        } else {
            column.sortable()
        }
    }
    fn perform_sort(
        &mut self,
        col: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.query.sort = match self.columns[col] {
            CollectionColumn::Creator => SortField::Creator,
            CollectionColumn::Type => SortField::MediaType,
            CollectionColumn::Year => SortField::Year,
            CollectionColumn::Title | CollectionColumn::Format => SortField::Title,
        };
        self.query.descending = sort == ColumnSort::Descending;
        self.request(cx);
    }
    fn move_column(
        &mut self,
        col: usize,
        to: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        let column = self.columns.remove(col);
        self.columns.insert(to, column);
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
            .when_some(self.failure.clone(), |empty, message| {
                empty.child(
                    div()
                        .id("library-error")
                        .role(Role::Alert)
                        .test_support()
                        .aria_label(message.clone())
                        .text_color(cx.theme().danger)
                        .child(Label::new(message)),
                )
            })
            .when(self.failure.is_none(), |empty| {
                let message = if self.busy && self.source.is_demo() {
                    "Preparing the demo collection…"
                } else if self.busy {
                    "Opening your library…"
                } else if self.items.is_empty() && !self.source.is_demo() {
                    "This library has no items yet."
                } else {
                    "No matching items. Try another search or category."
                };
                empty.child(
                    div()
                        .id("collection-empty")
                        .test_support()
                        .aria_label(message)
                        .child(Label::new(message)),
                )
            })
    }
}
