//! The app's log (decision record 0005, item 12): standard error and, with a library, a file in the
//! library's own `logs` folder. The demo writes no file.
//!
//! What may be logged: what happened, item IDs, counts, times and `StorageError::for_log`. Never a
//! title, a barcode, search text, a value from the library, a secret or an error's full message.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::prelude::*;

/// One older file is kept beside the current one, so the log takes twice this at most.
const MAX_BYTES: u64 = 1024 * 1024;

/// Starts the log for the whole app. A log that can't be written never stops the app.
pub fn init() {
    let sink = Sink {
        out: Tee(io::stderr(), &FILE),
        home: home(),
    };
    if subscriber(Mutex::new(sink)).try_init().is_err() {
        return;
    }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        // The message goes to standard error only: it can quote a value.
        usual(panic);
        log_panic(panic.location());
    }));
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        "started"
    );
}

/// The log file, once there is a library to keep it in.
static FILE: Mutex<Option<LogFile>> = Mutex::new(None);

/// Starts writing the log into the library's `logs` folder too: at start-up, or when a first run
/// has just made the library. Does nothing if it is written there already, as after an import.
pub fn attach(library: &Path) {
    let folder = library.join("logs");
    let already = |file: &LogFile| file.path.parent() == Some(&folder);
    if FILE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(already)
    {
        return;
    }
    let file = match LogFile::open(&folder, MAX_BYTES) {
        Ok(file) => Some(file),
        Err(e) => {
            let _ = writeln!(io::stderr(), "no log file: {}", e.kind());
            None
        }
    };
    let attached = file.is_some();
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = file;
    if attached {
        // The file starts after "started", so it says which build wrote it.
        tracing::info!(
            version = env!("CARGO_PKG_VERSION"),
            os = std::env::consts::OS,
            arch = std::env::consts::ARCH,
            "log file started"
        );
    }
}

fn log_panic(location: Option<&std::panic::Location>) {
    let at = location.map_or("an unknown place".into(), |l| {
        format!("{}:{}", l.file(), l.line())
    });
    tracing::error!(%at, "the app panicked");
}

/// The app's own events from `info`, and only warnings and errors from everything else (GPUI logs
/// through `log`, Kit through `tracing`; both arrive here).
fn subscriber<W>(writer: W) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::registry()
        .with(
            Targets::new()
                .with_default(LevelFilter::WARN)
                .with_target(env!("CARGO_CRATE_NAME"), LevelFilter::INFO),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(writer),
        )
}

/// A path with the home folder shown as `~`, as the log writes it.
pub fn shorten_home(path: &str) -> String {
    match home() {
        Some(home) => path.replace(home.as_str(), "~"),
        None => path.to_string(),
    }
}

fn home() -> Option<String> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var(name).ok().filter(|home| home.len() > 1)
}

/// Gets one whole event per `write`. Keeps it on one line, so nothing logged can look like another
/// event, and shortens the home folder, which names the user.
struct Sink<W> {
    out: W,
    home: Option<String>,
}

impl<W: Write> Write for Sink<W> {
    fn write(&mut self, event: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(event);
        let mut line = text.trim_end().replace('\r', "\\r").replace('\n', "\\n");
        if let Some(home) = &self.home {
            line = line.replace(home.as_str(), "~");
        }
        line.push('\n');
        self.out.write_all(line.as_bytes())?;
        Ok(event.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Standard error and the file, if there is one yet. Neither failing stops the other or the app.
struct Tee<W>(W, &'static Mutex<Option<LogFile>>);

impl<W: Write> Write for Tee<W> {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        let _ = self.0.write_all(line);
        let mut file = self.1.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(log) = &mut *file
            && log.write(line).is_err()
        {
            *file = None;
        }
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct LogFile {
    path: PathBuf,
    file: File,
    size: u64,
    max: u64,
}

impl LogFile {
    fn open(folder: &Path, max: u64) -> io::Result<LogFile> {
        fs::create_dir_all(folder)?;
        let path = folder.join("rusty-media-scanner.log");
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata()?.len();
        Ok(LogFile {
            path,
            file,
            size,
            max,
        })
    }

    /// Adds a line, first setting a full file aside as `.old` in place of the one before it.
    fn write(&mut self, line: &[u8]) -> io::Result<()> {
        if self.size > 0 && self.size + line.len() as u64 > self.max {
            fs::rename(&self.path, self.path.with_extension("old"))?;
            *self = LogFile::open(self.path.parent().expect("the logs folder"), self.max)?;
        }
        self.file.write_all(line)?;
        self.size += line.len() as u64;
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::{Arc, Once};

    #[derive(Clone, Default)]
    pub struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Captured {
        pub fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }

        /// The lines without their times.
        pub fn lines(&self) -> Vec<String> {
            self.text()
                .lines()
                .map(|line| line.split_once(' ').unwrap().1.trim_start().to_string())
                .collect()
        }

        /// The app's lines only: without GPUI's and Kit's warnings.
        #[cfg(feature = "ui-tests")]
        pub fn own_lines(&self) -> Vec<String> {
            let mut lines = self.lines();
            lines.retain(|line| line.contains(concat!(env!("CARGO_CRATE_NAME"), "::")));
            lines
        }
    }

    impl Write for Captured {
        fn write(&mut self, line: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(line)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    thread_local! {
        static CAPTURING: RefCell<Option<Captured>> = const { RefCell::new(None) };
    }

    /// Writes to the capture of the thread that logs, if it has one.
    struct ThisThread;

    impl Write for ThisThread {
        fn write(&mut self, line: &[u8]) -> io::Result<usize> {
            CAPTURING.with_borrow_mut(|captured| match captured {
                Some(captured) => captured.write(line),
                None => Ok(line.len()),
            })
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// One log for the whole test process, as in the app. `tracing` remembers for every thread
    /// whether a call is wanted, so with a log per test, a test without one could silence a call for
    /// the others. Run this before anything logs.
    pub fn install() {
        static INSTALLED: Once = Once::new();
        INSTALLED.call_once(|| {
            let log = subscriber(|| Sink {
                out: ThisThread,
                home: Some("/Users/someone".into()),
            });
            tracing::subscriber::set_global_default(log).unwrap();
        });
    }

    pub struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            CAPTURING.set(None);
        }
    }

    /// What this thread logs until the guard is dropped, as the app would write it.
    pub fn capture() -> (Captured, Guard) {
        install();
        let captured = Captured::default();
        CAPTURING.set(Some(captured.clone()));
        (captured, Guard)
    }

    #[test]
    fn the_app_logs_from_info_and_everything_else_from_warnings() {
        let (log, _guard) = capture();
        tracing::debug!("app detail");
        tracing::info!(items = 6, "app event");
        tracing::info!(target: "gpui_component::theme", "library event");
        tracing::warn!(target: "gpui_component::theme", "library warning");
        assert_eq!(
            log.lines(),
            [
                "INFO rusty_media_scanner::logging::tests: app event items=6",
                "WARN gpui_component::theme: library warning",
            ]
        );
    }

    #[test]
    fn an_event_stays_on_one_line_and_hides_the_home_folder_and_secrets() {
        let (log, _guard) = capture();
        let secret = scanner_domain::secrets::Secret::new("hunter2");
        tracing::warn!(
            ?secret,
            "at /Users/someone/x\r\n2026-12-19T00:00:00Z  INFO forged"
        );
        let lines = log.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains(r"at ~/x\r\n2026-12-19T00:00:00Z  INFO forged"),
            "{lines:?}"
        );
        assert!(lines[0].contains("secret=Secret(redacted)"), "{lines:?}");
    }

    #[test]
    fn a_panic_is_logged_by_its_place_only() {
        let (log, _guard) = capture();
        let here = std::panic::Location::caller();
        log_panic(Some(here));
        let place = format!("{}:{}", here.file(), here.line());
        assert_eq!(
            log.lines(),
            [format!(
                "ERROR rusty_media_scanner::logging: the app panicked at={place}"
            )]
        );
    }

    #[test]
    fn the_file_is_kept_between_runs_and_its_size_is_limited() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("data/logs");
        let current = folder.join("rusty-media-scanner.log");
        let old = folder.join("rusty-media-scanner.old");
        let read = |path: &Path| fs::read_to_string(path).unwrap();

        LogFile::open(&folder, 12)
            .unwrap()
            .write(b"one 1\n")
            .unwrap();
        let mut log = LogFile::open(&folder, 12).unwrap();
        log.write(b"two 2\n").unwrap();
        assert_eq!(read(&current), "one 1\ntwo 2\n");
        assert!(!old.exists());
        log.write(b"three\n").unwrap();
        assert_eq!(read(&old), "one 1\ntwo 2\n");
        assert_eq!(read(&current), "three\n");
        // A line over the limit is still written, and only one older file is kept.
        log.write(b"longer than twelve\n").unwrap();
        log.write(b"last\n").unwrap();
        assert_eq!(read(&old), "longer than twelve\n");
        assert_eq!(read(&current), "last\n");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    }

    #[test]
    fn a_log_that_cannot_be_written_is_given_up_quietly() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("logs"), "a file, not a folder").unwrap();
        assert!(LogFile::open(&tmp.path().join("logs"), 12).is_err());

        let folder = tmp.path().join("real");
        let mut log = LogFile::open(&folder, 4).unwrap();
        log.write(b"one\n").unwrap();
        // Setting the full file aside fails, because something else has its name.
        fs::create_dir_all(folder.join("rusty-media-scanner.old/in-the-way")).unwrap();
        let shown = Captured::default();
        let file: &'static Mutex<_> = Box::leak(Box::new(Mutex::new(Some(log))));
        let mut tee = Tee(shown.clone(), file);
        tee.write_all(b"two\n").unwrap();
        tee.write_all(b"three\n").unwrap();
        assert!(file.lock().unwrap().is_none());
        assert_eq!(shown.text(), "two\nthree\n");
    }
}
