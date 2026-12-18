extern crate gpui_kit as gpui;

use gpui_kit::{AppContext, TaskExt, WindowOptions, application, assets, init, open_window};
mod app;
mod collection_table;
mod demo;

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);
        app::bind_keys(cx);
        open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| app::CatalogueApp::new(10_000, window, cx))
        })
        .detach_and_log_err(cx);
    });
}
