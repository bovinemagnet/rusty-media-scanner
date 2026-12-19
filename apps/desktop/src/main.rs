extern crate gpui_kit as gpui;

use gpui_kit::{AppContext, TaskExt, WindowOptions, application, init, open_window};
mod app;
mod collection_grid;
mod collection_table;
mod demo;
mod icons;
mod item_form;
mod logging;

/// `--data-dir DIR` shows the library in that folder; without it the window shows the labelled demo.
/// There is no default data folder yet, so a plain run never creates or opens a real library
/// (decision record 0005).
fn source(args: impl IntoIterator<Item = String>) -> collection_table::Source {
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--data-dir"
            && let Some(dir) = args.next()
        {
            return collection_table::Source::Library(dir.into());
        }
    }
    collection_table::Source::Demo { count: 10_000 }
}

fn main() {
    let source = source(std::env::args().skip(1));
    logging::init(match &source {
        collection_table::Source::Library(dir) => Some(dir),
        collection_table::Source::Demo { .. } => None,
    });
    application().with_assets(icons::AppAssets).run(move |cx| {
        init(cx);
        app::bind_keys(cx);
        open_window(WindowOptions::default(), cx, move |window, cx| {
            cx.new(|cx| app::CatalogueApp::new(source, window, cx))
        })
        .detach_and_log_err(cx);
    });
}

#[cfg(test)]
mod tests {
    use super::{collection_table::Source, source};

    #[test]
    fn the_demo_runs_unless_a_data_folder_is_given() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert!(matches!(source(args(&[])), Source::Demo { count: 10_000 }));
        assert!(matches!(source(args(&["--data-dir"])), Source::Demo { .. }));
        assert!(
            matches!(source(args(&["--data-dir", "/tmp/lib"])), Source::Library(p) if p.ends_with("lib"))
        );
    }
}
