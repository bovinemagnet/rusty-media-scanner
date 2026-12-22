//! Drives the real window in a release build and reports what it did, for
//! `tests/performance/measure.py` (decision record 0005, item 19). Only in builds with the `measure`
//! feature. It prints raw times on standard output, one JSON object; the script works out the rest.

use std::cell::Cell;
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::profiler::{FrameEvent, FrameTiming, FrameTimingCollector, set_trace_enabled};
use gpui_kit::*;
use scanner_domain::catalogue::{MediaType, SortField};
use scanner_storage::{DataDir, media_items};

use super::CatalogueApp;
use crate::collection_table::{CollectionRows, Source};

/// What `RUSTY_MEDIA_MEASURE` asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Job {
    /// Fills an empty folder with this many made-up items, without a window.
    Make(usize),
    /// Stops at the first frame that shows the collection.
    Launch,
    /// Scrolls for ten seconds, by this many pixels a frame.
    Scroll { grid: bool, step: f32 },
    /// Runs the searches, filters and sorts, then types a word.
    Search,
}

impl Job {
    fn parse(text: &str) -> Option<Job> {
        let mut words = text.split_whitespace();
        let job = match words.next()? {
            "make" => Job::Make(words.next()?.parse().ok()?),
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
            _ => return None,
        };
        words.next().is_none().then_some(job)
    }

    pub fn from_env() -> Option<Job> {
        let text = std::env::var("RUSTY_MEDIA_MEASURE").ok()?;
        Some(Job::parse(&text).unwrap_or_else(|| panic!("RUSTY_MEDIA_MEASURE={text}?")))
    }
}

const ADJECTIVES: [&str; 20] = [
    "Silent", "Golden", "Broken", "Distant", "Hidden", "Burning", "Quiet", "Electric", "Winter",
    "Crimson", "Lost", "Endless", "Hollow", "Midnight", "Paper", "Glass", "Northern", "Restless",
    "Velvet", "Échoing",
];
const NOUNS: [&str; 24] = [
    "Harbour",
    "River",
    "Garden",
    "Machine",
    "Orchard",
    "Signal",
    "Mountain",
    "Letter",
    "Station",
    "Mirror",
    "Voyage",
    "Shadow",
    "Bridge",
    "Island",
    "Lantern",
    "Forest",
    "Clock",
    "Harvest",
    "Compass",
    "Tower",
    "Horizon",
    "Engine",
    "Archive",
    "千の海",
];
const FIRST: [&str; 12] = [
    "Ada", "Björk", "Carlos", "Dalia", "Edwin", "Farah", "Goran", "Hana", "Ines", "Jonas", "Kofi",
    "Leila",
];
const LAST: [&str; 16] = [
    "Almeida",
    "Brandt",
    "Costa",
    "Dubois",
    "Eriksen",
    "Fischer",
    "García",
    "Hughes",
    "Ito",
    "Jensen",
    "Kowalski",
    "Lindqvist",
    "Moreau",
    "Novak",
    "Okafor",
    "Petrov",
];

/// Writes the library through the storage crate, so the index is filled as it is for a real one.
pub fn make(count: usize, source: &Source) {
    let Source::Library(folder) = source else {
        panic!("make needs --data-dir");
    };
    let folder = DataDir::new(folder);
    assert!(!folder.has_library(), "the folder has a library already");
    let database = folder.open().expect("the library opens");
    database
        .call(move |conn| {
            // Only for making the file: a crash here costs nothing.
            conn.execute_batch("PRAGMA synchronous = OFF; PRAGMA journal_mode = MEMORY")?;
            // A fixed sequence, so every run measures the same library.
            let mut seed = 20_261_223_u64;
            let mut pick = |from: usize| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (seed >> 33) as usize % from
            };
            for ix in 0..count {
                let kind = ["music", "film", "book", "game", "tv"][pick(5)];
                let words: Vec<_> = (0..24)
                    .map(|_| match pick(3) {
                        0 => ADJECTIVES[pick(ADJECTIVES.len())],
                        1 => NOUNS[pick(NOUNS.len())],
                        _ => ["and", "the", "of", "a", "in", "with"][pick(6)],
                    })
                    .collect();
                let item = media_items::NewMediaItem {
                    barcode: format!("MEASURE{ix:07}"),
                    barcode_type: "MANUAL".into(),
                    media_type: kind.into(),
                    title: format!(
                        "{} {} {}",
                        ADJECTIVES[pick(ADJECTIVES.len())],
                        NOUNS[pick(NOUNS.len())],
                        pick(900) + 1
                    ),
                    subtitle: Some(format!(
                        "{} {}",
                        FIRST[pick(FIRST.len())],
                        LAST[pick(LAST.len())]
                    )),
                    year: Some(1950 + pick(76) as i64),
                    description: Some(format!("Synthetic entry. {}.", words.join(" "))),
                    publisher: Some("Synthetic Press".into()),
                    format: Some(["CD", "Blu-ray", "Paperback", "Switch"][pick(4)].into()),
                    ..Default::default()
                };
                let added = 1_796_083_200_000 - pick(1_000_000_000) as i64 * 60;
                media_items::add(conn, &item, added)?;
            }
            conn.execute(
                r#"UPDATE media_items SET
                     user_rating = iif(rowid % 3 = 0, NULL, (rowid % 11) / 2.0),
                     genres = CASE rowid % 5 WHEN 0 THEN '["Drama","Science fiction"]'
                       WHEN 1 THEN '["Jazz"]' WHEN 2 THEN '["Fantasy","Adventure"]'
                       WHEN 3 THEN '["Electronic","Ambient"]' ELSE '[]' END"#,
                [],
            )
        })
        .expect("the items are written");
    database.close().expect("the library closes");
}

/// Call first: the launch's frames are recorded too.
pub fn begin() {
    set_trace_enabled(true);
}

/// Opens the window, does the job and quits.
pub fn start(job: Job, source: Source, cx: &mut App) {
    let frames = FrameTimingCollector::new();
    // When the rows of the latest query arrived.
    let applied = Rc::new(Cell::new(None));
    // An inactive window is held to 30 frames a second, and another application may well have the
    // focus. Nothing else differs from the app's own window.
    let options = WindowOptions {
        inactive_frame_interval: None,
        ..Default::default()
    };
    let opened = open_window(options, cx, {
        let applied = applied.clone();
        move |window, cx| {
            let app = cx.new(|cx| CatalogueApp::new(source, window, cx));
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
            Job::Make(_) | Job::Launch => {}
            Job::Scroll { grid, step } => report += &self.scroll(grid, step, cx).await,
            Job::Search => report += &self.search(cx).await,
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
            assert!(
                since.elapsed() < Duration::from_secs(60),
                "no frame showed the result; is the window hidden?"
            );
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
        let places = Rc::new(Cell::new((0_usize, f32::NAN)));
        let app = self.app.clone();
        self.update(cx, {
            let (stop, places) = (stop.clone(), places.clone());
            move |_, window, _| turn_wheel(app, grid, step, 0, stop, places, window)
        });
        cx.background_executor()
            .timer(Duration::from_secs(10))
            .await;
        stop.set(true);
        let frames = self.shown();
        let mut report = format!(r#","moves":{}"#, places.get().0);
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
        let changes: [(&str, Change); 11] = [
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
            ("films", |app, _, cx| app.filter(Some(MediaType::Film), cx)),
            ("all types", |app, _, cx| app.filter(None, cx)),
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

/// Sends a wheel event at the start of each frame, as a trackpad does, and turns round every 200
/// frames. `places` counts the frames on which the list had moved.
fn turn_wheel(
    app: Entity<CatalogueApp>,
    grid: bool,
    step: f32,
    frame: usize,
    stop: Rc<Cell<bool>>,
    places: Rc<Cell<(usize, f32)>>,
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
        let (moves, last) = places.get();
        places.set((moves + usize::from(place != last), place));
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
        turn_wheel(app, grid, step, frame + 1, stop, places, window);
    });
}

fn list(report: &mut String, name: &str, times: impl Iterator<Item = Duration>) {
    let times: Vec<_> = times.map(|time| time.as_micros().to_string()).collect();
    write!(report, r#","{name}":[{}]"#, times.join(",")).unwrap();
}

#[cfg(test)]
mod tests {
    // Not `*`: GPUI has a `test` of its own.
    use super::{DataDir, Job, Source, make, media_items};

    #[test]
    fn a_job_is_read_whole_or_refused() {
        assert_eq!(Job::parse("make 10000"), Some(Job::Make(10_000)));
        assert_eq!(Job::parse("launch"), Some(Job::Launch));
        let grid = Job::Scroll {
            grid: true,
            step: 60.,
        };
        assert_eq!(Job::parse("scroll grid 60"), Some(grid));
        for wrong in ["", "make", "scroll", "scroll sideways 6", "launch twice"] {
            assert_eq!(Job::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_made_library_is_searchable_and_the_same_each_time() {
        let titles = || {
            let tmp = tempfile::tempdir().unwrap();
            let source = Source::Library(tmp.path().join("made"));
            make(50, &source);
            let database = DataDir::new(tmp.path().join("made")).open().unwrap();
            let all = database
                .call(|conn| media_items::search_ids(conn, "synthetic"))
                .unwrap();
            assert_eq!(all.len(), 50);
            let items = database.call(|conn| media_items::summaries(conn)).unwrap();
            assert!(items.iter().any(|item| !item.genres.is_empty()));
            items.into_iter().map(|item| item.title).collect::<Vec<_>>()
        };
        assert_eq!(titles(), titles());
    }
}
