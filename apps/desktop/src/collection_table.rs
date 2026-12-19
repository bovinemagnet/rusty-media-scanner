use std::{path::PathBuf, sync::Arc, time::Instant};

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme,
    label::Label,
    table::{Column, ColumnSort, TableDelegate, TableState},
};
use gpui_kit::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement, Pixels, Role, SharedString,
    StatefulInteractiveElement as _, Styled, Task, Window, div, prelude::FluentBuilder as _, px,
};
use jiff::{Timestamp, tz::TimeZone};
use scanner_domain::catalogue::{
    self, CollectionQuery, MediaSummary, MediaType, SortField, TextMatch,
};
use scanner_storage::{DataDir, Database, MediaItemRow, StorageError, media_items};

/// Where the rows come from. Demo data and a library are never mixed (decision record 0005).
#[derive(Clone, Debug)]
pub enum Source {
    /// Synthetic rows, visibly labelled; `count` changes with the stress toggle.
    Demo { count: usize },
    /// The library in this data folder, opened in the background.
    Library(PathBuf),
}

impl Source {
    pub fn is_demo(&self) -> bool {
        matches!(self, Source::Demo { .. })
    }
}

/// A change to one item of a library. Each is logged for sync as MyMediaScanner logs it.
#[derive(Clone, Copy, Debug)]
pub enum Change {
    /// Moves the item to the trash.
    Delete,
    /// Brings it back from the trash.
    Restore,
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
    Barcode,
    Added,
    Rating,
}

impl CollectionColumn {
    /// MyMediaScanner's columns, plus Year, which it sorts by from a menu instead.
    const ALL: [Self; 8] = [
        Self::Title,
        Self::Creator,
        Self::Type,
        Self::Year,
        Self::Format,
        Self::Barcode,
        Self::Added,
        Self::Rating,
    ];

    /// The sort a header click applies; Barcode doesn't sort, as in MyMediaScanner.
    fn sort(self) -> Option<SortField> {
        Some(match self {
            Self::Title => SortField::Title,
            Self::Creator => SortField::Creator,
            Self::Type => SortField::MediaType,
            Self::Year => SortField::Year,
            Self::Format => SortField::Format,
            Self::Barcode => return None,
            Self::Added => SortField::DateAdded,
            Self::Rating => SortField::UserRating,
        })
    }
}

/// MyMediaScanner's `DateFormat.yMMMd()` in English ("Dec 6, 2025"), in `zone`. A date that
/// can't be represented is blank.
pub fn added_label(millis: i64, zone: &TimeZone) -> String {
    local_time(millis, zone, "%b %-d, %Y")
}

/// When an item was deleted, as MyMediaScanner's trash shows it ("FILM • Trashed Dec 6, 2025 3:04 PM").
pub fn trashed_label(item: &MediaItemRow, zone: &TimeZone) -> String {
    format!(
        "{} • Trashed {}",
        MediaType::from_stored(&item.media_type)
            .label()
            .to_uppercase(),
        local_time(item.updated_at, zone, "%b %-d, %Y %-I:%M %p")
    )
}

fn local_time(millis: i64, zone: &TimeZone, format: &str) -> String {
    Timestamp::from_millisecond(millis)
        .map(|at| {
            at.to_zoned_datetime(zone.clone())
                .strftime(format)
                .to_string()
        })
        .unwrap_or_default()
}

/// A star and one decimal, as MyMediaScanner shows a rating; blank without one.
pub fn rating_label(rating: Option<f64>) -> String {
    rating.map_or_else(String::new, |rating| format!("★ {}", one_decimal(rating)))
}

/// Dart's `toStringAsFixed(1)`, for a rating.
pub fn one_decimal(rating: f64) -> String {
    // x.25 and x.75 are exact halves in tenths. Dart rounds them away from zero, and Rust's
    // formatting rounds them to even, so round them here first.
    let quarters = rating * 4.0;
    let rating = if quarters.fract() == 0.0 && quarters % 2.0 != 0.0 {
        (rating * 10.0).abs().ceil().copysign(rating) / 10.0
    } else {
        rating
    };
    format!("{rating:.1}")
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
    /// Why the last search couldn't run; cleared by the next query.
    pub search_failure: Option<String>,
    /// Why the last change couldn't be saved; cleared by the next one or by you.
    pub write_failure: Option<String>,
    /// The library's deleted items, the last one deleted first. Read with the items.
    pub trash: Vec<MediaItemRow>,
    /// After a change the list stays where it is; a new search, filter or sort starts at the top.
    keep_place: bool,
    /// Everything the last load read. `items` changes only with `rows`, when a query finishes, so a
    /// render between a load and its query never pairs old rows with new items.
    loaded_items: Arc<Vec<MediaSummary>>,
    /// The columns in their on-screen order; a drag in the header reorders them.
    columns: Vec<CollectionColumn>,
    /// Read once: jiff re-reads the system zone every few minutes, and `text` runs in `render`.
    pub zone: TimeZone,
    /// The genres "More filters" offers, found with the rows on the background executor.
    pub genres: Vec<String>,
    /// The in-app text scale; column widths follow it.
    text_scale: f32,
    /// The widths on screen when the sort last changed outside the header, so that rebuilding the
    /// columns keeps the ones you dragged.
    widths: Vec<(CollectionColumn, Pixels)>,
    database: Option<Arc<Database>>,
    loaded: bool,
    generation: u64,
    /// The last query whose rows arrived, so the grid can notice new ones. A change doesn't count.
    pub finished: u64,
    load_generation: u64,
    task: Option<Task<()>>,
    load_task: Option<Task<()>>,
}

struct Library {
    items: Vec<MediaSummary>,
    trash: Vec<MediaItemRow>,
    database: Option<Arc<Database>>,
}

/// Runs on the background executor: `DataDir::open` and `Database::call` block.
fn load(
    source: Source,
    extra: Vec<MediaSummary>,
    database: Option<Arc<Database>>,
) -> Result<Library, String> {
    match source {
        Source::Demo { count } => {
            let mut all = crate::demo::catalogue(count);
            all.extend(extra);
            Ok(Library {
                items: all,
                trash: Vec::new(),
                database: None,
            })
        }
        Source::Library(dir) => {
            let opening = database.is_none();
            let database = match database {
                Some(database) => database,
                None => Arc::new(DataDir::new(dir).open().map_err(|e| {
                    tracing::error!(error = %e.for_log(), "the library couldn't be opened");
                    format!("The library couldn't be opened: {e}")
                })?),
            };
            let (items, trash) = database
                .call(|conn| Ok((media_items::summaries(conn)?, media_items::trash(conn)?)))
                .map_err(|e: StorageError| {
                    tracing::error!(error = %e.for_log(), "the library couldn't be read");
                    format!("The library couldn't be read: {e}")
                })?;
            if opening {
                tracing::info!(items = items.len(), trash = trash.len(), "library opened");
            }
            Ok(Library {
                items,
                trash,
                database: Some(database),
            })
        }
    }
}

impl CollectionRows {
    pub fn new(source: Source) -> Self {
        // A library searches as MyMediaScanner does; the demo keeps its word search.
        let text_match = if source.is_demo() {
            TextMatch::Words
        } else {
            TextMatch::Title
        };
        Self {
            items: Arc::new(Vec::new()),
            rows: Vec::new(),
            query: CollectionQuery {
                text_match,
                ..CollectionQuery::default()
            },
            source,
            busy: true,
            elapsed_ms: 0,
            session_items: Vec::new(),
            pending_select: None,
            failure: None,
            search_failure: None,
            write_failure: None,
            trash: Vec::new(),
            keep_place: false,
            loaded_items: Arc::new(Vec::new()),
            database: None,
            loaded: false,
            generation: 0,
            finished: 0,
            load_generation: 0,
            task: None,
            load_task: None,
            columns: CollectionColumn::ALL.to_vec(),
            zone: TimeZone::system(),
            genres: Vec::new(),
            text_scale: 1.0,
            widths: Vec::new(),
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
                    Ok(library) => {
                        data.loaded_items = Arc::new(library.items);
                        data.trash = library.trash;
                        data.database = library.database.or(data.database.take());
                        data.failure = None;
                    }
                    Err(message) => {
                        data.loaded_items = Arc::new(Vec::new());
                        data.trash = Vec::new();
                        data.failure = Some(message);
                    }
                }
                data.run_query(cx);
            });
        }));
        cx.notify();
    }

    /// Saves a change on the database's own thread, then reads the library again. Nothing on screen
    /// changes until it is saved, and a failure says why.
    pub fn change(&mut self, change: Change, id: String, cx: &mut Context<TableState<Self>>) {
        let Some(database) = self.database.clone() else {
            return;
        };
        self.write_failure = None;
        let now = Timestamp::now().as_millisecond();
        let what = match change {
            Change::Delete => "deleted",
            Change::Restore => "restored",
        };
        let work = cx.background_executor().spawn(async move {
            let item = id.clone();
            let saved = database
                .call(move |conn| match change {
                    Change::Delete => media_items::soft_delete(conn, &id, now),
                    Change::Restore => media_items::restore(conn, &id, now),
                })
                .map_err(StorageError::from);
            match &saved {
                Ok(true) => tracing::info!(%item, "item {what}"),
                Ok(false) => tracing::warn!(%item, "the item wasn't there to be {what}"),
                Err(e) => {
                    tracing::error!(%item, error = %e.for_log(), "the item couldn't be {what}");
                }
            }
            saved
        });
        // Detached, so that a second change never cancels the first.
        cx.spawn(async move |this, cx| {
            let saved = work.await;
            let _ = this.update(cx, |table, cx| {
                let data = table.delegate_mut();
                match saved {
                    Ok(_) => {
                        data.keep_place = true;
                        data.load(cx);
                    }
                    Err(e) => {
                        data.write_failure = Some(format!("The item couldn't be {what}: {e}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Runs the current query over the loaded items. Before the first load finishes, the load runs it.
    pub fn request(&mut self, cx: &mut Context<TableState<Self>>) {
        self.keep_place = false;
        self.run_query(cx);
    }

    fn run_query(&mut self, cx: &mut Context<TableState<Self>>) {
        self.generation += 1;
        self.busy = true;
        if !self.loaded {
            cx.notify();
            return;
        }
        let generation = self.generation;
        let keep_place = self.keep_place;
        let items = self.loaded_items.clone();
        let query = self.query.clone();
        // A library searches its full-text index from two characters, as MyMediaScanner does.
        let index = self
            .database
            .clone()
            .filter(|_| catalogue::uses_full_text(&query.text));
        let work = cx.background_executor().spawn(async move {
            let start = Instant::now();
            let genres = catalogue::facet_genres(&items, query.media_type, &query.facets.genres);
            let (rows, failure) = match index {
                Some(database) => {
                    let text = query.text.clone();
                    match database.call(move |conn| media_items::search_ids(conn, &text)) {
                        Ok(ids) => (catalogue::ranked(&items, &ids, &query), None),
                        Err(e) => {
                            let e = StorageError::from(e);
                            tracing::error!(error = %e.for_log(), "the search couldn't run");
                            (Vec::new(), Some(format!("The search couldn't run: {e}")))
                        }
                    }
                }
                None => (catalogue::query(&items, &query), None),
            };
            (items, rows, start.elapsed().as_millis(), failure, genres)
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let (items, rows, elapsed_ms, search_failure, genres) = work.await;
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
                data.genres = genres;
                data.search_failure = search_failure;
                data.elapsed_ms = elapsed_ms;
                data.busy = false;
                if !keep_place {
                    data.finished = generation;
                }
                if let Some(row) = selected {
                    table.set_selected_row(row, cx);
                    if !keep_place {
                        table.scroll_to_row(row, cx);
                    }
                } else {
                    table.clear_selection(cx);
                    if !keep_place && !table.delegate().rows.is_empty() {
                        table.scroll_to_row(0, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Sorts from outside the table. Kit keeps its own copy of the header arrows, so the columns are
    /// rebuilt, at the widths they have now.
    pub fn sort_by(
        table: &mut TableState<Self>,
        field: SortField,
        descending: bool,
        cx: &mut Context<TableState<Self>>,
    ) {
        let widths = (0..table.delegate().columns.len())
            .filter_map(|ix| Some((table.delegate().columns[ix], table.col_width(ix)?)))
            .collect();
        let data = table.delegate_mut();
        data.widths = widths;
        (data.query.sort, data.query.descending) = (field, descending);
        table.refresh(cx);
        table.delegate_mut().request(cx);
    }

    /// Column widths are set in pixels, so they grow with the text; this resets any dragged widths.
    pub fn set_text_scale(
        table: &mut TableState<Self>,
        scale: f32,
        cx: &mut Context<TableState<Self>>,
    ) {
        let data = table.delegate_mut();
        data.text_scale = scale;
        data.widths.clear();
        table.refresh(cx);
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
            CollectionColumn::Barcode => item.barcode.clone(),
            CollectionColumn::Added => added_label(item.date_added, &self.zone),
            CollectionColumn::Rating => rating_label(item.user_rating),
        }
    }

    /// What to show in place of rows, in the table and the grid alike: why the library or a search
    /// failed, or why there is nothing to see.
    pub fn empty_state(&self, cx: &App) -> impl IntoElement + use<> {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .when_some(
                self.failure.clone().or(self.search_failure.clone()),
                |empty, message| {
                    empty.child(
                        div()
                            .id("library-error")
                            .role(Role::Alert)
                            .test_support()
                            .aria_label(message.clone())
                            .text_color(cx.theme().danger)
                            .child(Label::new(message)),
                    )
                },
            )
            .when(
                self.failure.is_none() && self.search_failure.is_none(),
                |empty| {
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
                },
            )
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
        let kind = self.columns[col];
        let (key, label, width) = match kind {
            CollectionColumn::Title => ("title", "Title", 180.),
            // Narrower, and the header's label pushes its sort button past the column's edge.
            CollectionColumn::Creator => ("creator", "Artist / Director", 200.),
            CollectionColumn::Type => ("type", "Type", 80.),
            CollectionColumn::Year => ("year", "Year", 72.),
            CollectionColumn::Format => ("format", "Format", 90.),
            CollectionColumn::Barcode => ("barcode", "Barcode", 140.),
            CollectionColumn::Added => ("added", "Added", 120.),
            CollectionColumn::Rating => ("rating", "Rating", 96.),
        };
        let kept = self.widths.iter().find(|(column, _)| *column == kind);
        let width = kept.map_or(px(width * self.text_scale), |(_, width)| *width);
        let column = Column::new(key, label).width(width);
        let column = if kind == CollectionColumn::Rating {
            column.text_right()
        } else {
            column
        };
        // The arrow shows the current sort, which starts as MyMediaScanner's: Added, newest first.
        match kind.sort() {
            None => column,
            Some(field) if field == self.query.sort => column.sort(if self.query.descending {
                ColumnSort::Descending
            } else {
                ColumnSort::Ascending
            }),
            Some(_) => column.sortable(),
        }
    }
    fn perform_sort(
        &mut self,
        col: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let default = CollectionQuery::default();
        match (sort, self.columns[col].sort()) {
            // Kit's third click clears the arrow; that is MyMediaScanner's default sort.
            (ColumnSort::Default, _) | (_, None) => {
                (self.query.sort, self.query.descending) = (default.sort, default.descending);
            }
            (sort, Some(field)) => {
                (self.query.sort, self.query.descending) = (field, sort == ColumnSort::Descending);
            }
        }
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
        self.empty_state(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{added_label, rating_label};
    use jiff::tz::{Offset, TimeZone};

    #[test]
    fn dates_added_read_as_mymediascanner_shows_them() {
        // MyMediaScanner's `DateFormat.yMMMd()` in English, in local time.
        let added = 1_765_000_000_000; // 2025-12-06 05:46:40 UTC
        assert_eq!(added_label(added, &TimeZone::UTC), "Dec 6, 2025");
        let pacific = TimeZone::fixed(Offset::constant(-8));
        assert_eq!(added_label(added, &pacific), "Dec 5, 2025");
        assert_eq!(
            added_label(i64::MAX, &TimeZone::UTC),
            "",
            "a date that can't be represented is blank, not a panic"
        );
    }

    #[test]
    fn ratings_show_one_decimal_as_mymediascanner_does() {
        assert_eq!(rating_label(Some(4.5)), "★ 4.5");
        assert_eq!(rating_label(Some(4.0)), "★ 4.0");
        assert_eq!(rating_label(None), "");
        // Dart's `toStringAsFixed(1)` rounds an exact half away from zero; Rust rounds it to even.
        assert_eq!(rating_label(Some(2.25)), "★ 2.3");
        // Checked against Dart 3: 2.25 → 2.3, 3.75 → 3.8, 0.05 → 0.1, 2.35 → 2.4, 0.15 → 0.1.
        assert_eq!(rating_label(Some(3.75)), "★ 3.8");
        assert_eq!(rating_label(Some(0.05)), "★ 0.1");
        assert_eq!(rating_label(Some(2.35)), "★ 2.4");
        assert_eq!(
            rating_label(Some(0.15)),
            "★ 0.1",
            "0.15 is stored just below the half, so it rounds down in both"
        );
    }
}
