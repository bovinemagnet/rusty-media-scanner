extern crate gpui_kit as gpui;

use std::path::PathBuf;

use gpui_kit::{AppContext, QuitMode, TaskExt, application, init, open_window};
mod app;
mod backup;
mod batch;
mod collection_grid;
mod collection_table;
mod covers;
mod demo;
mod icons;
mod import;
mod item_form;
mod locations;
mod logging;
mod missing_covers;
mod organised;
mod remembered;
mod scan;
mod shelves;
mod shelves_screen;
mod tags;

/// What to show: `--demo` the labelled demo, `--data-dir DIR` the library in that folder, and
/// otherwise the library in the default folder (`default`), which a first run creates only once
/// asked to (owner, 2026-12-22, PRD §10).
fn source(
    args: impl IntoIterator<Item = String>,
    default: Option<PathBuf>,
) -> Result<collection_table::Source, String> {
    let mut args = args.into_iter();
    let mut chosen = None;
    while let Some(arg) = args.next() {
        chosen = Some(match arg.as_str() {
            "--demo" => collection_table::Source::Demo { count: 10_000 },
            "--data-dir" => match args.next() {
                Some(dir) => collection_table::Source::Library(dir.into()),
                None => return Err("--data-dir needs a folder".into()),
            },
            _ => {
                return Err(format!(
                    "unknown argument {arg}; use --demo or --data-dir DIR"
                ));
            }
        });
    }
    match chosen {
        Some(source) => Ok(source),
        None => default
            .map(collection_table::Source::Library)
            .ok_or_else(|| {
                "there is no folder for the library (HOME isn't set); start with --data-dir DIR"
                    .into()
            }),
    }
}

fn main() {
    #[cfg(feature = "measure")]
    let job = app::measure::Job::from_env();
    let default = scanner_storage::default_data_dir();
    // The library to measure has to be named: never your own by default.
    #[cfg(feature = "measure")]
    let default = default.filter(|_| job.is_none());
    let source = match source(std::env::args().skip(1), default) {
        Ok(source) => source,
        Err(message) => {
            eprintln!("rusty-media-scanner: {message}");
            std::process::exit(2);
        }
    };
    #[cfg(feature = "measure")]
    if job == Some(app::measure::Job::Covers) {
        return app::measure::make_covers(&source);
    }
    // The log file starts in the library's folder once a library opens (`logging::attach`).
    logging::init();
    #[cfg(feature = "measure")]
    if job.is_some() {
        app::measure::begin();
    }
    application().with_assets(icons::AppAssets).run(move |cx| {
        init(cx);
        app::bind_keys(cx);
        app::set_menus(cx);
        // As MyMediaScanner does. macOS would otherwise keep the app running without a window.
        cx.set_quit_mode(QuitMode::LastWindowClosed);
        #[cfg(feature = "measure")]
        if let Some(job) = job {
            return app::measure::start(job, source, cx);
        }
        // Read before the window opens, because it says where. A small file, so not in the background.
        let remembered = remembered::Remembered::load(&source);
        open_window(remembered.window_options(cx), cx, move |window, cx| {
            cx.new(|cx| app::CatalogueApp::new(source, remembered, window, cx))
        })
        .detach_and_log_err(cx);
    });
}

#[cfg(test)]
mod tests {
    use super::{collection_table::Source, source};

    #[test]
    fn a_plain_launch_opens_the_default_library_and_the_demo_needs_asking_for() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let default = || Some(std::path::PathBuf::from("/home/default"));
        assert!(matches!(
            source(args(&[]), default()),
            Ok(Source::Library(p)) if p.ends_with("default")
        ));
        assert!(matches!(
            source(args(&["--demo"]), default()),
            Ok(Source::Demo { count: 10_000 })
        ));
        assert!(matches!(
            source(args(&["--data-dir", "/tmp/lib"]), default()),
            Ok(Source::Library(p)) if p.ends_with("lib")
        ));
        // A folder that isn't given is an error, not the demo or the default library.
        assert!(source(args(&["--data-dir"]), default()).is_err());
        assert!(source(args(&["--bogus"]), default()).is_err());
        let none = source(args(&[]), None).unwrap_err();
        assert!(none.contains("--data-dir"), "{none}");
        assert!(matches!(
            source(args(&["--demo"]), None),
            Ok(Source::Demo { .. })
        ));
    }
}
