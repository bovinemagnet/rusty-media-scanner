//! Drives the real window in a release build and reports what it did, for
//! `tests/performance/measure.py` (decision record 0005, item 19). Only in builds with the `measure`
//! feature. It prints raw times on standard output, one JSON object; the script works out the rest.

use std::cell::Cell;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::profiler::{FrameEvent, FrameTiming, FrameTimingCollector, set_trace_enabled};
use gpui_kit::*;
use scanner_domain::catalogue::{MediaType, SortField};
use scanner_storage::{
    BackupOptions, Cancel, DataDir, Database, ImportError, StorageError, backup_to_with,
    media_items,
};

use super::CatalogueApp;
use crate::collection_table::{CollectionRows, Source, TagChange};
use crate::covers::{self, Failure, Fetch};
use crate::import::{self, Kind};
use crate::remembered::Remembered;

/// What `RUSTY_MEDIA_MEASURE` asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Job {
    /// Stops at the first frame that shows the collection.
    Launch,
    /// Scrolls for ten seconds, by this many pixels a frame.
    Scroll { grid: bool, step: f32 },
    /// Runs the searches, filters and sorts, then types a word.
    Search,
    /// Does this again and again, cancelled a little later each time, at this many points.
    Cancel { work: Work, points: u32 },
    /// Makes the covers for the other jobs. No window is opened.
    Covers,
}

/// A long job that can be cancelled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Work {
    /// Reading the made-up backup beside the library, to import or restore it.
    Read(Kind),
    /// Backing up the open library.
    Backup,
}

impl Job {
    fn parse(text: &str) -> Option<Job> {
        let mut words = text.split_whitespace();
        let job = match words.next()? {
            "launch" => Job::Launch,
            "scroll" => Job::Scroll {
                grid: match words.next()? {
                    "grid" => true,
                    "table" => false,
                    _ => return None,
                },
                step: words.next()?.parse().ok()?,
            },
            "search" => Job::Search,
            "covers" => Job::Covers,
            "cancel" => Job::Cancel {
                work: match words.next()? {
                    "import" => Work::Read(Kind::Import),
                    "restore" => Work::Read(Kind::Restore),
                    "backup" => Work::Backup,
                    _ => return None,
                },
                points: words.next()?.parse().ok()?,
            },
            _ => return None,
        };
        words.next().is_none().then_some(job)
    }

    pub fn from_env() -> Option<Job> {
        let text = std::env::var("RUSTY_MEDIA_MEASURE").ok()?;
        Some(Job::parse(&text).unwrap_or_else(|| panic!("RUSTY_MEDIA_MEASURE={text}?")))
    }
}

/// Call first: the launch's frames are recorded too.
pub fn begin() {
    set_trace_enabled(true);
}

/// How many different pictures there are. The covers are copies of these.
const PICTURES: usize = 25;

fn picture_file(folder: &Path, number: usize) -> PathBuf {
    folder
        .join("pictures")
        .join(format!("{}.jpg", number % PICTURES))
}

/// The number that `make_library` ends a cover's address with.
fn number(address: &str) -> usize {
    let number = address.rsplit('/').next().and_then(|end| end.parse().ok());
    number.expect("a cover of a made-up library")
}

/// A JPEG the size of a service's cover, with about as much detail as a photograph.
fn draw_picture(seed: u32) -> Vec<u8> {
    let mut noise = seed + 1;
    let picture = image::RgbImage::from_fn(500, 750, |x, y| {
        noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let grain = (noise >> 28) as f32;
        let wave =
            |every: f32| ((x as f32 + seed as f32 * 9.) / every).sin() * (y as f32 / every).cos();
        image::Rgb([31., 47., 73.].map(|every| (112. + 90. * wave(every) + grain) as u8))
    });
    let mut file = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 85)
        .encode_image(&picture)
        .expect("it is encoded");
    file
}

/// Makes the pictures in `pictures/`, and keeps one for every cover address in the library.
pub fn make_covers(source: &Source) {
    let Source::Library(folder) = source else {
        panic!("only for a library");
    };
    std::fs::create_dir(folder.join("pictures")).expect("they aren't there yet");
    let pictures: Vec<_> = (0..PICTURES)
        .map(|ix| {
            let picture = draw_picture(ix as u32);
            std::fs::write(picture_file(folder, ix), &picture).expect("it is written");
            picture
        })
        .collect();
    let database = DataDir::new(folder).open().expect("the library opens");
    let items = database.call(|conn| media_items::summaries(conn));
    database.close().expect("the library closes");
    let addresses: std::collections::BTreeSet<_> = items
        .expect("the items are read")
        .into_iter()
        .filter_map(|item| item.cover_url)
        .collect();
    let covers = addresses
        .iter()
        .map(|address| (&**address, &*pictures[number(address) % PICTURES]));
    let kept = covers::keep_all(folder.join("covers"), covers);
    assert_eq!(kept, addresses.len(), "some didn't fit");
    println!("{{\"covers\":{kept}}}");
}

/// Takes the place of the network, so that a measuring run asks nobody. One in ten isn't found.
fn from_files(folder: PathBuf, asked: Arc<AtomicUsize>) -> Fetch {
    Arc::new(move |address| {
        asked.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(100));
        let number = number(address);
        if number.is_multiple_of(10) {
            return Err(Failure::NoCover);
        }
        Ok(std::fs::read(picture_file(&folder, number)).expect("the pictures were made"))
    })
}

/// Opens the window, does the job and quits.
pub fn start(job: Job, source: Source, cx: &mut App) {
    let frames = FrameTimingCollector::new();
    // When the rows of the latest query arrived.
    let applied = Rc::new(Cell::new(None));
    // An inactive window is held to 30 frames a second, and another application may well have the
    // focus. Nothing else differs from the app's own window.
    let remembered = Remembered::load(&source);
    let options = WindowOptions {
        inactive_frame_interval: None,
        ..remembered.window_options(cx)
    };
    let folder = match &source {
        Source::Library(folder) => folder.clone(),
        Source::Demo { .. } => PathBuf::new(),
    };
    let fetched = Arc::<AtomicUsize>::default();
    let fetch = from_files(folder, fetched.clone());
    let opened = open_window(options, cx, {
        let applied = applied.clone();
        move |window, cx| {
            let app = cx.new(|cx| CatalogueApp::new(source, remembered, window, cx));
            // Before anything is drawn, so before a cover is wanted.
            let covers = app.read(cx).covers.clone();
            covers.update(cx, |covers, _| covers.answer_with(fetch));
            let table = app.read(cx).table.clone();
            cx.observe(&table, move |table, cx| {
                let data = table.read(cx).delegate();
                if data.finished > 0 && !data.busy && applied.get().is_none() {
                    applied.set(Some(Instant::now()));
                }
            })
            .detach();
            app
        }
    });
    cx.spawn(async move |cx| {
        let (window, app) = opened.await.expect("the window opens");
        let mut run = Run {
            window,
            app,
            applied,
            frames,
            pending: None,
            fetched,
        };
        let report = run.job(job, cx).await;
        println!("{{{report}}}");
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// A drawn frame, once it has been handed to the display.
struct Shown {
    draw: FrameTiming,
    start: Instant,
    end: Instant,
}

struct Run {
    window: AnyWindowHandle,
    app: Entity<CatalogueApp>,
    applied: Rc<Cell<Option<Instant>>>,
    frames: FrameTimingCollector,
    pending: Option<FrameTiming>,
    /// How many covers were asked for.
    fetched: Arc<AtomicUsize>,
}

/// What was seen at the start of each frame of a scroll.
#[derive(Clone, Copy)]
struct Seen {
    place: f32,
    /// The frames on which the list had moved.
    moves: usize,
    /// The cards that wanted a cover, and those that had it, added up over the frames.
    cards: usize,
    covered: usize,
    /// The most that decoded covers took.
    covers_peak: usize,
}

impl Run {
    async fn job(&mut self, job: Job, cx: &mut AsyncApp) -> String {
        let shown = self.result(cx).await;
        let ago = Instant::now().duration_since(shown);
        let usable = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the clock is past 1970")
            - ago;
        let (rows, size, active) = self.update(cx, |app, window, cx| {
            (
                app.table.read(cx).delegate().rows.len(),
                window.viewport_size(),
                window.is_window_active(),
            )
        });
        let mut report = format!(
            r#""usable_at":{:.6},"rows":{rows},"window":[{},{}],"active":{active}"#,
            usable.as_secs_f64(),
            f32::from(size.width),
            f32::from(size.height),
        );
        match job {
            Job::Launch => {}
            Job::Covers => unreachable!("it needs no window"),
            Job::Scroll { grid, step } => report += &self.scroll(grid, step, cx).await,
            Job::Search => report += &self.search(cx).await,
            Job::Cancel { work, points } => {
                let (source, database) = self.update(cx, |app, _, cx| {
                    let data = app.table.read(cx).delegate();
                    (data.source.clone(), data.database.clone())
                });
                let (Source::Library(folder), Some(database)) = (source, database) else {
                    panic!("only for a library");
                };
                // Where the app reads one too.
                let sweep = cx.background_executor();
                report += &sweep
                    .spawn(async move {
                        match work {
                            Work::Read(kind) => {
                                cancel(points, |stamp, cancel| read(kind, &folder, stamp, cancel))
                            }
                            Work::Backup => {
                                cancel(points, |_, cancel| back_up(&database, &folder, cancel))
                            }
                        }
                    })
                    .await;
            }
        }
        report
    }

    fn update<R>(
        &self,
        cx: &mut AsyncApp,
        work: impl FnOnce(&mut CatalogueApp, &mut Window, &mut Context<CatalogueApp>) -> R,
    ) -> R {
        self.window
            .update(cx, |_, window, cx| {
                self.app.update(cx, |app, cx| work(app, window, cx))
            })
            .expect("the window is open")
    }

    /// The frames shown since the last call.
    fn shown(&mut self) -> Vec<Shown> {
        let mut shown = Vec::new();
        for event in self.frames.collect_unseen() {
            match event {
                FrameEvent::Draw(draw) => self.pending = Some(draw),
                FrameEvent::Present(present) => {
                    shown.extend(self.pending.take().map(|draw| Shown {
                        draw,
                        start: present.present_start,
                        end: present.present_end,
                    }))
                }
            }
        }
        shown
    }

    /// Waits for the current query's rows and for the first frame drawn with them.
    async fn result(&mut self, cx: &mut AsyncApp) -> Instant {
        let since = Instant::now();
        loop {
            let applied = self.applied.get();
            for frame in self.shown() {
                if applied.is_some_and(|applied| frame.draw.draw_start >= applied) {
                    return frame.end;
                }
            }
            if since.elapsed() > Duration::from_secs(10) {
                // Leaving is all there is to do: without frames nothing can be measured.
                eprintln!("no frame showed the result; the window was probably hidden");
                std::process::exit(3);
            }
            cx.background_executor()
                .timer(Duration::from_millis(1))
                .await;
        }
    }

    async fn scroll(&mut self, grid: bool, step: f32, cx: &mut AsyncApp) -> String {
        if grid {
            self.update(cx, |app, _, cx| {
                app.show_grid = true;
                cx.notify();
            });
        }
        // Let the launch settle, so only scrolling is timed.
        cx.background_executor().timer(Duration::from_secs(1)).await;
        self.shown();
        let stop = Rc::new(Cell::new(false));
        let seen = Rc::new(Cell::new(Seen {
            place: f32::NAN,
            moves: 0,
            cards: 0,
            covered: 0,
            covers_peak: 0,
        }));
        let app = self.app.clone();
        self.update(cx, {
            let (stop, seen) = (stop.clone(), seen.clone());
            move |_, window, _| turn_wheel(app, grid, step, 0, stop, seen, window)
        });
        cx.background_executor()
            .timer(Duration::from_secs(10))
            .await;
        stop.set(true);
        let frames = self.shown();
        let seen = seen.get();
        let mut report = format!(
            r#","moves":{},"cards":{},"covered":{},"covers_peak_bytes":{},"fetched":{}"#,
            seen.moves,
            seen.cards,
            seen.covered,
            seen.covers_peak,
            self.fetched.load(Ordering::SeqCst),
        );
        let refresh = frames
            .iter()
            .find_map(|frame| frame.draw.refresh_interval)
            .map_or("null".into(), |every| every.as_micros().to_string());
        write!(report, r#","refresh_us":{refresh}"#).unwrap();
        list(
            &mut report,
            "work_us",
            frames
                .iter()
                .filter_map(|frame| frame.draw.work(frame.start)),
        );
        list(
            &mut report,
            "draw_us",
            frames.iter().map(|frame| frame.draw.draw_duration()),
        );
        list(
            &mut report,
            "interval_us",
            frames.windows(2).map(|pair| pair[1].end - pair[0].end),
        );
        report
    }

    async fn search(&mut self, cx: &mut AsyncApp) -> String {
        type Change = fn(&mut CatalogueApp, &mut Window, &mut Context<CatalogueApp>);
        let changes: [(&str, Change); 13] = [
            ("one letter", |app, w, cx| app.type_text("h", w, cx)),
            ("two letters", |app, w, cx| app.type_text("ha", w, cx)),
            ("a word", |app, w, cx| app.type_text("harbour", w, cx)),
            ("two words", |app, w, cx| {
                app.type_text("silent harbour", w, cx)
            }),
            ("accents", |app, w, cx| app.type_text("björk", w, cx)),
            ("every item", |app, w, cx| app.type_text("synthetic", w, cx)),
            ("nothing", |app, w, cx| app.type_text("zzzz", w, cx)),
            ("cleared", |app, w, cx| app.type_text("", w, cx)),
            ("films", |app, window, cx| {
                app.filter(Some(MediaType::Film), window, cx)
            }),
            ("all types", |app, window, cx| app.filter(None, window, cx)),
            ("a tag", |app, _, cx| {
                app.change_facets(cx, |facets| {
                    facets.tags.insert("measure-tag-1".into());
                })
            }),
            ("any tag", |app, _, cx| {
                app.change_facets(cx, |facets| facets.tags.clear())
            }),
            ("by title", |app, _, cx| app.sort(SortField::Title, cx)),
        ];
        let mut report = String::from(r#","results":{"#);
        let mut times = vec![Vec::new(); changes.len()];
        let mut found = vec![0; changes.len()];
        for _ in 0..20 {
            for (ix, (_, change)) in changes.iter().enumerate() {
                times[ix].push(self.time(change, cx).await);
                found[ix] = self.update(cx, |app, _, cx| app.table.read(cx).delegate().rows.len());
            }
            // Back to the starting order, so "by title" always has something to do.
            self.time(&|app, _, cx| app.sort(SortField::DateAdded, cx), cx)
                .await;
        }
        for ((name, _), times) in changes.iter().zip(times) {
            list(&mut report, name, times.into_iter());
        }
        report = report.replacen("{,", "{", 1) + "}";
        write!(report, r#","found":{found:?}"#).unwrap();
        // Typing: a key every 80 ms, without waiting for results.
        let mut last = Vec::new();
        for _ in 0..10 {
            for end in 1.."harbour".len() {
                self.update(cx, |app, window, cx| {
                    app.type_text(&"harbour"[..end], window, cx)
                });
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
            last.push(
                self.time(&|app, w, cx| app.type_text("harbour", w, cx), cx)
                    .await,
            );
            self.time(&|app, w, cx| app.type_text("", w, cx), cx).await;
        }
        list(&mut report, "typed_us", last.into_iter());
        // A changed tag is written, and then the library is read again.
        let mut tagged = Vec::new();
        for on in [true, false].repeat(5) {
            let switch = move |app: &mut CatalogueApp, _: &mut Window, cx: &mut Context<_>| {
                app.table.update(cx, |table, cx| {
                    let data = table.delegate_mut();
                    let item = data.items[0].id.clone();
                    let tag = "measure-tag-0".to_string();
                    let change = if on {
                        TagChange::Assign { tag, item }
                    } else {
                        TagChange::Remove { tag, item }
                    };
                    data.change_tag(change, cx).detach();
                });
            };
            tagged.push(self.time(&switch, cx).await);
        }
        list(&mut report, "tagged_us", tagged.into_iter());
        report
    }

    /// From a change to the end of the first frame that shows its result.
    async fn time(
        &mut self,
        change: &dyn Fn(&mut CatalogueApp, &mut Window, &mut Context<CatalogueApp>),
        cx: &mut AsyncApp,
    ) -> Duration {
        self.applied.set(None);
        let start = Instant::now();
        self.update(cx, |app, window, cx| change(app, window, cx));
        self.result(cx).await.duration_since(start)
    }
}

impl CatalogueApp {
    /// As typing does: the search box reports the change, and the app runs the query.
    fn type_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| {
            input.replace_all(text.to_string(), window, cx)
        });
    }

    fn sort(&mut self, field: SortField, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            CollectionRows::sort_by(table, field, field == SortField::DateAdded, cx)
        });
    }
}

/// Removes what a finished job made. A cancelled one has nothing to remove, so it gives `None`.
type Tidy = Option<Box<dyn FnOnce()>>;

fn read(kind: Kind, folder: &Path, stamp: i64, cancel: &Cancel) -> Tidy {
    let backup = folder.join(match kind {
        Kind::Import => "import.sqlite",
        Kind::Restore => "restore.sqlite",
    });
    match import::read(kind, folder, &backup, stamp, cancel) {
        Ok(staged) => Some(Box::new(move || staged.discard())),
        Err(ImportError::Cancelled) => {
            assert!(!folder.join("work").exists(), "something was left behind");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn back_up(library: &Database, folder: &Path, cancel: &Cancel) -> Tidy {
    let to = folder.join("measured.sqlite");
    let options = BackupOptions {
        cancel: cancel.clone(),
        ..Default::default()
    };
    let dest = to.clone();
    match library.call(move |conn| backup_to_with(conn, &dest, &options)) {
        Ok(_) => Some(Box::new(move || {
            std::fs::remove_file(to).expect("it was saved")
        })),
        Err(StorageError::Cancelled) => {
            let left = [to.clone(), to.with_extension("sqlite.partial")];
            assert!(!left.iter().any(|file| file.exists()), "a file was left");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// How long a job goes on once it is cancelled, at points spread evenly over its length: `null` where
/// it had finished first. Blocks.
fn cancel(points: u32, job: impl Fn(i64, &Cancel) -> Tidy) -> String {
    let mut whole = Duration::ZERO;
    // The first only brings the files into the system's cache, where the others find them.
    for _ in 0..2 {
        let start = Instant::now();
        let tidy = job(0, &Cancel::default()).expect("nobody cancelled it");
        whole = start.elapsed();
        tidy();
    }
    let (mut at, mut late) = (Vec::new(), Vec::new());
    for ix in 0..points {
        let after = whole * ix / points;
        let flag = Arc::<AtomicBool>::default();
        let (tidy, ended, cancelled) = std::thread::scope(|scope| {
            let cancelled = scope.spawn(|| {
                std::thread::sleep(after);
                flag.store(true, Ordering::SeqCst);
                Instant::now()
            });
            let tidy = job(i64::from(ix) + 1, &flag.clone().into());
            (
                tidy,
                Instant::now(),
                cancelled.join().expect("it only waits"),
            )
        });
        at.push(after.as_micros().to_string());
        late.push(match tidy {
            None => ended.duration_since(cancelled).as_micros().to_string(),
            Some(tidy) => {
                tidy();
                "null".into()
            }
        });
    }
    format!(
        r#","whole_us":{},"at_us":[{}],"late_us":[{}]"#,
        whole.as_micros(),
        at.join(","),
        late.join(",")
    )
}

/// Sends a wheel event at the start of each frame, as a trackpad does, and turns round every 200
/// frames.
fn turn_wheel(
    app: Entity<CatalogueApp>,
    grid: bool,
    step: f32,
    frame: usize,
    stop: Rc<Cell<bool>>,
    seen: Rc<Cell<Seen>>,
    window: &mut Window,
) {
    window.on_next_frame(move |window, cx| {
        if stop.get() {
            return;
        }
        let place = if grid {
            app.read(cx).grid.read(cx).scrolled()
        } else {
            app.read(cx).table.read(cx).visible_range().rows().start as f32
        };
        let (cards, covered, in_memory) = app.read(cx).covers.read(cx).on_show();
        let last = seen.get();
        seen.set(Seen {
            place,
            moves: last.moves + usize::from(place != last.place),
            cards: last.cards + cards,
            covered: last.covered + covered,
            covers_peak: last.covers_peak.max(in_memory),
        });
        let size = window.viewport_size();
        let down = (frame / 200).is_multiple_of(2);
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position: point(size.width * 0.45, size.height * 0.6),
                delta: ScrollDelta::Pixels(point(px(0.), px(if down { -step } else { step }))),
                ..Default::default()
            }),
            cx,
        );
        turn_wheel(app, grid, step, frame + 1, stop, seen, window);
    });
}

fn list(report: &mut String, name: &str, times: impl Iterator<Item = Duration>) {
    let times: Vec<_> = times.map(|time| time.as_micros().to_string()).collect();
    write!(report, r#","{name}":[{}]"#, times.join(",")).unwrap();
}

#[cfg(test)]
mod tests {
    // Not `*`: GPUI has a `test` of its own.
    use super::{Job, Kind, Work};

    #[test]
    fn a_job_is_read_whole_or_refused() {
        assert_eq!(Job::parse("launch"), Some(Job::Launch));
        let grid = Job::Scroll {
            grid: true,
            step: 60.,
        };
        assert_eq!(Job::parse("scroll grid 60"), Some(grid));
        assert_eq!(
            Job::parse("cancel restore 40"),
            Some(Job::Cancel {
                work: Work::Read(Kind::Restore),
                points: 40
            })
        );
        assert_eq!(
            Job::parse("cancel backup 40"),
            Some(Job::Cancel {
                work: Work::Backup,
                points: 40
            })
        );
        assert_eq!(Job::parse("covers"), Some(Job::Covers));
        for wrong in [
            "covers 9",
            "",
            "make 9",
            "cancel",
            "cancel launch 40",
            "scroll",
            "scroll sideways 6",
            "launch twice",
        ] {
            assert_eq!(Job::parse(wrong), None, "{wrong}");
        }
    }
}
