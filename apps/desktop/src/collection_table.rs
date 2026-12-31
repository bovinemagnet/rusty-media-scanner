use std::{
    path::PathBuf,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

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
use scanner_domain::barcode;
use scanner_domain::batch::Item;
use scanner_domain::catalogue::{
    self, CollectionQuery, Facets, MediaSummary, MediaType, SortField, TextMatch,
};
use scanner_domain::lookup::{self, Found};
use scanner_storage::batches::{Past, Saving};
use scanner_storage::locations::{self, Location, Moved};
use scanner_storage::media_items::Missing;
use scanner_storage::shelves::{self, OnShelf, Shelf};
use scanner_storage::tags::{self, Renamed, Tag};
use scanner_storage::{
    BackupOptions, BarcodeMatch, Cancel, DataDir, Database, ItemDetails, ItemMetadata,
    MediaItemRow, Recovery, SharedClose, StorageError, backup_to_with, barcode_cache, batches,
    media_items,
};

use crate::scan::Scanned;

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
#[derive(Debug)]
pub enum Change {
    /// Moves the item with this ID to the trash.
    Delete(String),
    /// Brings it back from the trash.
    Restore(String),
    /// Saves what differs between the form as it opened and as it is now.
    Edit {
        id: String,
        before: Box<ItemMetadata>,
        after: Box<ItemMetadata>,
    },
    /// Adds an item, with what was scanned for it if anything was.
    Add {
        item: Box<ItemMetadata>,
        scanned: Option<Scanned>,
    },
    /// Sets or removes the rating.
    Rate { id: String, rating: Option<f64> },
}

impl Change {
    /// The item, for the log.
    fn item(&self) -> &str {
        match self {
            Change::Delete(id)
            | Change::Restore(id)
            | Change::Edit { id, .. }
            | Change::Rate { id, .. } => id,
            Change::Add { .. } => "new",
        }
    }

    /// Whether it puts an item in the collection. The wishlist isn't shown there.
    pub fn adds_to_collection(&self) -> bool {
        match self {
            Change::Add { scanned, .. } => !scanned.as_ref().is_some_and(|scan| scan.wishlist),
            _ => false,
        }
    }
}

/// A change to the tags, by ID. Each is logged for sync as MyMediaScanner logs it.
#[derive(Debug)]
pub enum TagChange {
    /// Makes a tag, unless there is one with the name, and puts it on the item.
    Add {
        name: String,
        item: String,
    },
    Assign {
        tag: String,
        item: String,
    },
    Remove {
        tag: String,
        item: String,
    },
    Rename {
        tag: String,
        name: String,
    },
    Delete(String),
}

impl TagChange {
    /// What it does, to which tag and which item, for the log. Never a name.
    fn said(&self) -> (&'static str, Option<String>, Option<String>) {
        let some = |id: &String| Some(id.clone());
        match self {
            TagChange::Add { item, .. } => ("add", None, some(item)),
            TagChange::Assign { tag, item } => ("assign", some(tag), some(item)),
            TagChange::Remove { tag, item } => ("remove", some(tag), some(item)),
            TagChange::Rename { tag, .. } => ("rename", some(tag), None),
            TagChange::Delete(tag) => ("delete", some(tag), None),
        }
    }
}

/// A change to the shelves. Shelves and items are named by their IDs.
pub enum ShelfChange {
    /// Makes an empty shelf.
    Make {
        name: String,
        description: String,
    },
    Rename {
        shelf: String,
        name: String,
    },
    Delete(String),
    /// Moves an item to before another, or to the end.
    Move {
        shelf: String,
        item: String,
        before: Option<String>,
    },
    /// Makes a shelf and puts the item on it.
    Create {
        name: String,
        item: String,
    },
    Put {
        shelf: String,
        item: String,
    },
    TakeOff {
        shelf: String,
        item: String,
    },
}

impl ShelfChange {
    /// What it does, to which shelf and which item, for the log. Never a name.
    fn said(&self) -> (&'static str, Option<String>, Option<String>) {
        let some = |id: &String| Some(id.clone());
        match self {
            ShelfChange::Make { .. } => ("make", None, None),
            ShelfChange::Rename { shelf, .. } => ("rename", some(shelf), None),
            ShelfChange::Delete(shelf) => ("delete", some(shelf), None),
            ShelfChange::Move { shelf, item, .. } => ("move", some(shelf), some(item)),
            ShelfChange::Create { item, .. } => ("create", None, some(item)),
            ShelfChange::Put { shelf, item } => ("put", some(shelf), some(item)),
            ShelfChange::TakeOff { shelf, item } => ("take off", some(shelf), some(item)),
        }
    }
}

/// A change to the locations. Locations and items are named by their IDs.
pub enum LocationChange {
    /// Makes one, in `parent` or at the top.
    Make {
        name: String,
        parent: Option<String>,
    },
    Rename {
        location: String,
        name: String,
    },
    Move {
        location: String,
        parent: Option<String>,
    },
    Delete(String),
    /// Puts an item in one, or in none.
    Put {
        item: String,
        location: Option<String>,
    },
}

impl LocationChange {
    /// What it does, to which location and which item, for the log. Never a name.
    fn said(&self) -> (&'static str, Option<String>, Option<String>) {
        let some = |id: &String| Some(id.clone());
        match self {
            LocationChange::Make { parent, .. } => ("make", parent.clone(), None),
            LocationChange::Rename { location, .. } => ("rename", some(location), None),
            LocationChange::Move { location, .. } => ("move", some(location), None),
            LocationChange::Delete(location) => ("delete", some(location), None),
            LocationChange::Put { item, location } => ("put", location.clone(), some(item)),
        }
    }
}

/// Every location, and the ID of the one that an item says it is in.
pub type Located = (Vec<Location>, Option<String>);

/// Every shelf, and the ID and the items of the open one, if there is any.
pub type Shelved = (Vec<Shelf>, Option<(String, Vec<OnShelf>)>);

const GONE: &str = "it is no longer in your library.";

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

pub fn local_time(millis: i64, zone: &TimeZone, format: &str) -> String {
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
    rating.map_or_else(String::new, |rating| {
        format!("★ {}", catalogue::one_decimal(rating))
    })
}

/// How long a swap waits for the library to be let go of, and how many times: ten seconds in all.
const CLOSE_WAIT: Duration = Duration::from_millis(20);
const CLOSE_WAITS: usize = 500;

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
    pub failure: Option<Failure>,
    /// No library in the folder yet: the window asks before one is made.
    pub first_run: bool,
    /// Set once asked to make a library where there is none.
    create: bool,
    /// What recovery did when the library opened, until it is dismissed.
    pub notice: Option<String>,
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
    /// Every tag's ID and name, as "More filters" offers them. Read with the items.
    pub tags: Vec<(String, String)>,
    /// The in-app text scale; column widths follow it.
    text_scale: f32,
    /// The widths on screen when the sort last changed outside the header, so that rebuilding the
    /// columns keeps the ones you dragged.
    widths: Vec<(CollectionColumn, Pixels)>,
    pub database: Option<Arc<Database>>,
    /// Another library is being swapped in: nothing may open or read one until that is done.
    replacing: bool,
    loaded: bool,
    generation: u64,
    /// The last query whose rows arrived, so the grid can notice new ones. A change doesn't count.
    pub finished: u64,
    load_generation: u64,
    other_changes: u64,
    task: Option<Task<()>>,
    load_task: Option<Task<()>>,
}

struct Library {
    items: Vec<MediaSummary>,
    tags: Vec<(String, String)>,
    trash: Vec<MediaItemRow>,
    database: Option<Arc<Database>>,
    first_run: bool,
    recovery: Recovery,
}

/// Why there is no library to show: a heading and what to do.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Failure {
    pub title: &'static str,
    pub message: String,
    /// The library is damaged, so restoring a backup is the way on.
    pub restore: bool,
}

impl Failure {
    /// The heading and message, as one sentence for a screen reader.
    pub fn spoken(&self) -> String {
        format!("{}. {}", self.title, self.message)
    }
}

/// What the window says when a library can't be opened. Each refusal changed nothing.
fn open_failure(e: &StorageError) -> Failure {
    let (title, message) = match e {
        StorageError::NewerSchema { found, supported } => (
            "This library is from a newer version",
            format!(
                "A newer version of Rusty Media Scanner made it (schema {found}; this one reads up to {supported}). Update Rusty Media Scanner to open it. Nothing was changed."
            ),
        ),
        StorageError::NotRustDatabase => (
            "This isn't a Rusty Media Scanner library",
            "The library file in this folder looks like a MyMediaScanner database, which this app never opens directly. Move it out of the folder and open this app again, then import a backup made in MyMediaScanner. Nothing was changed.".into(),
        ),
        StorageError::ForeignApplication(_) => (
            "This isn't a Rusty Media Scanner library",
            "The library file in this folder belongs to another application. Nothing was changed.".into(),
        ),
        StorageError::ReadOnly(_) => (
            "The library can't be written",
            "Check the permissions of the library's folder, then open it again. Nothing was changed.".into(),
        ),
        StorageError::Activation(_) => (
            "An interrupted import or restore couldn't be finished",
            format!("{e}."),
        ),
        _ => return unreadable("The library couldn't be opened", e),
    };
    Failure {
        title,
        message,
        ..Default::default()
    }
}

fn unreadable(title: &'static str, e: &StorageError) -> Failure {
    let restore = e.is_damaged();
    let message = if restore {
        format!(
            "Its file is damaged ({e}). Restore a backup to carry on; the damaged library is then kept in the previous folder. Nothing was changed."
        )
    } else {
        e.to_string()
    };
    Failure {
        title,
        message,
        restore,
    }
}

/// Runs on the background executor: `DataDir::open` and `Database::call` block.
fn load(
    source: Source,
    extra: Vec<MediaSummary>,
    database: Option<Arc<Database>>,
    create: bool,
) -> Result<Library, Failure> {
    match source {
        Source::Demo { count } => {
            let mut all = crate::demo::catalogue(count);
            all.extend(extra);
            Ok(Library {
                items: all,
                tags: Vec::new(),
                trash: Vec::new(),
                database: None,
                first_run: false,
                recovery: Recovery::NothingToDo,
            })
        }
        Source::Library(dir) => {
            let opening = database.is_none();
            let folder = DataDir::new(&dir);
            if opening && !create && !folder.has_library() {
                return Ok(Library {
                    items: Vec::new(),
                    tags: Vec::new(),
                    trash: Vec::new(),
                    database: None,
                    first_run: true,
                    recovery: Recovery::NothingToDo,
                });
            }
            let (database, recovery) = match database {
                Some(database) => (database, Recovery::NothingToDo),
                None => {
                    let created = !folder.has_library();
                    let (database, recovery) = folder.open_reporting().map_err(|e| {
                        tracing::error!(error = %e.for_log(), "the library couldn't be opened");
                        open_failure(&e)
                    })?;
                    // The log file starts only in a library that opened, so a refused folder is
                    // left as it was.
                    crate::logging::attach(&dir);
                    if created {
                        tracing::info!("library created");
                    }
                    match recovery {
                        Recovery::RolledForward => {
                            tracing::info!("an interrupted activation was finished")
                        }
                        Recovery::RolledBack => {
                            tracing::info!("an interrupted activation was undone")
                        }
                        Recovery::NothingToDo => {}
                    }
                    (Arc::new(database), recovery)
                }
            };
            let (items, tags, trash) = database
                .call(|conn| {
                    let items = media_items::summaries(conn)?;
                    Ok((items, tags::names(conn)?, media_items::trash(conn)?))
                })
                .map_err(|e: StorageError| {
                    tracing::error!(error = %e.for_log(), "the library couldn't be read");
                    unreadable("The library couldn't be read", &e)
                })?;
            if opening {
                tracing::info!(items = items.len(), trash = trash.len(), "library opened");
            }
            Ok(Library {
                items,
                tags,
                trash,
                database: Some(database),
                first_run: false,
                recovery,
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
            first_run: false,
            create: false,
            notice: None,
            search_failure: None,
            write_failure: None,
            trash: Vec::new(),
            keep_place: false,
            loaded_items: Arc::new(Vec::new()),
            database: None,
            replacing: false,
            loaded: false,
            generation: 0,
            finished: 0,
            load_generation: 0,
            other_changes: 0,
            task: None,
            load_task: None,
            columns: CollectionColumn::ALL.to_vec(),
            zone: TimeZone::system(),
            genres: Vec::new(),
            tags: Vec::new(),
            text_scale: 1.0,
            widths: Vec::new(),
        }
    }

    /// (Re)loads every item from the source in the background, then runs the current query.
    /// The latest load wins, like the latest query.
    pub fn load(&mut self, cx: &mut Context<TableState<Self>>) {
        if self.replacing {
            // `replace_library` loads once it is done.
            return;
        }
        self.load_generation += 1;
        self.loaded = false;
        self.busy = true;
        let generation = self.load_generation;
        let (source, extra, database, create) = (
            self.source.clone(),
            self.session_items.clone(),
            self.database.clone(),
            self.create,
        );
        let work = cx
            .background_executor()
            .spawn(async move { load(source, extra, database, create) });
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
                        data.tags = library.tags;
                        // A tag that is gone can't be chosen off any more.
                        let there = |id: &String| data.tags.iter().any(|(tag, _)| tag == id);
                        data.query.facets.tags.retain(there);
                        data.trash = library.trash;
                        data.database = library.database.or(data.database.take());
                        data.failure = None;
                        data.first_run = library.first_run;
                        match library.recovery {
                            Recovery::RolledForward => data.notice = Some("An import or restore was interrupted, and has now been finished. The library it replaced is kept in the previous folder.".into()),
                            Recovery::RolledBack => data.notice = Some("An import or restore was interrupted, and has been undone. Your library is as it was.".into()),
                            Recovery::NothingToDo => {}
                        }
                    }
                    Err(message) => {
                        data.loaded_items = Arc::new(Vec::new());
                        data.tags = Vec::new();
                        data.trash = Vec::new();
                        data.failure = Some(message);
                        data.notice = None;
                        // A library that couldn't be made says why, in place of the welcome.
                        data.first_run = false;
                    }
                }
                data.run_query(cx);
            });
        }));
        cx.notify();
    }

    /// Makes a library in the folder, where a first run found none, and opens it.
    pub fn start_empty(&mut self, cx: &mut Context<TableState<Self>>) {
        self.create = true;
        self.load(cx);
    }

    /// Swaps a staged database in for the library and opens it, keeping the old one in `previous`.
    /// If that fails, the old library is opened again and the error says why. Detach the task.
    pub fn replace_library(
        &mut self,
        staged: PathBuf,
        notice: String,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Result<(), String>> {
        let Source::Library(folder) = self.source.clone() else {
            return Task::ready(Err("the demo has no library to replace".into()));
        };
        // Whatever is still reading keeps its own hold on the database until it is done, and what
        // it brings is out of date.
        self.replacing = true;
        self.generation += 1;
        self.load_generation += 1;
        (self.task, self.load_task) = (None, None);
        (self.loaded, self.busy) = (false, true);
        (self.write_failure, self.notice, self.pending_select) = (None, None, None);
        let mut database = self.database.take();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut waits = 0;
            // Asked again and again, not blocking, so that a change under way can finish.
            let closed = loop {
                let Some(open) = database.take() else {
                    break Ok(());
                };
                let close = executor
                    .spawn(async move { Database::close_shared(open, Duration::ZERO) })
                    .await;
                match close {
                    SharedClose::Closed(closed) => {
                        break closed.map_err(|e| (e.for_log(), e.to_string()));
                    }
                    SharedClose::InUse(open) => {
                        database = Some(open);
                        if waits == CLOSE_WAITS {
                            let busy = "the library is still being used";
                            break Err((busy.into(), format!("{busy}. Try again in a moment")));
                        }
                        waits += 1;
                        executor.timer(CLOSE_WAIT).await;
                    }
                }
            };
            let swapped = match closed {
                Ok(()) => {
                    executor
                        .spawn(async move {
                            DataDir::new(&folder)
                                .swap_in(&staged, None)
                                .map_err(|e| (e.for_log(), e.to_string()))?;
                            // A first run's log starts here, so that it has the import.
                            crate::logging::attach(&folder);
                            Ok(())
                        })
                        .await
                }
                Err(e) => Err(e),
            };
            if let Err((for_log, _)) = &swapped {
                tracing::error!(error = %for_log, "the library couldn't be replaced");
            }
            let _ = this.update(cx, |table, cx| {
                let data = table.delegate_mut();
                data.replacing = false;
                data.database = database;
                data.keep_place = swapped.is_err();
                if swapped.is_ok() {
                    data.show_everything();
                    data.notice = Some(notice);
                    // The same item may be in both, but it is another library's.
                    table.clear_selection(cx);
                }
                table.delegate_mut().load(cx);
            });
            swapped.map_err(|(_, message)| format!("{message}."))
        })
    }

    /// Saves a copy of the open library as a new file, unless `cancel` says stop first. Changes made
    /// meanwhile wait for it.
    pub fn back_up(
        &self,
        to: PathBuf,
        cancel: Cancel,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Result<(), StorageError>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(Err(StorageError::Worker("no library is open".into())));
        };
        cx.background_executor().spawn(async move {
            let options = BackupOptions {
                cancel,
                ..Default::default()
            };
            match database.call(move |conn| backup_to_with(conn, &to, &options)) {
                Ok(info) => {
                    tracing::info!(rows = info.media_items, "backup saved");
                    Ok(())
                }
                Err(StorageError::Cancelled) => {
                    tracing::info!("the backup was cancelled");
                    Err(StorageError::Cancelled)
                }
                Err(e) => {
                    tracing::error!(error = %e.for_log(), "the backup couldn't be saved");
                    Err(e)
                }
            }
        })
    }

    /// Saves a change on the database's own thread, then reads the library again. Nothing on screen
    /// changes until it is saved, and a failure says why in `write_failure`. Returns whether it was
    /// saved; detach the task, so that nothing cancels the change.
    pub fn change(&mut self, change: Change, cx: &mut Context<TableState<Self>>) -> Task<bool> {
        let Some(database) = self.database.clone() else {
            return Task::ready(false);
        };
        self.write_failure = None;
        let now = Timestamp::now().as_millisecond();
        let what = match change {
            Change::Delete(_) => "deleted",
            Change::Restore(_) => "restored",
            Change::Edit { .. } => "edited",
            Change::Add { .. } => "added",
            Change::Rate { .. } => "rated",
        };
        let added = matches!(change, Change::Add { .. });
        let listed = change.adds_to_collection();
        let edited = matches!(change, Change::Edit { .. });
        let rated = matches!(change, Change::Rate { .. });
        let work = cx.background_executor().spawn(async move {
            let item = change.item().to_string();
            // The item's ID, and whether it was there to be changed.
            let saved: Result<(bool, String), StorageError> =
                database.call(move |conn| match change {
                    Change::Delete(id) => Ok((media_items::soft_delete(conn, &id, now)?, id)),
                    Change::Restore(id) => Ok((media_items::restore(conn, &id, now)?, id)),
                    Change::Edit { id, before, after } => {
                        Ok((media_items::edit(conn, &id, &before, &after, now)?, id))
                    }
                    Change::Add { item, scanned } => {
                        let id = match scanned {
                            Some(Scanned {
                                barcode,
                                found,
                                wishlist,
                                ..
                            }) => {
                                let found = found.as_deref();
                                media_items::add_scanned(
                                    conn, &item, &barcode, found, wishlist, now,
                                )?
                            }
                            None => media_items::add_by_hand(conn, &item, now)?,
                        };
                        Ok((true, id))
                    }
                    Change::Rate { id, rating } => {
                        Ok((media_items::rate(conn, &id, rating, now)?, id))
                    }
                });
            match &saved {
                Ok((true, item)) => tracing::info!(%item, "item {what}"),
                Ok((false, item)) => tracing::warn!(%item, "the item wasn't there to be {what}"),
                Err(e) => {
                    tracing::error!(%item, error = %e.for_log(), "the item couldn't be {what}");
                }
            }
            saved
        });
        let saving = cx.spawn(async move |this, cx| {
            let saved = work.await;
            this.update(cx, |table, cx| {
                let data = table.delegate_mut();
                let what = if added || edited { "saved" } else { what };
                let done = match saved {
                    Ok((found, id)) => {
                        data.keep_place = true;
                        if listed {
                            data.show_everything();
                        }
                        if listed || edited {
                            data.pending_select = Some(id);
                        }
                        if (edited || rated) && !found {
                            data.write_failure =
                                Some(format!("The item couldn't be {what}: {GONE}"));
                        }
                        data.load(cx);
                        found
                    }
                    Err(e) => {
                        data.write_failure = Some(format!("The item couldn't be {what}: {e}"));
                        false
                    }
                };
                cx.notify();
                done
            })
            .unwrap_or(false)
        });
        cx.notify();
        saving
    }

    /// Every tag, and whether this item has it, or why they couldn't be read.
    pub fn tags(
        &self,
        item: String,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Result<Vec<Tag>, String>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(Ok(Vec::new()));
        };
        cx.background_executor().spawn(async move {
            let read = database.call(move |conn| tags::list(conn, &item));
            read.map_err(|e| {
                let e = StorageError::from(e);
                tracing::error!(error = %e.for_log(), "the tags couldn't be read");
                format!("The tags couldn't be read: {e}")
            })
        })
    }

    /// Writes a change to the tags in the background, then reads the library again. The answer is
    /// why it couldn't be done, for whoever asked: it isn't a `write_failure`.
    pub fn change_tag(
        &mut self,
        change: TagChange,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Result<(), String>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(Err("No library is open.".into()));
        };
        let now = Timestamp::now().as_millisecond();
        let work = cx.background_executor().spawn(async move {
            let (what, tag, item) = change.said();
            let saved = database.call(move |conn| -> Result<Result<(), String>, StorageError> {
                // An item that has the tag already, or a tag that is gone already, is as it was wished.
                Ok(match change {
                    TagChange::Add { name, item } => {
                        let added = tags::add(conn, &name, &item, now)?;
                        added.map(|_| ()).ok_or(format!("The item couldn't be tagged: {GONE}"))
                    }
                    TagChange::Assign { tag, item } => {
                        tags::assign(conn, &tag, &item, now)?;
                        Ok(())
                    }
                    TagChange::Remove { tag, item } => {
                        tags::remove(conn, &tag, &item, now)?;
                        Ok(())
                    }
                    TagChange::Rename { tag, name } => match tags::rename(conn, &tag, &name, now)? {
                        Renamed::Done => Ok(()),
                        Renamed::Taken => Err("Another tag has that name.".into()),
                        Renamed::TakenByDeleted => Err("A deleted tag has that name. Add a tag with the name to bring that one back.".into()),
                        Renamed::Gone => Err(format!("The tag couldn't be renamed: {GONE}")),
                    },
                    TagChange::Delete(tag) => {
                        tags::delete(conn, &tag, now)?;
                        Ok(())
                    }
                })
            });
            let (tag, item) = (
                tag.map(tracing::field::display),
                item.map(tracing::field::display),
            );
            match saved {
                Ok(Ok(())) => {
                    tracing::info!(change = %what, tag, item, "a tag was saved");
                    Ok(())
                }
                Ok(Err(message)) => {
                    tracing::warn!(change = %what, tag, item, "a tag wasn't saved");
                    Err(message)
                }
                Err(e) => {
                    let error = e.for_log();
                    tracing::error!(change = %what, tag, item, %error, "a tag couldn't be saved");
                    Err(format!("The tag couldn't be saved: {e}"))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let saved = work.await;
            if saved.is_ok() {
                let _ = this.update(cx, |table, cx| {
                    table.delegate_mut().keep_place = true;
                    table.delegate_mut().load(cx);
                });
            }
            saved
        })
    }

    /// Holds the database as a task still using it would.
    #[cfg(all(test, feature = "ui-tests"))]
    pub fn hold(&self) -> Option<Arc<Database>> {
        self.database.clone()
    }

    /// How many items the open library's collection holds, whatever is searched for.
    pub fn library_items(&self) -> usize {
        self.loaded_items.len()
    }

    /// The demo, or a library that opened.
    pub fn can_add(&self) -> bool {
        self.source.is_demo() || self.database.is_some()
    }

    /// Clears the search and filters, so that nothing hides a new item.
    pub fn show_everything(&mut self) {
        self.query.text.clear();
        self.query.media_type = None;
        self.query.facets = Facets::default();
    }

    /// How many times the library has been read; the details are read again each time.
    pub fn loads(&self) -> u64 {
        self.load_generation
    }

    /// Differs once an item's details may have changed: after a load, and after a change that needs
    /// none, because the list doesn't show it.
    pub fn details_version(&self) -> (u64, u64) {
        (self.load_generation, self.other_changes)
    }

    /// Every shelf, and whether the item is on it.
    pub fn shelves_of(
        &self,
        item: String,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Result<Vec<Shelf>, String>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(Ok(Vec::new()));
        };
        cx.background_executor().spawn(async move {
            let read = database.call(move |conn| shelves::list(conn, &item));
            read.map_err(|e| {
                let e = StorageError::from(e);
                tracing::error!(error = %e.for_log(), "the shelves couldn't be read");
                format!("The shelves couldn't be read: {e}")
            })
        })
    }

    /// Every shelf, and the ID and the items of the one that is wanted, or of the first if that is gone.
    pub fn shelves_and_items(
        &self,
        wanted: Option<String>,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Result<Shelved, String>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(Ok((Vec::new(), None)));
        };
        cx.background_executor().spawn(async move {
            let read = database.call(move |conn| -> Result<Shelved, StorageError> {
                let shelves = shelves::list(conn, "")?;
                let open = (shelves
                    .iter()
                    .find(|shelf| wanted.as_ref() == Some(&shelf.id)))
                .or(shelves.first())
                .map(|shelf| shelf.id.clone());
                let contents = match open {
                    Some(id) => Some((id.clone(), shelves::contents(conn, &id)?)),
                    None => None,
                };
                Ok((shelves, contents))
            });
            read.map_err(|e| {
                tracing::error!(error = %e.for_log(), "the shelves couldn't be read");
                format!("The shelves couldn't be read: {e}")
            })
        })
    }

    /// Changes the shelves in the background, and answers with the ID of a shelf that was made. The
    /// list shows none, so only the details are read again, and after a move not even those. The error
    /// is for the user.
    pub fn change_shelf(
        &mut self,
        change: ShelfChange,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Result<Option<String>, String>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(Err("No library is open.".into()));
        };
        let now = Timestamp::now().as_millisecond();
        let is_move = matches!(change, ShelfChange::Move { .. });
        let work = cx.background_executor().spawn(async move {
            let (what, shelf, item) = change.said();
            let shelf = shelf.map(tracing::field::display);
            let item = item.map(tracing::field::display);
            // What is as it was wished already is no failure. `Err` is what has gone.
            type Saved = Result<Option<String>, String>;
            let saved = database.call(move |conn| -> Result<Saved, StorageError> {
                match change {
                    ShelfChange::Make { name, description } => {
                        return Ok(Ok(Some(shelves::make(conn, &name, &description, now)?)));
                    }
                    ShelfChange::Create { name, item } => {
                        let made = shelves::create(conn, &name, &item, now)?;
                        let gone = || format!("The item couldn't be put on the shelf: {GONE}");
                        return Ok(made.map(Some).ok_or_else(gone));
                    }
                    ShelfChange::Move {
                        shelf,
                        item,
                        before,
                    } => {
                        if !shelves::move_to(conn, &shelf, &item, before.as_deref(), now)? {
                            let gone = "The item couldn't be moved: the shelf has changed.";
                            return Ok(Err(gone.into()));
                        }
                    }
                    ShelfChange::Rename { shelf, name } => {
                        shelves::rename(conn, &shelf, &name, now)?;
                    }
                    ShelfChange::Delete(shelf) => {
                        shelves::delete(conn, &shelf, now)?;
                    }
                    ShelfChange::Put { shelf, item } => {
                        shelves::put(conn, &shelf, &item, now)?;
                    }
                    ShelfChange::TakeOff { shelf, item } => {
                        shelves::take_off(conn, &shelf, &item, now)?;
                    }
                }
                Ok(Ok(None))
            });
            match saved {
                Ok(Ok(made)) => {
                    tracing::info!(change = %what, shelf, item, "a shelf was saved");
                    Ok(made)
                }
                Ok(Err(gone)) => {
                    tracing::warn!(change = %what, shelf, item, "a shelf wasn't saved");
                    Err(gone)
                }
                Err(e) => {
                    let error = e.for_log();
                    tracing::error!(change = %what, shelf, item, %error, "a shelf couldn't be saved");
                    Err(format!("The shelf couldn't be saved: {e}"))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let saved = work.await;
            if saved.is_ok() && !is_move {
                let _ = this.update(cx, |table, cx| {
                    table.delegate_mut().other_changes += 1;
                    cx.notify();
                });
            }
            saved
        })
    }

    /// The tree of locations, and where `item` is.
    pub fn locations(
        &self,
        item: Option<String>,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Result<Located, String>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(Ok((Vec::new(), None)));
        };
        cx.background_executor().spawn(async move {
            let read = database.call(move |conn| -> Result<Located, StorageError> {
                let of_item = item
                    .map(|item| locations::of_item(conn, &item))
                    .transpose()?;
                Ok((locations::list(conn)?, of_item.flatten()))
            });
            read.map_err(|e| {
                tracing::error!(error = %e.for_log(), "the locations couldn't be read");
                format!("The locations couldn't be read: {e}")
            })
        })
    }

    /// Changes the locations in the background, and answers with the ID of one that was made. The
    /// list shows none, so only the details are read again. The error is for the user.
    pub fn change_location(
        &mut self,
        change: LocationChange,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Result<Option<String>, String>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(Err("No library is open.".into()));
        };
        let now = Timestamp::now().as_millisecond();
        let work = cx.background_executor().spawn(async move {
            let (what, location, item) = change.said();
            let location = location.map(tracing::field::display);
            let item = item.map(tracing::field::display);
            // `Err` is why it can't be done.
            type Saved = Result<Option<String>, &'static str>;
            let saved = database.call(move |conn| -> Result<Saved, StorageError> {
                let gone = "The location is no longer in your library.";
                Ok(match change {
                    LocationChange::Make { name, parent } => {
                        let made = locations::make(conn, &name, parent.as_deref(), now)?;
                        made.map(Some).ok_or(gone)
                    }
                    LocationChange::Rename { location, name } => {
                        let is_there = locations::rename(conn, &location, &name, now)?;
                        is_there.then_some(None).ok_or(gone)
                    }
                    LocationChange::Move { location, parent } => {
                        match locations::move_to(conn, &location, parent.as_deref(), now)? {
                            Moved::Done => Ok(None),
                            Moved::Inside => {
                                Err("A location can't go into itself or into one that is in it.")
                            }
                            Moved::Gone => Err(gone),
                        }
                    }
                    LocationChange::Delete(location) => {
                        locations::delete(conn, &location, now)?;
                        Ok(None)
                    }
                    LocationChange::Put { item, location } => {
                        if locations::put(conn, &item, location.as_deref(), now)? {
                            Ok(None)
                        } else {
                            Err("The item couldn't be put there: it or the location is no longer in your library.")
                        }
                    }
                })
            });
            match saved {
                Ok(Ok(made)) => {
                    tracing::info!(change = %what, location, item, "a location was saved");
                    Ok(made)
                }
                Ok(Err(why)) => {
                    tracing::warn!(change = %what, location, item, "a location wasn't saved");
                    Err(why.into())
                }
                Err(e) => {
                    let error = e.for_log();
                    tracing::error!(change = %what, location, item, %error, "a location couldn't be saved");
                    Err(format!("The location couldn't be saved: {e}"))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let saved = work.await;
            if saved.is_ok() {
                let _ = this.update(cx, |table, cx| {
                    table.delegate_mut().other_changes += 1;
                    cx.notify();
                });
            }
            saved
        })
    }

    /// Reads what the detail panel shows of an item: `None` if it has gone, or why it couldn't be read.
    pub fn details(
        &self,
        id: String,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Result<Option<ItemDetails>, String>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(Ok(None));
        };
        cx.background_executor().spawn(async move {
            let item = id.clone();
            database
                .call(move |conn| media_items::details(conn, &id))
                .map_err(|e| {
                    let e = StorageError::from(e);
                    tracing::error!(%item, error = %e.for_log(), "the details couldn't be read");
                    format!("The details couldn't be read: {e}")
                })
        })
    }

    /// The live items with this barcode, or why they couldn't be read. `None` if no library is open.
    pub fn with_barcode(
        &self,
        barcode: String,
        cx: &gpui_kit::App,
    ) -> Option<Task<Result<Vec<BarcodeMatch>, String>>> {
        let database = self.database.clone()?;
        Some(cx.background_executor().spawn(async move {
            let found = database.call(move |conn| media_items::with_barcode(conn, &barcode));
            match found {
                Ok(found) => {
                    tracing::info!(found = found.len(), "a barcode was looked for");
                    Ok(found)
                }
                Err(e) => {
                    let e = StorageError::from(e);
                    tracing::error!(error = %e.for_log(), "a barcode couldn't be looked for");
                    Err(format!("The barcode couldn't be looked for: {e}"))
                }
            }
        }))
    }

    /// The live items with this title and year, or why they couldn't be read.
    pub fn with_title(
        &self,
        title: String,
        year: Option<i64>,
        cx: &gpui_kit::App,
    ) -> Task<Result<Vec<BarcodeMatch>, String>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(Ok(Vec::new()));
        };
        cx.background_executor().spawn(async move {
            database
                .call(move |conn| media_items::with_title(conn, &title, year))
                .map_err(|e| {
                    let e = StorageError::from(e);
                    tracing::error!(error = %e.for_log(), "a title couldn't be looked for");
                    format!("The title couldn't be looked for: {e}")
                })
        })
    }

    /// Which library is open. It doesn't hold it, so that it can be closed.
    pub fn library(&self) -> Option<Weak<Database>> {
        self.database.as_ref().map(Arc::downgrade)
    }

    /// The batch that is waiting, or why it couldn't be read. `None` if no library is open.
    pub fn batch(&self, cx: &gpui_kit::App) -> Option<Task<Result<Vec<Item>, String>>> {
        let database = self.database.clone()?;
        Some(cx.background_executor().spawn(async move {
            let items = database.call(|conn| batches::waiting(conn));
            items.map_err(|e| {
                let e = StorageError::from(e);
                tracing::error!(error = %e.for_log(), "the batch couldn't be read");
                format!("The batch couldn't be read: {e}")
            })
        }))
    }

    /// Stores the batch as these items. The library itself isn't changed, so it isn't read again.
    pub fn store_batch(
        &self,
        items: Vec<Item>,
        cx: &gpui_kit::App,
    ) -> Option<Task<Result<(), String>>> {
        let database = self.database.clone()?;
        Some(cx.background_executor().spawn(async move {
            let now = Timestamp::now().as_millisecond();
            let stored = database.call(move |conn| batches::store(conn, &items, now));
            stored.map_err(|e| {
                let e = StorageError::from(e);
                tracing::error!(error = %e.for_log(), "the batch couldn't be saved");
                format!("The batch couldn't be saved: {e}")
            })
        }))
    }

    /// Saves an item of the batch to the library. `read_again` shows it, once all are saved.
    pub fn save_batched(
        &self,
        id: String,
        anyway: bool,
        wishlist: bool,
        cx: &gpui_kit::App,
    ) -> Option<Task<Result<Saving, String>>> {
        let database = self.database.clone()?;
        Some(cx.background_executor().spawn(async move {
            let now = Timestamp::now().as_millisecond();
            let of = id.clone();
            let saved =
                database.call(move |conn| batches::save(conn, &id, anyway, wishlist, now));
            match &saved {
                Ok(Saving::Saved(item)) => tracing::info!(%item, "an item of the batch was saved"),
                Ok(other) => tracing::info!(batched = %of, ?other, "an item of the batch wasn't saved"),
                Err(_) => {}
            }
            saved.map_err(|e| {
                let e = StorageError::from(e);
                tracing::error!(batched = %of, error = %e.for_log(), "an item of the batch couldn't be saved");
                e.to_string()
            })
        }))
    }

    /// Ends the batch, which then is in the history.
    pub fn finish_batch(&self, cx: &gpui_kit::App) -> Option<Task<Result<(), String>>> {
        let database = self.database.clone()?;
        Some(cx.background_executor().spawn(async move {
            let now = Timestamp::now().as_millisecond();
            let finished = database.call(move |conn| batches::finish(conn, now));
            finished.map_err(|e| {
                let e = StorageError::from(e);
                tracing::error!(error = %e.for_log(), "the batch couldn't be ended");
                format!("The batch couldn't be ended: {e}")
            })
        }))
    }

    /// The batches that have ended, the newest first and no more than `most`.
    pub fn past_batches(
        &self,
        most: usize,
        cx: &gpui_kit::App,
    ) -> Option<Task<Result<Vec<Past>, String>>> {
        let database = self.database.clone()?;
        Some(cx.background_executor().spawn(async move {
            let past = database.call(move |conn| batches::history(conn, most));
            past.map_err(|e| {
                let e = StorageError::from(e);
                tracing::error!(error = %e.for_log(), "the past batches couldn't be read");
                format!("The past batches couldn't be read: {e}")
            })
        }))
    }

    /// The items without a cover. `None` if no library is open.
    pub fn without_cover(&self, cx: &gpui_kit::App) -> Option<Task<Result<Missing, String>>> {
        let database = self.database.clone()?;
        Some(cx.background_executor().spawn(async move {
            let missing = database.call(|conn| media_items::without_cover(conn));
            missing.map_err(|e| {
                let e = StorageError::from(e);
                tracing::error!(error = %e.for_log(), "the items without a cover couldn't be read");
                format!("The items without a cover couldn't be read: {e}")
            })
        }))
    }

    /// Gives an item the cover that was found for it, unless it has one by now. `read_again` shows it.
    pub fn set_missing_cover(
        &self,
        id: String,
        address: String,
        cx: &gpui_kit::App,
    ) -> Option<Task<Result<bool, String>>> {
        let database = self.database.clone()?;
        Some(cx.background_executor().spawn(async move {
            let now = Timestamp::now().as_millisecond();
            let item = id.clone();
            let saved =
                database.call(move |conn| media_items::set_missing_cover(conn, &id, &address, now));
            match &saved {
                Ok(true) => tracing::info!(%item, "a missing cover was found"),
                Ok(false) => tracing::info!(%item, "the item needs no cover any more"),
                Err(_) => {}
            }
            saved.map_err(|e| {
                let e = StorageError::from(e);
                tracing::error!(%item, error = %e.for_log(), "a cover couldn't be saved");
                e.to_string()
            })
        }))
    }

    /// Reads the library again, and keeps the list's place.
    pub fn read_again(&mut self, cx: &mut Context<TableState<Self>>) {
        self.keep_place = true;
        self.load(cx);
    }

    /// The answer that was kept for a barcode, and whose it is, if that service would be asked. Another
    /// service's is left as it is.
    pub fn kept_answer(
        &self,
        barcode: String,
        cx: &gpui_kit::App,
    ) -> Option<Task<Option<(lookup::Source, Found)>>> {
        let database = self.database.clone()?;
        Some(cx.background_executor().spawn(async move {
            let kept = database.call(move |conn| {
                let kept = barcode_cache::kept(conn, &barcode, Timestamp::now().as_millisecond())?;
                let Some(kept) = kept else {
                    return Ok(None);
                };
                let mut order = lookup::Source::order(barcode::detect(&barcode)).iter();
                let Some(source) = order.find(|source| source.name() == kept.source) else {
                    return Ok(None);
                };
                let found = scanner_integrations::kept(*source, &kept.json);
                if found.is_none() {
                    barcode_cache::forget(conn, &barcode)?;
                }
                Ok::<_, StorageError>(found.map(|found| (*source, found)))
            });
            kept.unwrap_or_else(|e| {
                tracing::warn!(error = %e.for_log(), "a kept answer couldn't be read");
                None
            })
        }))
    }

    /// Keeps an answer for the next time. Without it the service is only asked again.
    pub fn keep_answer(
        &self,
        source: lookup::Source,
        barcode: String,
        json: String,
        cx: &gpui_kit::App,
    ) {
        let Some(database) = self.database.clone() else {
            return;
        };
        let keeping = cx.background_executor().spawn(async move {
            let kept = database.call(move |conn| {
                let now = Timestamp::now().as_millisecond();
                barcode_cache::keep(conn, &barcode, source, &json, now)
            });
            if let Err(e) = kept {
                tracing::warn!(error = %StorageError::from(e).for_log(), "an answer couldn't be kept");
            }
        });
        keeping.detach();
    }

    /// Reads an item's form fields for an edit. A failure, or an item that is no longer there, goes
    /// in `write_failure`.
    pub fn metadata(
        &mut self,
        id: String,
        cx: &mut Context<TableState<Self>>,
    ) -> Task<Option<ItemMetadata>> {
        let Some(database) = self.database.clone() else {
            return Task::ready(None);
        };
        self.write_failure = None;
        let work = cx.background_executor().spawn(async move {
            let item = id.clone();
            let read = database
                .call(move |conn| media_items::metadata(conn, &id))
                .map_err(StorageError::from);
            match read {
                Ok(Some(metadata)) => Ok(metadata),
                Ok(None) => Err(GONE.to_string()),
                Err(e) => {
                    tracing::error!(%item, error = %e.for_log(), "the item couldn't be read");
                    Err(e.to_string())
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let read = work.await;
            this.update(cx, |table, cx| {
                let data = table.delegate_mut();
                cx.notify();
                read.map_err(|e| {
                    data.write_failure = Some(format!("The item couldn't be opened: {e}"));
                })
                .ok()
            })
            .ok()
            .flatten()
        })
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
                let selected_id = pending.clone().or_else(|| {
                    table
                        .selected_row()
                        .and_then(|row| table.delegate().rows.get(row))
                        .map(|&ix| table.delegate().items[ix].id.clone())
                });
                let selected = selected_id
                    .as_ref()
                    .and_then(|id| catalogue::selected_row(&items, &rows, id));
                // An item just added or edited is brought into view, wherever the sort put it.
                let pending = pending.is_some() && selected.is_some();
                let data = table.delegate_mut();
                data.items = items;
                data.rows = rows;
                data.genres = genres;
                data.search_failure = search_failure;
                data.elapsed_ms = elapsed_ms;
                data.busy = false;
                if !keep_place || pending {
                    data.finished = generation;
                }
                if let Some(row) = selected {
                    table.set_selected_row(row, cx);
                    if !keep_place || pending {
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
            .when_some(self.search_failure.clone(), |empty, message| {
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
            .when(self.search_failure.is_none(), |empty| {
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
