use crate::{
    backup::{self, Backup},
    batch::Settled,
    collection_grid::{self, CollectionGrid},
    collection_table::{Change, CollectionRows, Failure, Source, trashed_label},
    covers::{self, Covers, Viewer, Wanted},
    import::{self, Import, Kind, Step},
    item_form::{self, Duplicate, ItemForm},
    locations::{self, LocationsScreen},
    organised,
    remembered::{Brightness, Remembered},
    scan::{self, Scan, Scanned, TurnedLookups},
    shelves::ItemShelves,
    shelves_screen::{self, Saved, ShelvesScreen, ShowItem},
    tags::Tags,
};
#[cfg(feature = "measure")]
#[path = "measure.rs"]
pub mod measure;

use gpui_kit::base::{TestSupportExt, actions as keys};
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Icon, IconName, ResizableState, Selectable, Sizable, Size,
    Theme, WindowExt as _,
    button::{Button, ButtonVariants},
    h_flex, h_resizable,
    input::{self, Input, InputEvent, InputState},
    label::Label,
    menu::{DropdownMenu as _, PopupMenuItem},
    resizable_panel,
    scroll::ScrollableElement as _,
    switch::Switch,
    table::{DataTable, TableState},
    v_flex,
};
use gpui_kit::{
    Action, AppContext, Context, Entity, FocusHandle, Focusable, Image, ImageFormat,
    InteractiveElement as _, IntoElement, KeyBinding, KeyBindingContextPredicate, Menu, MenuItem,
    NoAction, ObjectFit, OsAction, ParentElement, PathPromptOptions, Rems, Render, Role,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, Window, WindowAppearance,
    actions, assets, div, img, prelude::FluentBuilder as _, px, uniform_list,
};
use scanner_domain::{
    barcode::{self, BarcodeType},
    catalogue::{self, Facets, MediaSummary, MediaType, SortField},
    lookup::Coverless,
};
use scanner_storage::{ItemDetails, ItemMetadata};
use std::{
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

actions!(
    catalogue,
    [FocusSearch, ShowHelp, MoveToResults, DeleteItem, Quit]
);

const STRESS_ROWS: usize = 100_000;
/// Kit's dialogs take Enter for themselves, whatever has the focus, so Enter on Cancel would confirm.
/// In this key context Enter presses the focused button instead.
pub const DIALOG_BUTTONS: &str = "DialogButtons";
/// How tall MyMediaScanner's detail panel makes a cover (`cover_art_hero.dart`).
const PANEL_COVER: f32 = 320.;
/// One item in the trash; it grows with the text.
const TRASH_ROW: Rems = Rems(3.);
const SIDEBAR_WIDTH: gpui_kit::Pixels = px(200.);
const LIST_AT_LEAST: gpui_kit::Pixels = px(300.);
/// The detail panel's width until it is dragged.
const DETAIL_WIDTH: gpui_kit::Pixels = px(300.);

/// Draws the app light or dark, and on macOS the window's title bar with it.
fn show_brightness(brightness: Brightness, window: &mut Window, cx: &mut gpui_kit::App) {
    let chosen = match brightness {
        Brightness::System => None,
        Brightness::Light => Some(WindowAppearance::Light),
        Brightness::Dark => Some(WindowAppearance::Dark),
    };
    cx.set_window_appearance(chosen);
    // If the system's differs from what the window had, the window's observer calls this again.
    Theme::change(chosen.unwrap_or(window.appearance()), Some(window), cx);
    // Kit's dark theme draws the table's headings too dark to read (about 2.5:1).
    let theme = Theme::global_mut(cx);
    theme.table_head_foreground = theme.muted_foreground;
}

/// `KeyBinding::load` resolves `secondary-` to Cmd on macOS and Ctrl elsewhere.
pub fn bind_keys(cx: &mut gpui_kit::App) {
    let grid = collection_grid::CONTEXT;
    let form_input = format!("{} > Input", item_form::CONTEXT);
    let form_input = form_input.as_str();
    let shelf = shelves_screen::CONTEXT;
    let places = locations::CONTEXT;
    let bindings: [(&str, Box<dyn Action>, &str); 33] = [
        ("secondary-f", Box::new(FocusSearch), "CatalogueApp"),
        ("f1", Box::new(ShowHelp), "CatalogueApp"),
        ("down", Box::new(MoveToResults), "CatalogueApp > Input"),
        ("enter", Box::new(NoAction), DIALOG_BUTTONS),
        // Tab would type a tab in the description, and nothing else leaves it.
        ("tab", Box::new(item_form::NextField), form_input),
        ("shift-tab", Box::new(item_form::PreviousField), form_input),
        // MyMediaScanner's delete keys, only where a row or a card has the focus.
        ("delete", Box::new(DeleteItem), "DataTable"),
        ("backspace", Box::new(DeleteItem), "DataTable"),
        ("delete", Box::new(DeleteItem), grid),
        ("backspace", Box::new(DeleteItem), grid),
        // The grid has the keys Kit gives the table.
        ("left", Box::new(keys::SelectLeft), grid),
        ("right", Box::new(keys::SelectRight), grid),
        ("up", Box::new(keys::SelectUp), grid),
        ("down", Box::new(keys::SelectDown), grid),
        ("pageup", Box::new(keys::SelectPageUp), grid),
        ("pagedown", Box::new(keys::SelectPageDown), grid),
        ("home", Box::new(keys::SelectFirst), grid),
        ("end", Box::new(keys::SelectLast), grid),
        ("escape", Box::new(keys::Cancel), grid),
        ("up", Box::new(keys::SelectUp), shelf),
        ("down", Box::new(keys::SelectDown), shelf),
        ("pageup", Box::new(keys::SelectPageUp), shelf),
        ("pagedown", Box::new(keys::SelectPageDown), shelf),
        ("home", Box::new(keys::SelectFirst), shelf),
        ("end", Box::new(keys::SelectLast), shelf),
        ("alt-up", Box::new(shelves_screen::MoveUp), shelf),
        ("alt-down", Box::new(shelves_screen::MoveDown), shelf),
        ("up", Box::new(keys::SelectUp), places),
        ("down", Box::new(keys::SelectDown), places),
        ("pageup", Box::new(keys::SelectPageUp), places),
        ("pagedown", Box::new(keys::SelectPageDown), places),
        ("home", Box::new(keys::SelectFirst), places),
        ("end", Box::new(keys::SelectLast), places),
    ];
    let bindings: Vec<_> = bindings
        .into_iter()
        .map(|(keys, action, context)| {
            let context = Some(Rc::new(KeyBindingContextPredicate::parse(context).unwrap()));
            KeyBinding::load(keys, action, context, false, None, cx).unwrap()
        })
        .collect();
    cx.bind_keys(bindings);
    // Everywhere, dialogs too. The menu shows it beside Quit.
    let quit = KeyBinding::load("secondary-q", Box::new(Quit), None, false, None, cx).unwrap();
    cx.bind_keys([quit]);
}

/// The menu bar on macOS. Without one, nothing there can quit the app. Call it after `bind_keys`,
/// because each command shows its keys.
pub fn set_menus(cx: &mut gpui_kit::App) {
    let edit = |name, action: Box<dyn Action>, os_action| MenuItem::Action {
        name: SharedString::new_static(name),
        action,
        os_action: Some(os_action),
        checked: false,
        disabled: false,
    };
    cx.set_menus([
        Menu::new("Rusty Media Scanner")
            .items([MenuItem::action("Quit Rusty Media Scanner", Quit)]),
        Menu::new("Edit").items([
            edit("Undo", Box::new(input::Undo), OsAction::Undo),
            edit("Redo", Box::new(input::Redo), OsAction::Redo),
            MenuItem::separator(),
            edit("Cut", Box::new(input::Cut), OsAction::Cut),
            edit("Copy", Box::new(input::Copy), OsAction::Copy),
            edit("Paste", Box::new(input::Paste), OsAction::Paste),
            MenuItem::separator(),
            edit(
                "Select All",
                Box::new(input::SelectAll),
                OsAction::SelectAll,
            ),
        ]),
    ]);
}

pub struct CatalogueApp {
    focus: FocusHandle,
    demo_rows: usize,
    search: Entity<InputState>,
    table: Entity<TableState<CollectionRows>>,
    /// A second view over `table`'s rows and selection; only one of the two is on screen.
    grid: Entity<CollectionGrid>,
    show_grid: bool,
    /// The Scan screen, kept from one visit to the next.
    scan: Entity<Scan>,
    /// The Shelves screen, kept from one visit to the next.
    shelves: Entity<ShelvesScreen>,
    /// The Locations screen, and the dialogs about locations.
    locations: Entity<LocationsScreen>,
    /// The screen that is asked for; see `screen`.
    asked: Screen,
    /// The covers of the items on screen, shared by the grid and the detail panel.
    covers: Entity<Covers>,
    demo_cover: Arc<Image>,
    from_year: Entity<InputState>,
    to_year: Entity<InputState>,
    add_title: Entity<InputState>,
    add_barcode: Entity<InputState>,
    add_error: Option<SharedString>,
    session_added: usize,
    /// The selected item's details, read when it is selected and each time the library is read.
    details: Option<(String, Result<ItemDetails, String>)>,
    /// The item and library read the details are for, or being read for.
    details_for: Option<(String, (u64, u64))>,
    details_task: Option<Task<()>>,
    /// The detail panel's, so that the focus can move on when what had it goes away.
    panel_focus: FocusHandle,
    /// The form that adds or edits a library's item, kept from one opening to the next.
    form: Option<Entity<ItemForm>>,
    /// Reading an item for the edit form.
    opening: Option<Task<()>>,
    /// Importing or restoring a backup, from the file panel to the swap.
    import: Option<Import>,
    /// Saving a backup, and how the last one went while its dialog is open.
    backup: Option<Backup>,
    /// The window is to close once the backup being saved has stopped.
    leaving: bool,
    /// What the window keeps between launches.
    remembered: Entity<Remembered>,
    /// The in-app text scale, as Flutter's `text_scale_factor` (1.0–1.6).
    text_scale: f32,
    base_font_size: gpui_kit::Pixels,
    brightness: Brightness,
    detail_width: gpui_kit::Pixels,
    _subscriptions: Vec<Subscription>,
}

/// How soon after the question a press on Save is still the double-click that brought it up.
const SAME_PRESS: std::time::Duration = std::time::Duration::from_millis(500);

/// Asks whether to save an item whose title and year the library already has.
fn duplicate_question(duplicate: &Duplicate) -> impl IntoElement + use<> {
    let said =
        "Your library already has this title from the same year. Is this another edition or copy?";
    v_flex()
        .id("form-duplicate")
        .role(Role::Alert)
        .test_support()
        .track_focus(&duplicate.focus)
        .aria_label(said)
        .gap_1()
        .text_sm()
        .child(Label::new(said))
        .children(
            duplicate
                .items
                .iter()
                .take(3)
                .enumerate()
                .map(|(ix, item)| {
                    let item = scan::describe(item);
                    div()
                        .id(("form-duplicate-item", ix))
                        .test_support()
                        .aria_label(item.clone())
                        .child(Label::new(item))
                }),
        )
}

/// What is beside the sidebar.
#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Collection,
    Scan,
    Shelves,
    Locations,
}

impl CatalogueApp {
    pub fn new(
        source: Source,
        remembered: Remembered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let demo_rows = match source {
            Source::Demo { count } => count,
            Source::Library(_) => 0,
        };
        // The view holds focus by default so its shortcuts work before any control is focused.
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // A library's full-text index has no barcodes, so it uses MyMediaScanner's hint.
        let hint = if source.is_demo() {
            "Search titles, creators, or barcodes…"
        } else {
            "Search collection…"
        };
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let brightness = Brightness::of(&remembered.settings);
        show_brightness(brightness, window, cx);
        let detail_width = remembered.settings.detail_panel_width;
        let detail_width = detail_width.map_or(DETAIL_WIDTH, |width| px(width as f32));
        let base_font_size = cx.theme().font_size;
        let text_scale = remembered.settings.text_scale_factor as f32;
        // MyMediaScanner starts with the grid; here covers are off at first, so it is the table.
        let show_grid = remembered.settings.collection_view_mode.as_deref() == Some("grid");
        Theme::global_mut(cx).font_size = base_font_size * text_scale;
        // The demo has no covers to fetch, and nowhere to keep them.
        let folder = match &source {
            Source::Demo { .. } => None,
            Source::Library(folder) => Some(folder.join("covers")),
        };
        #[cfg(not(test))]
        let fetch = covers::from_the_internet();
        #[cfg(test)]
        let fetch: covers::Fetch = Arc::new(|_| panic!("a test asked the network"));
        let show_covers = folder.is_some() && remembered.settings.show_covers;
        let covers = cx.new(|_| Covers::new(folder, show_covers, fetch));
        let mut rows = CollectionRows::new(source);
        rows.notice = remembered.refused.clone();
        let table = cx.new(|cx| TableState::new(rows, window, cx));
        table.update(cx, |table, cx| {
            CollectionRows::set_text_scale(table, text_scale, cx)
        });
        let grid = cx.new(|cx| CollectionGrid::new(table.clone(), covers.clone(), cx));
        let scan = cx.new(|cx| Scan::new(table.clone(), window, cx));
        scan.update(cx, |scan, cx| {
            scan.set_online(remembered.settings.look_up_online, cx)
        });
        let lookups_turned = cx.subscribe(&scan, |app, _, turned: &TurnedLookups, cx| {
            app.remembered.update(cx, |remembered, cx| {
                remembered.keep_lookups(turned.0, cx);
            });
        });
        let batch = scan.read(cx).batch.clone();
        let batch_stored =
            cx.subscribe_in(&batch, window, |app, _, stored: &Settled, window, cx| {
                // Why it couldn't be stored or saved is on the Scan screen.
                if stored.failed && app.leaving {
                    app.open_scan(window, cx);
                }
                app.leave(stored.failed, window, cx);
            });
        let scan_events = cx.subscribe_in(&scan, window, |app, _, event: &Scanned, window, cx| {
            app.clear_write_failure(cx);
            app.open_form(None, Some(event.clone()), window, cx);
        });
        let shelves = cx.new(|cx| ShelvesScreen::new(table.clone(), cx));
        let locations = cx.new(|cx| LocationsScreen::new(table.clone(), cx));
        let shelf_events =
            cx.subscribe_in(&shelves, window, |app, _, show: &ShowItem, window, cx| {
                app.show_item(show.0.clone(), window, cx)
            });
        let shelves_saved =
            cx.subscribe_in(&shelves, window, |app, _, saved: &Saved, window, cx| {
                let failed = saved.failure.is_some();
                // The Shelves screen says it, but only while it is there.
                if failed && app.screen(cx) != Screen::Shelves {
                    app.table.update(cx, |table, cx| {
                        table.delegate_mut().write_failure = saved.failure.clone().map(Into::into);
                        cx.notify();
                    });
                }
                app.leave(failed, window, cx);
            });
        let search_events = cx.subscribe(&search, |this, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                this.table.update(cx, |table, cx| {
                    table.delegate_mut().query.text = text;
                    table.delegate_mut().request(cx);
                });
            }
        });
        // MyMediaScanner reads each year as it is typed; text that isn't a number sets no bound.
        let from_year = cx.new(|cx| InputState::new(window, cx));
        let to_year = cx.new(|cx| InputState::new(window, cx));
        let from_events = cx.subscribe(&from_year, |this, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                let year = catalogue::parse_year(&input.read(cx).value());
                this.change_facets(cx, |facets| facets.min_year = year);
            }
        });
        let to_events = cx.subscribe(&to_year, |this, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                let year = catalogue::parse_year(&input.read(cx).value());
                this.change_facets(cx, |facets| facets.max_year = year);
            }
        });
        let remembered = cx.new(|cx| {
            let mut remembered = remembered;
            remembered.opened_at(window, cx);
            remembered
        });
        let moves = cx.observe_window_bounds(window, |app, window, cx| app.keep_place(window, cx));
        // The system may name the new display after it has moved the window.
        let displays =
            cx.observe_window_display(window, |app, window, cx| app.keep_place(window, cx));
        let appearance = cx.observe_window_appearance(window, |app, window, cx| {
            show_brightness(app.brightness, window, cx)
        });
        // The app's own, not this view's: closing the window mustn't lose what is still to save.
        let kept = remembered.clone();
        gpui_kit::App::on_app_quit(cx, move |cx| {
            kept.read(cx).save_now();
            async {}
        })
        .detach();
        let table_updates = cx.observe_in(&table, window, |app, table, window, cx| {
            if table.read(cx).delegate().can_add() && !app.remembered.read(cx).is_opened() {
                app.remembered
                    .update(cx, |remembered, cx| remembered.library_opened(cx));
            }
            app.follow_selection(window, cx);
            match app.screen(cx) {
                Screen::Shelves => app.shelves.update(cx, |shelves, cx| shelves.follow(cx)),
                Screen::Locations => {
                    (app.locations).update(cx, |locations, cx| locations.follow(cx))
                }
                Screen::Scan | Screen::Collection => {}
            }
            cx.notify();
        });
        let (this, handle) = (cx.weak_entity(), window.window_handle());
        window.on_window_should_close(cx, {
            let this = this.clone();
            move |window, cx| {
                this.update(cx, |app, cx| app.may_close(window, cx))
                    .unwrap_or(true)
            }
        });
        // The app's own, not this view's: a dialog, or nothing at all, may have the focus.
        gpui_kit::App::on_action(cx, move |_: &Quit, cx| {
            let this = this.clone();
            // The window is busy while it passes a key on.
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    // The app quits with its last window (`main`).
                    if this
                        .update(cx, |app, cx| app.may_close(window, cx))
                        .unwrap_or(true)
                    {
                        window.remove_window();
                    }
                });
            });
        });
        let cover_updates = cx.observe(&covers, |_, _, cx| cx.notify());
        let missing = scan.read(cx).missing.clone();
        let missing_updates = cx.observe(&missing, |_, _, cx| cx.notify());
        table.update(cx, |table, cx| table.delegate_mut().load(cx));
        let add_title = cx.new(|cx| InputState::new(window, cx));
        let add_barcode =
            cx.new(|cx| InputState::new(window, cx).placeholder("EAN-13, UPC-A or ISBN"));
        Self {
            focus,
            demo_rows,
            search,
            table,
            grid,
            show_grid,
            scan,
            shelves,
            locations,
            asked: Screen::Collection,
            covers,
            demo_cover: Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                include_bytes!("../assets/demo-cover.svg").to_vec(),
            )),
            from_year,
            to_year,
            add_title,
            add_barcode,
            add_error: None,
            session_added: 0,
            form: None,
            details: None,
            details_for: None,
            details_task: None,
            panel_focus: cx.focus_handle(),
            opening: None,
            import: None,
            backup: None,
            leaving: false,
            remembered,
            text_scale,
            base_font_size,
            brightness,
            detail_width,
            _subscriptions: vec![
                scan_events,
                shelf_events,
                shelves_saved,
                batch_stored,
                lookups_turned,
                appearance,
                search_events,
                from_events,
                to_events,
                table_updates,
                cover_updates,
                missing_updates,
                moves,
                displays,
            ],
        }
    }

    fn keep_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remembered
            .update(cx, |remembered, cx| remembered.keep_place(window, cx));
    }

    fn show_covers(&mut self, show: bool, cx: &mut Context<Self>) {
        self.covers.update(cx, |covers, cx| covers.turn(show, cx));
        self.remembered
            .update(cx, |remembered, cx| remembered.keep_covers(show, cx));
    }

    /// Says which cover the detail panel shows, and that a grid that isn't there shows none. A grid
    /// says for itself what it has on screen.
    fn want_covers(&self, window: &Window, cx: &mut Context<Self>) {
        let panel = self.selected_cover(cx).map(|address| Wanted {
            address,
            height: (PANEL_COVER * window.scale_factor()) as u32,
        });
        let is_collection = self.screen(cx) == Screen::Collection;
        let panel = panel.filter(|_| is_collection);
        let no_cards =
            !is_collection || !self.show_grid || self.table.read(cx).delegate().rows.is_empty();
        self.covers.update(cx, |covers, cx| {
            covers.want(Viewer::Panel, panel.into_iter().collect(), cx);
            if no_cards {
                covers.want(Viewer::Grid, Vec::new(), cx);
            }
        });
    }

    /// Where the selected item's cover is, if covers are shown and it has one.
    fn selected_cover(&self, cx: &gpui_kit::App) -> Option<String> {
        if !self.covers.read(cx).is_on() {
            return None;
        }
        let table = self.table.read(cx);
        let data = table.delegate();
        let row = table.selected_row()?;
        data.items[*data.rows.get(row)?].cover_url.clone()
    }

    /// Asks before the app contacts anyone, and says whom it would ask and what they learn.
    fn open_covers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let missing = self.scan.read(cx).missing.clone();
        missing.update(cx, |missing, cx| missing.count(cx));
        window.open_dialog(cx, move |dialog, window, cx| {
            let show = view.read(cx).covers.read(cx).is_on();
            let turn = view.clone();
            dialog
                .w(window.rem_size() * 30.)
                .title(Label::new("Covers").id("covers-title"))
                .child(
                    v_flex()
                        .id("covers-body")
                        .test_support()
                        .key_context(DIALOG_BUTTONS)
                        .max_h(window.viewport_size().height * 0.6)
                        .overflow_y_scroll()
                        .gap_3()
                        .child(
                            Switch::new("show-covers")
                                .label("Show covers from the internet")
                                .checked(show)
                                .on_change(move |show, _, cx| {
                                    let show = *show;
                                    turn.update(cx, |app, cx| {
                                        app.show_covers(show, cx);
                                        cx.notify();
                                    })
                                }),
                        )
                        .child(
                            Label::new(
                                "Covers come from the services that supplied each item's details, such as TMDB, Open Library and the Cover Art Archive, or from the shops that UPCitemdb names. While this is on, the app asks them for the covers of the items on screen, so they can tell which items you are looking at.",
                            )
                            .text_sm(),
                        )
                        .child(
                            Label::new(
                                "Each cover is kept in your library's folder, up to 256 MB in all, so it isn't asked for every time.",
                            )
                            .text_sm(),
                        )
                        .child(
                            div()
                                .w_full()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .pt_3()
                                .child(missing.clone()),
                        ),
                )
                .footer(
                    h_flex()
                        .key_context(DIALOG_BUTTONS)
                        .justify_end()
                        .child(
                            Button::new("covers-done")
                                .label("Done")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
        });
    }

    /// The screen that is shown. Only an open library has another than the collection.
    fn screen(&self, cx: &gpui_kit::App) -> Screen {
        if self.has_library(cx) {
            self.asked
        } else {
            Screen::Collection
        }
    }

    fn is_scanning(&self, cx: &gpui_kit::App) -> bool {
        self.screen(cx) == Screen::Scan
    }

    fn has_library(&self, cx: &gpui_kit::App) -> bool {
        let data = self.table.read(cx).delegate();
        data.can_add() && !data.source.is_demo()
    }

    fn open_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked = Screen::Scan;
        // An edit still being read would open over the field.
        self.opening = None;
        self.scan.update(cx, |scan, cx| scan.start(window, cx));
        cx.notify();
    }

    fn open_shelves(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scan.update(cx, |scan, _| scan.forget_search());
        self.asked = Screen::Shelves;
        self.opening = None;
        self.shelves
            .update(cx, |shelves, cx| shelves.start(window, cx));
        cx.notify();
    }

    fn open_locations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scan.update(cx, |scan, _| scan.forget_search());
        self.asked = Screen::Locations;
        self.opening = None;
        self.locations
            .update(cx, |locations, cx| locations.start(window, cx));
        cx.notify();
    }

    /// Back to the collection. What had the focus goes away, so the results take the keys.
    fn open_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked != Screen::Collection {
            self.asked = Screen::Collection;
            self.scan.update(cx, |scan, _| scan.forget_search());
            window.focus(&self.results_focus(cx), cx);
            cx.notify();
        }
    }

    /// Shows an item in the collection, whatever was hiding it there.
    fn show_item(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_collection(window, cx);
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            data.show_everything();
            data.pending_select = Some(id);
            data.request(cx);
        });
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.empty_year_boxes(window, cx);
    }

    fn filter(&mut self, kind: Option<MediaType>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_collection(window, cx);
        self.table.update(cx, |table, cx| {
            table.delegate_mut().query.media_type = kind;
            table.delegate_mut().request(cx);
        });
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.table.read(cx).delegate().query.media_type;
        let screen = self.screen(cx);
        let is_collection = screen == Screen::Collection;
        let source = self.table.read(cx).delegate().source.clone();
        let can_import = self.table.read(cx).delegate().can_add();
        let stress = matches!(source, Source::Demo { count } if count == STRESS_ROWS);
        // The filters scroll and the footer stays pinned, so the text-size controls stay reachable
        // in a short window at large text sizes.
        let nav = v_flex()
            .id("sidebar-nav")
            .test_support()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_4()
            .gap_1()
            .child(Label::new("RUSTY / MEDIA").text_sm())
            .when(self.has_library(cx), |nav| {
                nav.child(
                    Button::new("open-scan")
                        .ghost()
                        .label("Scan")
                        .selected(screen == Screen::Scan)
                        .w_full()
                        .mt_4()
                        .on_click(cx.listener(|this, _, window, cx| this.open_scan(window, cx))),
                )
                .child(
                    Button::new("open-shelves")
                        .ghost()
                        .label("Shelves")
                        .selected(screen == Screen::Shelves)
                        .w_full()
                        .on_click(cx.listener(|this, _, window, cx| this.open_shelves(window, cx))),
                )
                .child(
                    Button::new("open-locations")
                        .ghost()
                        .label("Locations")
                        .selected(screen == Screen::Locations)
                        .w_full()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_locations(window, cx)),
                        ),
                )
            })
            .child(
                div()
                    .mt_6()
                    .mb_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(Label::new("COLLECTION")),
            )
            .child(
                Button::new("filter-all")
                    .ghost()
                    .label("All media")
                    .selected(is_collection && current.is_none())
                    .w_full()
                    .on_click(cx.listener(|this, _, window, cx| this.filter(None, window, cx))),
            )
            .children(MediaType::ALL.into_iter().map(|kind| {
                Button::new(SharedString::from(format!("filter-{}", kind.label())))
                    .ghost()
                    .label(kind.label())
                    .selected(is_collection && current == Some(kind))
                    .w_full()
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.filter(Some(kind), window, cx)),
                    )
            }));
        let footer = v_flex()
            .flex_shrink_0()
            .px_4()
            .pb_4()
            .gap_2()
            .child(
                div()
                    .id("text-size")
                    .role(Role::Status)
                    .test_support()
                    .aria_label(format!("Text size {}%", (self.text_scale * 100.).round()))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(Label::new(format!(
                        "Text size {}%",
                        (self.text_scale * 100.).round()
                    ))),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        Button::new("text-smaller")
                            .ghost()
                            .small()
                            .w_full()
                            .label("Smaller text")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.step_text_scale(-0.1, window, cx)
                            })),
                    )
                    .child(
                        Button::new("text-larger")
                            .ghost()
                            .small()
                            .w_full()
                            .label("Larger text")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.step_text_scale(0.1, window, cx)
                            })),
                    ),
            )
            .when(source.is_demo(), |footer| {
                footer
                    .child(Label::new("Demo workspace").id("demo-label").text_sm())
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(Label::new("Synthetic data · session only")),
                    )
                    .child(
                        Button::new("stress-mode")
                            .ghost()
                            .small()
                            .w_full()
                            .label(if stress {
                                "Back to normal demo size"
                            } else {
                                "Stress test: 100,000 rows"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_stress_mode(cx))),
                    )
            })
            .when(!source.is_demo(), |footer| {
                footer
                    .child(Label::new("Your library").id("library-label").text_sm())
                    .child(
                        Button::new("open-trash")
                            .ghost()
                            .small()
                            .w_full()
                            .label("Trash")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_trash(window, cx)),
                            ),
                    )
                    .when(can_import, |footer| {
                        footer
                            .child(
                                Button::new("open-covers")
                                    .ghost()
                                    .small()
                                    .w_full()
                                    .label("Covers…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_covers(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("open-import")
                                    .ghost()
                                    .small()
                                    .w_full()
                                    .label("Import…")
                                    .accessibility_label("Import from MyMediaScanner…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.choose_import(Kind::Import, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("open-backup")
                                    .ghost()
                                    .small()
                                    .w_full()
                                    .label("Backup…")
                                    .accessibility_label("Backup & restore…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_backup(window, cx)
                                    })),
                            )
                    })
            });
        v_flex()
            .w(SIDEBAR_WIDTH)
            .h_full()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .child(nav)
            .child(footer)
    }

    fn detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("detail-panel")
            .track_focus(&self.panel_focus)
            .test_support()
            .size_full()
            // Kit's scroll area brings what has the focus into view, as Tab moves through the panel.
            .child(self.detail_contents(cx).overflow_y_scrollbar())
    }

    fn detail_contents(&self, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let find_cover = self.find_cover(cx);
        let table = self.table.read(cx);
        let data = table.delegate();
        let item = table
            .selected_row()
            .and_then(|row| data.rows.get(row))
            .map(|&ix| &data.items[ix]);
        let panel = v_flex().size_full().p_5().gap_4();
        let cover = self.selected_cover(cx).map(|address| {
            covers::picture(
                "detail-cover-picture",
                self.covers.read(cx).get(&address),
                ObjectFit::Contain,
                px(0.),
                cx,
            )
            .id("detail-cover")
            .test_support()
            .flex_shrink_0()
            .w_full()
            .h(px(PANEL_COVER))
        });
        let demo = data.source.is_demo();
        let panel = panel.child(
            // In a narrow panel at large text sizes the button goes below the heading.
            h_flex()
                .flex_wrap()
                .gap_2()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(Label::new("ITEM DETAILS")),
                )
                .when(!demo && item.is_some(), |heading| {
                    heading.child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(Button::new("edit-item").small().label("Edit").on_click(
                                cx.listener(|this, _, window, cx| this.edit_item(window, cx)),
                            ))
                            .child(Button::new("edit-tags").small().label("Tags").on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.open_tags(window, cx);
                                }),
                            ))
                            .child(
                                Button::new("edit-shelves")
                                    .small()
                                    .label("Shelves")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_shelves_of(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("edit-location")
                                    .small()
                                    .label("Location")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(id) = this.selected_id(cx) {
                                            this.locations.update(cx, |locations, cx| {
                                                locations.put(id, window, cx)
                                            });
                                        }
                                    })),
                            )
                            .child(Button::new("delete-item").small().label("Delete").on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.confirm_delete(window, cx);
                                }),
                            )),
                    )
                }),
        );
        if let Some(item) = item {
            panel
                .when(demo, |panel| {
                    panel
                        .child(
                            div()
                                .id("detail-cover")
                                .test_support()
                                .flex_shrink_0()
                                .w(px(176.))
                                .h(px(176.))
                                .child(img(self.demo_cover.clone()).size_full().rounded_lg()),
                        )
                        .child(Label::new("Demo artwork").text_xs())
                })
                .children(cover)
                .children(find_cover)
                .child(Label::new(item.title.clone()).id("detail-title").text_xl())
                .when(!item.creator.is_empty(), |panel| {
                    panel.child(Label::new(item.creator.clone()).text_sm())
                })
                .child(
                    Label::new(match item.year {
                        _ if !demo => item.media_type.label().to_string(),
                        Some(year) => {
                            format!("{} · {year} · {}", item.media_type.label(), item.format)
                        }
                        None => format!("{} · {}", item.media_type.label(), item.format),
                    })
                    .id("detail-meta")
                    .text_sm(),
                )
                .when(demo, |panel| {
                    panel
                        .child(
                            div()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .pt_4()
                                .child(Label::new(item.description.clone()).text_sm()),
                        )
                        .child(Label::new(format!("Reference: {}", item.barcode)).text_xs())
                        .child(
                            Label::new("This entry is synthetic. No user data has been opened.")
                                .text_xs(),
                        )
                })
                .children(self.details.as_ref().filter(|(id, _)| *id == item.id).map(
                    |(_, details)| {
                        match details {
                            Ok(details) => self.library_details(details, cx).into_any_element(),
                            Err(message) => div()
                                .id("detail-error")
                                .role(Role::Alert)
                                .test_support()
                                .aria_label(message.clone())
                                .child(
                                    Label::new(message.clone())
                                        .text_sm()
                                        .text_color(cx.theme().danger),
                                )
                                .into_any_element(),
                        }
                    },
                ))
        } else {
            panel.child(
                Label::new("Select an item to explore its details.")
                    .id("detail-empty")
                    .text_sm(),
            )
        }
        .id("detail-contents")
    }

    /// The button that looks for an item's cover, if it has none, and what came of it.
    fn find_cover(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let table = self.table.read(cx);
        let data = table.delegate();
        if data.source.is_demo() {
            return None;
        }
        let item = &data.items[*data.rows.get(table.selected_row()?)?];
        let missing = self.scan.read(cx).missing.read(cx);
        let can_look =
            item.cover_url.is_none() && Coverless::new(&item.id, item.media_type, "", "").is_some();
        let said = missing.said_of(&item.id).map(|(said, is_wrong)| {
            let is_hidden = item.cover_url.is_some() && !self.covers.read(cx).is_on();
            let hint = if is_hidden {
                " Turn covers on, under Covers…, to see it."
            } else {
                ""
            };
            (format!("{said}{hint}"), is_wrong)
        });
        if !can_look && said.is_none() {
            return None;
        }
        let is_looking = missing.is_looking();
        let id = item.id.clone();
        Some(
            v_flex()
                .gap_1()
                .items_start()
                .when(can_look, |view| {
                    view.child(
                        Button::new("find-cover")
                            .small()
                            .label("Find a cover")
                            .disabled(is_looking)
                            .on_click(cx.listener(move |app, _, window, cx| {
                                // The button goes once there is a cover.
                                window.focus(&app.panel_focus, cx);
                                let missing = app.scan.read(cx).missing.clone();
                                if missing.read(cx).is_online() {
                                    let id = id.clone();
                                    missing.update(cx, |missing, cx| missing.look(Some(id), cx));
                                } else {
                                    // It says what would be sent, and has the switch.
                                    app.open_covers(window, cx);
                                }
                            })),
                    )
                })
                .children(said.map(|(said, is_wrong)| {
                    div()
                        .id("find-cover-said")
                        .role(if is_wrong { Role::Alert } else { Role::Status })
                        .test_support()
                        .aria_label(said.clone())
                        .child(
                            Label::new(said)
                                .text_sm()
                                .when(is_wrong, |said| said.text_color(cx.theme().danger)),
                        )
                })),
        )
    }

    /// Down in the search box selects the first result (if nothing is selected) and hands focus to the table.
    /// During IME composition, Down belongs to the input method, so the key passes through.
    fn move_to_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen(cx) != Screen::Collection || self.search.read(cx).is_composing() {
            cx.propagate();
            return;
        }
        self.table.update(cx, |table, cx| {
            if table.selected_row().is_none() && !table.delegate().rows.is_empty() {
                table.set_selected_row(0, cx);
            }
        });
        if self.show_grid {
            self.grid.update(cx, |grid, cx| grid.reveal_selection(cx));
        }
        window.focus(&self.results_focus(cx), cx);
    }

    /// What takes the keys when nothing else has them: the results, the field that waits for a scan, or
    /// the items of a shelf.
    fn results_focus(&self, cx: &gpui_kit::App) -> FocusHandle {
        match self.screen(cx) {
            Screen::Scan => self.scan.focus_handle(cx),
            Screen::Shelves => self.shelves.focus_handle(cx),
            Screen::Locations => self.locations.focus_handle(cx),
            Screen::Collection if self.show_grid => self.grid.focus_handle(cx),
            Screen::Collection => self.table.focus_handle(cx),
        }
    }

    /// Switches between the table and the grid. The selected item stays selected and in view, and
    /// focus never stays on the view that went away, where no shortcut would work.
    fn show_as_grid(&mut self, show_grid: bool, window: &mut Window, cx: &mut Context<Self>) {
        let had_focus = self.results_focus(cx).contains_focused(window, cx);
        self.show_grid = show_grid;
        self.remembered
            .update(cx, |remembered, cx| remembered.keep_view(show_grid, cx));
        if had_focus {
            window.focus(&self.results_focus(cx), cx);
        }
        if show_grid {
            self.grid.update(cx, |grid, cx| grid.reveal_selection(cx));
        } else {
            self.table.update(cx, |table, cx| {
                if let Some(row) = table.selected_row() {
                    table.scroll_to_row(row, cx);
                }
            });
        }
        cx.notify();
    }

    /// MyMediaScanner's view toggle.
    fn view_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let choice = |id: &'static str, icon: assets::IconName, name: &'static str, grid: bool| {
            Button::new(id)
                .small()
                .icon(Icon::new(icon))
                .tooltip(name)
                .selected(self.show_grid == grid)
                .toggled(self.show_grid == grid)
                .on_click(cx.listener(move |app, _, window, cx| app.show_as_grid(grid, window, cx)))
        };
        h_flex()
            .gap_1()
            .child(choice(
                "view-grid",
                assets::IconName::LayoutGrid,
                "Show as a grid",
                true,
            ))
            .child(choice(
                "view-table",
                assets::IconName::Rows3,
                "Show as a table",
                false,
            ))
    }

    /// Steps the text scale by `delta` within Flutter's range. Kit's root sets the window's rem size
    /// from the theme font size, so every rem-based size follows.
    fn step_text_scale(&mut self, delta: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.text_scale = ((self.text_scale + delta) * 10.).round().clamp(10., 16.) / 10.;
        Theme::global_mut(cx).font_size = self.base_font_size * self.text_scale;
        let scale = self.text_scale;
        self.remembered
            .update(cx, |remembered, cx| remembered.keep_text_scale(scale, cx));
        self.table.update(cx, |table, cx| {
            CollectionRows::set_text_scale(table, scale, cx)
        });
        window.refresh();
    }

    fn toggle_stress_mode(&mut self, cx: &mut Context<Self>) {
        let demo_rows = self.demo_rows;
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            if let Source::Demo { count } = &mut data.source {
                *count = if *count == STRESS_ROWS {
                    demo_rows
                } else {
                    STRESS_ROWS
                };
            }
            data.load(cx);
        });
    }

    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_collection(window, cx);
        self.search.update(cx, |input, cx| input.focus(window, cx));
    }

    fn sort_by(&mut self, field: SortField, descending: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            CollectionRows::sort_by(table, field, descending, cx)
        });
    }

    /// MyMediaScanner's sort menu and direction button. Both are drawn from the query, so they follow
    /// a sort from a table header too, including by a field the menu doesn't offer.
    fn sort_control(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = &self.table.read(cx).delegate().query;
        let (current, descending) = (query.sort, query.descending);
        let view = cx.entity();
        let (icon, direction) = if descending {
            (IconName::ArrowDown, "Descending")
        } else {
            (IconName::ArrowUp, "Ascending")
        };
        h_flex()
            .gap_1()
            .child(
                Button::new("sort-by")
                    .small()
                    .label(format!("Sort: {}", current.label()))
                    .dropdown_menu(move |menu, _, _| {
                        SortField::MENU.into_iter().fold(menu, |menu, field| {
                            let view = view.clone();
                            menu.item(
                                PopupMenuItem::new(field.label())
                                    .checked(field == current)
                                    .on_click(move |_, _, cx| {
                                        // A new field keeps the direction, as in MyMediaScanner.
                                        view.update(cx, |app, cx| {
                                            app.sort_by(field, descending, cx)
                                        })
                                    }),
                            )
                        })
                    }),
            )
            .child(
                Button::new("sort-direction")
                    .small()
                    .icon(icon)
                    .tooltip(direction)
                    .on_click(
                        cx.listener(move |app, _, _, cx| app.sort_by(current, !descending, cx)),
                    ),
            )
    }

    /// MyMediaScanner's three choices. It has them in its settings.
    fn theme_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (view, current) = (cx.entity(), self.brightness);
        Button::new("toggle-theme")
            .label(format!("Theme: {}", current.label()))
            .small()
            .dropdown_menu(move |menu, _, _| {
                Brightness::ALL.into_iter().fold(menu, |menu, choice| {
                    let view = view.clone();
                    menu.item(
                        PopupMenuItem::new(choice.label())
                            .checked(choice == current)
                            .on_click(move |_, window, cx| {
                                view.update(cx, |app, cx| {
                                    app.brightness = choice;
                                    show_brightness(choice, window, cx);
                                    app.remembered.update(cx, |remembered, cx| {
                                        remembered.keep_brightness(choice, cx)
                                    });
                                    cx.notify();
                                })
                            }),
                    )
                })
            })
    }

    fn change_facets(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Facets)) {
        self.table.update(cx, |table, cx| {
            change(&mut table.delegate_mut().query.facets);
            table.delegate_mut().request(cx);
        });
    }

    /// MyMediaScanner's "Clear facets". It also empties the year boxes, which MyMediaScanner leaves
    /// showing the old years.
    fn clear_facets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.empty_year_boxes(window, cx);
        self.change_facets(cx, |facets| *facets = Facets::default());
    }

    fn empty_year_boxes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for year in [&self.from_year, &self.to_year] {
            year.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    /// MyMediaScanner's "More filters" sheet: a year range, a minimum rating and genres. Each change
    /// applies at once, as there.
    fn open_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let app = view.read(cx);
            let data = app.table.read(cx).delegate();
            let facets = &data.query.facets;
            let year = |label: &'static str, id: &'static str, input: &Entity<InputState>| {
                v_flex()
                    .flex_1()
                    .gap_1()
                    .child(Label::new(label).text_sm())
                    .child(Input::new(input).id(id).aria_label(label))
            };
            let ratings = catalogue::MIN_RATINGS
                .into_iter()
                .enumerate()
                .map(|(ix, choice)| {
                    let view = view.clone();
                    let chosen = facets.min_rating == choice;
                    Button::new(("min-rating", ix))
                        .small()
                        .label(catalogue::rating_choice_label(choice))
                        .selected(chosen)
                        .toggled(chosen)
                        .on_click(move |_, _, cx| {
                            view.update(cx, |app, cx| {
                                app.change_facets(cx, |facets| facets.min_rating = choice)
                            })
                        })
                });
            let genres = data.genres.iter().enumerate().map(|(ix, genre)| {
                let view = view.clone();
                let chosen = facets.genres.contains(genre);
                let name = genre.clone();
                Button::new(("genre", ix))
                    .small()
                    .label(genre.clone())
                    .selected(chosen)
                    .toggled(chosen)
                    .on_click(move |_, _, cx| {
                        view.update(cx, |app, cx| {
                            app.change_facets(cx, |facets| {
                                if !facets.genres.remove(&name) {
                                    facets.genres.insert(name.clone());
                                }
                            })
                        })
                    })
            });
            let tags = data.tags.iter().map(|(id, name)| {
                let view = view.clone();
                let chosen = facets.tags.contains(id);
                let tag = id.clone();
                Button::new(SharedString::from(format!("tag-filter-{id}")))
                    .small()
                    .label(name.clone())
                    .selected(chosen)
                    .toggled(chosen)
                    .on_click(move |_, _, cx| {
                        view.update(cx, |app, cx| {
                            app.change_facets(cx, |facets| {
                                if !facets.tags.remove(&tag) {
                                    facets.tags.insert(tag.clone());
                                }
                            })
                        })
                    })
            });
            let has_tags = !data.tags.is_empty();
            let no_genres = data.genres.is_empty();
            let clear = view.clone();
            dialog
                .title(Label::new("More filters").id("filters-title"))
                .child(
                    v_flex()
                        .key_context(DIALOG_BUTTONS)
                        .gap_3()
                        .child(
                            h_flex()
                                .gap_3()
                                .child(year("From year", "from-year", &app.from_year))
                                .child(year("To year", "to-year", &app.to_year)),
                        )
                        .child(Label::new("Min rating").text_sm())
                        .child(h_flex().flex_wrap().gap_2().children(ratings))
                        .child(Label::new("Genres").text_sm())
                        .child(
                            div()
                                .id("genres")
                                .max_h(px(240.))
                                .overflow_y_scroll()
                                .child(h_flex().flex_wrap().gap_1().children(genres)),
                        )
                        .when(no_genres, |content| {
                            content.child(
                                Label::new("No genres in your collection yet.")
                                    .id("no-genres")
                                    .text_sm(),
                            )
                        })
                        .when(has_tags, |content| {
                            content.child(Label::new("Tags").text_sm()).child(
                                div()
                                    .id("filter-tags")
                                    .test_support()
                                    .max_h(px(240.))
                                    .overflow_y_scroll()
                                    .child(h_flex().flex_wrap().gap_1().children(tags)),
                            )
                        }),
                )
                .footer(
                    h_flex()
                        .key_context(DIALOG_BUTTONS)
                        .gap_2()
                        .justify_end()
                        .child(Button::new("clear-facets").label("Clear facets").on_click(
                            move |_, window, cx| {
                                clear.update(cx, |app, cx| app.clear_facets(window, cx))
                            },
                        ))
                        .child(
                            Button::new("filters-done")
                                .primary()
                                .label("Done")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
        });
    }

    /// A small labelled form: each field has an accessible name, and validation errors are announced as alerts.
    fn open_add_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_error = None;
        self.add_title
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.add_barcode
            .update(cx, |input, cx| input.set_value("", window, cx));
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let app = view.read(cx);
            let error = app.add_error.clone();
            let save = view.clone();
            let confirm = view.clone();
            dialog
                .title(Label::new("Add an item to the demo collection").id("add-dialog-title"))
                .child(
                    v_flex()
                        .gap_3()
                        .child(
                            Label::new(
                                "Items added here exist only for this session and are never saved.",
                            )
                            .text_sm(),
                        )
                        .child(
                            v_flex().gap_1().child(Label::new("Title").text_sm()).child(
                                Input::new(&app.add_title)
                                    .id("add-title")
                                    .aria_label("Title"),
                            ),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(Label::new("Barcode").text_sm())
                                .child(
                                    Input::new(&app.add_barcode)
                                        .id("add-barcode")
                                        .aria_label("Barcode"),
                                ),
                        )
                        .children(error.map(|message| {
                            div()
                                .id("add-error")
                                .role(Role::Alert)
                                .test_support()
                                .aria_label(message.clone())
                                .text_sm()
                                .text_color(cx.theme().danger)
                                .child(Label::new(message))
                        })),
                )
                .footer(
                    h_flex()
                        .key_context(DIALOG_BUTTONS)
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("add-cancel")
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("add-save")
                                .primary()
                                .label("Add to demo collection")
                                .on_click(move |_, window, cx| {
                                    if save.update(cx, |this, cx| this.add_item(window, cx)) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                // Enter anywhere in the dialog validates too, and keeps the dialog open on an error.
                .on_ok(move |_, window, cx| {
                    confirm.update(cx, |this, cx| this.add_item(window, cx))
                })
        });
        self.add_title
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// Validates the form and adds the item. Returns whether the dialog may close.
    fn add_item(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let title = self.add_title.read(cx).value().trim().to_string();
        let code = barcode::canonicalise(&self.add_barcode.read(cx).value());
        let kind = barcode::detect(&code);
        self.add_error = if title.is_empty() {
            Some("Enter a title.".into())
        } else if !matches!(
            kind,
            BarcodeType::Ean13 | BarcodeType::UpcA | BarcodeType::Isbn13 | BarcodeType::Isbn10
        ) {
            Some("Enter an EAN-13, UPC-A or ISBN barcode.".into())
        } else {
            None
        };
        if self.add_error.is_some() {
            cx.notify();
            window.refresh();
            return false;
        }
        self.session_added += 1;
        let id = format!("session-{:06}", self.session_added);
        let media_type = if matches!(kind, BarcodeType::Isbn13 | BarcodeType::Isbn10) {
            MediaType::Book
        } else {
            MediaType::Unknown
        };
        let mut item = MediaSummary::new(
            id.clone(),
            title,
            "Added in this session (demo)".into(),
            media_type,
        );
        item.barcode = code;
        item.format = "Demo entry".into();
        // Added now, so it is the newest, as an item added in MyMediaScanner is.
        item.date_added = jiff::Timestamp::now().as_millisecond();
        item.description =
            "Added through the demo form. It exists only for this session and is never saved."
                .into();
        item.reindex();
        // Clear a search or filter that would hide the new item, so it can be shown selected.
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.empty_year_boxes(window, cx);
        self.table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            data.show_everything();
            data.session_items.push(item);
            data.pending_select = Some(id);
            data.load(cx);
        });
        true
    }

    /// MyMediaScanner's question before a delete, naming the item. Returns false if there is nothing
    /// to delete: no selection, or the demo.
    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let table = self.table.read(cx);
        let data = table.delegate();
        let item = table
            .selected_row()
            .filter(|_| !data.source.is_demo())
            .and_then(|row| data.rows.get(row))
            .map(|&ix| &data.items[ix]);
        let Some(item) = item else {
            return false;
        };
        let (id, title) = (item.id.clone(), item.title.clone());
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (view, id) = (view.clone(), id.clone());
            dialog
                .title(Label::new("Delete item?").id("delete-title"))
                .child(
                    Label::new(format!(
                        "“{title}” will be removed from your collection. You can restore it from Trash."
                    ))
                    .id("delete-text")
                    .text_sm(),
                )
                .footer(
                    h_flex()
                        .key_context(DIALOG_BUTTONS)
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("delete-cancel")
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("delete-confirm")
                                .danger()
                                .label("Delete")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    view.update(cx, |app, cx| {
                                        app.change(Change::Delete(id.clone()), cx);
                                        // The Delete button goes away with the item.
                                        window.focus(&app.results_focus(cx), cx);
                                    });
                                }),
                        ),
                )
        });
        true
    }

    fn change(&mut self, change: Change, cx: &mut Context<Self>) {
        self.table
            .update(cx, |table, cx| table.delegate_mut().change(change, cx))
            .detach();
    }

    fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.read(cx).delegate().source.is_demo() {
            self.open_add_item(window, cx);
        } else {
            self.clear_write_failure(cx);
            // An edit still being read would open over this form.
            self.opening = None;
            self.open_form(None, None, window, cx);
        }
    }

    /// A first run: where the library will be kept, and how to begin. Nothing is made until asked.
    fn welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let data = self.table.read(cx).delegate();
        let folder = match &data.source {
            Source::Library(dir) => crate::logging::shorten_home(&dir.display().to_string()),
            Source::Demo { .. } => String::new(),
        };
        // Centred while it fits; taller than the window, it scrolls from its top.
        div().flex_1().min_h_0().child(
            div()
                .id("welcome")
                .size_full()
                .overflow_y_scrollbar()
                .child(
                    // Full width, so long lines wrap at large text sizes.
                    v_flex()
                        .min_h_full()
                        .p_5()
                        .justify_center()
                        .text_center()
                        .gap_3()
                        .child(
                            Label::new("Welcome to Rusty Media Scanner")
                                .id("welcome-title")
                                .text_xl(),
                        )
                        .child(Label::new("Your library will be kept in this folder:").text_sm())
                        .child(Label::new(folder).id("welcome-folder").text_sm())
                        .child(
                            Label::new("Nothing is created until you choose how to begin.")
                                .text_sm()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(
                            h_flex().justify_center().child(
                                Button::new("welcome-import")
                                    .primary()
                                    .label("Import from MyMediaScanner…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.choose_import(Kind::Import, window, cx)
                                    })),
                            ),
                        )
                        .child(
                            h_flex().justify_center().child(
                                Button::new("welcome-restore")
                                    .label("Restore a backup…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.choose_import(Kind::Restore, window, cx)
                                    })),
                            ),
                        )
                        .child(
                            h_flex().justify_center().child(
                                Button::new("start-empty")
                                    .label("Start an empty library")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.table.update(cx, |table, cx| {
                                            table.delegate_mut().start_empty(cx)
                                        });
                                        window.focus(&this.results_focus(cx), cx);
                                    })),
                            ),
                        ),
                ),
        )
    }

    /// Saving a backup, and the way to restore one. Restoring has its own dialog (`choose_import`).
    fn open_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.import.is_some() {
            return;
        }
        // An edit still being read would open over this.
        self.opening = None;
        self.backup = None;
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let state = &view.read(cx).backup;
            let busy = state.as_ref().is_some_and(Backup::busy);
            let status = match state {
                Some(Backup::Saving(cancel)) if cancel.load(Ordering::SeqCst) => {
                    Some("Stopping the backup…".to_string())
                }
                Some(Backup::Saving(_)) => Some("Saving and checking the backup…".to_string()),
                Some(Backup::Cancelled) => {
                    Some("The backup was cancelled. Nothing was saved.".to_string())
                }
                Some(Backup::Saved(path)) => Some(format!("Backup saved at {path}")),
                _ => None,
            };
            let failure = match state {
                Some(Backup::Failed(failure)) => Some(refusal("backup-error", failure, cx)),
                _ => None,
            };
            // While a backup is saved, whether it was asked to stop.
            let stopping = match state {
                Some(Backup::Saving(cancel)) => Some(cancel.load(Ordering::SeqCst)),
                _ => None,
            };
            let (create, restore, escape) = (view.clone(), view.clone(), view.clone());
            let cancel = view.clone();
            dialog
                .overlay_closable(false)
                .w(window.rem_size() * 30.)
                .title(Label::new("Backup & restore").id("backup-title"))
                .child(
                    v_flex()
                        .id("backup-body")
                        .key_context(DIALOG_BUTTONS)
                        .max_h(window.viewport_size().height * 0.6)
                        .overflow_y_scroll()
                        .gap_3()
                        .child(
                            Label::new(
                                "A backup is your whole library in one file. Restoring one replaces the library that is open, which is kept in the previous folder.",
                            )
                            .text_sm(),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    Button::new("backup-create")
                                        .primary()
                                        .label("Create backup…")
                                        .disabled(busy)
                                        .on_click(move |_, window, cx| {
                                            create.update(cx, |app, cx| {
                                                app.choose_backup(window, cx)
                                            })
                                        }),
                                )
                                .child(
                                    Button::new("backup-restore")
                                        .label("Restore from a backup file…")
                                        .disabled(busy)
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            restore.update(cx, |app, cx| {
                                                app.choose_import(Kind::Restore, window, cx)
                                            })
                                        }),
                                ),
                        )
                        .children(status.map(|status| {
                            div()
                                .id("backup-status")
                                .role(Role::Status)
                                .test_support()
                                .aria_label(status.clone())
                                .child(Label::new(status).text_sm())
                        }))
                        .children(failure),
                )
                .footer(
                    h_flex()
                        .key_context(DIALOG_BUTTONS)
                        .justify_end()
                        .child(match stopping {
                            Some(stopping) => Button::new("backup-cancel")
                                .label("Cancel")
                                .disabled(stopping)
                                .on_click(move |_, window, cx| {
                                    cancel.update(cx, |app, _| app.cancel_backup(window))
                                }),
                            None => Button::new("backup-done")
                                .label("Done")
                                .disabled(busy)
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        }),
                )
                .on_ok(|_, _, _| false)
                .on_cancel(move |_, window, cx| {
                    escape.update(cx, |app, _| {
                        app.cancel_backup(window);
                        !app.backup.as_ref().is_some_and(Backup::busy)
                    })
                })
        });
    }

    /// Whether the window can close now. A backup being saved is cancelled first, so that no
    /// unfinished file is left, the last scans of a batch are stored, an item of it that is being saved
    /// is saved, and so are the moves on a shelf. The window closes once all that is done.
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.leaving = self.must_wait(cx);
        let batch = self.scan.read(cx).batch.clone();
        batch.update(cx, |batch, _| batch.stop_saving());
        self.cancel_backup(window);
        !self.leaving
    }

    fn must_wait(&self, cx: &gpui_kit::App) -> bool {
        matches!(self.backup, Some(Backup::Saving(_)))
            || self.scan.read(cx).batch.read(cx).is_storing()
            || self.shelves.read(cx).is_saving()
    }

    /// Closes a window that waited to, unless something `failed`: that is still to be read.
    fn leave(&mut self, failed: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.leaving &= !failed;
        if self.leaving && !self.must_wait(cx) {
            window.remove_window();
        }
    }

    fn set_backup(&mut self, backup: Option<Backup>, window: &mut Window) {
        self.backup = backup;
        // The dialog is drawn with the window, not with this view.
        window.refresh();
    }

    /// Asks a backup being saved to stop. The dialog waits until it has, because the library is in use
    /// until then.
    fn cancel_backup(&self, window: &mut Window) {
        if let Some(Backup::Saving(cancel)) = &self.backup {
            cancel.store(true, Ordering::SeqCst);
            window.refresh();
        }
    }

    /// Asks where to save a backup, then saves it. Closing the panel changes nothing.
    fn choose_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_backup(Some(Backup::Choosing), window);
        let now = jiff::Timestamp::now().as_millisecond();
        let name = backup::suggested_name(now, &self.table.read(cx).delegate().zone);
        let chosen = choose_new_file(name, cx);
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update_in(cx, |app, window, cx| match chosen {
                Ok(Some(to)) => app.save_backup(to, window, cx),
                Ok(None) => app.set_backup(None, window),
                Err(message) => {
                    app.set_backup(Some(Backup::Failed(no_panel(message))), window);
                }
            });
        })
        .detach();
    }

    fn save_backup(&mut self, to: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let cancel = Arc::<AtomicBool>::default();
        self.set_backup(Some(Backup::Saving(cancel.clone())), window);
        let place = crate::logging::shorten_home(&to.display().to_string());
        let saving = self.table.update(cx, |table, cx| {
            table.delegate().back_up(to, cancel.into(), cx)
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            let _ = this.update_in(cx, |app, window, cx| {
                let state = match saved {
                    // A cancel that came too late: the file is there, so say so.
                    Ok(()) => Backup::Saved(place),
                    Err(scanner_storage::StorageError::Cancelled) => Backup::Cancelled,
                    Err(e) => Backup::Failed(backup::failure(&e)),
                };
                let failed = matches!(state, Backup::Failed(_));
                app.set_backup(Some(state), window);
                app.leave(failed, window, cx);
            });
        })
        .detach();
    }

    /// Asks for a backup of this kind, then reads it. The library stays open until the import or
    /// restore is confirmed, and closing the file panel changes nothing.
    fn choose_import(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if self.import.is_some() {
            return;
        }
        // An edit still being read would open over this, and outlive the library it is from.
        self.opening = None;
        self.import = Some(Import {
            kind,
            step: Step::Choosing,
            cancel: Arc::default(),
        });
        let chosen = choose_file(cx);
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update_in(cx, |app, window, cx| match chosen {
                Ok(Some(backup)) => app.read_import(backup, window, cx),
                Ok(None) => app.import = None,
                Err(message) => {
                    app.set_import_step(Step::Refused(no_panel(message)), window);
                    app.open_import_dialog(window, cx);
                }
            });
        })
        .detach();
    }

    fn set_import_step(&mut self, step: Step, window: &mut Window) {
        if let Some(import) = &mut self.import {
            import.step = step;
        }
        // The dialog is drawn with the window, not with this view.
        window.refresh();
    }

    fn read_import(&mut self, backup: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.table.read(cx).delegate().source.clone();
        let (Some(import), Source::Library(folder)) = (&mut self.import, source) else {
            return;
        };
        import.step = Step::Reading;
        let kind = import.kind;
        let cancel = import.cancel.clone();
        let stamp = jiff::Timestamp::now().as_millisecond();
        let stop = cancel.clone();
        let read = cx
            .background_executor()
            .spawn(async move { import::read(kind, &folder, &backup, stamp, &stop.into()) });
        self.open_import_dialog(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |app, window, cx| {
                // Cancelled: the reading stops by itself, unless it had just finished.
                let current = app.import.as_ref().map(|import| &import.cancel);
                if !current.is_some_and(|current| Arc::ptr_eq(current, &cancel)) {
                    if let Ok(staged) = read {
                        discard(Arc::new(staged), cx);
                    }
                    return;
                }
                let step = match read {
                    Ok(staged) => Step::Ready(Arc::new(staged)),
                    Err(e) => {
                        match kind {
                            Kind::Import => {
                                tracing::warn!(error = %e.for_log(), "a backup couldn't be imported")
                            }
                            Kind::Restore => {
                                tracing::warn!(error = %e.for_log(), "a backup couldn't be restored")
                            }
                        }
                        Step::Refused(import::failure(kind, &e))
                    }
                };
                app.set_import_step(step, window);
            });
        })
        .detach();
    }

    /// Stops the import, and removes what it had read. Returns false during the swap, which can't be
    /// stopped.
    fn cancel_import(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(import) = self.import.take() else {
            return true;
        };
        if matches!(import.step, Step::Swapping) {
            self.import = Some(import);
            return false;
        }
        import.cancel.store(true, Ordering::SeqCst);
        if let Step::Ready(staged) = import.step {
            discard(staged, cx);
        }
        true
    }

    fn confirm_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Import {
            kind,
            step: Step::Ready(staged),
            ..
        }) = &self.import
        else {
            return;
        };
        let (kind, staged) = (*kind, staged.clone());
        let data = self.table.read(cx).delegate();
        let kept = if data.first_run {
            ""
        } else {
            " The library it replaced is kept in the previous folder."
        };
        let items = staged.items.collection;
        let notice = format!("{}{kept}", kind.done(items));
        self.set_import_step(Step::Swapping, window);
        let swap = self.table.update(cx, |table, cx| {
            table
                .delegate_mut()
                .replace_library(staged.file.clone(), notice, cx)
        });
        cx.spawn_in(window, async move |this, cx| {
            let swapped = swap.await;
            let _ = this.update_in(cx, |app, window, cx| match swapped {
                Ok(()) => {
                    match staged.flutter {
                        Some((schema, pending)) => tracing::info!(
                            schema,
                            items,
                            pending,
                            "a MyMediaScanner backup was imported"
                        ),
                        None => {
                            tracing::info!(items, "a backup was restored");
                            // An import's workspace keeps its report; this one is empty now.
                            discard(staged, cx);
                        }
                    }
                    app.import = None;
                    app.search
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    app.empty_year_boxes(window, cx);
                    window.close_dialog(cx);
                    window.focus(&app.results_focus(cx), cx);
                }
                Err(message) => {
                    discard(staged, cx);
                    app.set_import_step(
                        Step::Refused(Failure {
                            title: kind.unfinished(),
                            message,
                            ..Default::default()
                        }),
                        window,
                    );
                }
            });
        })
        .detach();
    }

    /// The import or restore, from reading the backup to the swap: what it brings, what it replaces,
    /// and why it can't be done.
    fn open_import_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.import.as_ref().map(|import| import.kind) else {
            return;
        };
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let app = view.read(cx);
            let step = app.import.as_ref().map(|import| &import.step);
            let (cancel, escape, confirm) = (view.clone(), view.clone(), view.clone());
            let data = app.table.read(cx).delegate();
            let replaces = !data.first_run;
            let muted = cx.theme().muted_foreground;
            let body = v_flex().gap_3();
            let body = match step {
                Some(Step::Ready(staged)) => {
                    let what = if data.failure.is_some() {
                        "This replaces the library that couldn't be opened. It is kept in the previous folder, beside the new one.".into()
                    } else if replaces {
                        let now = import::count(data.library_items() as u64, "item", "items");
                        format!(
                            "This replaces the library that is open, with {now} in its collection. The old one is kept in the previous folder, beside the new one."
                        )
                    } else {
                        "This becomes your library.".into()
                    };
                    let source = match kind {
                        Kind::Import => " MyMediaScanner's own library isn't changed.",
                        Kind::Restore => "",
                    };
                    body.child(Label::new(import::items(&staged.items)).id("import-items"))
                        .child(
                            Label::new(format!("{what}{source}"))
                                .id("import-replaces")
                                .text_sm(),
                        )
                        .children(staged.notes.iter().enumerate().map(|(ix, note)| {
                            Label::new(note.clone())
                                .id(("import-note", ix))
                                .text_sm()
                                .text_color(muted)
                        }))
                }
                Some(Step::Refused(failure)) => {
                    body.child(refusal("import-error", failure, cx))
                }
                step => {
                    let doing = if matches!(step, Some(Step::Swapping)) {
                        kind.swapping()
                    } else {
                        "Reading and checking the backup…"
                    };
                    body.child(
                        div()
                            .id("import-status")
                            .role(Role::Status)
                            .test_support()
                            .aria_label(doing)
                            .child(Label::new(doing).text_sm()),
                    )
                }
            };
            let ready = matches!(step, Some(Step::Ready(_)));
            let refused = matches!(step, Some(Step::Refused(_)));
            let swapping = matches!(step, Some(Step::Swapping));
            dialog
                // A click beside it would throw away what was read.
                .overlay_closable(false)
                .w(window.rem_size() * 30.)
                .title(Label::new(kind.title()).id("import-title"))
                .child(
                    div()
                        .id("import-body")
                        .max_h(window.viewport_size().height * 0.45)
                        .overflow_y_scroll()
                        .child(body),
                )
                .footer(
                    h_flex()
                        .key_context(DIALOG_BUTTONS)
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("import-cancel")
                                .label(if refused { "Close" } else { "Cancel" })
                                .disabled(swapping)
                                .on_click(move |_, window, cx| {
                                    if cancel.update(cx, |app, cx| app.cancel_import(cx)) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        )
                        .when(ready, |buttons| {
                            buttons.child(
                                Button::new("import-confirm")
                                    .primary()
                                    .label(if replaces { "Replace library" } else { kind.verb() })
                                    .on_click(move |_, window, cx| {
                                        confirm.update(cx, |app, cx| app.confirm_import(window, cx))
                                    }),
                            )
                        }),
                )
                // Only the button imports: Enter anywhere else would replace a library by accident.
                .on_ok(|_, _, _| false)
                .on_cancel(move |_, _, cx| escape.update(cx, |app, cx| app.cancel_import(cx)))
        });
    }

    /// The selected item's ID, in a library.
    fn selected_id(&self, cx: &gpui_kit::App) -> Option<String> {
        let table = self.table.read(cx);
        let data = table.delegate();
        if data.source.is_demo() {
            return None;
        }
        let row = table.selected_row()?;
        Some(data.items[*data.rows.get(row)?].id.clone())
    }

    /// Reads the details of the selected item when it changes, or when the library was read again.
    fn follow_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let version = self.table.read(cx).delegate().details_version();
        let wanted = self.selected_id(cx).map(|id| (id, version));
        if wanted == self.details_for {
            return;
        }
        // Details of another item stay until these arrive, but the panel never shows them.
        self.details_for = wanted.clone();
        let Some((id, _)) = wanted else {
            // The stars went with the item: the results take the keys.
            if self.panel_focus.contains_focused(window, cx) {
                window.focus(&self.results_focus(cx), cx);
            }
            self.details_task = None;
            return;
        };
        let read = self
            .table
            .update(cx, |table, cx| table.delegate().details(id.clone(), cx));
        self.details_task = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |app, cx| {
                if app.details_for.as_ref().map(|(wanted, _)| wanted) != Some(&id) {
                    return;
                }
                app.details = match read {
                    Ok(Some(details)) => Some((id, Ok(details))),
                    // Gone since it was read: the reload that follows clears the selection.
                    Ok(None) => None,
                    Err(message) => Some((id, Err(message))),
                };
                cx.notify();
            });
        }));
    }

    /// What MyMediaScanner's collection panel shows below the title: the rating, the critic score,
    /// the review, the description, the details and the sources.
    fn library_details(&self, details: &ItemDetails, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let heading = |text: &'static str| Label::new(text).text_xs().text_color(muted);
        let row = |(label, value): (&'static str, String)| {
            h_flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .flex_none()
                        .w(gpui_kit::rems(6.))
                        .child(Label::new(label).text_sm().text_color(muted)),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(value)
                            .id(SharedString::from(format!("detail-{label}")))
                            .text_sm(),
                    ),
                )
        };
        let now = jiff::Timestamp::now().as_millisecond();
        let zone = &self.table.read(cx).delegate().zone;
        let mut sections = organised::sections(&details.organised, now, zone);
        sections.push(("DETAILS", details.rows.clone()));
        v_flex()
            .gap_4()
            .child(self.rating(details.rating, cx))
            .children(details.critic.clone().map(|critic| {
                Label::new(critic)
                    .id("detail-critic")
                    .text_sm()
                    .text_color(muted)
            }))
            .children(details.review.clone().map(|review| {
                v_flex()
                    .gap_1()
                    .child(heading("YOUR REVIEW"))
                    .child(Label::new(review).id("detail-review").text_sm())
            }))
            .children(details.description.clone().map(|description| {
                v_flex()
                    .gap_1()
                    .child(heading("DESCRIPTION"))
                    .child(Label::new(description).id("detail-description").text_sm())
            }))
            .children(sections.into_iter().map(|(text, rows)| {
                v_flex()
                    .gap_2()
                    .child(heading(text))
                    .children(rows.into_iter().map(row))
            }))
            .when(!details.sources.is_empty(), |panel| {
                panel.child(
                    v_flex().gap_1().child(heading("SOURCES")).child(
                        Label::new(details.sources.join(", "))
                            .id("detail-sources")
                            .text_sm(),
                    ),
                )
            })
    }

    /// Saves a rating, unless it is the one the item has.
    fn rate(&mut self, rating: Option<f64>, cx: &mut Context<Self>) {
        let Some((id, Ok(details))) = &self.details else {
            return;
        };
        if details.rating == rating {
            return;
        }
        let id = id.clone();
        self.change(Change::Rate { id, rating }, cx);
    }

    /// MyMediaScanner's star rating: star n is filled from a rating of n, and gives n. Unlike there,
    /// the rating can be removed.
    fn rating(&self, rating: Option<f64>, cx: &mut Context<Self>) -> impl IntoElement {
        let stars = (0..5usize).map(|ix| {
            let stars = ix + 1;
            let filled = rating.is_some_and(|rating| rating >= stars as f64);
            Button::new(("rate", ix))
                .ghost()
                .small()
                .icon(Icon::new(if filled {
                    assets::IconName::StarFill
                } else {
                    assets::IconName::Star
                }))
                .when(filled, |star| star.text_color(cx.theme().yellow))
                .accessibility_label(if stars == 1 {
                    "Rate 1 star".to_string()
                } else {
                    format!("Rate {stars} stars")
                })
                .selected(filled)
                .toggled(filled)
                .on_click(cx.listener(move |app, _, _, cx| app.rate(Some(stars as f64), cx)))
        });
        h_flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(stars)
            .children(rating.map(|rating| {
                Label::new(catalogue::one_decimal(rating))
                    .id("detail-rating")
                    .text_sm()
            }))
            .when(rating.is_some(), |row| {
                row.child(
                    Button::new("clear-rating")
                        .ghost()
                        .small()
                        .label("Clear")
                        .accessibility_label("Clear your rating")
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.rate(None, cx);
                            // The button goes once the rating has.
                            window.focus(&app.results_focus(cx), cx);
                        })),
                )
            })
    }

    /// Reads the selected item afresh, then opens the form on it.
    fn edit_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.table.read(cx);
        let data = table.delegate();
        let Some(id) = table
            .selected_row()
            .and_then(|row| data.rows.get(row))
            .map(|&ix| data.items[ix].id.clone())
        else {
            return;
        };
        let read = self.table.update(cx, |table, cx| {
            table.delegate_mut().metadata(id.clone(), cx)
        });
        // Kept, not detached: a second click replaces the first, so only one form opens.
        self.opening = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(before) = read.await {
                let _ = this.update_in(cx, |app, window, cx| {
                    app.open_form(Some((id, before)), None, window, cx)
                });
            }
        }));
    }

    /// MyMediaScanner's form for adding an item by hand or editing one.
    fn open_form(
        &mut self,
        editing: Option<(String, ItemMetadata)>,
        scanned: Option<Scanned>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Whichever form it is, a scanner is likely to be in hand.
        let scanning = self.is_scanning(cx);
        let is_edit = editing.is_some();
        let title = match &scanned {
            _ if is_edit => "Edit item",
            Some(scanned) if scanned.found.is_some() => "Check what was found",
            _ => "Add item by hand",
        };
        let save_label = match &scanned {
            _ if is_edit => "Save changes",
            Some(scanned) if scanned.wishlist => "Save to wishlist",
            _ => "Save to collection",
        };
        let form = cx.new(|cx| ItemForm::new(editing, scanned, window, cx));
        self.form = Some(form.clone());
        let view = cx.entity();
        let shown = form.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            let form = shown.read(cx);
            let (saving, error) = (form.saving, form.error.clone());
            let duplicate = form.duplicate.as_ref().map(duplicate_question);
            let save_label = match duplicate {
                _ if saving => "Saving…",
                Some(_) => "Save anyway",
                None => save_label,
            };
            let (save, confirm) = (view.clone(), view.clone());
            let (cancel, escape, composing) = (shown.clone(), shown.clone(), shown.clone());
            dialog
                // A click beside the form would lose what you typed.
                .overlay_closable(false)
                .w(window.rem_size() * 32.)
                .title(Label::new(title).id("form-dialog-title"))
                .child(shown.clone())
                .footer(
                    v_flex()
                        .gap_2()
                        // Beside the buttons, so that it is never scrolled out of view.
                        .children(error.map(|message| {
                            div()
                                .id("form-error")
                                .role(Role::Alert)
                                .test_support()
                                .aria_label(message.clone())
                                .child(Label::new(message).text_sm().text_color(cx.theme().danger))
                        }))
                        .children(duplicate)
                        .child(
                            h_flex()
                                .key_context(DIALOG_BUTTONS)
                                .gap_2()
                                .justify_end()
                                .child(Button::new("form-cancel").label("Cancel").on_click(
                                    move |_, window, cx| {
                                        if !cancel.read(cx).saving {
                                            window.close_dialog(cx);
                                        }
                                    },
                                ))
                                .child(
                                    Button::new("form-save")
                                        .primary()
                                        .label(save_label)
                                        .on_click(move |_, window, cx| {
                                            save.update(cx, |app, cx| app.save_form(window, cx));
                                        }),
                                ),
                        ),
                )
                // Enter in a one-line box saves too. The form closes itself once it is saved. On the
                // Scan screen only the button does: the next scan would type into the form and press
                // Enter.
                .on_ok(move |_, window, cx| {
                    if !scanning && !composing.update(cx, |form, cx| form.is_composing(cx)) {
                        confirm.update(cx, |app, cx| app.save_form(window, cx));
                    }
                    false
                })
                // While it is saving the form stays, so there is somewhere to say if that fails.
                .on_cancel(move |_, _, cx| !escape.read(cx).saving)
        });
        form.update(cx, |form, cx| form.focus(window, cx));
    }

    /// Saves the form, and closes it only once that has worked, so a failure loses nothing you typed.
    /// What is saved from a scan is asked about first if its title is there already, and saving the
    /// same again is the answer. Enter can't give it, because it saves nothing on the Scan screen.
    fn save_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.clone() else {
            return;
        };
        let filled = form.update(cx, |form, cx| {
            if form.saving {
                return None;
            }
            cx.notify();
            match form.filled(cx) {
                Err(message) => {
                    form.error = Some(message.into());
                    None
                }
                Ok(after) => {
                    form.error = None;
                    Some(after)
                }
            }
        });
        // The footer is drawn with the dialog, not with the form.
        window.refresh();
        let Some(after) = filled else {
            return;
        };
        let (id, before, scanned) = {
            let form = form.read(cx);
            (form.id.clone(), form.before.clone(), form.scanned.clone())
        };
        let Some(id) = id else {
            let of = (after.title.clone(), after.year);
            let now = cx.background_executor().now();
            let is_same_press = form.read(cx).duplicate.as_ref().is_some_and(|asked| {
                asked.of == of && now.duration_since(asked.asked_at) < SAME_PRESS
            });
            if is_same_press {
                return;
            }
            let asked = form.update(cx, |form, _| form.duplicate.take());
            let is_answered = asked.is_some_and(|asked| asked.of == of);
            let ask = scanned.as_ref().is_some_and(|scan| !scan.anyway) && !is_answered;
            let change = Change::Add {
                item: after.into(),
                scanned,
            };
            return if ask {
                self.save_unless_there(of, change, form, window, cx)
            } else {
                self.save_change(change, form, window, cx)
            };
        };
        if after == before {
            // Nothing to save. MyMediaScanner would mark the item as changed, and sync it.
            return self.close_form(window, cx);
        }
        let change = Change::Edit {
            id,
            before: before.into(),
            after: after.into(),
        };
        self.save_change(change, form, window, cx);
    }

    /// Looks for the title and year that are about to be saved, and asks if they are there already.
    fn save_unless_there(
        &mut self,
        of: (String, Option<i64>),
        change: Change,
        form: Entity<ItemForm>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        form.update(cx, |form, _| form.saving = true);
        let search = self
            .table
            .read(cx)
            .delegate()
            .with_title(of.0.clone(), of.1, cx);
        cx.spawn_in(window, async move |this, cx| {
            let found = search.await;
            let _ = this.update_in(cx, |app, window, cx| {
                let problem = match found {
                    Ok(items) if items.is_empty() => {
                        return app.save_change(change, form, window, cx);
                    }
                    Ok(items) => Ok(Duplicate {
                        of,
                        items,
                        asked_at: cx.background_executor().now(),
                        focus: cx.focus_handle(),
                    }),
                    Err(message) => Err(message),
                };
                form.update(cx, |form, cx| {
                    form.saving = false;
                    match problem {
                        Ok(duplicate) => {
                            window.focus(&duplicate.focus, cx);
                            form.duplicate = Some(duplicate);
                        }
                        Err(message) => form.error = Some(message.into()),
                    }
                    cx.notify();
                });
                window.refresh();
            });
        })
        .detach();
    }

    fn save_change(
        &mut self,
        change: Change,
        form: Entity<ItemForm>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        form.update(cx, |form, _| form.saving = true);
        let listed = change.adds_to_collection();
        let saving = self
            .table
            .update(cx, |table, cx| table.delegate_mut().change(change, cx));
        cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            let _ = this.update_in(cx, |app, window, cx| {
                if saved && listed {
                    app.search
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    app.empty_year_boxes(window, cx);
                }
                if saved {
                    app.close_form(window, cx);
                } else {
                    let message = app.table.read(cx).delegate().write_failure.clone();
                    form.update(cx, |form, cx| {
                        form.saving = false;
                        form.error = message.map(Into::into);
                        cx.notify();
                    });
                    window.refresh();
                }
            });
        })
        .detach();
    }

    /// Closes the form and moves to the results, where the item is.
    fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.close_dialog(cx);
        window.focus(&self.results_focus(cx), cx);
    }

    fn clear_write_failure(&mut self, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            table.delegate_mut().write_failure = None;
            cx.notify();
        });
    }

    /// The tags of the selected item, and all the others to choose from.
    fn open_tags(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Tags>> {
        let id = self.selected_id(cx)?;
        let tags = cx.new(|cx| Tags::new(self.table.clone(), id, window, cx));
        let shown = tags.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let enter = shown.clone();
            dialog
                .title(Label::new("Tags").id("tags-title"))
                .child(shown.clone())
                .footer(
                    h_flex().key_context(DIALOG_BUTTONS).justify_end().child(
                        Button::new("tags-done")
                            .primary()
                            .label("Done")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
                // Enter belongs to the fields, and never closes the dialog.
                .on_ok(move |_, window, cx| {
                    enter.update(cx, |tags, cx| tags.enter(window, cx));
                    false
                })
        });
        tags.update(cx, |tags, cx| tags.focus(window, cx));
        Some(tags)
    }

    /// The shelves of the selected item, and all the others to choose from.
    fn open_shelves_of(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ItemShelves>> {
        let id = self.selected_id(cx)?;
        let shelves = cx.new(|cx| ItemShelves::new(self.table.clone(), id, window, cx));
        let shown = shelves.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let enter = shown.clone();
            dialog
                .title(Label::new("Shelves").id("shelves-title"))
                .child(shown.clone())
                .footer(
                    h_flex().key_context(DIALOG_BUTTONS).justify_end().child(
                        Button::new("shelves-done")
                            .primary()
                            .label("Done")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
                // Enter belongs to the field, and never closes the dialog.
                .on_ok(move |_, window, cx| {
                    enter.update(cx, |shelves, cx| shelves.enter(window, cx));
                    false
                })
        });
        shelves.update(cx, |shelves, cx| shelves.focus(window, cx));
        Some(shelves)
    }

    /// The deleted items, each with a way back. Deleting for good comes with P4.4.
    fn open_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_write_failure(cx);
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let app = view.read(cx);
            let data = app.table.read(cx).delegate();
            let count = data.trash.len();
            let rows = view.clone();
            dialog
                .title(Label::new("Trash").id("trash-dialog-title"))
                .child(
                    v_flex()
                        .id("trash")
                        .key_context(DIALOG_BUTTONS)
                        .gap_3()
                        .children(data.write_failure.clone().map(|message| {
                            div()
                                .id("trash-error")
                                .role(Role::Alert)
                                .test_support()
                                .aria_label(message.clone())
                                .child(Label::new(message).text_sm().text_color(cx.theme().danger))
                        }))
                        .when(count == 0, |trash| {
                            trash.child(
                                Label::new(
                                    "Nothing in trash. Deleted items appear here so you can restore them.",
                                )
                                .id("trash-empty")
                                .text_sm(),
                            )
                        })
                        .when(count > 0, |trash| {
                            trash.child(
                                uniform_list("trash-rows", count, move |range, _, cx| {
                                    range.map(|ix| Self::trash_row(&rows, ix, cx)).collect()
                                })
                                .h(TRASH_ROW * count.min(6) as f32),
                            )
                        }),
                )
                .footer(
                    h_flex().justify_end().child(
                        Button::new("trash-done")
                            .primary()
                            .label("Done")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }

    fn trash_row(view: &Entity<Self>, ix: usize, cx: &gpui_kit::App) -> impl IntoElement + use<> {
        let data = view.read(cx).table.read(cx).delegate();
        let item = &data.trash[ix];
        let (view, id) = (view.clone(), item.id.clone());
        h_flex()
            .w_full()
            .h(TRASH_ROW)
            .gap_3()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        Label::new(item.title.clone())
                            .id(("trash-title", ix))
                            .text_sm()
                            .truncate(),
                    )
                    .child(
                        Label::new(trashed_label(item, &data.zone))
                            .id(("trash-when", ix))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate(),
                    ),
            )
            .child(
                Button::new(("trash-restore", ix))
                    .small()
                    .label("Restore")
                    .accessibility_label(format!("Restore {}", item.title))
                    .on_click(move |_, _, cx| {
                        view.update(cx, |app, cx| app.change(Change::Restore(id.clone()), cx))
                    }),
            )
    }

    fn show_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let data = self.table.read(cx).delegate();
        let about = if data.source.is_demo() {
            "This window uses synthetic demo data only. No user data is opened or changed."
        } else if !data.can_add() {
            "No library is open. The window says how to begin, or what went wrong."
        } else {
            "This window shows your library. You can add, edit, rate and delete items, and restore deleted ones from Trash. Scan, Shelves, Locations, Import and Backup are in the sidebar."
        };
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title(Label::new("Welcome to the desktop preview").id("help-title"))
                .child(
                    v_flex()
                        .gap_2()
                        .child(Label::new(about).id("help-about").text_sm())
                        .child(Label::new("⌘F / Ctrl+F: search the collection").text_sm())
                        .child(Label::new("F1: show this help").text_sm())
                        .child(
                            Label::new(
                                "⌥↑ and ⌥↓ / Alt+Up and Alt+Down: move an item on its shelf",
                            )
                            .id("help-move")
                            .text_sm(),
                        )
                        .child(Label::new("⌘Q / Ctrl+Q: quit").id("help-quit").text_sm())
                        .child(Label::new("Esc: close this dialog").text_sm()),
                )
        });
    }
}

impl Focusable for CatalogueApp {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The system's file panel, for one file: `None` if it was closed.
fn choose_file(cx: &mut Context<CatalogueApp>) -> Task<Result<Option<PathBuf>, String>> {
    // The real-window checks can't work the system's panel, so they name the file instead.
    #[cfg(feature = "driver")]
    if let Some(file) = std::env::var_os("RUSTY_MEDIA_OPEN_FILE") {
        return Task::ready(Ok(Some(file.into())));
    }
    let panel = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    cx.spawn(async move |_, _| match panel.await {
        Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
        Ok(Err(e)) => Err(e.to_string()),
        // The window that asked has gone.
        Err(_) => Ok(None),
    })
}

/// The system's panel for a new file, starting in the home folder: `None` if it was closed.
fn choose_new_file(
    name: String,
    cx: &mut Context<CatalogueApp>,
) -> Task<Result<Option<PathBuf>, String>> {
    #[cfg(feature = "driver")]
    if let Some(file) = std::env::var_os("RUSTY_MEDIA_SAVE_FILE") {
        return Task::ready(Ok(Some(file.into())));
    }
    let folder = std::env::home_dir().unwrap_or_else(|| "/".into());
    let panel = cx.prompt_for_new_path(&folder, Some(&name));
    cx.spawn(async move |_, _| match panel.await {
        Ok(chosen) => chosen.map_err(|e| e.to_string()),
        // The window that asked has gone.
        Err(_) => Ok(None),
    })
}

fn no_panel(message: String) -> Failure {
    Failure {
        title: "The file panel couldn't be opened",
        message,
        ..Default::default()
    }
}

/// Why something in a dialog couldn't be done.
fn refusal(id: &'static str, failure: &Failure, cx: &gpui_kit::App) -> impl IntoElement + use<> {
    v_flex()
        .id(id)
        .role(Role::Alert)
        .test_support()
        .aria_label(failure.spoken())
        .gap_2()
        .child(Label::new(failure.title).text_color(cx.theme().danger))
        .child(Label::new(failure.message.clone()).text_sm())
}

/// Removes what an import had read, off the window's thread.
fn discard(staged: Arc<import::Staged>, cx: &mut Context<CatalogueApp>) {
    cx.background_executor()
        .spawn(async move { staged.discard() })
        .detach();
}

/// A library that couldn't be opened or made, in place of the list: a heading and what to do. It
/// scrolls from its top when the text is larger than the window.
fn refused(failure: Failure, cx: &mut Context<CatalogueApp>) -> impl IntoElement {
    div().flex_1().min_h_0().child(
        div()
            .id("library-refused")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .min_h_full()
                    .p_5()
                    .justify_center()
                    .gap_4()
                    .child(
                        v_flex()
                            .id("library-error")
                            .role(Role::Alert)
                            .test_support()
                            .aria_label(failure.spoken())
                            .w_full()
                            .max_w(gpui_kit::rems(36.))
                            .mx_auto()
                            .gap_2()
                            .child(
                                Label::new(failure.title)
                                    .id("library-error-title")
                                    .text_lg()
                                    .text_color(cx.theme().danger),
                            )
                            .child(Label::new(failure.message)),
                    )
                    .when(failure.restore, |refused| {
                        refused.child(
                            h_flex()
                                .w_full()
                                .max_w(gpui_kit::rems(36.))
                                .mx_auto()
                                .child(
                                    Button::new("refused-restore")
                                        .primary()
                                        .label("Restore a backup…")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.choose_import(Kind::Restore, window, cx)
                                        })),
                                ),
                        )
                    }),
            ),
    )
}

impl Render for CatalogueApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.want_covers(window, cx);
        // A small window at a large text size needs the room for the list.
        let roomy = window.viewport_size().height > window.rem_size() * 25.;
        // A panel left wide leaves room for the list when the window is small.
        let room = window.viewport_size().width - SIDEBAR_WIDTH - LIST_AT_LEAST;
        let widest_detail = room.clamp(px(240.), px(600.));
        let data = self.table.read(cx).delegate();
        let can_add = data.can_add();
        let facet_summary = data.query.facets.summary();
        let write_failure = data.write_failure.clone();
        let first_run = data.first_run;
        let screen = self.screen(cx);
        let is_collection = screen == Screen::Collection;
        let failure = data.failure.clone();
        let notice = data.notice.clone();
        let status = if data.failure.is_some() {
            "Library unavailable".to_string()
        } else if first_run {
            "No library yet".to_string()
        } else {
            import::count(data.rows.len() as u64, "item", "items")
        };
        let timing = if data.busy {
            "Updating…".into()
        } else {
            format!("Query: {} ms", data.elapsed_ms)
        };
        h_flex()
            .size_full()
            .key_context("CatalogueApp")
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &FocusSearch, window, cx| this.focus_search(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowHelp, window, cx| this.show_help(window, cx)))
            .on_action(
                cx.listener(|this, _: &MoveToResults, window, cx| this.move_to_results(window, cx)),
            )
            .on_action(cx.listener(|this, _: &DeleteItem, window, cx| {
                if !this.confirm_delete(window, cx) {
                    cx.propagate();
                }
            }))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        h_flex()
                            .p_5()
                            .gap_4()
                            .flex_wrap()
                            .justify_between()
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        Label::new(match screen {
                                            Screen::Scan => "Scan",
                                            Screen::Shelves => "Shelves",
                                            Screen::Locations => "Locations",
                                            Screen::Collection => "Your collection",
                                        })
                                        .id("main-title")
                                        .text_2xl(),
                                    )
                                    .when(roomy && is_collection, |heading| {
                                        heading.child(
                                            div()
                                                .text_sm()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(Label::new(
                                                    "A place for every album, film, book and game.",
                                                )),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .when(can_add, |actions| {
                                        actions.child(
                                            Button::new("add-item")
                                                .label("Add item")
                                                .small()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_add(window, cx)
                                                })),
                                        )
                                    })
                                    .child(Button::new("help").label("Help").small().on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.show_help(window, cx)
                                        }),
                                    ))
                                    .child(self.theme_menu(cx)),
                            ),
                    )
                    .when(is_collection, |main| {
                        main.child(
                            h_flex()
                                .px_5()
                                .pb_4()
                                .gap_2()
                                .child(
                                    div().flex_1().child(
                                        Input::new(&self.search)
                                            .id("search")
                                            .aria_label("Search collection"),
                                    ),
                                )
                                .child(Button::new("clear-search").label("Clear search").on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.search.update(cx, |input, cx| {
                                            input.set_value("", window, cx)
                                        });
                                        this.table.update(cx, |table, cx| {
                                            table.delegate_mut().query.text.clear();
                                            table.delegate_mut().request(cx);
                                        });
                                    }),
                                ))
                                .child(Button::new("more-filters").label("More filters").on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.open_filters(window, cx)
                                    }),
                                )),
                        )
                        // The active filters and the sort have their own line: beside the search box they
                        // squeezed it in a small window at large text sizes.
                        .child(
                            h_flex()
                                .px_5()
                                .pb_4()
                                .gap_2()
                                .child(div().flex_1().min_w_0().when(
                                    !facet_summary.is_empty(),
                                    |line| {
                                        // One line at most: wrapped, it took the results' last rows in a
                                        // small window at large text sizes.
                                        line.truncate().child(
                                            Label::new(format!("Filters: {facet_summary}"))
                                                .id("facet-summary")
                                                .text_sm()
                                                .truncate(),
                                        )
                                    },
                                ))
                                .child(self.sort_control(cx))
                                .child(self.view_toggle(cx)),
                        )
                    })
                    .children(write_failure.map(|message| {
                        h_flex()
                            .px_5()
                            .pb_4()
                            .gap_2()
                            .child(
                                div()
                                    .id("write-error")
                                    .role(Role::Alert)
                                    .test_support()
                                    .aria_label(message.clone())
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        Label::new(message).text_sm().text_color(cx.theme().danger),
                                    ),
                            )
                            .child(
                                Button::new("dismiss-error")
                                    .small()
                                    .label("Dismiss")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_write_failure(cx);
                                        // The button goes away with the message.
                                        window.focus(&this.results_focus(cx), cx);
                                    })),
                            )
                    }))
                    .children(notice.map(|message| {
                        h_flex()
                            .px_5()
                            .pb_4()
                            .gap_2()
                            .child(
                                div()
                                    .id("library-notice")
                                    .role(Role::Status)
                                    .test_support()
                                    .aria_label(message.clone())
                                    .flex_1()
                                    .min_w_0()
                                    .child(Label::new(message).text_sm()),
                            )
                            .child(
                                Button::new("dismiss-notice")
                                    .small()
                                    .label("Dismiss")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.table.update(cx, |table, cx| {
                                            table.delegate_mut().notice = None;
                                            cx.notify();
                                        });
                                        window.focus(&this.results_focus(cx), cx);
                                    })),
                            )
                    }))
                    .when(first_run, |main| main.child(self.welcome(cx)))
                    .when_some(failure.clone(), |main, failure| {
                        main.child(refused(failure, cx))
                    })
                    .when(screen == Screen::Scan, |main| {
                        main.child(div().flex_1().min_h_0().child(self.scan.clone()))
                    })
                    .when(screen == Screen::Shelves, |main| {
                        main.child(div().flex_1().min_h_0().child(self.shelves.clone()))
                    })
                    .when(screen == Screen::Locations, |main| {
                        main.child(div().flex_1().min_h_0().child(self.locations.clone()))
                    })
                    .when(is_collection && !first_run && failure.is_none(), |main| {
                        main.child(
                            div().flex_1().min_h_0().child(
                                h_resizable("collection-split")
                                    .on_resize(cx.listener(
                                        |app, state: &Entity<ResizableState>, _, cx| {
                                            let width = state.read(cx).sizes()[1];
                                            app.detail_width = width;
                                            app.remembered.update(cx, |remembered, cx| {
                                                remembered.keep_detail_width(width, cx)
                                            });
                                        },
                                    ))
                                    .child(
                                        resizable_panel()
                                            .size_range(LIST_AT_LEAST..px(3000.))
                                            .child(div().size_full().map(|results| {
                                                if self.show_grid {
                                                    return results.child(self.grid.clone());
                                                }
                                                results.px_5().child(
                                                    DataTable::new(&self.table)
                                                        .stripe(true)
                                                        // Kit's rows are a fixed 32 px; scale them with the text so descenders are not clipped.
                                                        .with_size(Size::Size(
                                                            px(32.) * self.text_scale,
                                                        )),
                                                )
                                            })),
                                    )
                                    .child(
                                        resizable_panel()
                                            .size(self.detail_width)
                                            .size_range(px(240.)..widest_detail)
                                            // It stays as wide as it was left when the window
                                            // changes.
                                            .fixed()
                                            .child(self.detail(cx)),
                                    ),
                            ),
                        )
                    })
                    .child(
                        h_flex()
                            .p_4()
                            .justify_between()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .id("collection-status")
                                    .role(Role::Status)
                                    .test_support()
                                    .aria_label(status.clone())
                                    .child(Label::new(status)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(Label::new(timing)),
                            ),
                    ),
            )
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::CatalogueApp;
    use crate::collection_table::{Change, Source};
    use crate::covers;
    use crate::remembered::{Brightness, Remembered};
    use crate::tags::Open;
    use gpui_kit::component::ActiveTheme as _;
    use gpui_kit::component::table::{ColumnSort, TableDelegate};
    use gpui_kit::{
        AppContext, Entity, ScrollDelta, SharedString, TestAppContext, WindowHandle, base, point,
        px, size, test::TestWindowExt,
    };
    use scanner_domain::lookup::Trouble;
    use scanner_integrations::service::Reply;

    fn mount(cx: &mut TestAppContext) -> WindowHandle<base::Root> {
        mount_view(cx).0
    }

    fn mount_view(cx: &mut TestAppContext) -> (WindowHandle<base::Root>, Entity<CatalogueApp>) {
        mount_source(cx, Source::Demo { count: 8 })
    }

    fn mount_source(
        cx: &mut TestAppContext,
        source: Source,
    ) -> (WindowHandle<base::Root>, Entity<CatalogueApp>) {
        crate::logging::tests::install();
        cx.update(|cx| {
            gpui_kit::init(cx);
            super::bind_keys(cx);
        });
        let mut content = None;
        let remembered = Remembered::load(&source);
        let dark = remembered.settings.theme_brightness == "dark";
        let handle = cx.open_window(size(px(1200.), px(800.)), |window, cx| {
            let view = cx.new(|cx| CatalogueApp::new(source, remembered, window, cx));
            assert_eq!(cx.theme().is_dark(), dark, "right from the first frame");
            content = Some(view.clone());
            base::Root::new(view, window, cx)
        });
        (handle, content.unwrap())
    }

    #[gpui_kit::test]
    fn searching_unicode_updates_results_and_retains_input_across_theme_change(
        cx: &mut TestAppContext,
    ) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("8 items"));
            window.click("search", cx);
            window.input("BJÖRK", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
        })
        .unwrap();
        choose_theme(cx, handle, 2);
        turn(cx, handle, |window, cx| {
            assert!(cx.theme().is_dark());
            assert_eq!(window.find("search").value(), Some("BJÖRK"));
        });
    }

    /// Chooses from the theme's menu: 0 is System, 1 is Light and 2 is Dark.
    fn choose_theme(cx: &mut TestAppContext, handle: WindowHandle<base::Root>, choice: usize) {
        turn(cx, handle, |window, cx| window.click("toggle-theme", cx));
        turn(cx, handle, |window, cx| window.click(choice, cx));
    }

    #[gpui_kit::test]
    fn category_filter_and_clear_search_have_real_empty_and_recovery_states(
        cx: &mut TestAppContext,
    ) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("filter-Music", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("2 items"));
            window.click("search", cx);
            window.input("no such title", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("0 items"));
            window.click("clear-search", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("2 items"));
            assert_eq!(window.find("search").value(), Some(""));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn detail_and_selection_follow_identity_after_sort_and_clear_when_hidden(
        cx: &mut TestAppContext,
    ) {
        let (handle, view) = mount_view(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            view.read(cx).table.clone().update(cx, |table, cx| {
                let row = table
                    .delegate()
                    .rows
                    .iter()
                    .position(|&ix| table.delegate().items[ix].id == "demo-000000")
                    .unwrap();
                table.set_selected_row(row, cx);
            });
            window.render_frame(cx);
            assert_eq!(window.find("detail-title").value(), Some("Kind of Blue"));
            view.read(cx).table.clone().update(cx, |table, cx| {
                table
                    .delegate_mut()
                    .perform_sort(0, ColumnSort::Descending, window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            let table = view.read(cx).table.read(cx);
            let data = table.delegate();
            assert!(data.query.descending);
            assert_eq!(
                data.items[data.rows[table.selected_row().unwrap()]].id,
                "demo-000000"
            );
            window.render_frame(cx);
            assert_eq!(window.find("detail-title").value(), Some("Kind of Blue"));
            window.click("filter-Book", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            assert!(view.read(cx).table.read(cx).selected_row().is_none());
            window.render_frame(cx);
            assert_eq!(
                window.find("detail-empty").value(),
                Some("Select an item to explore its details.")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn latest_query_wins_when_inputs_change_before_background_work_finishes(
        cx: &mut TestAppContext,
    ) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("search", cx);
            window.input("Arrival", cx);
            window.click("clear-search", cx);
            window.click("search", cx);
            window.input("BJÖRK", cx);
            window.click("filter-Music", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
            assert_eq!(window.find("search").value(), Some("BJÖRK"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn search_shortcut_and_help_dialog_preserve_text_and_restore_focus(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("filter-Music", cx);
            window.press("secondary-f", cx);
            assert_eq!(window.find("search").focused(), Some(true));
            window.input("Miles", cx);
            window.click("help", cx);
            assert_eq!(
                window.find("help-title").value(),
                Some("Welcome to the desktop preview")
            );
            window.press("escape", cx);
            assert_eq!(window.find("search").value(), Some("Miles"));
            window.press("secondary-f", cx);
            assert_eq!(window.find("search").focused(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn add_item_form_labels_its_fields_and_announces_validation_errors(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("add-item", cx);
            let title = window.find("add-title");
            assert_eq!(title.label(), Some("Title"));
            assert_eq!(title.focused(), Some(true));
            assert_eq!(window.find("add-barcode").label(), Some("Barcode"));
            assert!(window.try_find("add-error").is_none());

            window.click("add-save", cx);
            let error = window.find("add-error");
            assert_eq!(error.role(), Some(gpui_kit::Role::Alert));
            assert_eq!(error.label(), Some("Enter a title."));

            window.click("add-title", cx);
            window.input("Test Pressing", cx);
            window.press("tab", cx);
            assert_eq!(window.find("add-barcode").focused(), Some(true));
            window.input("12345", cx);
            window.click("add-save", cx);
            assert_eq!(
                window.find("add-error").label(),
                Some("Enter an EAN-13, UPC-A or ISBN barcode.")
            );
            assert_eq!(window.find("add-title").value(), Some("Test Pressing"));

            window.press("escape", cx);
            assert!(window.try_find("add-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("8 items"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn add_item_form_can_be_completed_with_the_keyboard_alone(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("add-item", cx);
            window.press("enter", cx);
            assert_eq!(window.find("add-error").label(), Some("Enter a title."));
            window.input("Test Pressing", cx);
            window.press("tab", cx);
            window.input("0 12345 67890 5", cx);
            window.press("tab", cx);
            assert_eq!(window.find("add-cancel").focused(), Some(true));
            window.press("tab", cx);
            assert_eq!(window.find("add-save").focused(), Some(true));
            window.press("enter", cx);
            assert!(window.try_find("add-title").is_none());
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("9 items"));
            let today = crate::collection_table::added_label(
                jiff::Timestamp::now().as_millisecond(),
                &jiff::tz::TimeZone::system(),
            );
            let first = window
                .find(("row", 0usize))
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(
                first.starts_with("Test Pressing") && first.contains(&today),
                "a new item is the newest, added today: {first}"
            );
            window.click("add-item", cx);
            window.input("Second", cx);
            window.press("tab", cx);
            window.input("9780141036144", cx);
            window.press("enter", cx);
            assert!(window.try_find("add-title").is_none());
        })
        .unwrap();
        // Focus returns to the opener once the closing animation ends.
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("10 items"));
            window.press("secondary-f", cx);
            assert_eq!(window.find("search").focused(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn adding_an_item_clears_a_search_and_filter_that_would_hide_it(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("filter-Music", cx);
            window.click("search", cx);
            window.input("Miles", cx);
            window.click("more-filters", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("from-year", cx);
            window.input("1950", cx);
            window.click("filters-done", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
            assert_eq!(window.find("facet-summary").value(), Some("Filters: year"));
            window.click("add-item", cx);
            window.input("Test Pressing", cx);
            window.click("add-barcode", cx);
            window.input("9780141036144", cx);
            window.click("add-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("9 items"));
            assert_eq!(window.find("search").value(), Some(""));
            assert_eq!(window.find("detail-title").value(), Some("Test Pressing"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn adding_a_valid_item_selects_it_and_marks_it_as_session_only(cx: &mut TestAppContext) {
        let (handle, view) = mount_view(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("add-item", cx);
            window.input("Test Pressing", cx);
            window.click("add-barcode", cx);
            window.input("978-0-14-103614-4", cx);
            window.click("add-save", cx);
            assert!(window.try_find("add-title").is_none());
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("9 items"));
            assert_eq!(window.find("detail-title").value(), Some("Test Pressing"));
            // No year is known, so none is shown (not "0").
            assert_eq!(
                window.find("detail-meta").value(),
                Some("Book · Demo entry")
            );
            let table = view.read(cx).table.read(cx);
            let item =
                &table.delegate().items[table.delegate().rows[table.selected_row().unwrap()]];
            assert_eq!(item.id, "session-000001");
            assert_eq!(item.barcode, "9780141036144");
            assert_eq!(item.media_type, scanner_domain::catalogue::MediaType::Book);
            assert_eq!(item.creator, "Added in this session (demo)");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn f1_opens_help_without_moving_focus_into_search(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("help-title").is_none());
            window.press("f1", cx);
            assert_eq!(window.find("help-quit").value(), Some("⌘Q / Ctrl+Q: quit"));
            assert_eq!(
                window.find("help-move").value(),
                Some("⌥↑ and ⌥↓ / Alt+Up and Alt+Down: move an item on its shelf")
            );
            assert_eq!(
                window.find("help-title").value(),
                Some("Welcome to the desktop preview")
            );
            assert_eq!(window.find("search").focused(), Some(false));
        })
        .unwrap();
    }

    /// Drags with the mouse as a person would: move, press, move in steps, release.
    fn drag(
        window: &mut gpui_kit::Window,
        start: gpui_kit::Point<gpui_kit::Pixels>,
        end: gpui_kit::Point<gpui_kit::Pixels>,
        cx: &mut gpui_kit::App,
    ) {
        use gpui_kit::{
            InputEvent as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
        };
        let moved = |position, pressed_button| MouseMoveEvent {
            position,
            pressed_button,
            modifiers: Default::default(),
        };
        window.dispatch_event(moved(start, None).to_platform_input(), cx);
        window.render_frame(cx);
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: start,
                modifiers: Default::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        for step in 1..=6 {
            let t = step as f32 / 6.;
            let position = point(start.x + (end.x - start.x) * t, start.y);
            window.dispatch_event(
                moved(position, Some(MouseButton::Left)).to_platform_input(),
                cx,
            );
            window.render_frame(cx);
        }
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: end,
                modifiers: Default::default(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    }

    #[gpui_kit::test]
    fn a_moved_column_keeps_its_cells_and_its_sort(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let creator = window.find(("col-header", 1usize)).bounds().center();
            let past_type = window.find(("col-header", 2usize)).bounds().center().x + px(20.);
            drag(window, creator, point(past_type, creator.y), cx);
            assert_eq!(
                window.find(("col-header", 2usize)).label(),
                Some("Artist / Director"),
                "the drag moved the header"
            );
            let first_row = window
                .find(("row", 0usize))
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(
                first_row.starts_with("Kind of Blue, Music, Miles Davis"),
                "the cells follow their header: {first_row}"
            );
            window.click(("icon-sort", 2usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(("col-header", 2usize)).label(),
                Some("Artist / Director")
            );
            let first_row = window
                .find(("row", 0usize))
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(
                first_row.contains("宮崎 駿"),
                "the moved header sorts by creator, descending first: {first_row}"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn down_from_search_moves_into_results_and_arrows_change_the_detail(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("filter-Music", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.press("secondary-f", cx);
            window.press("down", cx);
            window.render_frame(cx);
            assert_eq!(window.find("search").focused(), Some(false));
            // Newest first, as in MyMediaScanner: the demo's first items are its newest.
            assert_eq!(window.find("detail-title").value(), Some("Kind of Blue"));
            window.press("down", cx);
            window.render_frame(cx);
            assert_eq!(window.find("detail-title").value(), Some("Homogenic"));
            window.press("up", cx);
            window.render_frame(cx);
            assert_eq!(window.find("detail-title").value(), Some("Kind of Blue"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn stress_mode_switches_between_demo_size_and_one_hundred_thousand_rows(
        cx: &mut TestAppContext,
    ) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("stress-mode", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("collection-status").label(),
                Some("100000 items")
            );
            window.click("stress-mode", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("8 items"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn down_during_ime_composition_stays_in_search_then_moves_after_commit(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{ElementInputHandler, test::TestInput};
        let (handle, view) = mount_view(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.press("secondary-f", cx);
            let search = view.read(cx).search.clone();
            let bounds = window.find("search").bounds();
            TestInput::new(ElementInputHandler::new(bounds, search.clone()), window)
                .compose_text(None, "せん", None, cx);
            assert!(search.read(cx).is_composing());
            window.press("down", cx);
            window.render_frame(cx);
            assert_eq!(window.find("search").focused(), Some(true));
            assert!(view.read(cx).table.read(cx).selected_row().is_none());
            TestInput::new(ElementInputHandler::new(bounds, search), window).commit_text("千", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
            window.press("down", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("detail-title").value(),
                Some("千と千尋の神隠し")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn search_text_round_trips_through_the_clipboard_shortcuts(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.press("secondary-f", cx);
            window.input("Kind", cx);
            window.press("secondary-a", cx);
            window.press("secondary-c", cx);
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some("Kind")
            );
            window.click("clear-search", cx);
            window.press("secondary-f", cx);
            window.press("secondary-v", cx);
            assert_eq!(window.find("search").value(), Some("Kind"));
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn text_size_steps_within_flutters_range_and_keeps_the_window_usable(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("text-size").label(), Some("Text size 100%"));
            window.click("text-smaller", cx);
            assert_eq!(window.find("text-size").label(), Some("Text size 100%"));
            // Flutter's text_scale_factor runs from 1.0 to 1.6; extra presses stay at the limit.
            for _ in 0..8 {
                window.click("text-larger", cx);
            }
            window.render_frame(cx);
            assert_eq!(window.find("text-size").label(), Some("Text size 160%"));
            assert_eq!(window.rem_size(), px(25.6));
            let bounds = window.bounds();
            for id in [
                "search",
                "collection-status",
                "filter-all",
                "add-item",
                "text-smaller",
                "text-larger",
            ] {
                let element = window.find(id);
                assert!(element.visible(), "{id} hidden at 160%");
                assert!(
                    element.bounds().bottom() <= bounds.size.height
                        && element.bounds().right() <= bounds.size.width,
                    "{id} outside the window at 160%"
                );
            }
            // The filter list scrolls when it no longer fits above the pinned footer.
            window.scroll(
                "sidebar-nav",
                ScrollDelta::Pixels(point(px(0.), px(-400.))),
                cx,
            );
            window.render_frame(cx);
            let last = window.find("filter-Unknown");
            assert!(
                last.visible() && last.bounds().bottom() <= bounds.size.height,
                "the last filter must scroll into view at 160%"
            );
            window.scroll(
                "sidebar-nav",
                ScrollDelta::Pixels(point(px(0.), px(400.))),
                cx,
            );
            window.render_frame(cx);
            // Found in the real window at 160%: rows clipped descenders, the cover collapsed and the
            // Larger button overflowed the sidebar.
            let row = window.find(("row", 0usize)).bounds().size.height;
            assert!(
                row >= window.rem_size() * 1.5,
                "table rows must grow with the text ({row:?})"
            );
            assert!(
                window.find(("col-header", 0usize)).bounds().size.height >= window.rem_size() * 1.5,
                "the header must grow with the text"
            );
            window.click("filter-all", cx);
            window.press("secondary-f", cx);
            window.press("down", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("detail-cover").bounds().size.height,
                px(176.),
                "the cover must keep its size"
            );
            assert!(
                window.find("text-larger").bounds().right() <= px(200.),
                "Larger must stay inside the sidebar"
            );
            window.click("add-item", cx);
            for id in ["add-title", "add-barcode", "add-save", "add-cancel"] {
                let element = window.find(id);
                assert!(element.visible(), "{id} hidden at 160%");
                assert!(
                    element.bounds().bottom() <= bounds.size.height,
                    "{id} below the window at 160%"
                );
            }
            window.press("escape", cx);
            for _ in 0..8 {
                window.click("text-smaller", cx);
            }
            window.render_frame(cx);
            assert_eq!(window.find("text-size").label(), Some("Text size 100%"));
            assert_eq!(window.rem_size(), px(16.));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn text_size_controls_stay_reachable_in_a_small_window(cx: &mut TestAppContext) {
        // Hosted CI's smaller screen pushed Larger text out of the window at 140%.
        let handle = mount(cx);
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            for _ in 0..6 {
                window.render_frame(cx);
                window.click("text-larger", cx);
            }
            window.render_frame(cx);
            assert_eq!(window.find("text-size").label(), Some("Text size 160%"));
            for id in ["text-smaller", "text-larger"] {
                assert!(
                    window.find(id).bounds().bottom() <= window.bounds().size.height,
                    "{id} below the window at 160%"
                );
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn small_window_and_high_display_scale_keep_input_and_controls_usable(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("search", cx);
            window.input("Miles", cx);
        })
        .unwrap();
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        cx.simulate_window_scale_factor_change(handle.into(), 2.0);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("search").value(), Some("Miles"));
            assert!(window.find("filter-Music").visible());
            assert!(window.find("collection-status").visible());
            window.click("filter-Music", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
        })
        .unwrap();
    }

    /// A data folder holding the schema-26 fixture, imported and activated as the app would.
    fn imported_library() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let backup = tmp.path().join("backup.sqlite");
        std::fs::copy(
            "../../tests/fixtures/flutter-schema-26-populated/snapshot.sqlite",
            &backup,
        )
        .unwrap();
        let dir = scanner_storage::DataDir::new(tmp.path().join("data"));
        std::fs::create_dir_all(tmp.path().join("data")).unwrap();
        let report = dir.import(&backup, "import-test").unwrap();
        dir.activate(&report.staging, None).unwrap();
        tmp
    }

    #[gpui_kit::test]
    fn the_library_has_mymediascanners_columns_newest_first(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, view) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // The table renders only the headers in view, so read the columns themselves.
            let table = view.read(cx).table.read(cx).delegate();
            let columns: Vec<_> = (0..table.columns_count(cx))
                .map(|ix| table.column(ix, cx))
                .collect();
            let headers: Vec<&str> = columns.iter().map(|c| c.name.as_ref()).collect();
            assert_eq!(
                headers,
                [
                    "Title",
                    "Artist / Director",
                    "Type",
                    "Year",
                    "Format",
                    "Barcode",
                    "Added",
                    "Rating"
                ]
            );
            assert_eq!(columns[5].sort, None, "Barcode doesn't sort");
            assert_eq!(
                columns[6].sort,
                Some(ColumnSort::Descending),
                "the arrow starts on Added, newest first"
            );
            assert_eq!(columns[0].sort, Some(ColumnSort::Default));
            let first = window
                .find(("row", 0usize))
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(
                first.starts_with("Fixture Legacy DVD"),
                "newest first: {first}"
            );
            let added = crate::collection_table::added_label(
                1_765_000_000_000,
                &jiff::tz::TimeZone::system(),
            );
            let last = window
                .find(("row", 5usize))
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(
                last.starts_with("Fixture Film") && last.ends_with(&format!("{added}, ★ 4.5")),
                "the oldest item, with its date added and rating: {last}"
            );
            // Kit cycles a header through descending, ascending and back to no sort. No sort is
            // MyMediaScanner's default: newest first.
            window.click(("icon-sort", 0usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let first = window
                .find(("row", 0usize))
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(
                first.starts_with("Fixture Novel"),
                "the first click sorts by title, descending: {first}"
            );
            window.click(("icon-sort", 0usize), cx);
            window.click(("icon-sort", 0usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let first = window
                .find(("row", 0usize))
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(
                first.starts_with("Fixture Legacy DVD"),
                "newest first again: {first}"
            );
        })
        .unwrap();
        // Found in this test: a narrower header pushed its sort button past the column's edge,
        // where a click resizes the column instead. Checked at 100% and at the largest text size.
        for larger_clicks in [0, 6] {
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                for _ in 0..larger_clicks {
                    window.click("text-larger", cx);
                    window.render_frame(cx);
                }
            })
            .unwrap();
            for ix in 0..8usize {
                let table = view.read_with(cx, |view, _| view.table.clone());
                table.update(cx, |table, cx| table.scroll_to_col(ix, cx));
                cx.update_window(handle.into(), |_, window, cx| {
                    window.render_frame(cx);
                    let Some(icon) = window.try_find(("icon-sort", ix)) else {
                        assert_eq!(ix, 5, "only Barcode has no sort button (column {ix})");
                        return;
                    };
                    let header = window.find(("col-header", ix)).bounds();
                    let icon = icon.bounds();
                    assert!(
                        icon.left() >= header.left() && icon.right() <= header.right(),
                        "after {larger_clicks} larger-text clicks, column {ix}'s sort button \
                         {icon:?} is outside its header {header:?}"
                    );
                })
                .unwrap();
            }
        }
    }

    fn first_row(window: &gpui_kit::Window) -> String {
        let row = window.find(("row", 0usize));
        row.label().unwrap_or_default().to_string()
    }

    #[gpui_kit::test]
    fn the_sort_menu_orders_the_collection_as_mymediascanners_does(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, view) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        let table = view.read_with(cx, |view, _| view.table.clone());
        let width = |cx: &TestAppContext| table.read_with(cx, |table, _| table.col_width(1));
        let before = width(cx);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("sort-by").label(), Some("Sort: Date Added"));
            assert_eq!(window.find("sort-direction").label(), Some("Descending"));
            let creator = window.find(("col-header", 1usize)).bounds();
            let edge = point(creator.right(), creator.center().y);
            drag(window, edge, point(edge.x + px(40.), edge.y), cx);
            window.click("sort-by", cx);
        })
        .unwrap();
        let dragged = width(cx);
        assert_ne!(dragged, before, "the drag resized the column");
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let choices: Vec<_> = (0..4usize)
                .map(|ix| {
                    let choice = window.find(ix);
                    (
                        choice.label().unwrap().to_string(),
                        choice.checked() == Some(true),
                    )
                })
                .collect();
            assert_eq!(
                choices,
                [
                    ("Date Added".to_string(), true),
                    ("Title".to_string(), false),
                    ("Year".to_string(), false),
                    ("Rating".to_string(), false),
                ]
            );
            window.click(1usize, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("sort-by").label(), Some("Sort: Title"));
            assert_eq!(
                window.find("sort-direction").label(),
                Some("Descending"),
                "a new field keeps the direction"
            );
            let first = first_row(window);
            assert!(first.starts_with("Fixture Novel"), "title, Z to A: {first}");
            window.click("sort-direction", cx);
        })
        .unwrap();
        assert_eq!(width(cx), dragged, "sorting keeps a dragged width");
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("sort-direction").label(), Some("Ascending"));
            let first = first_row(window);
            assert!(first.starts_with("Fixture Album"), "title, A to Z: {first}");
            // Kit goes from ascending to no arrow, which is newest first. It would go to
            // descending if the header hadn't followed the menu.
            window.click(("icon-sort", 0usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("sort-by").label(), Some("Sort: Date Added"));
            assert_eq!(window.find("sort-direction").label(), Some("Descending"));
            // A header can sort by a field that isn't in the menu.
            window.click(("icon-sort", 1usize), cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("sort-by").label(),
                Some("Sort: Artist / Director")
            );
            window.click("sort-by", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            for ix in 0..4usize {
                assert_ne!(window.find(ix).checked(), Some(true), "choice {ix}");
            }
            // From the keyboard: the second choice.
            window.press("down", cx);
            window.press("down", cx);
            window.press("enter", cx);
            window.render_frame(cx);
            assert_eq!(window.find("sort-by").label(), Some("Sort: Title"));
        })
        .unwrap();
    }

    /// One turn of the app: draws a frame, runs `act` in it, then lets background work finish.
    fn turn(
        cx: &mut TestAppContext,
        handle: WindowHandle<base::Root>,
        act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
    ) {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            act(window, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn card_label(window: &gpui_kit::Window, ix: usize) -> String {
        let card = window.find(("card", ix));
        card.label().unwrap_or_default().to_string()
    }

    #[gpui_kit::test]
    fn the_grid_shows_the_same_items_and_keeps_the_selection(cx: &mut TestAppContext) {
        let (handle, view) = mount_view(cx);
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("view-table").checked(), Some(true));
            assert_eq!(window.find("view-grid").checked(), Some(false));
            assert_eq!(window.find("view-grid").label(), Some("Show as a grid"));
            assert!(window.try_find("grid").is_none());
            window.click("view-grid", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("view-grid").checked(), Some(true));
            assert!(
                window.try_find("table").is_none(),
                "the grid replaces the table"
            );
            assert_eq!(window.find("collection-status").label(), Some("8 items"));
            assert_eq!(
                card_label(window, 0),
                "Kind of Blue, Music, 1959, Rated 0.0",
                "read as MyMediaScanner's card is"
            );
            assert_eq!(
                card_label(window, 2),
                "The Left Hand of Darkness, Book, 1969",
                "unrated"
            );
            window.click(("card", 1usize), cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("card", 1usize)).selected(), Some(true));
            assert_eq!(window.find(("card", 0usize)).selected(), Some(false));
            assert_eq!(window.find("detail-title").value(), Some("Arrival"));
            assert_eq!(window.find("grid").focused(), Some(true));
            window.click("sort-by", cx);
        });
        // The selection follows the item, not its place, when the sort changes.
        turn(cx, handle, |window, cx| window.click(1usize, cx));
        turn(cx, handle, |window, cx| {
            assert!(
                card_label(window, 7).starts_with("Arrival"),
                "title, Z to A after the kanji"
            );
            assert_eq!(window.find(("card", 7usize)).selected(), Some(true));
            assert_eq!(window.find("detail-title").value(), Some("Arrival"));
            window.click("view-table", cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("grid").is_none());
            assert!(window.find("table").visible());
            assert_eq!(view.read(cx).table.read(cx).selected_row(), Some(7));
            assert_eq!(window.find("detail-title").value(), Some("Arrival"));
            // Focus moves with the view, or no shortcut would work.
            assert_eq!(window.find("table").focused(), Some(true));
            window.press("up", cx);
            assert_eq!(view.read(cx).table.read(cx).selected_row(), Some(6));
            window.click("view-grid", cx);
            window.render_frame(cx);
            assert_eq!(window.find("grid").focused(), Some(true));
        });
    }

    #[gpui_kit::test]
    fn the_grid_is_worked_from_the_keyboard(cx: &mut TestAppContext) {
        let (handle, view) = mount_view(cx);
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("view-grid", cx);
            window.render_frame(cx);
            window.click("search", cx);
            window.press("down", cx);
        });
        let selected = |cx: &gpui_kit::App| view.read(cx).table.read(cx).selected_row();
        let mut columns = 0;
        turn(cx, handle, |window, cx| {
            assert_eq!(
                selected(cx),
                Some(0),
                "Down in the search box moves to the first card"
            );
            assert_eq!(window.find("grid").focused(), Some(true));
            let top = window.find(("card", 0usize)).bounds().top();
            columns = (0..8usize)
                .take_while(|&ix| window.find(("card", ix)).bounds().top() == top)
                .count();
            assert!(
                (2..8).contains(&columns),
                "{columns} cards in the first row"
            );
            for (key, expected) in [
                ("right", 1),
                ("down", 1 + columns),
                ("left", columns),
                ("up", 0),
                ("up", 0),
                ("left", 0),
                ("end", 7),
                ("right", 7),
                ("down", 7),
                ("home", 0),
                ("pagedown", 7),
                ("pageup", 0),
            ] {
                window.press(key, cx);
                window.render_frame(cx);
                assert_eq!(selected(cx), Some(expected), "after {key}");
            }
            window.press("escape", cx);
            assert_eq!(
                selected(cx),
                None,
                "Esc clears the selection, as in the table"
            );
            window.press("secondary-f", cx);
            assert_eq!(window.find("search").focused(), Some(true));
        });
        // Narrower: fewer columns, and Down follows them.
        cx.simulate_window_resize(handle.into(), size(px(860.), px(800.)));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            let top = window.find(("card", 0usize)).bounds().top();
            let narrow = (0..4usize)
                .take_while(|&ix| window.find(("card", ix)).bounds().top() == top)
                .count();
            assert!(narrow < columns, "{narrow} columns, {columns} before");
            window.click(("card", 0usize), cx);
            window.press("down", cx);
            assert_eq!(selected(cx), Some(narrow));
        });
    }

    #[gpui_kit::test]
    fn the_grid_draws_only_the_cards_in_view(cx: &mut TestAppContext) {
        let (handle, view) = mount_source(cx, Source::Demo { count: 100_000 });
        cx.run_until_parked();
        let drawn = |window: &gpui_kit::Window, from: usize| {
            (from..from + 200)
                .filter(|&ix| window.try_find(("card", ix)).is_some())
                .count()
        };
        turn(cx, handle, |window, cx| window.click("view-grid", cx));
        turn(cx, handle, |window, cx| {
            assert!((1..60).contains(&drawn(window, 0)), "{}", drawn(window, 0));
            window.click(("card", 0usize), cx);
            window.press("end", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(drawn(window, 0), 0, "scrolled away from the first cards");
            assert!(window.find(("card", 99_999usize)).visible());
            // Sorting the other way puts the selected card first, and the grid goes with it.
            window.click("sort-direction", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(view.read(cx).table.read(cx).selected_row(), Some(0));
            assert!(window.find(("card", 0usize)).visible());
            window.press("end", cx);
            window.render_frame(cx);
            window.press("escape", cx);
            window.click("filter-Music", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(
                window.find(("card", 0usize)).visible(),
                "new results with nothing selected start at the top"
            );
        });
    }

    #[gpui_kit::test]
    fn the_grid_scrolls_with_the_wheel_and_keeps_the_selection_in_view(cx: &mut TestAppContext) {
        let (handle, _) = mount_source(cx, Source::Demo { count: 1_000 });
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("view-grid", cx));
        turn(cx, handle, |window, cx| {
            window.scroll("grid", ScrollDelta::Pixels(point(px(0.), px(-4_000.))), cx);
            window.render_frame(cx);
            assert!(window.try_find(("card", 0usize)).is_none(), "scrolled down");
            assert!(
                (30..120usize).any(|ix| window
                    .try_find(("card", ix))
                    .is_some_and(|card| card.visible())),
                "later cards are drawn"
            );
            window.press("secondary-f", cx);
            window.press("down", cx);
            window.press("end", cx);
        });
        cx.simulate_window_resize(handle.into(), size(px(860.), px(700.)));
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            let grid = window.find("grid").bounds();
            let card = window.find(("card", 999usize)).bounds();
            assert!(
                card.top() >= grid.top() && card.bottom() <= grid.bottom(),
                "a narrower grid moved the selected card out of view: {card:?} in {grid:?}"
            );
        });
        // The middle of the list moves furthest when the columns change.
        turn(cx, handle, |window, cx| {
            for _ in 0..250 {
                window.press("pageup", cx);
            }
        });
        let mut selected = None;
        turn(cx, handle, |window, _| {
            selected = (0..1_000usize).find(|&ix| {
                window
                    .try_find(("card", ix))
                    .is_some_and(|card| card.selected() == Some(true))
            });
        });
        let selected = selected.expect("the selected card is drawn");
        assert!((100..900).contains(&selected), "{selected}");
        cx.simulate_window_resize(handle.into(), size(px(1400.), px(700.)));
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(
                window
                    .try_find(("card", selected))
                    .is_some_and(|card| card.visible()),
                "a wider grid moved the selected card {selected} out of view"
            );
        });
    }

    #[gpui_kit::test]
    fn the_grid_says_why_it_is_empty(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("view-grid", cx);
            window.click("search", cx);
            window.input("no such title", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(
                window.find("collection-empty").label(),
                Some("No matching items. Try another search or category.")
            );
        });
    }

    #[gpui_kit::test]
    fn a_library_that_cannot_be_opened_shows_why_in_the_grid_too(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("library.sqlite"), b"not a database at all").unwrap();
        let (handle, _) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("view-grid", cx));
        turn(cx, handle, |window, _| {
            let error = window.find("library-error");
            assert_eq!(error.role(), Some(gpui_kit::Role::Alert));
            assert!(error.label().unwrap().contains("couldn't be opened"));
            assert!(window.try_find(("card", 0usize)).is_none());
        });
    }

    #[gpui_kit::test]
    fn the_grid_stays_usable_in_a_small_window_at_large_text(cx: &mut TestAppContext) {
        let (handle, app) = mount_view(cx);
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("view-grid", cx));
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            // Selected before the toolbar grows and leaves the grid less height.
            window.click(("card", 0usize), cx);
            for _ in 0..6 {
                window.click("text-larger", cx);
                window.render_frame(cx);
            }
            let view = window.bounds().size;
            for id in ["sort-by", "sort-direction", "view-grid", "view-table"] {
                let found = window.find(id);
                assert!(
                    found.visible() && found.bounds().right() <= view.width,
                    "{id} cut off at 160%: {:?}",
                    found.bounds()
                );
            }
            let grid = window.find("grid").bounds();
            let card = window.find(("card", 0usize)).bounds();
            assert!(
                card.left() >= grid.left() && card.right() <= grid.right(),
                "{card:?} outside {grid:?}"
            );
            // A card is taller than the grid here, and its title is at the bottom.
            for key in ["no key", "end", "home", "down"] {
                if key != "no key" {
                    window.press(key, cx);
                }
                window.render_frame(cx);
                let ix = app.read(cx).table.read(cx).selected_row().unwrap();
                let card = window.find(("card", ix)).bounds();
                assert!(
                    card.bottom() <= grid.bottom() && card.bottom() > grid.center().y,
                    "after {key}, card {ix}'s title is out of view: {card:?} in {grid:?}"
                );
            }
            window.press("end", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.find(("card", 7usize)).visible());
            assert_eq!(
                window.find("detail-title").value(),
                Some("Unidentified release")
            );
        });
    }

    #[gpui_kit::test]
    fn an_imported_library_is_shown_without_demo_labels_or_demo_controls(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            for demo_only in ["stress-mode", "demo-label"] {
                assert!(
                    window.try_find(demo_only).is_none(),
                    "{demo_only} is demo-only"
                );
            }
            assert!(window.try_find("library-label").is_some());
            window.click("search", cx);
            window.input("Ünïcødé", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
        })
        .unwrap();
    }

    /// The label of an element, or nothing if it isn't drawn.
    fn label(window: &gpui_kit::Window, id: &'static str) -> Option<String> {
        window
            .try_find(id)
            .and_then(|found| found.label().map(String::from))
    }

    /// A library of 400 numbered items, newest first by number, and its folder.
    fn long_library() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let database = scanner_storage::DataDir::new(tmp.path().join("data"))
            .open()
            .unwrap();
        database.call(|conn| {
            for n in 0..400 {
                let item = scanner_storage::NewMediaItem {
                    barcode: "5099749534728".into(),
                    barcode_type: "ean13".into(),
                    media_type: "music".into(),
                    title: format!("Album {n:03}"),
                    ..Default::default()
                };
                scanner_storage::media_items::add(conn, &item, 1_000_000 - n).unwrap();
            }
        });
        database.close().unwrap();
        tmp
    }

    #[gpui_kit::test]
    fn an_item_is_deleted_after_a_question_and_restored_from_the_trash(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let source = || Source::Library(tmp.path().join("data"));
        let (handle, view) = mount_source(cx, source());
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("delete-item").is_none(), "nothing selected");
            window.click("search", cx);
            window.press("down", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("detail-title").value(),
                Some("Fixture Legacy DVD")
            );
            window.click("delete-item", cx);
            window.render_frame(cx);
            assert_eq!(window.find("delete-title").value(), Some("Delete item?"));
            assert_eq!(
                window.find("delete-text").value(),
                Some(
                    "“Fixture Legacy DVD” will be removed from your collection. You can restore it from Trash."
                )
            );
            window.click("delete-cancel", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            window.click("delete-item", cx);
            window.render_frame(cx);
            window.click("delete-confirm", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("5 items"));
            assert!(
                window.try_find("detail-empty").is_some(),
                "the selection is cleared"
            );
            // The Delete button went away with the item, so focus must not be left on it.
            assert_eq!(window.find("table").focused(), Some(true));
            assert!(window.try_find("write-error").is_none());
            window.press("down", cx);
            window.render_frame(cx);
            assert_eq!(window.find("detail-title").value(), Some("Fixture Game"));
            window.click("open-trash", cx);
            window.render_frame(cx);
            // The last one deleted comes first; the film was deleted in MyMediaScanner.
            assert_eq!(
                window.find(("trash-title", 0usize)).value(),
                Some("Fixture Legacy DVD")
            );
            let when = window
                .find(("trash-when", 0usize))
                .value()
                .unwrap()
                .to_string();
            assert!(when.starts_with("UNKNOWN • Trashed "), "{when}");
            assert_eq!(
                window.find(("trash-title", 1usize)).value(),
                Some("Fixture Film Sequel")
            );
            assert_eq!(
                window.find(("trash-restore", 0usize)).label(),
                Some("Restore Fixture Legacy DVD")
            );
            window.click(("trash-restore", 1usize), cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            assert!(window.try_find(("trash-title", 1usize)).is_none());
            window.click(("trash-restore", 0usize), cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("7 items"));
            assert_eq!(
                window.find("trash-empty").value(),
                Some("Nothing in trash. Deleted items appear here so you can restore them.")
            );
            // Its Restore button went away too; Esc must still close the dialog.
            window.press("escape", cx);
        });
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("trash-title").is_none());
            assert!(window.try_find("trash-empty").is_none(), "Esc closed it");
            window.click("search", cx);
            window.input("sequel", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(
                window.find("collection-status").label(),
                Some("1 item"),
                "a restored item is searchable"
            );
            window.press("down", cx);
            window.press("delete", cx);
            window.render_frame(cx);
            window.click("delete-confirm", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("collection-status").label(), Some("0 items"));
        });
        // It is all in the database: a second window on the folder shows the same.
        drop(view);
        cx.update_window(handle.into(), |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        let (handle, _) = mount_source(cx, source());
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            window.click("open-trash", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find(("trash-title", 0usize)).value(),
                Some("Fixture Film Sequel")
            );
        });
    }

    #[gpui_kit::test]
    fn delete_and_backspace_ask_only_from_the_results(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        let asks = |window: &gpui_kit::Window| window.try_find("delete-title").is_some();
        for view in ["view-table", "view-grid"] {
            turn(cx, handle, |window, cx| {
                window.click(view, cx);
                window.click("search", cx);
                window.press("down", cx);
            });
            for key in ["delete", "backspace"] {
                turn(cx, handle, |window, cx| {
                    window.press(key, cx);
                    window.render_frame(cx);
                    assert!(asks(window), "{key} in {view}");
                    window.press("escape", cx);
                });
                cx.executor()
                    .advance_clock(std::time::Duration::from_secs(1));
                turn(cx, handle, |window, cx| {
                    assert!(!asks(window));
                    // Focus is back in the results, so the next key works.
                    window.press("down", cx);
                });
            }
            turn(cx, handle, |window, cx| {
                window.press("escape", cx);
                window.press("delete", cx);
                window.render_frame(cx);
                assert!(!asks(window), "nothing is selected in {view}");
            });
        }
        // In the search box they edit the text, even with an item selected.
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.press("down", cx);
            window.click("search", cx);
            window.input("ab", cx);
            window.press("backspace", cx);
            window.press("delete", cx);
            window.render_frame(cx);
            assert_eq!(window.find("search").value(), Some("a"));
            assert!(!asks(window));
        });
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
        });
    }

    /// Tabs until `id` has the focus.
    fn tab_to(
        window: &mut gpui_kit::Window,
        id: impl Into<gpui_kit::ElementId>,
        cx: &mut gpui_kit::App,
    ) {
        let id = id.into();
        for _ in 0..160 {
            window.render_frame(cx);
            if window
                .try_find(id.clone())
                .is_some_and(|found| found.focused() == Some(true))
            {
                return;
            }
            window.press("tab", cx);
        }
        panic!("Tab never reached {id:?}");
    }

    #[gpui_kit::test]
    fn deleting_and_restoring_work_with_the_keyboard_alone(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        let second = std::time::Duration::from_secs(1);
        turn(cx, handle, |window, cx| {
            window.press("secondary-f", cx);
            window.press("down", cx);
            tab_to(window, "delete-item", cx);
            // The delete keys belong to the results, not to every control.
            window.press("backspace", cx);
            window.render_frame(cx);
            assert!(window.try_find("delete-title").is_none());
            window.press("space", cx);
            tab_to(window, "delete-confirm", cx);
            window.press("space", cx);
        });
        cx.executor().advance_clock(second);
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("5 items"));
            assert_eq!(
                window.find("table").focused(),
                Some(true),
                "focus went with the Delete button"
            );
            // Enter presses the button that has the focus, and that is Cancel at first.
            window.press("down", cx);
            window.press("delete", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("delete-cancel").focused(), Some(true));
            window.press("enter", cx);
        });
        cx.executor().advance_clock(second);
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("delete-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("5 items"));
            window.press("delete", cx);
            tab_to(window, "delete-confirm", cx);
            window.press("enter", cx);
        });
        cx.executor().advance_clock(second);
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("4 items"));
            assert_eq!(window.find("table").focused(), Some(true));
            tab_to(window, "open-trash", cx);
            window.press("space", cx);
        });
        // Restoring the bottom one leaves nothing in its place: Tab must stay in the dialog.
        turn(cx, handle, |window, cx| {
            tab_to(window, ("trash-restore", 2usize), cx);
            window.press("space", cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(window.try_find(("trash-restore", 2usize)).is_none());
            window.press("tab", cx);
            window.render_frame(cx);
            let inside = window.find("trash-done").focused() == Some(true)
                || (0..2usize).any(|ix| window.find(("trash-restore", ix)).focused() == Some(true));
            assert!(inside, "Tab left the dialog");
        });
        for left in (0..2usize).rev() {
            turn(cx, handle, |window, cx| {
                tab_to(window, ("trash-restore", 0usize), cx);
                window.press(if left == 1 { "enter" } else { "space" }, cx);
            });
            turn(cx, handle, |window, _| {
                assert!(window.try_find(("trash-restore", left)).is_none());
                if left > 0 {
                    let next = window.find(("trash-restore", 0usize));
                    assert_eq!(next.focused(), Some(true), "focus is on the next item");
                }
                assert_eq!(window.try_find("trash-empty").is_some(), left == 0);
            });
        }
        turn(cx, handle, |window, cx| window.press("escape", cx));
        cx.executor().advance_clock(second);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("trash-empty").is_none(), "Esc closed it");
            assert_eq!(window.find("collection-status").label(), Some("7 items"));
        });
    }

    #[gpui_kit::test]
    fn restore_stays_in_reach_beside_a_long_title_at_large_text(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let database = scanner_storage::DataDir::new(&data).open().unwrap();
        database.call(|conn| {
            for title in ["Short", &"A title that can't fit on one line ".repeat(5)] {
                let item = scanner_storage::NewMediaItem {
                    title: title.into(),
                    media_type: "film".into(),
                    ..Default::default()
                };
                let id = scanner_storage::media_items::add(conn, &item, 1).unwrap();
                scanner_storage::media_items::add(conn, &item, 2).unwrap();
                scanner_storage::media_items::soft_delete(conn, &id, 3).unwrap();
            }
        });
        database.close().unwrap();
        let (handle, _) = mount_source(cx, Source::Library(data));
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            for _ in 0..6 {
                window.click("text-larger", cx);
                window.render_frame(cx);
            }
            window.click("search", cx);
            window.press("down", cx);
            window.render_frame(cx);
            let (panel, delete) = (
                window.find("detail-panel").bounds(),
                window.find("delete-item").bounds(),
            );
            assert!(delete.right() <= panel.right(), "{delete:?} in {panel:?}");
            window.click("open-trash", cx);
        });
        turn(cx, handle, |window, _| {
            let done = window.find("trash-done").bounds();
            for ix in 0..2usize {
                let restore = window.find(("trash-restore", ix)).bounds();
                assert!(
                    (restore.right() - done.right()).abs() < px(1.),
                    "Restore {ix} isn't at the dialog's edge: {restore:?}, Done is at {done:?}"
                );
            }
        });
    }

    #[gpui_kit::test]
    fn the_demo_has_nothing_to_delete(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.press("down", cx);
            window.press("delete", cx);
            window.render_frame(cx);
            assert!(window.try_find("detail-title").is_some());
            for library_only in ["delete-title", "delete-item", "open-trash"] {
                assert!(window.try_find(library_only).is_none(), "{library_only}");
            }
        });
    }

    #[gpui_kit::test]
    fn a_change_that_cannot_be_saved_says_so_and_changes_nothing(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let database = scanner_storage::DataDir::new(&data).open().unwrap();
        database
            .call(|conn| {
                conn.execute_batch(
                    "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log
                     BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
                )
            })
            .unwrap();
        database.close().unwrap();
        let (handle, _) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.press("down", cx);
            window.press("delete", cx);
            window.render_frame(cx);
            window.click("delete-confirm", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(
                label(window, "write-error").as_deref(),
                Some("The item couldn't be deleted: log unavailable")
            );
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            assert_eq!(
                window.find("detail-title").value(),
                Some("Fixture Legacy DVD"),
                "the item stays, still selected"
            );
            window.click("dismiss-error", cx);
            window.render_frame(cx);
            assert!(window.try_find("write-error").is_none());
            window.click("open-trash", cx);
            window.render_frame(cx);
            window.click(("trash-restore", 0usize), cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(
                label(window, "trash-error").as_deref(),
                Some("The item couldn't be restored: log unavailable")
            );
            assert!(window.try_find(("trash-title", 0usize)).is_some());
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
        });
    }

    #[gpui_kit::test]
    fn the_log_says_what_changed_by_id_and_never_by_title(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, app) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        let change = |cx: &mut TestAppContext, change| {
            turn(cx, handle, |_, cx| {
                app.update(cx, |app, cx| {
                    app.table.update(cx, |table, cx| {
                        table.delegate_mut().change(change, cx).detach();
                    })
                });
            });
        };
        let id = || "med-dvd-legacy".to_string();
        change(cx, Change::Delete(id()));
        change(cx, Change::Delete(id()));
        change(cx, Change::Restore(id()));
        let lines = log.own_lines();
        assert!(
            lines[0].starts_with("INFO rusty_media_scanner::logging: log file started version="),
            "{}",
            lines[0]
        );
        assert_eq!(
            lines[1..],
            [
                "INFO rusty_media_scanner::collection_table: library opened items=6 trash=1",
                "INFO rusty_media_scanner::collection_table: item deleted item=med-dvd-legacy",
                "WARN rusty_media_scanner::collection_table: the item wasn't there to be deleted item=med-dvd-legacy",
                "INFO rusty_media_scanner::collection_table: item restored item=med-dvd-legacy",
            ]
        );
    }

    #[gpui_kit::test]
    fn failures_are_logged_without_the_users_text(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let database = scanner_storage::DataDir::new(&data).open().unwrap();
        database
            .call(|conn| {
                conn.execute_batch(
                    "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log
                     BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
                )
            })
            .unwrap();
        database.close().unwrap();
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.press("down", cx);
            window.press("delete", cx);
            window.render_frame(cx);
            window.click("delete-confirm", cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("write-error").is_some());
            scanner_storage::open(&data.join("library.sqlite"))
                .unwrap()
                .execute_batch("DROP TABLE media_items_fts")
                .unwrap();
            window.click("search", cx);
            window.input("hunter2", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("library-error").is_some());
        });
        let lines = log.own_lines();
        assert_eq!(
            lines[2],
            "ERROR rusty_media_scanner::collection_table: the item couldn't be deleted item=med-dvd-legacy error=SQLite error 1811 (constraint failed)"
        );
        assert_eq!(
            lines.last().unwrap(),
            "ERROR rusty_media_scanner::collection_table: the search couldn't run error=SQLite error 1 (SQL logic error)"
        );
        for text in ["hunter2", "Legacy DVD", "log unavailable", "media_items"] {
            assert!(!log.text().contains(text), "{text} in {}", log.text());
        }
    }

    #[gpui_kit::test]
    fn a_library_that_cannot_be_opened_is_logged_without_its_folder(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("library.sqlite"), vec![0xAB; 8192]).unwrap();
        let (log, _guard) = crate::logging::tests::capture();
        mount_source(cx, Source::Library(tmp.path().to_path_buf()));
        cx.run_until_parked();
        assert_eq!(
            log.own_lines(),
            [
                "ERROR rusty_media_scanner::collection_table: the library couldn't be opened error=SQLite error 26 (file is not a database)"
            ]
        );
    }

    /// One row of the library, as SQLite holds it.
    fn stored(data: &std::path::Path, sql: &str) -> Vec<String> {
        scanner_storage::open(&data.join("library.sqlite"))
            .unwrap()
            .query_row(sql, [], |row| {
                (0..row.as_ref().column_count())
                    .map(|ix| row.get::<_, Option<String>>(ix))
                    .map(|value| Ok(value?.unwrap_or("NULL".into())))
                    .collect()
            })
            .unwrap()
    }

    fn in_library(data: &std::path::Path, sql: &str) {
        scanner_storage::open(&data.join("library.sqlite"))
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }

    fn replace(
        window: &mut gpui_kit::Window,
        id: &'static str,
        text: &str,
        cx: &mut gpui_kit::App,
    ) {
        window.click(id, cx);
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        if !text.is_empty() {
            window.input(text, cx);
        }
        window.render_frame(cx);
    }

    fn value(window: &gpui_kit::Window, id: impl Into<gpui_kit::ElementId>) -> String {
        let found = window.find(id);
        found.value().unwrap_or_default().to_string()
    }

    /// Kit's `Textarea` takes no ID of its own.
    fn description(app: &Entity<CatalogueApp>, cx: &gpui_kit::App) -> gpui_kit::ElementId {
        let form = app.read(cx).form.clone().unwrap();
        ("input", form.read(cx).description.entity_id()).into()
    }

    const SECOND: std::time::Duration = std::time::Duration::from_secs(1);

    /// Opens the form for the first item, "Fixture Legacy DVD".
    fn edit_first(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) {
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.press("down", cx);
        });
        turn(cx, handle, |window, cx| window.click("edit-item", cx));
    }

    #[gpui_kit::test]
    fn an_edit_is_saved_and_shown_and_keeps_what_it_did_not_change(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        // A single-line box would drop the line break.
        in_library(
            &data,
            "UPDATE media_items SET publisher = 'Two' || char(10) || 'lines' WHERE id = 'med-dvd-legacy'",
        );
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        edit_first(cx, handle);
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("form-dialog-title").value(), Some("Edit item"));
            assert_eq!(value(window, "form-title"), "Fixture Legacy DVD");
            assert_eq!(window.find("form-title").focused(), Some(true));
            // "dvd" isn't a type MyMediaScanner knows.
            assert_eq!(window.find(("form-type", 5usize)).checked(), Some(true));
            replace(window, "form-title", " Renamed DVD ", cx);
            replace(window, "form-year", "1999", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none(), "saved, so closed");
            assert_eq!(window.find("detail-title").value(), Some("Renamed DVD"));
            assert_eq!(value(window, "detail-Year"), "1999");
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            assert_eq!(window.find("table").focused(), Some(true));
        });
        assert_eq!(
            stored(
                &data,
                "SELECT title, media_type, publisher, subtitle FROM media_items WHERE id = 'med-dvd-legacy'"
            ),
            ["Renamed DVD", "dvd", "Two\nlines", "NULL"]
        );
        assert_eq!(
            stored(
                &data,
                "SELECT entity_id, operation, payload_json ->> 'title' FROM sync_log ORDER BY created_at DESC, rowid DESC LIMIT 1"
            ),
            ["med-dvd-legacy", "update", "Renamed DVD"]
        );
        assert_eq!(
            log.own_lines().last().unwrap(),
            "INFO rusty_media_scanner::collection_table: item edited item=med-dvd-legacy"
        );
        assert!(!log.text().contains("Renamed"));
    }

    #[gpui_kit::test]
    fn saving_without_a_change_writes_nothing(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let count = "SELECT count(*) || '' FROM sync_log";
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let before = stored(&data, count);
        edit_first(cx, handle);
        turn(cx, handle, |window, cx| window.click("form-save", cx));
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none());
        });
        assert_eq!(stored(&data, count), before);
    }

    #[gpui_kit::test]
    fn an_item_added_by_hand_is_saved_selected_and_first(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("filter-Music", cx);
            window.click("search", cx);
            window.input("nothing like it", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("0 items"));
            window.click("add-item", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("form-dialog-title").value(),
                Some("Add item by hand")
            );
            window.input("Solaris", cx);
            // The form follows the type, as MyMediaScanner's does.
            assert_eq!(label(window, "form-subtitle").as_deref(), Some("Subtitle"));
            assert!(window.try_find(("form-format-choice", 0usize)).is_none());
            window.click(("form-type", 2usize), cx);
            window.render_frame(cx);
            assert_eq!(label(window, "form-subtitle").as_deref(), Some("Artist"));
            window.click(("form-type", 4usize), cx);
            window.render_frame(cx);
            assert_eq!(label(window, "form-subtitle").as_deref(), Some("Platform"));
            window.click(("form-subtitle-choice", 2usize), cx);
            window.render_frame(cx);
            assert_eq!(value(window, "form-subtitle"), "Xbox Series X|S");
            replace(window, "form-subtitle", "", cx);
            window.click(("form-type", 0usize), cx);
            window.render_frame(cx);
            assert!(window.try_find(("form-resolution", 0usize)).is_none());
            window.click(("form-format-choice", 1usize), cx);
            window.render_frame(cx);
            assert_eq!(value(window, "form-format"), "Blu-ray");
            window.click(("form-resolution", 1usize), cx);
            window.render_frame(cx);
            assert_eq!(
                window.find(("form-resolution", 1usize)).checked(),
                Some(true)
            );
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("7 items"));
            assert_eq!(value(window, "search"), "", "nothing hides the new item");
            assert_eq!(window.find("detail-title").value(), Some("Solaris"));
            let first = window.find(("row", 0usize));
            assert!(first.label().unwrap().starts_with("Solaris"));
            assert_eq!(window.find("table").focused(), Some(true));
        });
        let row = stored(
            &data,
            "SELECT id, substr(barcode, 1, 7), media_type, subtitle, format, extra_metadata FROM media_items WHERE title = 'Solaris'",
        );
        assert_eq!(
            row[1..],
            [
                "MANUAL-",
                "film",
                "NULL",
                "Blu-ray",
                r#"{"resolution":"1080p"}"#
            ]
        );
        assert_eq!(
            log.own_lines().last().unwrap(),
            &format!(
                "INFO rusty_media_scanner::collection_table: item added item={}",
                row[0]
            )
        );
    }

    #[gpui_kit::test]
    fn a_resolution_that_no_longer_fits_the_format_is_not_saved(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let extra = "SELECT extra_metadata FROM media_items WHERE id = 'med-dvd-legacy'";
        in_library(
            &data,
            r#"UPDATE media_items SET media_type = 'film', format = 'DVD',
               extra_metadata = '{"b":1,"resolution":"576p","a":2}' WHERE id = 'med-dvd-legacy'"#,
        );
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        edit_first(cx, handle);
        turn(cx, handle, |window, cx| {
            assert_eq!(
                window.find(("form-resolution", 1usize)).checked(),
                Some(true)
            );
            window.click(("form-format-choice", 2usize), cx);
            window.render_frame(cx);
            assert!(window.try_find(("form-resolution", 0usize)).is_none());
            window.click("form-save", cx);
        });
        assert_eq!(stored(&data, extra), [r#"{"b":1,"a":2}"#]);
    }

    #[gpui_kit::test]
    fn the_form_says_what_is_wrong_and_keeps_what_you_typed(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        edit_first(cx, handle);
        turn(cx, handle, |window, cx| {
            replace(window, "form-title", "  ", cx);
            window.click("form-save", cx);
            window.render_frame(cx);
            let error = window.find("form-error");
            assert_eq!(error.role(), Some(gpui_kit::Role::Alert));
            assert_eq!(error.label(), Some("Enter a title."));
            replace(window, "form-title", "Typed", cx);
            // MyMediaScanner would clear the year without a word.
            replace(window, "form-year", "199x", cx);
            window.click("form-save", cx);
            window.render_frame(cx);
            assert_eq!(
                label(window, "form-error").as_deref(),
                Some("Enter the year as a number, or leave it empty.")
            );
            replace(window, "form-year", "", cx);
        });
        in_library(
            &data,
            "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log
             BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
        );
        turn(cx, handle, |window, cx| window.click("form-save", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(
                label(window, "form-error").as_deref(),
                Some("The item couldn't be saved: log unavailable")
            );
            assert_eq!(value(window, "form-title"), "Typed");
            in_library(&data, "DROP TRIGGER fail_log");
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none());
            assert!(window.try_find("write-error").is_none());
            assert_eq!(window.find("detail-title").value(), Some("Typed"));
        });
    }

    #[gpui_kit::test]
    fn a_resolution_nobody_touched_stays_even_if_the_form_cannot_offer_it(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            r#"UPDATE media_items SET extra_metadata = '{"resolution":"576p"}'
               WHERE id = 'med-dvd-legacy'"#,
        );
        let count = "SELECT count(*) || '' FROM sync_log";
        let before = stored(&data, count);
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        edit_first(cx, handle);
        turn(cx, handle, |window, cx| window.click("form-save", cx));
        cx.executor().advance_clock(SECOND);
        assert_eq!(stored(&data, count), before, "no change, no write");
        edit_first(cx, handle);
        turn(cx, handle, |window, cx| {
            replace(window, "form-title", "Renamed", cx);
            window.click("form-save", cx);
        });
        assert_eq!(
            stored(
                &data,
                "SELECT title, extra_metadata FROM media_items WHERE id = 'med-dvd-legacy'"
            ),
            ["Renamed", r#"{"resolution":"576p"}"#]
        );
    }

    #[gpui_kit::test]
    fn enter_while_composing_does_not_save_the_form(cx: &mut TestAppContext) {
        use gpui_kit::{ElementInputHandler, test::TestInput};
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("add-item", cx));
        turn(cx, handle, |window, cx| {
            let form = app.read(cx).form.clone().unwrap();
            let title = form.read(cx).title.input.clone();
            let bounds = window.find("form-title").bounds();
            TestInput::new(ElementInputHandler::new(bounds, title.clone()), window)
                .compose_text(None, "せん", None, cx);
            assert!(title.read(cx).is_composing());
            window.press("enter", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("form-title").is_some(), "still open");
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            let form = app.read(cx).form.clone().unwrap();
            for text in [
                form.read(cx).description.clone(),
                form.read(cx).review.clone(),
            ] {
                let id: gpui_kit::ElementId = ("input", text.entity_id()).into();
                window.click(id.clone(), cx);
                let bounds = window.find(id).bounds();
                TestInput::new(ElementInputHandler::new(bounds, text.clone()), window)
                    .compose_text(None, "せん", None, cx);
                assert!(text.read(cx).is_composing());
                window.press("enter", cx);
                window.render_frame(cx);
                assert!(window.try_find("form-title").is_some(), "still open");
                TestInput::new(ElementInputHandler::new(bounds, text), window)
                    .commit_text("千", cx);
            }
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_some(), "still open");
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
        });
    }

    #[gpui_kit::test]
    fn the_form_saves_once_and_stays_until_it_has(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        in_library(
            &data,
            "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log
             BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
        );
        turn(cx, handle, |window, cx| {
            window.click("add-item", cx);
            window.input("Solaris", cx);
            window.press("enter", cx);
            window.press("escape", cx);
            window.render_frame(cx);
            window.click("form-cancel", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "form-title"), "Solaris");
            assert!(window.try_find("form-error").is_some());
            in_library(&data, "DROP TRIGGER fail_log");
            window.press("enter", cx);
            window.press("enter", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("7 items"));
        });
    }

    #[gpui_kit::test]
    fn an_item_that_is_gone_cannot_be_edited_and_the_window_says_so(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let gone = "UPDATE media_items SET deleted = 1 WHERE id = 'med-dvd-legacy'";
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        edit_first(cx, handle);
        in_library(&data, gone);
        turn(cx, handle, |window, cx| {
            replace(window, "form-title", "Typed", cx);
            window.click("form-save", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(
                label(window, "form-error").as_deref(),
                Some("The item couldn't be saved: it is no longer in your library.")
            );
            assert_eq!(value(window, "form-title"), "Typed");
            window.click("form-cancel", cx);
        });
        // Gone before the form opens.
        in_library(&data, "UPDATE media_items SET deleted = 0");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.press("down", cx);
        });
        in_library(&data, gone);
        turn(cx, handle, |window, cx| window.click("edit-item", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none());
            assert_eq!(
                label(window, "write-error").as_deref(),
                Some("The item couldn't be opened: it is no longer in your library.")
            );
        });
    }

    #[gpui_kit::test]
    fn the_form_works_with_the_keyboard_alone(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let saved = "SELECT description, title FROM media_items WHERE id = 'med-dvd-legacy'";
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.press("secondary-f", cx);
            window.press("down", cx);
        });
        let open = |cx: &mut TestAppContext| {
            turn(cx, handle, |window, cx| {
                tab_to(window, "edit-item", cx);
                window.press("enter", cx);
            })
        };
        open(cx);
        turn(cx, handle, |window, cx| {
            let description = description(&app, cx);
            tab_to(window, description.clone(), cx);
            window.press("secondary-a", cx);
            window.input("one", cx);
            window.press("enter", cx);
            window.input("two", cx);
            window.render_frame(cx);
            assert_eq!(
                value(window, description.clone()),
                "one\ntwo",
                "Enter is a new line"
            );
            // Tab leaves the box, both ways, and types nothing.
            let review = app
                .read(cx)
                .form
                .clone()
                .unwrap()
                .read(cx)
                .review
                .entity_id();
            window.press("tab", cx);
            window.render_frame(cx);
            assert_eq!(window.find(("input", review)).focused(), Some(true));
            window.press("shift-tab", cx);
            window.render_frame(cx);
            assert_eq!(window.find(description.clone()).focused(), Some(true));
            window.press("shift-tab", cx);
            window.render_frame(cx);
            assert_eq!(window.find("form-publisher").focused(), Some(true));
            assert_eq!(value(window, description.clone()), "one\ntwo");
            // Enter presses the button that has the focus: here it picks a type.
            tab_to(window, ("form-type", 0usize), cx);
            window.press("enter", cx);
            window.render_frame(cx);
            assert_eq!(window.find(("form-type", 0usize)).checked(), Some(true));
            tab_to(window, "form-cancel", cx);
            window.press("enter", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none(), "Cancel closes");
            assert_eq!(window.find("edit-item").focused(), Some(true));
        });
        assert_eq!(stored(&data, saved)[1], "Fixture Legacy DVD");
        open(cx);
        turn(cx, handle, |window, cx| {
            tab_to(window, "form-title", cx);
            window.press("secondary-a", cx);
            window.input("By key", cx);
            window.press("enter", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(
                window.try_find("form-title").is_none(),
                "Enter in a box saves"
            );
            assert_eq!(window.find("detail-title").value(), Some("By key"));
        });
    }

    #[gpui_kit::test]
    fn the_form_stays_usable_in_a_small_window_at_large_text(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        turn(cx, handle, |window, cx| {
            for id in ["add-item", "help", "toggle-theme"] {
                assert!(window.find(id).bounds().right() <= px(800.), "{id}");
            }
            window.click("add-item", cx);
            window.render_frame(cx);
            window.click(("form-type", 0usize), cx);
            window.render_frame(cx);
            for id in ["form-cancel", "form-save"] {
                let button = window.find(id);
                assert!(
                    button.visible() && button.bounds().bottom() <= px(500.),
                    "{id}"
                );
            }
            window.click("form-save", cx);
            window.render_frame(cx);
            let error = window.find("form-error");
            assert!(error.visible() && error.bounds().bottom() <= px(500.));
        });
        // Tab brings each box into view.
        let description = cx.update(|cx| description(&app, cx));
        for id in [
            "form-title".into(),
            "form-year".into(),
            ("form-format-choice", 2usize).into(),
            description,
            ("form-type", 0usize).into(),
            ("form-format-choice", 0usize).into(),
        ] {
            turn(cx, handle, |window, cx| tab_to(window, id.clone(), cx));
            turn(cx, handle, |window, _| {
                let (field, save) = (
                    window.find(id.clone()).bounds(),
                    window.find("form-save").bounds(),
                );
                let top = window.find("form-dialog-title").bounds().bottom();
                assert!(
                    field.top() >= top && field.bottom() <= save.top(),
                    "{id} {field:?} is not between {top:?} and {save:?}"
                );
            });
        }
    }

    #[gpui_kit::test]
    fn an_edited_item_stays_selected_where_the_sort_puts_it(cx: &mut TestAppContext) {
        let tmp = long_library();
        let (handle, app) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| {
            app.update(cx, |app, cx| {
                app.sort_by(super::SortField::Title, false, cx)
            })
        });
        for (view, from, to) in [
            ("view-table", "Album 000", "zz 1"),
            ("view-grid", "Album 001", "zz 2"),
        ] {
            turn(cx, handle, |window, cx| {
                window.click(view, cx);
                app.update(cx, |app, cx| {
                    app.table.update(cx, |table, cx| {
                        table.set_selected_row(0, cx);
                        table.scroll_to_row(0, cx);
                    })
                });
                window.render_frame(cx);
                assert_eq!(window.find("detail-title").value(), Some(from));
                window.click("edit-item", cx);
            });
            turn(cx, handle, |window, cx| {
                replace(window, "form-title", to, cx);
                window.click("form-save", cx);
            });
            cx.executor().advance_clock(SECOND);
            turn(cx, handle, |window, _| {
                assert_eq!(window.find("detail-title").value(), Some(to));
                let last = if view == "view-grid" {
                    ("card", 399usize)
                } else {
                    ("row", 399usize)
                };
                assert!(window.try_find(last).is_some(), "{view}: scrolled to it");
            });
        }
        // An edit that takes it out of the search clears the selection, and the form still closes.
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.input("zz", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("2 items"));
            window.press("down", cx);
            window.render_frame(cx);
            window.click("edit-item", cx);
        });
        turn(cx, handle, |window, cx| {
            replace(window, "form-title", "Elsewhere", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
            assert!(window.try_find("detail-empty").is_some());
            assert_eq!(window.find("grid").focused(), Some(true));
        });
    }

    /// Selects an item of the library by its ID.
    fn select(app: &Entity<CatalogueApp>, id: &str, cx: &mut gpui_kit::App) {
        app.update(cx, |app, cx| {
            app.table.update(cx, |table, cx| {
                let data = table.delegate();
                let row = data.rows.iter().position(|&ix| data.items[ix].id == id);
                table.set_selected_row(row.unwrap(), cx);
            })
        });
    }

    /// How many stars are filled.
    fn stars(window: &gpui_kit::Window) -> usize {
        (0..5usize)
            .filter(|&ix| window.find(("rate", ix)).checked() == Some(true))
            .count()
    }

    #[gpui_kit::test]
    fn the_detail_panel_shows_what_mymediascanners_does(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| select(&app, "med-film-1", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(
                window.find("detail-title").value(),
                Some("Fixture Film 千と千尋 Café")
            );
            assert_eq!(value(window, "detail-meta"), "Film");
            // Four and a half: the half isn't filled, as in MyMediaScanner, but the number says it.
            assert_eq!(stars(window), 4);
            assert_eq!(window.find(("rate", 0usize)).label(), Some("Rate 1 star"));
            assert_eq!(window.find(("rate", 2usize)).label(), Some("Rate 3 stars"));
            assert_eq!(value(window, "detail-rating"), "4.5");
            assert_eq!(value(window, "detail-critic"), "87.0/100 fixture");
            assert_eq!(value(window, "detail-review"), "Synthetic review.");
            assert_eq!(
                value(window, "detail-description"),
                "A synthetic film record with Unicode text."
            );
            for (row, expected) in [
                ("detail-Format", "Blu-ray"),
                ("detail-Publisher", "Fixture Pictures"),
                ("detail-Year", "2001"),
                ("detail-Barcode", "5012345678900 (ean13)"),
                ("detail-Genres", "Animation, Fantasy"),
                ("detail-sources", "tmdb"),
            ] {
                assert_eq!(value(window, row), expected, "{row}");
            }
            // What it belongs to, as item_detail_screen.dart shows it.
            for (row, expected) in [
                ("detail-Tags", "favourite ⭐"),
                ("detail-Shelves", "Fixture Shelf ✨"),
                ("detail-Location", "Fixture Living Room 🛋 › Fixture Shelf A"),
                ("detail-Series", "Fixture Saga, 1 of 3"),
                ("detail-Condition", "Near Mint"),
                ("detail-Price paid", "12.50"),
            ] {
                assert_eq!(value(window, row), expected, "{row}");
            }
            let lent = value(window, "detail-Lent to");
            assert!(lent.starts_with("Fixture Borrower since Dec "), "{lent}");
            assert!(lent.ends_with(" days overdue)"), "{lent}");
            // Nothing of the last item stays with the next one, not even for a frame.
            select(&app, "med-game-1", cx);
            window.render_frame(cx);
            assert!(window.try_find("detail-review").is_none());
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("detail-title").value(), Some("Fixture Game"));
            assert_eq!(stars(window), 0);
            for absent in [
                "detail-rating",
                "detail-critic",
                "detail-review",
                "detail-description",
                "detail-Format",
                "detail-sources",
                "clear-rating",
                "detail-Tags",
                "detail-Lent to",
            ] {
                assert!(window.try_find(absent).is_none(), "{absent}");
            }
            assert!(window.try_find("detail-Barcode").is_some());
            window.click("view-grid", cx);
        });
        // The grid's cards show the same panel, and rate as the table's rows do.
        turn(cx, handle, |window, cx| {
            let card = (0..6usize)
                .find(|&ix| card_label(window, ix).contains("Café"))
                .unwrap();
            window.click(("card", card), cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "detail-critic"), "87.0/100 fixture");
            assert_eq!(stars(window), 4);
            window.click(("rate", 4usize), cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(value(window, "detail-rating"), "5.0");
            assert!(window.find("grid").visible());
        });
    }

    #[gpui_kit::test]
    fn loans_have_a_line_each(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            "UPDATE borrowers SET name = 'A';
             UPDATE loans SET lent_at = 1765000000000, due_at = NULL, returned_at = NULL;
             INSERT INTO loans (id, media_item_id, borrower_id, lent_at, updated_at)
             VALUES ('loan-3', 'med-book-1', 'bor-1', 1765000000000, 1);",
        );
        // Wide enough for both on one line, so that only a line break can part them.
        std::fs::write(
            data.join("settings.json"),
            r#"{"version":1,"settings":{"detail_panel_width":600}}"#,
        )
        .unwrap();
        let (handle, app) = mount_source(cx, Source::Library(data));
        cx.simulate_window_resize(handle.into(), size(px(1600.), px(900.)));
        cx.run_until_parked();
        assert!(detail_width(cx, handle) > 500.);
        let height = |id: &str, cx: &mut TestAppContext| {
            turn(cx, handle, |_, cx| select(&app, id, cx));
            let mut height = px(0.);
            turn(cx, handle, |window, _| {
                height = window.find("detail-Lent to").bounds().size.height;
            });
            height
        };
        let one = height("med-film-1", cx);
        let two = height("med-book-1", cx);
        assert!(two > one * 1.9, "{one:?} {two:?}");
    }

    /// The Tags dialog of an imported library's film, which has "favourite ⭐".
    fn tags_of_the_film(
        cx: &mut TestAppContext,
        data: &std::path::Path,
    ) -> WindowHandle<base::Root> {
        let (handle, app) = mount_source(cx, Source::Library(data.to_path_buf()));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| select(&app, "med-film-1", cx));
        turn(cx, handle, |window, cx| window.click("edit-tags", cx));
        turn(cx, handle, |_, _| {});
        handle
    }

    fn tag(what: &str, id: &str) -> SharedString {
        format!("tag-{what}-{id}").into()
    }

    /// The live tags of the film, by name.
    fn tags_stored(data: &std::path::Path) -> String {
        let sql = "SELECT group_concat(name, '|') FROM (SELECT t.name FROM media_item_tags i
                   JOIN tags t ON t.id = i.tag_id AND t.deleted = 0
                   WHERE i.media_item_id = 'med-film-1' AND i.deleted = 0 ORDER BY t.name)";
        stored(data, sql).remove(0)
    }

    #[gpui_kit::test]
    fn tags_are_switched_on_and_off_and_new_ones_added(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let handle = tags_of_the_film(cx, &data);
        turn(cx, handle, |window, cx| {
            let (fav, watch) = (tag("on", "tag-fav"), tag("on", "tag-watch"));
            assert_eq!(window.find("new-tag").focused(), Some(true));
            assert_eq!(window.find(fav.clone()).checked(), Some(true));
            assert_eq!(
                window.find(fav.clone()).label(),
                Some("favourite ⭐, on 2 items")
            );
            assert_eq!(window.find(watch.clone()).checked(), Some(false));
            assert_eq!(
                window.find(watch.clone()).label(),
                Some("to-watch, on 1 item")
            );
            assert!(window.try_find(tag("on", "tag-old")).is_none(), "deleted");
            window.click(watch, cx);
        });
        assert_eq!(tags_stored(&data), "favourite ⭐|to-watch");
        turn(cx, handle, |window, cx| {
            let watch = tag("on", "tag-watch");
            assert_eq!(window.find(watch.clone()).checked(), Some(true));
            assert_eq!(window.find(watch).label(), Some("to-watch, on 2 items"));
            assert_eq!(value(window, "detail-Tags"), "favourite ⭐, to-watch");
            window.click(tag("on", "tag-fav"), cx);
        });
        assert_eq!(tags_stored(&data), "to-watch");
        // Enter adds, and so does the button. The field is ready for the next.
        turn(cx, handle, |window, cx| {
            window.click("new-tag", cx);
            window.input("  Gift ", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "new-tag"), "");
            assert_eq!(window.find("new-tag").focused(), Some(true));
            window.press("enter", cx);
            window.input("   ", cx);
            window.click("add-tag", cx);
        });
        assert_eq!(tags_stored(&data), "Gift|to-watch", "nothing adds nothing");
        turn(cx, handle, |window, cx| {
            replace(window, "new-tag", "favourite ⭐", cx);
            window.click("add-tag", cx);
        });
        assert_eq!(tags_stored(&data), "Gift|favourite ⭐|to-watch");
        turn(cx, handle, |window, cx| window.click("tags-done", cx));
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("new-tag").is_none());
            assert_eq!(value(window, "detail-Tags"), "favourite ⭐, Gift, to-watch");
        });
    }

    #[gpui_kit::test]
    fn a_tag_is_renamed_and_deleted_after_a_question(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let handle = tags_of_the_film(cx, &data);
        let name = "SELECT name FROM tags WHERE id = 'tag-fav'";
        turn(cx, handle, |window, cx| {
            window.click(tag("rename", "tag-fav"), cx)
        });
        let rename = |text: &str, cx: &mut TestAppContext| {
            turn(cx, handle, |window, cx| {
                replace(window, "tag-name", text, cx);
                window.press("enter", cx);
            });
            turn(cx, handle, |_, _| {});
        };
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("tag-name").focused(), Some(true));
            assert_eq!(value(window, "tag-name"), "favourite ⭐");
        });
        for (text, said) in [
            ("to-watch", "Another tag has that name."),
            (
                "retired",
                "A deleted tag has that name. Add a tag with the name to bring that one back.",
            ),
            (" ", "Enter a name for the tag."),
        ] {
            rename(text, cx);
            turn(cx, handle, |window, _| {
                assert_eq!(window.find("tags-error").label(), Some(said));
                assert!(window.try_find("tag-name").is_some(), "to be corrected");
            });
            assert_eq!(stored(&data, name), ["favourite ⭐"]);
        }
        rename("Best", cx);
        assert_eq!(stored(&data, name), ["Best"]);
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("tags-error").is_none());
            assert!(window.try_find("tag-name").is_none());
            assert_eq!(window.find("new-tag").focused(), Some(true));
            assert_eq!(value(window, "detail-Tags"), "Best");
            window.click(tag("delete", "tag-fav"), cx);
        });
        let deleted = "SELECT CAST(deleted AS TEXT) FROM tags WHERE id = 'tag-fav'";
        turn(cx, handle, |window, cx| {
            let said = "Delete “Best”? It is taken off 2 items.";
            assert_eq!(window.find("tag-question").label(), Some(said));
            // The question has the focus, so that a second Space or Enter answers nothing.
            window.press("space", cx);
            window.press("enter", cx);
            window.click("tag-keep", cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("tag-question").is_none());
            assert_eq!(stored(&data, deleted), ["0"]);
            window.click(tag("delete", "tag-fav"), cx);
        });
        turn(cx, handle, |window, cx| window.click("tag-delete-yes", cx));
        assert_eq!(stored(&data, deleted), ["1"]);
        turn(cx, handle, |window, _| {
            assert!(window.try_find(tag("on", "tag-fav")).is_none());
            assert!(window.try_find("detail-Tags").is_none());
            assert_eq!(window.find("new-tag").focused(), Some(true));
        });
    }

    #[gpui_kit::test]
    fn enter_while_composing_saves_no_tag(cx: &mut TestAppContext) {
        use gpui_kit::{ElementInputHandler, test::TestInput};
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| select(&app, "med-film-1", cx));
        let mut tags = None;
        turn(cx, handle, |window, cx| {
            tags = app.update(cx, |app, cx| app.open_tags(window, cx));
        });
        let tags = tags.unwrap();
        for id in ["new-tag", "tag-name"] {
            if id == "tag-name" {
                turn(cx, handle, |window, cx| {
                    window.click(tag("rename", "tag-fav"), cx)
                });
            }
            turn(cx, handle, |window, cx| {
                let field = match &tags.read(cx).open {
                    Some(Open::Rename(_, name)) => name.clone(),
                    _ => tags.read(cx).name.clone(),
                };
                let bounds = window.find(id).bounds();
                TestInput::new(ElementInputHandler::new(bounds, field.clone()), window)
                    .compose_text(None, "せん", None, cx);
                assert!(field.read(cx).is_composing());
                window.press("enter", cx);
            });
            cx.executor().advance_clock(SECOND);
            turn(cx, handle, |window, _| {
                assert!(window.try_find(id).is_some(), "{id} is still open");
            });
            assert_eq!(tags_stored(&data), "favourite ⭐", "{id}");
        }
    }

    #[gpui_kit::test]
    fn two_quick_clicks_change_two_tags_and_the_list_keeps_its_place(cx: &mut TestAppContext) {
        let tmp = long_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            "INSERT INTO tags (id, name, updated_at) VALUES ('a', 'A', 1), ('b', 'B', 1)",
        );
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            // The selected item is scrolled out of view.
            app.update(cx, |app, cx| {
                app.table.update(cx, |table, cx| {
                    table.set_selected_row(200, cx);
                    table.scroll_to_row(0, cx);
                })
            });
            window.render_frame(cx);
        });
        turn(cx, handle, |_, _| {});
        let seen = |cx: &mut TestAppContext| {
            cx.update(|cx| app.read(cx).table.read(cx).visible_range().rows().clone())
        };
        let before = seen(cx);
        turn(cx, handle, |window, cx| window.click("edit-tags", cx));
        turn(cx, handle, |window, cx| {
            window.click(tag("on", "a"), cx);
            window.click(tag("on", "b"), cx);
        });
        turn(cx, handle, |window, cx| {
            for id in ["a", "b"] {
                assert_eq!(window.find(tag("on", id)).checked(), Some(true), "{id}");
            }
            window.click(tag("on", "a"), cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "detail-Tags"), "B");
            window.click(tag("delete", "a"), cx);
        });
        turn(cx, handle, |window, _| {
            let said = "Delete “A”? No item has it.";
            assert_eq!(window.find("tag-question").label(), Some(said));
        });
        assert!(!before.contains(&200), "{before:?}");
        assert_eq!(seen(cx), before);
    }

    #[gpui_kit::test]
    fn a_saved_tag_wipes_neither_the_next_name_nor_the_last_error(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            "CREATE TRIGGER fail_off BEFORE UPDATE ON media_item_tags
             WHEN NEW.deleted = 1 BEGIN SELECT RAISE(ABORT, 'broken'); END;",
        );
        let handle = tags_of_the_film(cx, &data);
        turn(cx, handle, |window, cx| {
            window.input("Gift", cx);
            window.press("enter", cx);
            window.input("s to give", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "new-tag"), "Gifts to give");
            window.click(tag("on", "tag-fav"), cx);
            window.click(tag("on", "tag-watch"), cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(tags_stored(&data), "Gift|favourite ⭐|to-watch");
            assert!(window.try_find("tags-error").is_some(), "the first failed");
            window.click("add-tag", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("tags-error").is_none());
        });
    }

    #[gpui_kit::test]
    fn a_tag_that_fails_after_the_dialog_is_closed_is_said_in_the_window(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let handle = tags_of_the_film(cx, &data);
        in_library(
            &data,
            "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log
             BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
        );
        turn(cx, handle, |window, cx| {
            window.click(tag("on", "tag-watch"), cx);
            window.click("tags-done", cx);
            window.render_frame(cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("tags-done").is_none());
            let said = label(window, "write-error").unwrap_or_default();
            assert!(said.starts_with("The tag couldn't be saved: "), "{said}");
        });
    }

    #[gpui_kit::test]
    fn a_tag_that_cannot_be_saved_says_so_and_the_log_has_no_names(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log WHEN NEW.operation <> 'update'
             BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
        );
        let (log, _guard) = crate::logging::tests::capture();
        let handle = tags_of_the_film(cx, &data);
        turn(cx, handle, |window, cx| {
            window.input("Hunter", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            let said = window.find("tags-error").label().unwrap().to_string();
            assert!(said.starts_with("The tag couldn't be saved: "), "{said}");
            assert_eq!(value(window, "new-tag"), "Hunter", "nothing typed is lost");
            window.click(tag("rename", "tag-fav"), cx);
        });
        turn(cx, handle, |window, cx| {
            replace(window, "tag-name", "Hunters", cx);
            window.click("tag-save", cx);
        });
        turn(cx, handle, |_, _| {});
        assert_eq!(tags_stored(&data), "Hunters");
        let lines = log.own_lines();
        let lines: Vec<_> = lines.iter().filter(|line| line.contains(" tag")).collect();
        assert_eq!(
            lines,
            [
                "ERROR rusty_media_scanner::collection_table: a tag couldn't be saved change=add item=med-film-1 error=SQLite error 1811 (constraint failed)",
                "INFO rusty_media_scanner::collection_table: a tag was saved change=rename tag=tag-fav",
            ]
        );
        assert!(!log.text().contains("Hunter"));
    }

    #[gpui_kit::test]
    fn tags_work_from_the_keyboard_in_a_small_window_at_large_text(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40)
             INSERT INTO tags (id, name, updated_at)
             SELECT 't' || i, printf('A tag with a rather long name, number %02d', i), 1 FROM n",
        );
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        turn(cx, handle, |_, cx| select(&app, "med-film-1", cx));
        turn(cx, handle, |window, cx| {
            tab_to(window, "edit-tags", cx);
            window.press("space", cx);
        });
        turn(cx, handle, |_, _| {});
        turn(cx, handle, |window, cx| {
            tab_to(window, tag("on", "tag-watch"), cx)
        });
        turn(cx, handle, |window, cx| {
            let row = window.find(tag("on", "tag-watch"));
            let done = window.find("tags-done");
            assert!(row.visible() && row.bounds().bottom() <= done.bounds().top());
            assert!(done.visible() && done.bounds().bottom() <= px(500.));
            for what in ["rename", "delete"] {
                let button = window.find(tag(what, "tag-watch"));
                assert!(button.visible(), "{what}");
                assert!(button.bounds().right() <= px(800.), "{what}");
            }
            window.press("space", cx);
        });
        turn(cx, handle, |window, cx| {
            let row = window.find(tag("on", "tag-watch"));
            assert_eq!(row.checked(), Some(true));
            assert_eq!(row.focused(), Some(true), "it keeps the focus");
            window.press("enter", cx);
        });
        assert_eq!(
            tags_stored(&data),
            "favourite ⭐",
            "Enter switched it off again"
        );
        turn(cx, handle, |window, cx| {
            tab_to(window, tag("delete", "tag-watch"), cx);
            window.press("space", cx);
        });
        turn(cx, handle, |window, cx| {
            window.press("tab", cx);
            window.render_frame(cx);
            assert_eq!(window.find("tag-keep").focused(), Some(true));
            window.press("space", cx);
        });
        turn(cx, handle, |window, cx| window.press("escape", cx));
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("tags-done").is_none());
        });
    }

    /// The Shelves dialog of an imported library's book, which was on "Fixture Shelf ✨".
    fn shelves_of_the_book(
        cx: &mut TestAppContext,
        data: &std::path::Path,
    ) -> (WindowHandle<base::Root>, Entity<CatalogueApp>) {
        let (handle, app) = mount_source(cx, Source::Library(data.to_path_buf()));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| select(&app, "med-book-1", cx));
        turn(cx, handle, |window, cx| window.click("edit-shelves", cx));
        turn(cx, handle, |_, _| {});
        (handle, app)
    }

    /// Where the book is, as "shelf position".
    fn shelves_stored(data: &std::path::Path) -> String {
        let sql = "SELECT coalesce(group_concat(said, '|'), '') FROM (
                       SELECT s.name || ' ' || i.position AS said FROM shelf_items i
                       JOIN shelves s ON s.id = i.shelf_id AND s.deleted = 0
                       WHERE i.media_item_id = 'med-book-1' AND i.deleted = 0 ORDER BY s.name)";
        stored(data, sql).remove(0)
    }

    #[gpui_kit::test]
    fn an_item_is_put_on_shelves_and_taken_off(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = shelves_of_the_book(cx, &data);
        let loads = |cx: &mut TestAppContext| {
            cx.update(|cx| app.read(cx).table.read(cx).delegate().loads())
        };
        let before = loads(cx);
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("new-shelf").focused(), Some(true));
            let main = window.find("shelf-on-shelf-main");
            assert_eq!(main.checked(), Some(false));
            assert_eq!(main.label(), Some("Fixture Shelf ✨, has 2 items"));
            assert!(window.try_find("shelf-on-shelf-old").is_none(), "deleted");
            assert!(window.try_find("detail-Shelves").is_none());
            window.click("shelf-on-shelf-main", cx);
        });
        assert_eq!(shelves_stored(&data), "Fixture Shelf ✨ 3", "at the end");
        turn(cx, handle, |window, cx| {
            let main = window.find("shelf-on-shelf-main");
            assert_eq!(main.checked(), Some(true));
            assert_eq!(main.label(), Some("Fixture Shelf ✨, has 3 items"));
            assert_eq!(value(window, "detail-Shelves"), "Fixture Shelf ✨");
            // Enter adds, and so does the button. The field is ready for the next.
            window.click("new-shelf", cx);
            window.input("  Hall ", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "new-shelf"), "");
            assert_eq!(window.find("new-shelf").focused(), Some(true));
            window.press("enter", cx);
            window.input("   ", cx);
            window.click("add-shelf", cx);
        });
        assert_eq!(shelves_stored(&data), "Fixture Shelf ✨ 3|Hall 0");
        turn(cx, handle, |window, cx| {
            replace(window, "new-shelf", "Attic", cx);
            window.click("add-shelf", cx);
            window.click("shelf-on-shelf-main", cx);
        });
        assert_eq!(shelves_stored(&data), "Attic 0|Hall 0");
        turn(cx, handle, |window, cx| window.click("shelves-done", cx));
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("new-shelf").is_none());
            assert_eq!(value(window, "detail-Shelves"), "Attic, Hall");
        });
        // Nothing the list shows has changed, so the library isn't read again.
        assert_eq!(loads(cx), before);
    }

    #[gpui_kit::test]
    fn a_shelf_that_cannot_be_saved_says_so_and_the_log_has_no_names(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (logged, _guard) = crate::logging::tests::capture();
        let (handle, _) = shelves_of_the_book(cx, &data);
        turn(cx, handle, |window, cx| {
            window.input("Secret hall", cx);
            window.click("add-shelf", cx);
        });
        turn(cx, handle, |_, _| {});
        in_library(
            &data,
            "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log
             BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
        );
        turn(cx, handle, |window, cx| {
            window.input("Secret attic", cx);
            window.click("add-shelf", cx);
        });
        turn(cx, handle, |window, cx| {
            let said = window.find("shelves-error").label().unwrap().to_string();
            assert!(said.starts_with("The shelf couldn't be saved: "), "{said}");
            assert_eq!(value(window, "new-shelf"), "Secret attic", "to try again");
            // One that fails after the dialog has closed is said in the window.
            window.click("shelf-on-shelf-main", cx);
            window.click("shelves-done", cx);
            window.render_frame(cx);
        });
        assert_eq!(shelves_stored(&data), "Secret hall 0");
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("shelves-done").is_none());
            let said = label(window, "write-error").unwrap_or_default();
            assert!(said.starts_with("The shelf couldn't be saved: "), "{said}");
        });
        let log = logged.lines().join("\n");
        assert!(log.contains("a shelf was saved"), "{log}");
        assert!(
            log.contains("med-book-1") && log.contains("shelf-main"),
            "{log}"
        );
        assert!(
            !log.contains("Secret") && !log.contains("log unavailable"),
            "{log}"
        );
    }

    #[gpui_kit::test]
    fn an_item_deleted_meanwhile_goes_on_no_shelf(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(&data, "UPDATE shelves SET deleted = 1");
        let (handle, _) = shelves_of_the_book(cx, &data);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("no-shelves").is_some());
        });
        in_library(
            &data,
            "UPDATE media_items SET deleted = 1 WHERE id = 'med-book-1'",
        );
        turn(cx, handle, |window, cx| {
            window.input("Hall", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, _| {
            let said = "The item couldn't be put on the shelf: it is no longer in your library.";
            assert_eq!(window.find("shelves-error").label(), Some(said));
        });
        assert_eq!(
            stored(
                &data,
                "SELECT CAST(count(*) AS TEXT) FROM shelves WHERE deleted = 0"
            ),
            ["0"]
        );
    }

    #[gpui_kit::test]
    fn shelves_work_from_the_keyboard_in_a_small_window_at_large_text(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40)
             INSERT INTO shelves (id, name, updated_at)
             SELECT 's' || i, printf('A shelf with a rather long name, number %02d', i), 1 FROM n",
        );
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        turn(cx, handle, |_, cx| select(&app, "med-book-1", cx));
        turn(cx, handle, |window, cx| {
            tab_to(window, "edit-shelves", cx);
            window.render_frame(cx);
            assert!(window.find("delete-item").bounds().right() <= px(800.));
            window.press("space", cx);
        });
        turn(cx, handle, |_, _| {});
        turn(cx, handle, |window, cx| {
            tab_to(window, "shelf-on-shelf-main", cx)
        });
        turn(cx, handle, |window, cx| {
            let row = window.find("shelf-on-shelf-main");
            let done = window.find("shelves-done");
            assert!(row.visible() && row.bounds().bottom() <= done.bounds().top());
            assert!(row.bounds().right() <= px(800.));
            assert!(done.visible() && done.bounds().bottom() <= px(500.));
            window.press("space", cx);
        });
        turn(cx, handle, |window, cx| {
            let row = window.find("shelf-on-shelf-main");
            assert_eq!(row.checked(), Some(true));
            assert_eq!(row.focused(), Some(true), "it keeps the focus");
            window.press("escape", cx);
        });
        assert_eq!(shelves_stored(&data), "Fixture Shelf ✨ 3");
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("shelves-done").is_none());
        });
    }

    #[gpui_kit::test]
    fn a_shelf_that_fails_wipes_no_next_name_and_its_error_goes_with_the_next(
        cx: &mut TestAppContext,
    ) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            "CREATE TRIGGER fail_hall BEFORE INSERT ON shelves
             WHEN NEW.name = 'Hall' BEGIN SELECT RAISE(ABORT, 'broken'); END;",
        );
        let (handle, _) = shelves_of_the_book(cx, &data);
        turn(cx, handle, |window, cx| {
            window.input("Hall", cx);
            window.press("enter", cx);
            window.input("Attic", cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("shelves-error").is_some());
            assert_eq!(value(window, "new-shelf"), "Attic");
            window.press("enter", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("shelves-error").is_none());
        });
        assert_eq!(shelves_stored(&data), "Attic 0");
    }

    #[gpui_kit::test]
    fn enter_while_composing_makes_no_shelf(cx: &mut TestAppContext) {
        use gpui_kit::{ElementInputHandler, test::TestInput};
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| select(&app, "med-book-1", cx));
        let mut shelves = None;
        turn(cx, handle, |window, cx| {
            shelves = app.update(cx, |app, cx| app.open_shelves_of(window, cx));
        });
        let field = shelves
            .unwrap()
            .read_with(cx, |shelves, _| shelves.name.clone());
        turn(cx, handle, |window, cx| {
            let bounds = window.find("new-shelf").bounds();
            TestInput::new(ElementInputHandler::new(bounds, field.clone()), window)
                .compose_text(None, "せん", None, cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |_, _| {});
        assert_eq!(shelves_stored(&data), "");
    }

    /// The Shelves screen of an imported library, with a shelf "Hall" of four items.
    fn shelves_screen(
        cx: &mut TestAppContext,
        data: &std::path::Path,
    ) -> (WindowHandle<base::Root>, Entity<CatalogueApp>) {
        in_library(
            data,
            "INSERT INTO shelves (id, name, description, updated_at) VALUES ('hall', 'Hall', 'By the door', 1);
             INSERT INTO shelf_items (shelf_id, media_item_id, position, updated_at) VALUES
             ('hall', 'med-book-1', 0, 1), ('hall', 'med-tv-1', 1, 1),
             ('hall', 'med-game-1', 2, 1), ('hall', 'med-film-1', 3, 1)",
        );
        let (handle, app) = mount_source(cx, Source::Library(data.to_path_buf()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-shelves", cx));
        turn(cx, handle, |window, cx| window.click("shelf-hall", cx));
        (handle, app)
    }

    /// The items the screen shows, by the first word that tells them apart, and which is chosen.
    fn on_screen(window: &gpui_kit::Window) -> String {
        let names = [
            ("Novel", "book"),
            ("Series", "tv"),
            ("Fixture Game", "game"),
            ("Café", "film"),
        ];
        (0..9usize)
            .map_while(|ix| window.try_find(("shelf-item", ix)))
            .map(|row| {
                let label = row.label().unwrap_or_default().to_string();
                let name = names.iter().find(|(text, _)| label.contains(text));
                let name = name.unwrap_or_else(|| panic!("{label}")).1;
                match row.selected() {
                    Some(true) => format!("[{name}]"),
                    _ => name.to_string(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The items stored on "Hall", as "position item".
    fn hall_stored(data: &std::path::Path) -> String {
        let sql = "SELECT coalesce(group_concat(said, ' '), '') FROM (
                       SELECT position || substr(media_item_id, 5) AS said FROM shelf_items
                       WHERE shelf_id = 'hall' AND deleted = 0 ORDER BY position)";
        stored(data, sql).remove(0)
    }

    #[gpui_kit::test]
    fn the_shelves_screen_shows_each_shelf_with_its_items_in_order(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = shelves_screen(cx, &data);
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "main-title"), "Shelves");
            assert!(window.try_find("search").is_none());
            assert!(window.try_find("detail-panel").is_none());
            let hall = window.find("shelf-hall");
            assert_eq!(hall.label(), Some("Hall, 4 items"));
            assert_eq!(hall.checked(), Some(true));
            assert!(window.try_find("shelf-shelf-old").is_none(), "deleted");
            assert_eq!(value(window, "shelf-title"), "Hall");
            assert_eq!(value(window, "shelf-about"), "By the door");
            // Beside the shelf's name, away from what is done with an item.
            let delete = window.find("delete-shelf").bounds();
            assert!(delete.bottom() <= window.find("item-off").bounds().top());
            // One on the wishlist is on the shelf too, and says so.
            assert_eq!(on_screen(window), "book tv game film");
            let label = |ix: usize| window.find(("shelf-item", ix)).label().map(str::to_string);
            assert_eq!(label(1).unwrap(), "Fixture Series 📺 · TV · Wishlist");
            assert_eq!(
                label(3).unwrap(),
                "Fixture Film 千と千尋 Café · Film · 2001"
            );
            // This one is on both shelves, but was chosen on one.
            window.click(("shelf-item", 3usize), cx);
            window.click("shelf-shelf-main", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("shelf-empty").is_none(),
                "it isn't read yet"
            );
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "shelf-title"), "Fixture Shelf ✨");
            assert_eq!(on_screen(window), "film game");
            window.click("filter-all", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "main-title"), "Your collection");
            assert!(window.try_find("shelf-items").is_none());
            // The shelf that was open is open still.
            window.click("open-shelves", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "shelf-title"), "Fixture Shelf ✨");
            assert_eq!(window.find("shelf-items").focused(), Some(true));
            window.click("open-scan", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "main-title"), "Scan");
            window.click("open-shelves", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "main-title"), "Shelves");
            window.press("secondary-f", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(value(window, "main-title"), "Your collection");
            assert_eq!(window.find("search").focused(), Some(true));
        });
    }

    #[gpui_kit::test]
    fn an_item_is_moved_on_its_shelf_by_keys_and_by_buttons_and_stays_there(
        cx: &mut TestAppContext,
    ) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = shelves_screen(cx, &data);
        let version = |cx: &mut TestAppContext| {
            cx.update(|cx| app.read(cx).table.read(cx).delegate().details_version())
        };
        let before = version(cx);
        turn(cx, handle, |window, cx| {
            // Nothing is chosen yet, so nothing moves.
            window.press("alt-down", cx);
            assert_eq!(on_screen(window), "book tv game film");
            window.press("down", cx);
            assert_eq!(on_screen(window), "[book] tv game film");
            window.press("up", cx);
            window.press("alt-up", cx);
            assert_eq!(on_screen(window), "[book] tv game film");
            // As fast as a key repeats: each is shown at once, and all are saved in turn.
            window.press("alt-down", cx);
            assert_eq!(on_screen(window), "tv [book] game film");
            window.press("alt-down", cx);
            window.press("alt-down", cx);
            window.press("alt-down", cx);
            assert_eq!(on_screen(window), "tv game film [book]");
            window.press("alt-up", cx);
        });
        assert_eq!(hall_stored(&data), "0tv-1 1game-1 2book-1 3film-1");
        turn(cx, handle, |window, cx| {
            assert_eq!(on_screen(window), "tv game [book] film");
            window.press("end", cx);
            assert_eq!(on_screen(window), "tv game book [film]");
            window.press("home", cx);
            window.press("down", cx);
            window.click("item-up", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(on_screen(window), "[game] tv book film");
            window.click("item-down", cx);
            window.click("item-down", cx);
            window.click(("shelf-item", 3usize), cx);
            window.click("item-up", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(on_screen(window), "tv book [film] game");
        });
        assert_eq!(hall_stored(&data), "0tv-1 1book-1 2film-1 3game-1");
        assert_eq!(
            version(cx),
            before,
            "neither the library nor the details are read again"
        );
        // The order is there after a restart.
        let (handle, _) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-shelves", cx));
        turn(cx, handle, |window, cx| window.click("shelf-hall", cx));
        turn(cx, handle, |window, _| {
            assert_eq!(on_screen(window), "tv book film game");
        });
    }

    /// Whatever order the threads work in, what was moved never jumps back while it is being saved.
    #[gpui_kit::test(iterations = 6)]
    fn a_late_read_never_undoes_a_move(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = shelves_screen(cx, &data);
        let shelves = app.read_with(cx, |app, _| app.shelves.clone());
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        turn(cx, handle, |window, cx| {
            window.press("down", cx);
            // A read is under way when it is moved, and another change to the library comes between.
            window.click("shelf-hall", cx);
            window.press("alt-down", cx);
            window.press("alt-down", cx);
            window.press("alt-down", cx);
            let orders = seen.clone();
            cx.observe(&shelves, move |shelves, cx| {
                orders.borrow_mut().push(shelves.read(cx).order().join(" "));
            })
            .detach();
            let rating = Change::Rate {
                id: "med-film-3".into(),
                rating: Some(4.),
            };
            app.update(cx, |app, cx| app.change(rating, cx));
        });
        let moved = "med-tv-1 med-game-1 med-film-1 med-book-1";
        assert!(!seen.borrow().is_empty());
        for order in seen.borrow().iter() {
            assert_eq!(order, moved);
        }
        assert_eq!(hall_stored(&data), "0tv-1 1game-1 2film-1 3book-1");
    }

    #[gpui_kit::test]
    fn a_scan_left_for_another_screen_is_looked_up_nowhere(cx: &mut TestAppContext) {
        for screen in ["open-shelves", "open-locations"] {
            let tmp = imported_library();
            let data = tmp.path().join("data");
            let (handle, app) = scanning(cx, &data);
            let asked = answer_lookups(cx, &app, one_release);
            look_up_online(cx, handle);
            // Enter reaches the screen when its update ends, so leaving is an update of its own.
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.input("4006381333931", cx);
                window.press("enter", cx);
            })
            .unwrap();
            turn(cx, handle, |window, cx| window.click(screen, cx));
            turn(cx, handle, |_, _| {});
            assert!(asked.lock().unwrap().is_empty());
            // Stayed for, it is.
            turn(cx, handle, |window, cx| window.click("open-scan", cx));
            scan(cx, handle, "4006381333948");
            assert!(!asked.lock().unwrap().is_empty());
        }
    }

    #[gpui_kit::test]
    fn quitting_waits_for_the_moves_that_are_shown_already(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = shelves_screen(cx, &data);
        cx.update_window(handle.into(), |_, window, cx| {
            window.press("down", cx);
            window.press("alt-down", cx);
            window.press("alt-down", cx);
            window.press("alt-down", cx);
            window.press("secondary-q", cx);
            let kept = app.update(cx, |app, cx| !app.may_close(window, cx));
            assert!(kept, "they are still being saved");
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!is_open(cx, handle), "it closes once they are");
        assert_eq!(hall_stored(&data), "0tv-1 1game-1 2film-1 3book-1");
    }

    #[gpui_kit::test]
    fn a_move_that_fails_is_said_wherever_you_are_and_keeps_the_window(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = shelves_screen(cx, &data);
        in_library(
            &data,
            "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log
             BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
        );
        for quits in [false, true] {
            turn(cx, handle, |window, cx| {
                window.press("down", cx);
                window.press("alt-down", cx);
                window.click("filter-all", cx);
                if quits {
                    window.press("secondary-q", cx);
                }
            });
            assert!(is_open(cx, handle), "it has something to say");
            turn(cx, handle, |window, cx| {
                let said = label(window, "write-error").unwrap();
                assert!(said.starts_with("The shelf couldn't be saved: "), "{said}");
                window.click("open-shelves", cx);
                window.render_frame(cx);
                window.click("dismiss-error", cx);
            });
            // It was said, so it isn't said again.
            turn(cx, handle, |window, _| {
                assert_eq!(window.find("shelf-items").focused(), Some(true));
                assert!(window.try_find("shelves-failed").is_none());
                assert!(
                    on_screen(window)
                        .replace(['[', ']'], "")
                        .eq("book tv game film")
                );
            });
        }
        assert!(may_close(cx, handle));
    }

    #[gpui_kit::test]
    fn an_item_dragged_onto_another_takes_its_place(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = shelves_screen(cx, &data);
        let drag = |cx: &mut TestAppContext, from: usize, to: usize| {
            turn(cx, handle, |window, cx| {
                window.drag_to(("shelf-item", from), ("shelf-item", to), cx)
            });
            let mut shown = String::new();
            turn(cx, handle, |window, _| shown = on_screen(window));
            shown
        };
        // Down, up, and to either end. The one that was dragged is chosen.
        assert_eq!(drag(cx, 0, 2), "tv game [book] film");
        assert_eq!(hall_stored(&data), "0tv-1 1game-1 2book-1 3film-1");
        assert_eq!(drag(cx, 3, 1), "tv [film] game book");
        assert_eq!(drag(cx, 0, 3), "film game book [tv]");
        assert_eq!(drag(cx, 3, 0), "[tv] film game book");
        assert_eq!(hall_stored(&data), "0tv-1 1film-1 2game-1 3book-1");
        // Dropped where it was, or beside the list, it stays.
        let logged = "SELECT CAST(count(*) AS TEXT) FROM sync_log";
        let before = stored(&data, logged);
        drag(cx, 1, 1);
        turn(cx, handle, |window, cx| {
            window.drag_to(("shelf-item", 1usize), "main-title", cx)
        });
        turn(cx, handle, |window, _| {
            assert!(
                on_screen(window)
                    .replace(['[', ']'], "")
                    .eq("tv film game book")
            );
        });
        assert_eq!(stored(&data, logged), before);
    }

    #[gpui_kit::test]
    fn a_move_that_cannot_be_saved_is_undone_and_says_so(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (logged, _guard) = crate::logging::tests::capture();
        let (handle, _) = shelves_screen(cx, &data);
        in_library(
            &data,
            "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log
             BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
        );
        turn(cx, handle, |window, cx| {
            window.press("down", cx);
            window.press("alt-down", cx);
            assert_eq!(on_screen(window), "tv [book] game film");
        });
        turn(cx, handle, |window, _| {
            assert_eq!(on_screen(window), "[book] tv game film");
            let said = label(window, "shelves-failed").unwrap();
            assert!(said.starts_with("The shelf couldn't be saved: "), "{said}");
        });
        in_library(&data, "DROP TRIGGER fail_log");
        // Those after one that failed were made from an order that isn't there.
        in_library(
            &data,
            "CREATE TRIGGER fail_film BEFORE INSERT ON sync_log
             WHEN NEW.entity_id = 'hall|med-film-1'
             BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
        );
        turn(cx, handle, |window, cx| {
            window.press("end", cx);
            window.press("alt-up", cx);
            window.press("home", cx);
            window.press("alt-down", cx);
            assert_eq!(on_screen(window), "tv [book] film game");
        });
        turn(cx, handle, |window, _| {
            assert_eq!(on_screen(window), "[book] tv game film");
            assert!(window.try_find("shelves-failed").is_some());
            assert!(window.try_find("write-error").is_none(), "said once");
        });
        assert_eq!(hall_stored(&data), "0book-1 1tv-1 2game-1 3film-1");
        in_library(&data, "DROP TRIGGER fail_film");
        // One that another part of the app has taken away meanwhile.
        in_library(
            &data,
            "UPDATE media_items SET deleted = 1 WHERE id = 'med-book-1'",
        );
        turn(cx, handle, |window, cx| window.press("alt-down", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(on_screen(window), "tv game film");
            let said = "The item couldn't be moved: the shelf has changed.";
            assert_eq!(label(window, "shelves-failed").as_deref(), Some(said));
            // The next that works takes the message away.
            window.press("down", cx);
            window.press("alt-down", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(on_screen(window), "game [tv] film");
            assert!(window.try_find("shelves-failed").is_none());
        });
        // The one in the trash has its place still.
        assert_eq!(hall_stored(&data), "0book-1 1game-1 2tv-1 3film-1");
        let log = logged.lines().join("\n");
        assert!(
            log.contains("a shelf was saved change=move shelf=hall item=med-tv-1"),
            "{log}"
        );
        assert!(!log.contains("Hall") && !log.contains("Fixture"), "{log}");
        assert!(!log.contains("log unavailable"), "{log}");
    }

    #[gpui_kit::test]
    fn a_shelf_is_made_renamed_and_deleted_on_its_screen(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = shelves_screen(cx, &data);
        turn(cx, handle, |window, cx| window.click("make-shelf", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "shelf-dialog-title"), "New shelf");
            assert_eq!(window.find("shelf-name").focused(), Some(true));
            window.press("enter", cx);
            window.render_frame(cx);
            let said = "Enter a name for the shelf.";
            assert_eq!(label(window, "shelf-error").as_deref(), Some(said));
            window.input("  Attic ", cx);
            window.click("shelf-description", cx);
            window.input(" Under the roof ", cx);
            // The second changes nothing: one shelf is made.
            window.press("enter", cx);
            window.press("enter", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("shelf-name").is_none(), "closed");
            assert_eq!(value(window, "shelf-title"), "Attic", "the new one is open");
            assert_eq!(value(window, "shelf-about"), "Under the roof");
            let said = "No items on this shelf yet. To put one here, choose it in your collection and press Shelves in its details.";
            assert_eq!(value(window, "shelf-empty"), said);
            assert_eq!(window.find("shelf-items").focused(), Some(true));
            window.click("rename-shelf", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "shelf-dialog-title"), "Rename shelf");
            assert_eq!(value(window, "shelf-name"), "Attic");
            assert!(window.try_find("shelf-description").is_none());
            replace(window, "shelf-name", "Loft", cx);
            window.click("shelf-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        let shelves =
            "SELECT group_concat(name || ': ' || coalesce(description, '-'), ', ' ORDER BY name)
                       FROM shelves WHERE deleted = 0";
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "shelf-title"), "Loft");
            window.click("shelf-hall", cx);
        });
        assert_eq!(
            stored(&data, shelves),
            ["Fixture Shelf ✨: Synthetic shelf, Hall: By the door, Loft: Under the roof"]
        );
        turn(cx, handle, |window, cx| window.click("delete-shelf", cx));
        turn(cx, handle, |window, cx| {
            let said = "“Hall” will be removed. The items on it will not be deleted.";
            assert_eq!(value(window, "delete-shelf-text"), said);
            window.click("delete-shelf-cancel", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| window.click("delete-shelf", cx));
        turn(cx, handle, |window, cx| {
            window.click("delete-shelf-confirm", cx)
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("shelf-hall").is_none());
            assert_eq!(value(window, "shelf-title"), "Fixture Shelf ✨");
            assert_eq!(window.find("shelf-items").focused(), Some(true));
        });
        assert_eq!(
            stored(&data, shelves),
            ["Fixture Shelf ✨: Synthetic shelf, Loft: Under the roof"]
        );
        // The detail panel says the same, though the library wasn't read again.
        turn(cx, handle, |window, cx| window.click("rename-shelf", cx));
        turn(cx, handle, |window, cx| {
            replace(window, "shelf-name", "Lounge", cx);
            window.press("enter", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| window.click("filter-all", cx));
        turn(cx, handle, |_, cx| select(&app, "med-film-1", cx));
        turn(cx, handle, |window, _| {
            assert_eq!(value(window, "detail-Shelves"), "Lounge");
        });
    }

    #[gpui_kit::test]
    fn a_library_without_shelves_says_how_to_begin(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(&data, "UPDATE shelves SET deleted = 1");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-shelves", cx));
        turn(cx, handle, |window, cx| {
            let said = "No shelves yet. Create one to organise your collection!";
            assert_eq!(value(window, "shelves-empty"), said);
            assert!(window.try_find("rename-shelf").is_none());
            window.click("make-shelf", cx);
        });
        in_library(
            &data,
            "CREATE TRIGGER fail_attic BEFORE INSERT ON shelves
             WHEN NEW.name = 'Attic' BEGIN SELECT RAISE(ABORT, 'broken'); END;",
        );
        turn(cx, handle, |window, cx| {
            window.input("Attic", cx);
            window.press("enter", cx);
            // It stays until that is saved, so that there is somewhere to say if it fails.
            window.press("escape", cx);
            window.click("shelf-cancel", cx);
        });
        cx.executor().advance_clock(SECOND);
        // What was typed is still there, to try again.
        turn(cx, handle, |window, cx| {
            let said = label(window, "shelf-error").unwrap();
            assert!(said.starts_with("The shelf couldn't be saved: "), "{said}");
            assert_eq!(value(window, "shelf-name"), "Attic");
            replace(window, "shelf-name", "Hall", cx);
            window.click("shelf-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("shelves-empty").is_none());
            assert_eq!(value(window, "shelf-title"), "Hall");
        });
    }

    #[gpui_kit::test]
    fn an_item_is_taken_off_or_shown_in_the_collection_from_its_shelf(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = shelves_screen(cx, &data);
        turn(cx, handle, |window, cx| {
            for button in ["item-up", "item-down", "item-off", "item-show"] {
                assert_eq!(window.find(button).disabled(), Some(true), "{button}");
            }
            assert_eq!(window.find("item-up").label(), Some("Move the item up"));
            assert_eq!(window.find("item-down").label(), Some("Move the item down"));
            window.click(("shelf-item", 1usize), cx);
        });
        turn(cx, handle, |window, cx| {
            // The collection doesn't show the wishlist.
            assert_eq!(window.find("item-show").disabled(), Some(true));
            window.click("item-off", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(on_screen(window), "book [game] film", "the next is chosen");
            assert_eq!(window.find("shelf-hall").label(), Some("Hall, 3 items"));
            window.press("end", cx);
            window.click("item-off", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(on_screen(window), "book [game]", "or the last");
        });
        assert_eq!(hall_stored(&data), "0book-1 2game-1");
        // It waits its turn after the moves, and is shown at once like them.
        turn(cx, handle, |window, cx| {
            window.press("alt-up", cx);
            window.press("alt-down", cx);
            window.press("alt-up", cx);
            window.click("item-off", cx);
            window.render_frame(cx);
            assert_eq!(on_screen(window), "[book]");
        });
        assert_eq!(hall_stored(&data), "1book-1");
        in_library(
            &data,
            "UPDATE shelf_items SET deleted = 0, position = 2
             WHERE shelf_id = 'hall' AND media_item_id = 'med-game-1'",
        );
        turn(cx, handle, |window, cx| window.click("shelf-hall", cx));
        turn(cx, handle, |window, cx| {
            window.click(("shelf-item", 1usize), cx)
        });
        // Whatever hid it in the collection is cleared.
        turn(cx, handle, |window, cx| window.click("filter-Music", cx));
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.input("album", cx);
        });
        turn(cx, handle, |window, cx| window.click("open-shelves", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(on_screen(window), "book [game]", "chosen still");
            window.click("item-show", cx);
        });
        turn(cx, handle, |_, _| {});
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "main-title"), "Your collection");
            assert_eq!(value(window, "detail-title"), "Fixture Game");
            assert_eq!(value(window, "search"), "");
            assert_eq!(window.find("table").focused(), Some(true));
            let query = &app.read(cx).table.read(cx).delegate().query;
            assert_eq!((query.media_type, query.text.as_str()), (None, ""));
        });
    }

    #[gpui_kit::test]
    fn the_shelves_screen_follows_the_library(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = shelves_screen(cx, &data);
        let change = |cx: &mut TestAppContext, change| {
            turn(cx, handle, |_, cx| {
                app.update(cx, |app, cx| app.change(change, cx))
            });
            cx.run_until_parked();
        };
        change(cx, Change::Delete("med-game-1".into()));
        turn(cx, handle, |window, _| {
            assert_eq!(on_screen(window), "book tv film");
            assert_eq!(window.find("shelf-hall").label(), Some("Hall, 3 items"));
        });
        change(cx, Change::Restore("med-game-1".into()));
        turn(cx, handle, |window, _| {
            assert_eq!(on_screen(window), "book tv game film", "where it was");
        });
    }

    #[gpui_kit::test]
    fn the_shelves_screen_works_from_the_keyboard_in_a_small_window_at_large_text(
        cx: &mut TestAppContext,
    ) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            "INSERT INTO shelves (id, name, updated_at) VALUES ('long', 'A long shelf', 1);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60)
             INSERT INTO media_items (id, barcode, barcode_type, media_type, title, date_added, date_scanned, updated_at)
             SELECT 'n' || i, i, 'ean13', 'book', printf('A book with a rather long title, number %02d', i), 1, 1, 1 FROM n;
             INSERT INTO shelf_items (shelf_id, media_item_id, position, updated_at)
             SELECT 'long', id, CAST(barcode AS INTEGER), 1 FROM media_items WHERE id LIKE 'n%';
             INSERT INTO shelves (id, name, updated_at) VALUES ('other', 'Other', 1);
             INSERT INTO shelf_items (shelf_id, media_item_id, position, updated_at)
             SELECT 'other', media_item_id, position, 1 FROM shelf_items WHERE shelf_id = 'long'",
        );
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        turn(cx, handle, |window, cx| tab_to(window, "open-shelves", cx));
        turn(cx, handle, |window, cx| window.press("space", cx));
        turn(cx, handle, |window, cx| tab_to(window, "shelf-long", cx));
        turn(cx, handle, |window, cx| window.press("space", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("shelf-long").focused(), Some(true));
            tab_to(window, "shelf-items", cx);
            window.press("end", cx);
            window.press("alt-up", cx);
        });
        turn(cx, handle, |window, cx| {
            // It is followed, and it can be seen whole.
            let list = window.find("shelf-items").bounds();
            let last = window.find(("shelf-item", 58usize));
            assert!(last.label().unwrap().contains("number 60"));
            assert_eq!(last.selected(), Some(true));
            assert!(last.visible() && last.bounds().bottom() <= list.bottom());
            assert!(list.bottom() <= px(500.) && last.bounds().right() <= px(800.));
            window.press("pageup", cx);
            window.press("home", cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(window.find(("shelf-item", 0usize)).visible());
            window.press("pagedown", cx);
        });
        turn(cx, handle, |window, _| {
            let list = window.find("shelf-items").bounds();
            let chosen = (0..60usize)
                .filter_map(|ix| Some((ix, window.try_find(("shelf-item", ix))?)))
                .find(|(_, row)| row.selected() == Some(true));
            let (ix, row) = chosen.unwrap();
            assert!(ix > 0 && row.bounds().bottom() <= list.bottom(), "{ix}");
            for button in [
                "item-up",
                "item-down",
                "item-off",
                "item-show",
                "rename-shelf",
            ] {
                let button = window.find(button).bounds();
                assert!(button.right() <= px(800.) && button.bottom() <= list.top());
            }
        });
        // One that is moved out of view is followed.
        turn(cx, handle, |window, cx| {
            window.press("home", cx);
            for _ in 0..12 {
                window.press("alt-down", cx);
            }
        });
        turn(cx, handle, |window, cx| {
            let list = window.find("shelf-items").bounds();
            let moved = window.find(("shelf-item", 12usize));
            assert_eq!(moved.selected(), Some(true));
            assert!(moved.visible() && moved.bounds().bottom() <= list.bottom());
            tab_to(window, "shelf-other", cx);
        });
        turn(cx, handle, |window, cx| window.press("space", cx));
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("shelf-other").checked(), Some(true));
            assert!(
                window.find(("shelf-item", 0usize)).visible(),
                "from the top"
            );
        });
    }

    #[gpui_kit::test]
    fn enter_while_composing_the_name_of_a_shelf_saves_nothing(cx: &mut TestAppContext) {
        use gpui_kit::{ElementInputHandler, test::TestInput};
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = shelves_screen(cx, &data);
        turn(cx, handle, |window, cx| window.click("make-shelf", cx));
        let field = cx.update(|cx| app.read(cx).shelves.read(cx).name_field().unwrap());
        turn(cx, handle, |window, cx| {
            let bounds = window.find("shelf-name").bounds();
            TestInput::new(ElementInputHandler::new(bounds, field.clone()), window)
                .compose_text(None, "せん", None, cx);
            window.press("enter", cx);
        });
        let count = "SELECT CAST(count(*) AS TEXT) FROM shelves WHERE deleted = 0";
        assert_eq!(stored(&data, count), ["2"]);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("shelf-name").is_some());
        });
    }

    /// The Locations screen of an imported library, whose film is in "Fixture Shelf A", in "Fixture
    /// Living Room 🛋". There is an attic too, and a box with the book and the wishlist's series in it
    /// on that shelf.
    fn locations_screen(
        cx: &mut TestAppContext,
        data: &std::path::Path,
    ) -> (WindowHandle<base::Root>, Entity<CatalogueApp>) {
        in_library(
            data,
            "INSERT INTO locations (id, parent_id, name, updated_at) VALUES
             ('attic', NULL, 'Attic', 1), ('box', 'loc-shelf', 'Box', 1);
             UPDATE media_items SET location_id = 'box' WHERE id IN ('med-book-1', 'med-tv-1')",
        );
        let (handle, app) = mount_source(cx, Source::Library(data.to_path_buf()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-locations", cx));
        turn(cx, handle, |_, _| {});
        (handle, app)
    }

    /// The places that a list shows, each with its label, and the chosen one in brackets.
    fn places(window: &gpui_kit::Window, row: &'static str) -> Vec<String> {
        (0..20usize)
            .map_while(|ix| window.try_find((row, ix)))
            .map(|row| {
                let label = row.label().unwrap_or_default();
                match row.selected() {
                    Some(true) => format!("[{label}]"),
                    _ => label.to_string(),
                }
            })
            .collect()
    }

    /// The live places as they are stored, "name<parent's name", by name.
    fn places_stored(data: &std::path::Path) -> String {
        let sql = "SELECT coalesce(group_concat(said, '|'), '') FROM (
                       SELECT l.name || coalesce('<' || p.name, '') AS said FROM locations l
                       LEFT JOIN locations p ON p.id = l.parent_id
                       WHERE l.deleted = 0 ORDER BY l.name)";
        stored(data, sql).remove(0)
    }

    #[gpui_kit::test]
    fn the_locations_screen_shows_the_tree(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = locations_screen(cx, &data);
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "main-title"), "Locations");
            assert!(window.try_find("search").is_none());
            assert!(window.try_find("detail-panel").is_none());
            assert_eq!(
                places(window, "place"),
                [
                    "Attic, 0 items",
                    "Fixture Living Room 🛋, 0 items",
                    "Fixture Shelf A, in Fixture Living Room 🛋, 1 item",
                    "Box, in Fixture Shelf A, 2 items",
                ]
            );
            // How many items there are is to be seen too, where there are any.
            let counts = [0usize, 1, 2, 3]
                .map(|ix| Some(window.try_find(("place-count", ix))?.value()?.to_string()));
            assert_eq!(counts, [None, None, Some("1".into()), Some("2".into())]);
            assert_eq!(window.find("places").focused(), Some(true));
            // What needs a chosen place can't be pressed yet, so nothing opens.
            for button in ["place-inside", "place-rename", "place-move", "place-delete"] {
                assert_eq!(window.find(button).disabled(), Some(true), "{button}");
                window.click(button, cx);
                window.render_frame(cx);
                assert!(window.try_find("place-dialog-title").is_none(), "{button}");
            }
            window.press("end", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("place", 3usize)).selected(), Some(true));
            window.press("up", cx);
            window.press("up", cx);
        });
        // It is still chosen after a visit elsewhere.
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("place", 1usize)).selected(), Some(true));
            window.click("filter-all", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "main-title"), "Your collection");
            window.click("open-locations", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("place", 1usize)).selected(), Some(true));
            window.click(("place", 0usize), cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(window.find(("place", 0usize)).selected(), Some(true));
        });
        // It follows the library.
        turn(cx, handle, |_, cx| {
            app.update(cx, |app, cx| {
                app.change(Change::Delete("med-book-1".into()), cx)
            })
        });
        turn(cx, handle, |window, _| {
            assert_eq!(
                places(window, "place")[3],
                "Box, in Fixture Shelf A, 1 item"
            );
        });
    }

    #[gpui_kit::test]
    fn a_place_is_made_renamed_moved_and_deleted(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = locations_screen(cx, &data);
        let open = |cx: &mut TestAppContext, button: &'static str| {
            turn(cx, handle, |window, cx| window.click(button, cx));
            turn(cx, handle, |_, _| {});
        };
        let is_closed = |cx: &mut TestAppContext| {
            cx.executor().advance_clock(SECOND);
            turn(cx, handle, |window, _| {
                assert!(window.try_find("place-dialog-title").is_none());
                assert_eq!(window.find("places").focused(), Some(true));
            });
        };
        open(cx, "make-place");
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "place-dialog-title"), "New location");
            assert_eq!(window.find("place-name").focused(), Some(true));
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            let said = Some("Enter a name for the location.");
            assert_eq!(window.find("place-error").label(), said);
            window.input(" Shed ", cx);
            window.press("enter", cx);
            window.press("enter", cx);
        });
        is_closed(cx);
        assert_eq!(
            places_stored(&data),
            "Attic|Box<Fixture Shelf A|Fixture Living Room 🛋|Fixture Shelf A<Fixture Living Room 🛋|Shed"
        );
        // The new one is chosen, and another goes into it.
        turn(cx, handle, |window, _| {
            assert_eq!(places(window, "place").last().unwrap(), "[Shed, 0 items]");
        });
        open(cx, "place-inside");
        turn(cx, handle, |window, cx| {
            assert_eq!(
                value(window, "place-dialog-title"),
                "New location in “Shed”"
            );
            window.input("Drawer", cx);
            window.click("place-save", cx);
        });
        is_closed(cx);
        turn(cx, handle, |window, _| {
            assert_eq!(
                places(window, "place").last().unwrap(),
                "[Drawer, in Shed, 0 items]"
            );
        });
        open(cx, "place-rename");
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "place-dialog-title"), "Rename location");
            assert_eq!(value(window, "place-name"), "Drawer");
            replace(window, "place-name", "Top drawer", cx);
            window.press("enter", cx);
        });
        is_closed(cx);
        // Into the box, by the keys. What it can't go into isn't offered: here, itself.
        open(cx, "place-move");
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "place-dialog-title"), "Move “Top drawer” to");
            assert_eq!(
                places(window, "choice"),
                [
                    "Top level",
                    "Attic, 0 items",
                    "Fixture Living Room 🛋, 0 items",
                    "Fixture Shelf A, in Fixture Living Room 🛋, 1 item",
                    "Box, in Fixture Shelf A, 2 items",
                    "[Shed, 0 items]",
                ]
            );
            assert_eq!(window.find("place-choices").focused(), Some(true));
            window.press("up", cx);
            window.press("enter", cx);
        });
        is_closed(cx);
        assert_eq!(
            places_stored(&data),
            "Attic|Box<Fixture Shelf A|Fixture Living Room 🛋|Fixture Shelf A<Fixture Living Room 🛋|Shed|Top drawer<Box"
        );
        turn(cx, handle, |window, cx| {
            assert_eq!(
                places(window, "place")[4],
                "[Top drawer, in Box, 0 items]",
                "it is still chosen"
            );
            // Nor is what is in it.
            window.click(("place", 2usize), cx);
        });
        open(cx, "place-move");
        turn(cx, handle, |window, cx| {
            assert_eq!(
                places(window, "choice"),
                [
                    "Top level",
                    "Attic, 0 items",
                    "[Fixture Living Room 🛋, 0 items]",
                    "Shed, 0 items",
                ]
            );
            window.click(("choice", 0usize), cx);
            window.click("place-save", cx);
        });
        is_closed(cx);
        // What is in it moves up, and its items are nowhere.
        open(cx, "place-delete");
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "place-dialog-title"), "Delete location?");
            // Enter alone deletes nothing, because Cancel has the focus.
            assert_eq!(window.find("place-cancel").focused(), Some(true));
            window.press("enter", cx);
        });
        is_closed(cx);
        assert!(places_stored(&data).contains("Fixture Shelf A"));
        open(cx, "place-delete");
        turn(cx, handle, |window, cx| {
            assert_eq!(
                value(window, "place-text"),
                "“Fixture Shelf A” will be deleted. The location in it will move to the top level. The item in it will have no location, but it will not be deleted."
            );
            window.click("place-save", cx);
        });
        is_closed(cx);
        assert_eq!(
            places_stored(&data),
            "Attic|Box|Fixture Living Room 🛋|Shed|Top drawer<Box"
        );
        let film = "SELECT location_id FROM media_items WHERE id = 'med-film-1'";
        assert_eq!(stored(&data, film), ["NULL"]);
        // The next one is chosen.
        turn(cx, handle, |window, _| {
            assert_eq!(
                places(window, "place"),
                [
                    "Attic, 0 items",
                    "Box, 2 items",
                    "Top drawer, in Box, 0 items",
                    "[Fixture Living Room 🛋, 0 items]",
                    "Shed, 0 items",
                ]
            );
        });
    }

    #[gpui_kit::test]
    fn a_place_that_cannot_be_saved_says_so_in_its_dialog(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, app) = locations_screen(cx, &data);
        in_library(
            &data,
            "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log
             BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;",
        );
        let said = |window: &gpui_kit::Window| label(window, "place-error").unwrap();
        for button in ["make-place", "place-rename", "place-move", "place-delete"] {
            turn(cx, handle, |window, cx| {
                window.click(("place", 0usize), cx);
                window.render_frame(cx);
                window.click(button, cx);
            });
            turn(cx, handle, |window, cx| {
                match button {
                    "make-place" => window.input("Secret den", cx),
                    "place-rename" => replace(window, "place-name", "Secret den", cx),
                    "place-move" => window.click(("choice", 1usize), cx),
                    _ => {}
                }
                window.render_frame(cx);
                window.click("place-save", cx);
                // It stays while that is saved, so that there is somewhere to say if it fails.
                window.press("escape", cx);
                window.click("place-cancel", cx);
                window.click("close", cx);
            });
            cx.executor().advance_clock(SECOND);
            turn(cx, handle, |window, cx| {
                let said = said(window);
                assert!(
                    said.starts_with("The location couldn't be saved: "),
                    "{button}: {said}"
                );
                window.click("place-cancel", cx);
            });
            cx.executor().advance_clock(SECOND);
            turn(cx, handle, |window, _| {
                assert!(window.try_find("place-dialog-title").is_none(), "{button}");
            });
        }
        assert!(places_stored(&data).starts_with("Attic|Box<"));
        in_library(&data, "DROP TRIGGER fail_log");
        // One that another program deleted or moved meanwhile.
        turn(cx, handle, |window, cx| window.click("place-move", cx));
        in_library(
            &data,
            "UPDATE locations SET parent_id = 'attic' WHERE id = 'loc-root'",
        );
        turn(cx, handle, |window, cx| {
            window.click(("choice", 1usize), cx);
            window.click("place-save", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(
                said(window),
                "A location can't go into itself or into one that is in it."
            );
            window.click("place-cancel", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| window.click("place-inside", cx));
        in_library(&data, "UPDATE locations SET deleted = 1 WHERE id = 'attic'");
        turn(cx, handle, |window, cx| {
            window.input("Secret den", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(said(window), "The location is no longer in your library.");
            window.click("close", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| window.click("place-rename", cx));
        turn(cx, handle, |window, cx| {
            replace(window, "place-name", "Secret den", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(said(window), "The location is no longer in your library.");
        });
        drop(app);
        let log = log.text();
        assert!(
            log.contains("a location couldn't be saved change=rename location=attic"),
            "{log}"
        );
        for name in ["Secret", "Attic", "Fixture"] {
            assert!(!log.contains(name), "{name}: {log}");
        }
    }

    #[gpui_kit::test]
    fn a_library_without_locations_says_how_to_begin(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(&data, "UPDATE locations SET deleted = 1");
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("open-locations", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("places-empty").is_none(),
                "it isn't read yet"
            );
        });
        turn(cx, handle, |window, cx| {
            let said = "No locations yet. Make one for a room, a shelf, a box or a slot.";
            assert_eq!(value(window, "places-empty"), said);
            window.click("filter-all", cx);
        });
        turn(cx, handle, |_, cx| select(&app, "med-book-1", cx));
        turn(cx, handle, |window, cx| window.click("edit-location", cx));
        turn(cx, handle, |window, _| {
            assert_eq!(places(window, "choice"), ["[No location]"]);
            let said = "You have no locations yet. Make one with Locations, in the sidebar.";
            assert_eq!(value(window, "place-text"), said);
        });
    }

    #[gpui_kit::test]
    fn an_item_is_put_in_a_place_and_taken_out(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let where_it_is = "SELECT location_id FROM media_items WHERE id = 'med-book-1'";
        turn(cx, handle, |_, cx| select(&app, "med-book-1", cx));
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("detail-Location").is_none());
            tab_to(window, "edit-location", cx);
            window.press("space", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "place-dialog-title"), "Location");
            assert_eq!(
                places(window, "choice"),
                [
                    "[No location]",
                    "Fixture Living Room 🛋, 0 items",
                    "Fixture Shelf A, in Fixture Living Room 🛋, 1 item",
                ]
            );
            assert!(window.try_find("place-text").is_none());
            window.press("end", cx);
            window.press("enter", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(stored(&data, where_it_is), ["loc-shelf"]);
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("place-dialog-title").is_none());
            assert_eq!(
                value(window, "detail-Location"),
                "Fixture Living Room 🛋 › Fixture Shelf A"
            );
            // The focus is back where it was.
            assert_eq!(window.find("edit-location").focused(), Some(true));
            window.press("space", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("choice", 2usize)).selected(), Some(true));
            window.click(("choice", 0usize), cx);
            window.click("place-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(stored(&data, where_it_is), ["NULL"]);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("detail-Location").is_none());
        });
        // One whose place was deleted has none chosen, and then there is nothing to save.
        in_library(
            &data,
            "UPDATE media_items SET location_id = 'loc-old' WHERE id = 'med-book-1'",
        );
        turn(cx, handle, |window, cx| window.click("edit-location", cx));
        turn(cx, handle, |window, cx| {
            assert!(
                places(window, "choice")
                    .iter()
                    .all(|row| !row.starts_with('['))
            );
            window.press("enter", cx);
            window.click("place-save", cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("place-dialog-title").is_some());
            assert!(window.try_find("place-error").is_none());
            window.press("down", cx);
            window.press("enter", cx);
        });
        assert_eq!(stored(&data, where_it_is), ["NULL"]);
    }

    #[gpui_kit::test]
    fn an_item_that_goes_meanwhile_is_put_nowhere_and_that_is_said(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| select(&app, "med-book-1", cx));
        turn(cx, handle, |window, cx| window.click("edit-location", cx));
        in_library(
            &data,
            "UPDATE media_items SET deleted = 1 WHERE id = 'med-book-1'",
        );
        turn(cx, handle, |window, cx| {
            window.press("end", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, _| {
            let said =
                "The item couldn't be put there: it or the location is no longer in your library.";
            assert_eq!(label(window, "place-error").unwrap(), said);
        });
    }

    #[gpui_kit::test]
    fn locations_work_from_the_keyboard_in_a_small_window_at_large_text(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        // Forty places, each in the one before.
        in_library(
            &data,
            "UPDATE locations SET deleted = 1;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40)
             INSERT INTO locations (id, parent_id, name, updated_at)
             SELECT 'n' || i, CASE WHEN i > 1 THEN 'n' || (i - 1) END, 'Place ' || i, 1 FROM n",
        );
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        turn(cx, handle, |window, cx| {
            tab_to(window, "open-locations", cx)
        });
        turn(cx, handle, |window, cx| window.press("space", cx));
        turn(cx, handle, |window, cx| window.press("end", cx));
        turn(cx, handle, |window, cx| {
            let list = window.find("places").bounds();
            let last = window.find(("place", 39usize));
            assert_eq!(last.label(), Some("Place 40, in Place 39, 0 items"));
            assert!(last.visible() && last.bounds().bottom() <= list.bottom());
            assert!(
                list.bottom() <= px(500.) && list.size.height >= px(80.),
                "{list:?}"
            );
            // As deep as it is, there is room for its name.
            let name = window.find(("place-label", 39usize)).bounds();
            assert!(
                name.size.width >= px(100.) && name.right() <= px(800.),
                "{name:?}"
            );
            for button in [
                "make-place",
                "place-inside",
                "place-rename",
                "place-move",
                "place-delete",
            ] {
                let button = window.find(button).bounds();
                assert!(button.right() <= px(800.) && button.bottom() <= list.top());
            }
            window.press("pageup", cx);
            window.press("home", cx);
            window.press("pagedown", cx);
            tab_to(window, "place-move", cx);
            window.press("space", cx);
        });
        turn(cx, handle, |window, _| {
            for button in ["place-cancel", "place-save"] {
                let button = window.find(button);
                assert!(button.visible() && button.bounds().bottom() <= px(500.));
            }
            assert!(window.find(("choice", 0usize)).bounds().bottom() <= px(500.));
        });
        turn(cx, handle, |window, cx| window.press("escape", cx));
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| tab_to(window, "filter-all", cx));
        turn(cx, handle, |window, cx| window.press("space", cx));
        turn(cx, handle, |_, cx| select(&app, "med-book-1", cx));
        turn(cx, handle, |window, cx| tab_to(window, "edit-location", cx));
        turn(cx, handle, |window, _| {
            let button = window.find("edit-location");
            assert!(button.visible() && button.bounds().right() <= px(800.));
        });
    }

    #[gpui_kit::test]
    fn enter_while_composing_the_name_of_a_place_saves_nothing(cx: &mut TestAppContext) {
        use gpui_kit::{ElementInputHandler, test::TestInput};
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = locations_screen(cx, &data);
        let before = places_stored(&data);
        turn(cx, handle, |window, cx| window.click("make-place", cx));
        let field = cx.update(|cx| app.read(cx).locations.read(cx).name_field().unwrap());
        turn(cx, handle, |window, cx| {
            let bounds = window.find("place-name").bounds();
            TestInput::new(ElementInputHandler::new(bounds, field.clone()), window)
                .compose_text(None, "せん", None, cx);
            window.press("enter", cx);
        });
        assert_eq!(places_stored(&data), before);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("place-name").is_some());
        });
    }

    #[gpui_kit::test]
    fn the_sidebar_shows_every_kind_of_media_in_a_window_of_a_usual_size(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.simulate_window_resize(handle.into(), size(px(1024.), px(700.)));
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            let last = window.find("filter-Game");
            let below = window.find("text-size").bounds();
            assert!(last.visible() && last.bounds().bottom() <= below.top());
        });
    }

    #[gpui_kit::test]
    fn the_keys_go_back_to_the_places(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = locations_screen(cx, &data);
        turn(cx, handle, |_, cx| {
            app.update(cx, |app, cx| {
                app.table.update(cx, |table, cx| {
                    table.delegate_mut().write_failure = Some("Made up".into());
                    cx.notify();
                })
            })
        });
        turn(cx, handle, |window, cx| window.click("dismiss-error", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("places").focused(), Some(true));
            window.press("secondary-f", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(value(window, "main-title"), "Your collection");
            assert_eq!(window.find("search").focused(), Some(true));
        });
    }

    #[gpui_kit::test]
    fn the_demo_has_no_shelves_screen(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(window.try_find("open-shelves").is_none());
            assert!(window.try_find("open-locations").is_none());
        });
    }

    #[gpui_kit::test]
    fn the_demo_has_no_tags(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.press("down", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("detail-title").is_some());
            assert!(window.try_find("edit-tags").is_none());
            assert!(window.try_find("edit-shelves").is_none());
        });
    }

    #[gpui_kit::test]
    fn a_rating_is_saved_with_a_star_and_can_be_cleared(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let rating = "SELECT user_rating || '' FROM media_items WHERE id = 'med-film-1'";
        let count = "SELECT count(*) || '' FROM sync_log";
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| select(&app, "med-film-1", cx));
        turn(cx, handle, |window, cx| window.click(("rate", 2usize), cx));
        turn(cx, handle, |window, _| {
            assert_eq!(stars(window), 3);
            assert_eq!(value(window, "detail-rating"), "3.0");
            let row = (0..6usize)
                .map(|ix| window.find(("row", ix)).label().unwrap().to_string())
                .find(|row| row.contains("Café"))
                .unwrap();
            assert!(row.contains("★ 3.0"), "the table follows: {row}");
        });
        assert_eq!(stored(&data, rating), ["3.0"]);
        assert_eq!(
            log.own_lines().last().unwrap(),
            "INFO rusty_media_scanner::collection_table: item rated item=med-film-1"
        );
        assert!(!log.text().contains("Fixture"));

        // The same rating again writes nothing.
        let before = stored(&data, count);
        turn(cx, handle, |window, cx| window.click(("rate", 2usize), cx));
        assert_eq!(stored(&data, count), before);

        turn(cx, handle, |window, cx| window.click("clear-rating", cx));
        turn(cx, handle, |window, _| {
            assert_eq!(stars(window), 0);
            assert!(window.try_find("detail-rating").is_none());
            assert_eq!(window.find("table").focused(), Some(true));
        });
        assert_eq!(stored(&data, rating), ["NULL"]);
    }

    #[gpui_kit::test]
    fn ratings_work_from_the_keyboard_and_keep_the_selection(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            "UPDATE media_items SET user_rating = 2 WHERE id = 'med-game-1'",
        );
        let (handle, app) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| {
            app.update(cx, |app, cx| {
                app.sort_by(super::SortField::UserRating, true, cx)
            })
        });
        turn(cx, handle, |window, cx| {
            window.press("secondary-f", cx);
            window.press("down", cx);
        });
        // The best rated film goes below the game, and stays selected.
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "detail-rating"), "4.5");
            tab_to(window, ("rate", 0usize), cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "detail-rating"), "1.0");
            assert_eq!(app.read(cx).table.read(cx).selected_row(), Some(1));
            assert_eq!(window.find(("rate", 0usize)).focused(), Some(true));
            app.update(cx, |app, cx| {
                app.table.update(cx, |table, cx| {
                    table.delegate_mut().query.facets.min_rating = Some(1.0);
                    table.delegate_mut().request(cx);
                })
            });
        });
        // A rating that the filter leaves out: the item goes, and the keys still work.
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("2 items"));
            window.click("clear-rating", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
            assert!(window.try_find("detail-empty").is_some());
            assert_eq!(window.find("table").focused(), Some(true));
            app.update(cx, |app, cx| {
                app.table.update(cx, |table, cx| {
                    table.delegate_mut().query.facets.min_rating = Some(2.0);
                    table.delegate_mut().request(cx);
                })
            });
        });
        turn(cx, handle, |window, cx| window.press("down", cx));
        turn(cx, handle, |window, cx| {
            tab_to(window, ("rate", 0usize), cx);
            window.press("space", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("collection-status").label(), Some("0 items"));
            assert_eq!(
                window.find("table").focused(),
                Some(true),
                "the stars went away with the item, so the results have the focus"
            );
        });
    }

    #[gpui_kit::test]
    fn a_rating_or_details_that_fail_say_so(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            "CREATE TRIGGER fail_log BEFORE INSERT ON sync_log
             BEGIN SELECT RAISE(ABORT, 'log unavailable'); END;
             UPDATE media_items SET source_apis = x'ff' WHERE id = 'med-game-1';",
        );
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| select(&app, "med-film-1", cx));
        turn(cx, handle, |window, cx| window.click(("rate", 0usize), cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(
                label(window, "write-error").as_deref(),
                Some("The item couldn't be rated: log unavailable")
            );
            assert_eq!(stars(window), 4, "nothing changed");
            in_library(
                &data,
                "UPDATE media_items SET deleted = 1 WHERE id = 'med-film-1'",
            );
            window.click(("rate", 0usize), cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(
                label(window, "write-error").as_deref(),
                Some("The item couldn't be rated: it is no longer in your library.")
            );
            select(&app, "med-game-1", cx);
        });
        turn(cx, handle, |window, _| {
            let error = window.find("detail-error");
            assert_eq!(error.role(), Some(gpui_kit::Role::Alert));
            assert!(
                error
                    .label()
                    .unwrap()
                    .starts_with("The details couldn't be read: ")
            );
            assert_eq!(window.find("detail-title").value(), Some("Fixture Game"));
            assert!(window.try_find(("rate", 0usize)).is_none());
        });
        assert!(
            log.own_lines()
                .last()
                .unwrap()
                .contains("the details couldn't be read item=med-game-1"),
            "{:?}",
            log.own_lines()
        );
    }

    #[gpui_kit::test]
    fn a_review_is_written_in_the_form(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |_, cx| select(&app, "med-film-1", cx));
        turn(cx, handle, |window, cx| window.click("edit-item", cx));
        turn(cx, handle, |window, cx| {
            let form = app.read(cx).form.clone().unwrap();
            let id: gpui_kit::ElementId = ("input", form.read(cx).review.entity_id()).into();
            assert_eq!(window.find(id.clone()).label(), Some("Your review"));
            assert_eq!(value(window, id.clone()), "Synthetic review.");
            tab_to(window, id, cx);
            window.press("secondary-a", cx);
            window.input("Better twice.", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert_eq!(value(window, "detail-review"), "Better twice.");
        });
        assert_eq!(
            stored(
                &data,
                "SELECT user_review, user_rating || '' FROM media_items WHERE id = 'med-film-1'"
            ),
            ["Better twice.", "4.5"]
        );
    }

    #[gpui_kit::test]
    fn the_stars_stay_in_reach_in_a_small_window_at_large_text(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        turn(cx, handle, |_, cx| select(&app, "med-film-1", cx));
        for ix in 0..5usize {
            turn(cx, handle, |window, cx| tab_to(window, ("rate", ix), cx));
            turn(cx, handle, |window, _| {
                let star = window.find(("rate", ix));
                assert!(
                    star.visible()
                        && star.bounds().right() <= px(800.)
                        && star.bounds().bottom() <= px(500.),
                    "star {ix}: {:?}",
                    star.bounds()
                );
            });
        }
    }

    #[gpui_kit::test]
    fn enter_presses_the_focused_button_in_the_demo_form_and_the_filters(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("add-item", cx);
            window.input("Not wanted", cx);
            window.press("tab", cx);
            window.input("9780141036144", cx);
            tab_to(window, "add-cancel", cx);
            window.press("enter", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("add-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("8 items"));
            window.click("more-filters", cx);
            tab_to(window, ("min-rating", 1usize), cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("min-rating", 1usize)).checked(), Some(true));
            tab_to(window, "clear-facets", cx);
            window.press("enter", cx);
            window.render_frame(cx);
            assert_eq!(window.find(("min-rating", 1usize)).checked(), Some(false));
        });
    }

    #[gpui_kit::test]
    fn deleting_far_down_a_long_list_keeps_your_place(cx: &mut TestAppContext) {
        let tmp = long_library();
        let (handle, app) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        for view in ["view-table", "view-grid"] {
            turn(cx, handle, |window, cx| {
                window.click(view, cx);
                window.click("search", cx);
                app.update(cx, |app, cx| {
                    app.table
                        .update(cx, |table, cx| table.set_selected_row(200, cx))
                });
                window.press("down", cx);
            });
            turn(cx, handle, |window, cx| {
                // Moving brings the selected item into view.
                window.press("up", cx);
                window.press("delete", cx);
                window.render_frame(cx);
                window.click("delete-confirm", cx);
            });
            turn(cx, handle, |window, cx| {
                assert!(window.try_find("detail-empty").is_some());
                let visible = if view == "view-grid" {
                    (0..400usize)
                        .filter(|&ix| {
                            window
                                .try_find(("card", ix))
                                .is_some_and(|card| card.visible())
                        })
                        .collect::<Vec<_>>()
                } else {
                    let rows = app.read(cx).table.read(cx).visible_range().rows().clone();
                    rows.collect()
                };
                assert!(
                    visible.iter().any(|ix| (190..200).contains(ix)),
                    "{view} jumped to {visible:?}"
                );
            });
        }
        // A new search still starts at the top.
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.input("album", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.find(("card", 0usize)).visible());
        });
    }

    #[gpui_kit::test]
    fn library_search_follows_mymediascanners_full_text_search(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("search").placeholder(),
                Some("Search collection…"),
                "MyMediaScanner's hint: its index has no barcodes"
            );
        })
        .unwrap();
        // (search text, status, first row's title): ranked full-text search from two characters,
        // a title substring below that.
        let cases = [
            ("Fixture", "6 items", Some("Fixture Game")),
            ("nandu", "1 item", Some("Fixture Novel — Ñandú")),
            ("5012345678900", "0 items", None),
            ("m", "4 items", Some("Fixture Game")),
        ];
        for (text, status, first) in cases {
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click("clear-search", cx);
                window.click("search", cx);
                window.input(text, cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(
                    window.find("collection-status").label(),
                    Some(status),
                    "searching {text:?}"
                );
                if let Some(first) = first {
                    let row = window
                        .find(("row", 0usize))
                        .label()
                        .unwrap_or_default()
                        .to_string();
                    assert!(row.starts_with(first), "searching {text:?}: {row}");
                }
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn more_filters_narrow_a_library_as_mymediascanners_facets_do(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        // Runs `act`, lets the query finish, then reads the status, the facet summary and the genres on offer.
        let mut step = |act: &mut dyn FnMut(&mut gpui_kit::Window, &mut gpui_kit::App)| {
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                act(window, cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                let genres: Vec<String> = (0usize..)
                    .map_while(|ix| window.try_find(("genre", ix)))
                    .map(|e| e.label().unwrap_or_default().to_string())
                    .collect();
                let status = window.find("collection-status");
                let summary = window.try_find("facet-summary");
                (
                    status.label().unwrap_or_default().to_string(),
                    summary
                        .and_then(|s| s.value().map(|v| v.replace("Filters: ", "")))
                        .unwrap_or_default(),
                    genres,
                )
            })
            .unwrap()
        };
        let seen = |status: &str, summary: &str, genres: &[&str]| {
            (
                status.to_string(),
                summary.to_string(),
                genres.iter().map(|g| g.to_string()).collect::<Vec<_>>(),
            )
        };
        let all = ["Animation", "Fantasy", "Jazz"];
        assert_eq!(
            step(&mut |w, cx| w.click("more-filters", cx)),
            seen("6 items", "", &all)
        );
        // Choosing a genre keeps the others on offer (MyMediaScanner's fdbdbee).
        assert_eq!(
            step(&mut |w, cx| w.click(("genre", 2usize), cx)),
            seen("1 item", "genre×1", &all)
        );
        assert_eq!(
            step(&mut |w, cx| w.click(("genre", 0usize), cx)),
            seen("2 items", "genre×2", &all)
        );
        assert_eq!(
            step(&mut |w, cx| {
                w.click(("genre", 0usize), cx);
                w.click(("genre", 2usize), cx);
            }),
            seen("6 items", "", &all)
        );
        // Any, 2.0+, 3.0+, 4.0+, 4.5+: only the film is rated, 4.5.
        assert_eq!(
            step(&mut |w, cx| w.click(("min-rating", 4usize), cx)),
            seen("1 item", "rating", &all)
        );
        assert_eq!(
            step(&mut |w, cx| w.click(("min-rating", 0usize), cx)),
            seen("6 items", "", &all)
        );
        // The film is from 2001; the other five have no year, so any bound leaves them out.
        assert_eq!(
            step(&mut |w, cx| {
                w.click("from-year", cx);
                w.input("2001", cx);
            }),
            seen("1 item", "year", &all)
        );
        assert_eq!(
            step(&mut |w, cx| {
                w.click("to-year", cx);
                w.input("2000", cx);
            }),
            seen("0 items", "year", &all)
        );
        // Clear facets empties the year boxes too.
        assert_eq!(
            step(&mut |w, cx| w.click("clear-facets", cx)),
            seen("6 items", "", &all)
        );
        step(&mut |w, _| {
            assert_eq!(w.find("from-year").value(), Some(""));
            assert_eq!(w.find("to-year").value(), Some(""));
        });
        // Facets apply to ranked search results, and the order stays the index's. Titles descending put
        // the film first, so the album first can only be rank order.
        step(&mut |w, cx| {
            w.click(("genre", 1usize), cx);
            w.click(("genre", 2usize), cx);
            w.press("escape", cx);
        });
        step(&mut |w, cx| w.click(("icon-sort", 0usize), cx));
        for (text, first) in [("", "Fixture Film 千と千尋"), ("Fixture", "Fixture Album")] {
            let shown = step(&mut |w, cx| {
                w.click("search", cx);
                w.input(text, cx);
            });
            assert_eq!(shown, seen("2 items", "genre×2", &[]), "searching {text:?}");
            step(&mut |w, _| {
                let row = w
                    .find(("row", 0usize))
                    .label()
                    .unwrap_or_default()
                    .to_string();
                assert!(row.starts_with(first), "searching {text:?}: {row}");
            });
        }
        // The genres on offer are those of the chosen type, plus the selected ones.
        step(&mut |w, cx| {
            w.click("clear-search", cx);
            w.click("filter-Music", cx);
        });
        assert_eq!(
            step(&mut |w, cx| w.click("more-filters", cx)),
            seen("1 item", "genre×2", &["Fantasy", "Jazz"])
        );
        assert_eq!(
            step(&mut |w, cx| w.click("clear-facets", cx)),
            seen("1 item", "", &["Jazz"])
        );
    }

    #[gpui_kit::test]
    fn the_collection_is_filtered_by_tag(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let filter = |id: &str| tag("filter", id);
        // The status and the line that says what is filtered.
        let seen = |cx: &mut TestAppContext| {
            let mut seen = Default::default();
            turn(cx, handle, |window, _| {
                let summary = window.try_find("facet-summary");
                let summary = summary.and_then(|line| line.value().map(String::from));
                seen = (label(window, "collection-status").unwrap(), summary);
            });
            seen
        };
        let says = |status: &str, filters: &str| (status.to_string(), Some(filters.to_string()));
        turn(cx, handle, |window, cx| window.click("more-filters", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(filter("tag-fav")).label(), Some("favourite ⭐"));
            assert_eq!(window.find(filter("tag-fav")).checked(), Some(false));
            assert!(window.try_find(filter("tag-old")).is_none(), "deleted");
            window.click(filter("tag-fav"), cx);
        });
        assert_eq!(seen(cx), says("2 items", "Filters: tag×1"));
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(filter("tag-fav")).checked(), Some(true));
            // Only something on the wishlist has this one, so the two add up to the same.
            window.click(filter("tag-watch"), cx);
        });
        assert_eq!(seen(cx), says("2 items", "Filters: tag×2"));
        // Off, and on again.
        for left in [
            says("0 items", "Filters: tag×1"),
            says("2 items", "Filters: tag×2"),
        ] {
            turn(cx, handle, |window, cx| window.click(filter("tag-fav"), cx));
            assert_eq!(seen(cx), left);
        }
        turn(cx, handle, |window, cx| window.click("filters-done", cx));
        cx.executor().advance_clock(SECOND);

        // A new name is the same tag.
        turn(cx, handle, |_, cx| select(&app, "med-film-1", cx));
        turn(cx, handle, |window, cx| window.click("edit-tags", cx));
        turn(cx, handle, |window, cx| {
            window.click(tag("rename", "tag-fav"), cx)
        });
        turn(cx, handle, |window, cx| {
            replace(window, "tag-name", "Best", cx);
            window.press("enter", cx);
        });
        assert_eq!(seen(cx), says("2 items", "Filters: tag×2"));
        // Off the selected item: it leaves the list, and the dialog is still about it.
        turn(cx, handle, |window, cx| {
            window.click(tag("on", "tag-fav"), cx)
        });
        assert_eq!(seen(cx), says("1 item", "Filters: tag×2"));
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("detail-empty").is_some());
            window.click(tag("on", "tag-watch"), cx);
        });
        assert_eq!(seen(cx), says("2 items", "Filters: tag×2"));
        // A deleted tag can't be chosen off any more, so it stops filtering by itself.
        for (id, left) in [
            ("tag-fav", says("1 item", "Filters: tag×1")),
            ("tag-watch", ("6 items".to_string(), None)),
        ] {
            turn(cx, handle, |window, cx| window.click(tag("delete", id), cx));
            turn(cx, handle, |window, cx| window.click("tag-delete-yes", cx));
            assert_eq!(seen(cx), left);
        }
        turn(cx, handle, |window, cx| window.click("tags-done", cx));
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| window.click("more-filters", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find(filter("tag-fav")).is_none());
            assert!(window.try_find("filter-tags").is_none(), "no empty heading");
        });
    }

    #[gpui_kit::test]
    fn more_filters_stay_reachable_in_a_small_window_at_large_text(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            for _ in 0..6 {
                window.render_frame(cx);
                window.click("text-larger", cx);
            }
            window.render_frame(cx);
            window.click("more-filters", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let view = window.bounds().size;
            for id in ["from-year", "to-year", "clear-facets", "filters-done"] {
                let bounds = window.find(id).bounds();
                assert!(
                    bounds.right() <= view.width && bounds.bottom() <= view.height,
                    "{id} outside the window at 160%: {bounds:?}"
                );
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn active_filters_leave_the_search_row_usable_in_a_small_window(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("more-filters", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("from-year", cx);
            window.input("1950", cx);
            window.click(("min-rating", 1usize), cx);
            window.click(("genre", 0usize), cx);
            window.click(("genre", 1usize), cx);
            window.click("filters-done", cx);
        })
        .unwrap();
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            for _ in 0..6 {
                window.render_frame(cx);
                window.click("text-larger", cx);
            }
            window.render_frame(cx);
            assert_eq!(
                window.find("facet-summary").value(),
                Some("Filters: year · rating · genre×2")
            );
            let view = window.bounds().size;
            for id in ["search", "clear-search", "more-filters", "facet-summary"] {
                let bounds = window.find(id).bounds();
                assert!(
                    bounds.right() <= view.width && bounds.size.width >= px(80.),
                    "{id} cut off or squeezed at 160%: {bounds:?}"
                );
            }
            for id in ["sort-by", "sort-direction"] {
                let found = window.find(id);
                assert!(
                    found.visible() && found.bounds().right() <= view.width,
                    "{id} cut off at 160%: {:?}",
                    found.bounds()
                );
            }
            let rows = window.find("table").bounds();
            assert!(
                rows.size.height >= px(96.),
                "the table keeps room for its header and a row at 160%: {rows:?}"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn more_filters_show_what_is_chosen_and_work_from_the_keyboard(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("more-filters", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(("min-rating", 0usize)).checked(), Some(true));
            assert_eq!(window.find(("genre", 0usize)).checked(), Some(false));
            // From year, To year, five ratings, then the first genre.
            for _ in 0..7 {
                window.press("tab", cx);
                window.render_frame(cx);
            }
            assert_eq!(window.find(("genre", 0usize)).focused(), Some(true));
            window.press("space", cx);
            window.click(("min-rating", 1usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(("genre", 0usize)).checked(), Some(true));
            assert_eq!(window.find(("min-rating", 0usize)).checked(), Some(false));
            assert_eq!(window.find(("min-rating", 1usize)).checked(), Some(true));
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("filters-title").is_none());
            window.press("secondary-f", cx);
            window.render_frame(cx);
            assert_eq!(window.find("search").focused(), Some(true));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_search_that_cannot_run_says_so(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        // A damaged library: its full-text index is gone.
        scanner_storage::open(&data.join("library.sqlite"))
            .unwrap()
            .execute_batch("DROP TABLE media_items_fts")
            .unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("search", cx);
            window.input("Fixture", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let alert = window
                .find("library-error")
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(alert.starts_with("The search couldn't run"), "{alert}");
            assert!(window.try_find("collection-empty").is_none());
            window.click("clear-search", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("library-error").is_none(),
                "the next query clears it"
            );
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn demo_mode_is_labelled_as_demo(cx: &mut TestAppContext) {
        let handle = mount(cx);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("demo-label").is_some());
            assert!(window.try_find("library-label").is_none());
            assert_eq!(
                window.find("search").placeholder(),
                Some("Search titles, creators, or barcodes…")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_library_that_cannot_be_opened_shows_why_and_no_demo_rows(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("library.sqlite"), vec![0xAB; 8192]).unwrap();
        let (handle, _) = mount_source(cx, Source::Library(tmp.path().to_path_buf()));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("collection-status").label(),
                Some("Library unavailable")
            );
            let error = window
                .find("library-error")
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(error.contains("couldn't be opened"), "{error}");
            assert!(window.try_find("demo-label").is_none());
        })
        .unwrap();
    }

    /// A file's bytes, to show that nothing changed it.
    fn bytes(path: &std::path::Path) -> Vec<u8> {
        std::fs::read(path).unwrap()
    }

    #[gpui_kit::test]
    fn a_first_run_creates_nothing_until_you_start_a_library(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert_eq!(
                window.find("welcome-title").value(),
                Some("Welcome to Rusty Media Scanner")
            );
            let folder = value(window, "welcome-folder");
            assert!(folder.contains("data"), "{folder}");
            assert_eq!(
                window.find("collection-status").label(),
                Some("No library yet")
            );
            for absent in ["demo-label", "library-error", "add-item", "table"] {
                assert!(window.try_find(absent).is_none(), "{absent}");
            }
        });
        assert!(!data.exists(), "nothing is created before you choose");
        turn(cx, handle, |window, cx| window.click("start-empty", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("welcome-title").is_none());
            assert_eq!(
                window.find("collection-empty").label(),
                Some("This library has no items yet.")
            );
            assert_eq!(window.find("collection-status").label(), Some("0 items"));
            assert!(window.try_find("add-item").is_some());
        });
        assert!(data.join("library.sqlite").exists());
        assert!(
            data.join("logs").is_dir(),
            "the log file starts with the library"
        );
        assert!(
            log.own_lines()
                .contains(&"INFO rusty_media_scanner::collection_table: library created".into()),
            "{:?}",
            log.own_lines()
        );
        assert!(!log.text().contains(&*tmp.path().to_string_lossy()));
    }

    #[gpui_kit::test]
    fn a_library_the_app_cannot_open_says_what_to_do_and_is_left_as_it_was(
        cx: &mut TestAppContext,
    ) {
        let newer = tempfile::tempdir().unwrap();
        let dir = scanner_storage::DataDir::new(newer.path());
        dir.open().unwrap().close().unwrap();
        in_library(
            newer.path(),
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (99, 'future', 0)",
        );
        let mymediascanner = tempfile::tempdir().unwrap();
        std::fs::copy(
            "../../tests/fixtures/flutter-schema-26-populated/snapshot.sqlite",
            mymediascanner.path().join("library.sqlite"),
        )
        .unwrap();
        let damaged = tempfile::tempdir().unwrap();
        std::fs::write(damaged.path().join("library.sqlite"), vec![0xAB; 8192]).unwrap();
        for (folder, title, advice) in [
            (
                newer.path(),
                "This library is from a newer version",
                "Update Rusty Media Scanner to open it.",
            ),
            (
                mymediascanner.path(),
                "This isn't a Rusty Media Scanner library",
                "import a backup made in MyMediaScanner",
            ),
            (
                damaged.path(),
                "The library couldn't be opened",
                "file is not a database",
            ),
        ] {
            let file = folder.join("library.sqlite");
            let before = bytes(&file);
            let (handle, _) = mount_source(cx, Source::Library(folder.to_path_buf()));
            cx.run_until_parked();
            turn(cx, handle, |window, _| {
                assert_eq!(window.find("library-error-title").value(), Some(title));
                let error = window.find("library-error");
                assert_eq!(error.role(), Some(gpui_kit::Role::Alert));
                let message = error.label().unwrap().to_string();
                assert!(message.starts_with(title), "{message}");
                assert!(message.contains(advice), "{message}");
                assert_eq!(
                    window.find("collection-status").label(),
                    Some("Library unavailable")
                );
                for absent in ["demo-label", "welcome-title", "add-item", "table"] {
                    assert!(window.try_find(absent).is_none(), "{absent}");
                }
            });
            assert!(bytes(&file) == before, "{title}: the file is as it was");
            assert!(
                !folder.join("logs").exists(),
                "{title}: no log folder either"
            );
        }
    }

    #[gpui_kit::test]
    fn an_interrupted_import_is_finished_or_undone_and_the_window_says_which(
        cx: &mut TestAppContext,
    ) {
        use scanner_storage::{DataDir, Failpoint};
        for (failpoint, notice, line) in [
            (
                Failpoint::AfterMovedAside,
                "An import or restore was interrupted, and has now been finished. The library it replaced is kept in the previous folder.",
                "INFO rusty_media_scanner::collection_table: an interrupted activation was finished",
            ),
            (
                Failpoint::AfterJournal,
                "An import or restore was interrupted, and has been undone. Your library is as it was.",
                "INFO rusty_media_scanner::collection_table: an interrupted activation was undone",
            ),
        ] {
            let tmp = imported_library();
            let data = tmp.path().join("data");
            let dir = DataDir::new(&data);
            let backup = tmp.path().join("backup.sqlite");
            let report = dir.import(&backup, "again").unwrap();
            assert!(dir.activate(&report.staging, Some(failpoint)).is_err());
            let (log, _guard) = crate::logging::tests::capture();
            let (handle, _) = mount_source(cx, Source::Library(data));
            cx.run_until_parked();
            turn(cx, handle, |window, cx| {
                let shown = window.find("library-notice");
                assert_eq!(shown.label(), Some(notice), "{failpoint:?}");
                assert_ne!(window.find("collection-status").label(), Some("0 items"));
                window.click("dismiss-notice", cx);
            });
            turn(cx, handle, |window, _| {
                assert!(window.try_find("library-notice").is_none());
            });
            assert!(
                log.own_lines().contains(&line.into()),
                "{:?}",
                log.own_lines()
            );
        }
    }

    #[gpui_kit::test]
    fn a_library_that_cannot_be_made_says_why_in_place_of_the_welcome(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("file"), "not a folder").unwrap();
        let data = tmp.path().join("file").join("data");
        let (handle, _) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("start-empty", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("welcome-title").is_none());
            assert_eq!(
                window.find("library-error-title").value(),
                Some("The library couldn't be opened")
            );
        });
    }

    #[gpui_kit::test]
    fn the_log_file_starts_once_a_library_opens(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        assert!(!data.join("logs").exists());
        mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        assert!(data.join("logs").is_dir());
    }

    #[gpui_kit::test]
    fn the_new_screens_work_from_the_keyboard_in_a_small_window_at_large_text(
        cx: &mut TestAppContext,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let damaged = tempfile::tempdir().unwrap();
        std::fs::write(damaged.path().join("library.sqlite"), vec![0xAB; 8192]).unwrap();
        // The theme's font size is the app's, and each window scales from it, so only the first
        // window steps it up to 160%.
        for (ix, source) in [data.clone(), damaged.path().to_path_buf()]
            .into_iter()
            .enumerate()
        {
            let (handle, _) = mount_source(cx, Source::Library(source));
            cx.run_until_parked();
            cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
            for _ in 0..if ix == 0 { 6 } else { 0 } {
                turn(cx, handle, |window, cx| window.click("text-larger", cx));
            }
            // The heading shows; what follows scrolls into view (Tab, below).
            turn(cx, handle, |window, _| {
                let shown = window
                    .try_find("welcome-title")
                    .unwrap_or_else(|| window.find("library-error-title"));
                let bounds = shown.bounds();
                assert!(
                    shown.visible() && bounds.right() <= px(800.) && bounds.top() >= px(0.),
                    "{bounds:?}"
                );
            });
        }
        // The first window: Tab reaches the button, and Enter presses it.
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        turn(cx, handle, |window, cx| tab_to(window, "start-empty", cx));
        turn(cx, handle, |window, cx| {
            let button = window.find("start-empty").bounds();
            assert!(button.bottom() <= px(500.), "in view: {button:?}");
            window.press("enter", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("welcome-title").is_none());
        });
        assert!(data.join("library.sqlite").exists());
    }
    const FLUTTER_27: &str = "../../tests/fixtures/flutter-schema-27-populated/snapshot.sqlite";

    /// A library with one item of its own, and a MyMediaScanner backup beside it.
    fn own_library() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let (data, backup) = (tmp.path().join("data"), tmp.path().join("backup.db"));
        let database = scanner_storage::DataDir::new(&data).open().unwrap();
        database
            .call(|conn| {
                let item = scanner_storage::NewMediaItem {
                    media_type: "music".into(),
                    title: "Only in this library".into(),
                    barcode_type: "unknown".into(),
                    ..Default::default()
                };
                scanner_storage::media_items::add(conn, &item, 1)
            })
            .unwrap();
        database.close().unwrap();
        std::fs::copy(FLUTTER_27, &backup).unwrap();
        (tmp, data, backup)
    }

    fn names(folder: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// The titles in the one library kept in `previous`.
    fn kept_titles(data: &std::path::Path) -> Vec<String> {
        let previous = data.join("previous");
        let kept = names(&previous);
        assert_eq!(kept.len(), 1, "{kept:?}");
        let copy = tempfile::tempdir().unwrap();
        let file = copy.path().join("kept.sqlite");
        std::fs::copy(previous.join(&kept[0]), &file).unwrap();
        let conn = scanner_storage::open(&file).unwrap();
        let rows = scanner_storage::media_items::list(&conn).unwrap();
        rows.into_iter().map(|row| row.title).collect()
    }

    /// Clicks `button` and answers the file panel.
    fn choose(
        cx: &mut TestAppContext,
        handle: WindowHandle<base::Root>,
        button: &'static str,
        file: Option<&std::path::Path>,
    ) {
        turn(cx, handle, |window, cx| window.click(button, cx));
        cx.simulate_path_prompt_response(|options| {
            assert!(options.files && !options.directories && !options.multiple);
            file.map(|file| vec![file.to_path_buf()])
        });
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn importing_a_backup_replaces_the_library_and_keeps_the_old_one(cx: &mut TestAppContext) {
        let (tmp, data, backup) = own_library();
        let original = bytes(&backup);
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        // A search and a filter that would hide everything the import brings.
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.input("Only in", cx);
        });
        turn(cx, handle, |window, cx| window.click("filter-Music", cx));
        turn(cx, handle, |window, cx| window.click("more-filters", cx));
        turn(cx, handle, |window, cx| {
            window.click("from-year", cx);
            window.input("1900", cx);
        });
        turn(cx, handle, |window, cx| window.click("filters-done", cx));
        choose(cx, handle, "open-import", Some(&backup));
        turn(cx, handle, |window, _| {
            assert_eq!(
                value(window, "import-items"),
                "6 items in the collection, 1 on the wishlist and 1 in Trash."
            );
            let replaces = value(window, "import-replaces");
            assert!(
                replaces.starts_with(
                    "This replaces the library that is open, with 1 item in its collection."
                ),
                "{replaces}"
            );
            assert!(replaces.ends_with("MyMediaScanner's own library isn't changed."));
            assert!(value(window, ("import-note", 0usize)).starts_with("It also brings 2 series"));
            assert_eq!(
                window.find("import-confirm").label(),
                Some("Replace library")
            );
        });
        assert!(!data.join("previous").exists(), "nothing yet");
        turn(cx, handle, |window, cx| window.click("import-confirm", cx));
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("import-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            assert_eq!(window.find("search").value(), Some(""));
            assert!(window.try_find("facet-summary").is_none());
            assert_eq!(app.read(cx).from_year.read(cx).value(), "");
            assert_eq!(
                window.find("library-notice").label(),
                Some(
                    "Imported 6 items from MyMediaScanner. The library it replaced is kept in the previous folder."
                )
            );
            assert!(window.try_find("write-error").is_none());
        });
        assert_eq!(kept_titles(&data), ["Only in this library"]);
        assert_eq!(bytes(&backup), original, "the backup is only read");
        let left = names(&data.join("work"));
        assert_eq!(left.len(), 1, "{left:?}");
        assert_eq!(
            names(&data.join("work").join(&left[0])),
            ["import-report.json"]
        );
        // The new library takes changes.
        turn(cx, handle, |window, cx| {
            window.press("secondary-f", cx);
            window.press("down", cx);
        });
        turn(cx, handle, |window, cx| window.click(("rate", 4usize), cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("write-error").is_none());
        });
        let lines = log.own_lines();
        assert!(
            lines.contains(&"INFO rusty_media_scanner::app: a MyMediaScanner backup was imported schema=27 items=6 pending=35".into()),
            "{lines:?}"
        );
        assert!(lines.last().unwrap().contains("item rated"), "{lines:?}");
        assert!(!log.text().contains(&*tmp.path().to_string_lossy()));
    }

    #[gpui_kit::test]
    fn a_first_run_can_import_and_creates_nothing_if_you_change_your_mind(cx: &mut TestAppContext) {
        let (tmp, _, backup) = own_library();
        let data = tmp.path().join("fresh");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        choose(cx, handle, "welcome-import", None);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_none());
        });
        assert!(!data.exists(), "the file panel was closed");
        choose(cx, handle, "welcome-import", Some(&backup));
        turn(cx, handle, |window, _| {
            assert!(value(window, "import-replaces").starts_with("This becomes your library."));
            assert_eq!(window.find("import-confirm").label(), Some("Import"));
        });
        assert!(data.exists(), "it is read into the library's folder");
        turn(cx, handle, |window, cx| window.click("import-cancel", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_none());
            assert!(window.try_find("welcome-title").is_some());
        });
        assert!(!data.exists(), "cancelled, so nothing is left");
        choose(cx, handle, "welcome-import", Some(&backup));
        turn(cx, handle, |window, cx| window.click("import-confirm", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("welcome-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            assert_eq!(
                window.find("library-notice").label(),
                Some("Imported 6 items from MyMediaScanner.")
            );
        });
        assert!(data.join("library.sqlite").exists());
        assert!(names(&data.join("previous")).is_empty());
    }

    #[gpui_kit::test]
    fn a_file_that_cannot_be_imported_says_what_to_do_and_the_library_carries_on(
        cx: &mut TestAppContext,
    ) {
        let (tmp, data, backup) = own_library();
        let with_version = |name: &str, version: &str| {
            let path = tmp.path().join(name);
            std::fs::copy(&backup, &path).unwrap();
            set_user_version(&path, version);
            path
        };
        let newer = with_version("newer.db", "28");
        let older = with_version("older.db", "25");
        let text = tmp.path().join("notes.txt");
        std::fs::write(&text, "not a database").unwrap();
        let live = tmp.path().join("live.db");
        std::fs::copy(&backup, &live).unwrap();
        std::fs::write(tmp.path().join("live.db-wal"), "changes").unwrap();
        let own = tmp.path().join("own.sqlite");
        std::fs::copy(data.join("library.sqlite"), &own).unwrap();
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        for (file, title, advice) in [
            (
                &newer,
                "This backup is from a newer MyMediaScanner",
                "Update Rusty Media Scanner",
            ),
            (
                &older,
                "This backup is from an older MyMediaScanner",
                "Update MyMediaScanner",
            ),
            (
                &text,
                "This isn't a MyMediaScanner backup",
                "choose Create backup",
            ),
            (&live, "This backup is incomplete", "choose Create backup"),
            (
                &own,
                "This is a Rusty Media Scanner library",
                "Only a backup made by MyMediaScanner",
            ),
            (
                &tmp.path().join("gone.db"),
                "The backup couldn't be read",
                "cannot read the file",
            ),
        ] {
            choose(cx, handle, "open-import", Some(file));
            turn(cx, handle, |window, cx| {
                let error = window.find("import-error");
                let said = error.label().unwrap().to_string();
                assert_eq!(error.role(), Some(gpui_kit::Role::Alert));
                assert!(said.starts_with(title), "{said}");
                assert!(said.contains(advice), "{said}");
                assert!(said.ends_with("Nothing was changed."), "{said}");
                assert!(window.try_find("import-confirm").is_none());
                assert_eq!(window.find("import-cancel").label(), Some("Close"));
                window.click("import-cancel", cx);
            });
            assert!(!data.join("work").exists(), "{title}");
        }
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("import-title").is_none());
            window.press("secondary-f", cx);
            window.press("down", cx);
        });
        turn(cx, handle, |window, cx| window.click(("rate", 2usize), cx));
        let lines = log.own_lines();
        assert!(lines.last().unwrap().contains("item rated"), "{lines:?}");
        assert!(!log.text().contains(&*tmp.path().to_string_lossy()));
        assert!(!data.join("previous").exists());
    }

    /// Gives a copied backup another MyMediaScanner schema version.
    fn set_user_version(path: &std::path::Path, version: &str) {
        // SQLite keeps `user_version` as a big-endian number at byte 60 of the file.
        let mut file = bytes(path);
        file[60..64].copy_from_slice(&version.parse::<u32>().unwrap().to_be_bytes());
        std::fs::write(path, file).unwrap();
    }

    #[gpui_kit::test]
    fn an_import_that_cannot_be_swapped_in_opens_the_old_library_again(cx: &mut TestAppContext) {
        let (_tmp, data, backup) = own_library();
        // A file where the old library would go stops the swap before anything moves.
        std::fs::write(data.join("previous"), "in the way").unwrap();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        choose(cx, handle, "open-import", Some(&backup));
        turn(cx, handle, |window, cx| window.click("import-confirm", cx));
        turn(cx, handle, |window, cx| {
            let said = window.find("import-error").label().unwrap().to_string();
            assert!(
                said.starts_with("The import couldn't be finished."),
                "{said}"
            );
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
            assert!(window.try_find("library-notice").is_none());
            window.click("import-cancel", cx);
        });
        assert!(!data.join("work").exists());
        turn(cx, handle, |window, cx| {
            window.press("secondary-f", cx);
            window.press("down", cx);
        });
        turn(cx, handle, |window, cx| window.click(("rate", 2usize), cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("write-error").is_none());
            assert_eq!(
                window.find("detail-title").value(),
                Some("Only in this library")
            );
        });
    }

    #[gpui_kit::test]
    fn a_change_under_way_is_saved_before_the_swap(cx: &mut TestAppContext) {
        let (_tmp, data, backup) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        choose(cx, handle, "open-import", Some(&backup));
        // Both start in the same turn, so the change still has the database when the swap wants it.
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| {
                let id = app.table.read(cx).delegate().items[0].id.clone();
                app.change(Change::Delete(id), cx);
                app.confirm_import(window, cx);
                assert!(!app.cancel_import(cx), "a swap can't be stopped");
            });
        })
        .unwrap();
        for _ in 0..5 {
            cx.run_until_parked();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(50));
        }
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            assert!(window.try_find("write-error").is_none());
        });
        assert!(
            kept_titles(&data).is_empty(),
            "the delete is in the library that was kept"
        );
    }

    #[gpui_kit::test]
    fn a_library_still_in_use_is_not_swapped(cx: &mut TestAppContext) {
        let (_tmp, data, backup) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let held = cx.update(|cx| app.read(cx).table.read(cx).delegate().hold());
        assert!(held.is_some());
        choose(cx, handle, "open-import", Some(&backup));
        turn(cx, handle, |window, cx| window.click("import-confirm", cx));
        turn(cx, handle, |window, cx| {
            assert!(
                window
                    .find("import-status")
                    .label()
                    .unwrap()
                    .starts_with("Opening")
            );
            // Neither the button nor Escape stops a swap.
            window.click("import-cancel", cx);
            window.press("escape", cx);
            // A change that finishes now asks for a reload, which must not open the library again
            // while its file is about to move.
            app.read(cx).table.clone().update(cx, |table, cx| {
                table.delegate_mut().load(cx);
            });
        });
        cx.update(|cx| {
            let table = app.read(cx).table.read(cx).delegate();
            assert!(table.hold().is_none(), "opened during the swap");
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_some());
        });
        for _ in 0..600 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(50));
            cx.run_until_parked();
        }
        turn(cx, handle, |window, cx| {
            let said = window.find("import-error").label().unwrap().to_string();
            assert!(said.contains("still being used"), "{said}");
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
            assert!(window.try_find("add-item").is_some(), "it is open again");
            let now = app.read(cx).table.read(cx).delegate().hold();
            assert!(
                std::sync::Arc::ptr_eq(&now.unwrap(), held.as_ref().unwrap()),
                "the same connection, not a second one"
            );
            window.click("import-cancel", cx);
        });
        assert!(!data.join("work").exists());
        assert!(!data.join("previous").exists());
    }

    #[gpui_kit::test]
    fn cancelling_an_import_at_any_point_leaves_nothing(cx: &mut TestAppContext) {
        let (_tmp, data, backup) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        // While it is being read: the file is chosen and cancelled in one turn.
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| {
                app.import = Some(super::Import {
                    kind: super::Kind::Import,
                    step: super::Step::Choosing,
                    cancel: Default::default(),
                });
                app.read_import(backup.clone(), window, cx);
            });
            window.render_frame(cx);
            assert!(
                window
                    .find("import-status")
                    .label()
                    .unwrap()
                    .starts_with("Reading")
            );
            assert!(window.try_find("import-confirm").is_none());
            let stop = app.read(cx).import.as_ref().unwrap().cancel.clone();
            window.press("escape", cx);
            assert!(stop.load(std::sync::atomic::Ordering::SeqCst));
        })
        .unwrap();
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_none());
        });
        assert!(!data.join("work").exists());
        // Just as the reading finishes, too late for it to notice.
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| {
                app.import = Some(super::Import {
                    kind: super::Kind::Import,
                    step: super::Step::Choosing,
                    cancel: Default::default(),
                });
                app.read_import(backup.clone(), window, cx);
                app.import = None;
            });
            gpui_kit::component::WindowExt::close_dialog(window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!data.join("work").exists());
        // At the preview.
        choose(cx, handle, "open-import", Some(&backup));
        assert!(data.join("work").exists());
        turn(cx, handle, |window, cx| window.press("escape", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
        });
        assert!(!data.join("work").exists());
        // And another can follow.
        choose(cx, handle, "open-import", Some(&backup));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-confirm").is_some());
        });
    }

    #[gpui_kit::test]
    fn an_import_works_from_the_keyboard_in_a_small_window_at_large_text(cx: &mut TestAppContext) {
        let (_tmp, data, backup) = own_library();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        turn(cx, handle, |window, cx| {
            tab_to(window, "open-import", cx);
            assert_eq!(
                window.find("open-import").label(),
                Some("Import from MyMediaScanner…")
            );
            window.press("enter", cx);
        });
        cx.simulate_path_prompt_response(|_| Some(vec![backup.clone()]));
        cx.run_until_parked();
        // Cancel has the focus at first, so an Enter too many never replaces the library.
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("import-cancel").focused(), Some(true));
            window.press("enter", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
        });
        choose(cx, handle, "open-import", Some(&backup));
        turn(cx, handle, |window, cx| {
            for id in ["import-items", "import-confirm", "import-cancel"] {
                let bounds = window.find(id).bounds();
                assert!(
                    window.find(id).visible()
                        && bounds.top() >= px(0.)
                        && bounds.bottom() <= px(500.)
                        && bounds.right() <= px(800.),
                    "{id} {bounds:?}"
                );
            }
            tab_to(window, "import-confirm", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            // The focus is on the results, so the arrows work at once.
            window.press("down", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("detail-title").is_some());
        });
    }

    #[gpui_kit::test]
    fn the_demo_and_a_library_that_did_not_open_offer_no_import(cx: &mut TestAppContext) {
        let damaged = tempfile::tempdir().unwrap();
        std::fs::write(damaged.path().join("library.sqlite"), vec![0xAB; 8192]).unwrap();
        for source in [
            Source::Demo { count: 8 },
            Source::Library(damaged.path().into()),
        ] {
            let (handle, _) = mount_source(cx, source);
            cx.run_until_parked();
            turn(cx, handle, |window, _| {
                assert!(window.try_find("open-import").is_none());
                assert!(window.try_find("welcome-import").is_none());
                assert!(window.try_find("open-backup").is_none());
            });
        }
    }
    #[gpui_kit::test]
    fn the_close_icon_cancels_an_import_but_not_a_swap(cx: &mut TestAppContext) {
        let (_tmp, data, backup) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        choose(cx, handle, "open-import", Some(&backup));
        turn(cx, handle, |window, cx| window.click("close", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_none());
        });
        assert!(!data.join("work").exists());
        // Another can start, and this time the icon is too late.
        choose(cx, handle, "open-import", Some(&backup));
        let held = cx.update(|cx| app.read(cx).table.read(cx).delegate().hold());
        turn(cx, handle, |window, cx| window.click("import-confirm", cx));
        turn(cx, handle, |window, cx| window.click("close", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-status").is_some());
        });
        drop(held);
        for _ in 0..5 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(50));
            cx.run_until_parked();
        }
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
        });
    }

    #[gpui_kit::test]
    fn enter_away_from_the_buttons_never_replaces_a_library(cx: &mut TestAppContext) {
        let (_tmp, data, backup) = own_library();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        choose(cx, handle, "open-import", Some(&backup));
        // The close icon isn't one of the footer's buttons, so Kit takes Enter there for its own
        // "OK", whatever that does.
        turn(cx, handle, |window, cx| {
            tab_to(window, "close", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
        });
        assert!(!data.join("previous").exists());
    }

    #[gpui_kit::test]
    fn a_read_under_way_at_the_swap_does_not_bring_the_old_library_back(cx: &mut TestAppContext) {
        let (_tmp, data, backup) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        choose(cx, handle, "open-import", Some(&backup));
        // A reload and a search, each holding the database, as after a change just saved.
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| {
                app.table.clone().update(cx, |table, cx| {
                    table.delegate_mut().query.text = "Only".into();
                    table.delegate_mut().request(cx);
                    table.delegate_mut().load(cx);
                });
                app.confirm_import(window, cx);
            });
        })
        .unwrap();
        for _ in 0..5 {
            cx.run_until_parked();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(50));
        }
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
        });
        assert_eq!(kept_titles(&data), ["Only in this library"]);
    }

    #[gpui_kit::test]
    fn an_edit_being_read_does_not_open_over_an_import(cx: &mut TestAppContext) {
        let (_tmp, data, backup) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| {
                app.table.clone().update(cx, |table, cx| {
                    table.set_selected_row(0, cx);
                });
                app.edit_item(window, cx);
                assert!(app.opening.is_some());
                app.choose_import(super::Kind::Import, window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.simulate_path_prompt_response(|_| Some(vec![backup.clone()]));
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-dialog-title").is_none());
            assert!(window.try_find("import-confirm").is_some());
        });
    }

    /// Opens Backup & restore, asks for a backup and answers the save panel.
    fn back_up(
        cx: &mut TestAppContext,
        handle: WindowHandle<base::Root>,
        to: Option<&std::path::Path>,
    ) {
        turn(cx, handle, |window, cx| window.click("backup-create", cx));
        cx.simulate_new_path_selection(|folder| {
            assert!(folder.is_absolute(), "{folder:?}");
            to.map(Into::into)
        });
        cx.run_until_parked();
    }

    /// Opens Backup & restore, asks to restore and answers the file panel.
    fn restore(
        cx: &mut TestAppContext,
        handle: WindowHandle<base::Root>,
        file: Option<&std::path::Path>,
    ) {
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        choose(cx, handle, "backup-restore", file);
    }

    /// A Rusty Media Scanner backup of the library in `data`.
    fn backup_of(data: &std::path::Path, to: &std::path::Path) {
        let database = scanner_storage::DataDir::new(data).open().unwrap();
        let dest = to.to_path_buf();
        database
            .call(move |conn| scanner_storage::backup_to(conn, &dest))
            .unwrap();
        database.close().unwrap();
    }

    #[gpui_kit::test]
    fn a_backup_from_the_window_brings_the_library_back(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let elsewhere = tempfile::tempdir().unwrap();
        let backup = elsewhere.path().join("mine.sqlite");
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let before = names(&data.join("work"));
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        turn(cx, handle, |window, _| {
            assert_eq!(
                window.find("backup-title").value(),
                Some("Backup & restore")
            );
            assert!(window.try_find("backup-status").is_none());
        });
        back_up(cx, handle, Some(&backup));
        turn(cx, handle, |window, cx| {
            let status = window.find("backup-status");
            let said = status.label().unwrap().to_string();
            assert_eq!(status.role(), Some(gpui_kit::Role::Status));
            assert!(said.starts_with("Backup saved at "), "{said}");
            assert!(said.ends_with("mine.sqlite"), "{said}");
            window.click("backup-done", cx);
        });
        let saved = bytes(&backup);
        assert_eq!(names(elsewhere.path()), ["mine.sqlite"]);

        // Change the library, then hide everything behind a search before going back.
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("backup-title").is_none());
            window.press("secondary-f", cx);
            window.press("down", cx);
        });
        turn(cx, handle, |window, cx| window.press("delete", cx));
        turn(cx, handle, |window, cx| window.click("delete-confirm", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("5 items"));
            window.click("search", cx);
            window.input("nothing like it", cx);
        });
        restore(cx, handle, Some(&backup));
        turn(cx, handle, |window, _| {
            assert!(
                window.try_find("backup-title").is_none(),
                "one dialog at a time"
            );
            assert_eq!(
                window.find("import-title").value(),
                Some("Restore a backup")
            );
            assert_eq!(
                value(window, "import-items"),
                "6 items in the collection, 1 on the wishlist and 1 in Trash."
            );
            assert_eq!(
                value(window, "import-replaces"),
                "This replaces the library that is open, with 5 items in its collection. The old one is kept in the previous folder, beside the new one."
            );
            assert_eq!(value(window, ("import-note", 0usize)), "From mine.sqlite.");
            assert_eq!(
                window.find("import-confirm").label(),
                Some("Replace library")
            );
            assert_eq!(window.find("import-cancel").focused(), Some(true));
        });
        turn(cx, handle, |window, cx| window.click("import-confirm", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("import-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            assert_eq!(window.find("search").value(), Some(""));
            assert_eq!(
                window.find("library-notice").label(),
                Some(
                    "Restored 6 items from a backup. The library it replaced is kept in the previous folder."
                )
            );
        });
        assert_eq!(bytes(&backup), saved, "the backup is only read");
        assert_eq!(names(&data.join("work")), before, "no workspace is left");
        assert_eq!(
            kept_titles(&data).len(),
            6,
            "with the wishlist, one deleted"
        );
        let lines = log.own_lines();
        for line in [
            "INFO rusty_media_scanner::collection_table: backup saved rows=8",
            "INFO rusty_media_scanner::app: a backup was restored items=6",
        ] {
            assert!(lines.contains(&line.into()), "{line}: {lines:?}");
        }
        assert!(!log.text().contains(&*elsewhere.path().to_string_lossy()));
        assert!(!log.text().contains("mine.sqlite"));
    }

    #[gpui_kit::test]
    fn a_first_run_can_restore_and_creates_nothing_if_you_change_your_mind(
        cx: &mut TestAppContext,
    ) {
        let (tmp, own, flutter) = own_library();
        let backup = tmp.path().join("mine.sqlite");
        backup_of(&own, &backup);
        let data = tmp.path().join("fresh");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(window.try_find("open-backup").is_none());
        });
        choose(cx, handle, "welcome-restore", None);
        assert!(!data.exists(), "the file panel was closed");
        for file in [&flutter, &backup] {
            choose(cx, handle, "welcome-restore", Some(file));
            turn(cx, handle, |window, cx| {
                assert!(window.try_find("import-title").is_some());
                window.click("import-cancel", cx);
            });
            assert!(!data.exists(), "refused or cancelled, so nothing is left");
        }
        choose(cx, handle, "welcome-restore", Some(&backup));
        turn(cx, handle, |window, cx| {
            assert_eq!(
                value(window, "import-replaces"),
                "This becomes your library."
            );
            assert_eq!(window.find("import-confirm").label(), Some("Restore"));
            window.click("import-confirm", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("welcome-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
            assert_eq!(
                window.find("library-notice").label(),
                Some("Restored 1 item from a backup.")
            );
        });
        assert!(names(&data.join("previous")).is_empty());
        assert!(!data.join("work").exists());
    }

    #[gpui_kit::test]
    fn a_file_that_cannot_be_restored_says_what_to_do_and_the_library_carries_on(
        cx: &mut TestAppContext,
    ) {
        let (tmp, data, flutter) = own_library();
        let good = tmp.path().join("good.sqlite");
        backup_of(&data, &good);
        let live = tmp.path().join("live.sqlite");
        std::fs::copy(&good, &live).unwrap();
        std::fs::write(tmp.path().join("live.sqlite-wal"), "changes").unwrap();
        let text = tmp.path().join("notes.txt");
        std::fs::write(&text, "not a database").unwrap();
        // SQLite keeps `application_id` as a big-endian number at byte 68 of the file.
        let foreign = tmp.path().join("foreign.sqlite");
        let mut file = bytes(&good);
        file[68..72].copy_from_slice(&7u32.to_be_bytes());
        std::fs::write(&foreign, file).unwrap();
        let newer = tmp.path().join("newer.sqlite");
        std::fs::copy(&good, &newer).unwrap();
        newer_schema(&newer);
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        for (file, title, advice) in [
            (
                &flutter,
                "This isn't a Rusty Media Scanner backup",
                "If MyMediaScanner made it, choose Import from MyMediaScanner instead.",
            ),
            (
                &foreign,
                "This isn't a Rusty Media Scanner backup",
                "Choose a file made with Create backup",
            ),
            (
                &text,
                "This backup can't be used",
                "Choose a file made with Create backup",
            ),
            (&live, "This backup can't be used", "a -wal file beside it"),
            (
                &newer,
                "This backup is from a newer version",
                "Update Rusty Media Scanner",
            ),
            (
                &tmp.path().join("gone.sqlite"),
                "The backup couldn't be read",
                "os error",
            ),
        ] {
            restore(cx, handle, Some(file));
            turn(cx, handle, |window, cx| {
                let said = window.find("import-error").label().unwrap().to_string();
                assert!(said.starts_with(title), "{said}");
                assert!(said.contains(advice), "{said}");
                assert!(said.ends_with("Nothing was changed."), "{said}");
                assert!(window.try_find("import-confirm").is_none());
                window.click("import-cancel", cx);
            });
            assert!(!data.join("work").exists(), "{title}");
        }
        // And one of its own backups given to the import says where to go.
        choose(cx, handle, "open-import", Some(&good));
        turn(cx, handle, |window, cx| {
            let said = window.find("import-error").label().unwrap().to_string();
            assert!(said.contains("choose Restore instead"), "{said}");
            window.click("import-cancel", cx);
        });
        assert!(!data.join("previous").exists());
        assert!(!log.text().contains(&*tmp.path().to_string_lossy()));
    }

    /// Gives a library or backup a schema that this build doesn't know.
    fn newer_schema(path: &std::path::Path) {
        scanner_storage::open(path)
            .unwrap()
            .execute_batch("INSERT INTO schema_migrations VALUES (99, 'later', 1)")
            .unwrap();
    }

    #[gpui_kit::test]
    fn a_backup_that_cannot_be_saved_says_why_and_overwrites_nothing(cx: &mut TestAppContext) {
        let (tmp, data, taken) = own_library();
        let original = bytes(&taken);
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, _) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        back_up(cx, handle, None);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("backup-status").is_none());
            assert!(window.try_find("backup-error").is_none());
        });
        for (to, title, advice) in [
            (
                taken.clone(),
                "There is already a file with that name",
                "Choose another name.",
            ),
            (
                tmp.path().join("no-such-folder/b.sqlite"),
                "The backup couldn't be saved",
                "",
            ),
        ] {
            back_up(cx, handle, Some(&to));
            turn(cx, handle, |window, _| {
                let error = window.find("backup-error");
                let said = error.label().unwrap().to_string();
                assert_eq!(error.role(), Some(gpui_kit::Role::Alert));
                assert!(said.starts_with(title), "{said}");
                assert!(said.contains(advice), "{said}");
                assert!(window.try_find("backup-status").is_none());
            });
        }
        assert_eq!(bytes(&taken), original);
        // The next one can still work, and the failure goes.
        back_up(cx, handle, Some(&tmp.path().join("b.sqlite")));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("backup-error").is_none());
            assert!(window.try_find("backup-status").is_some());
        });
        // Nor does it stay for the next time the dialog is opened.
        turn(cx, handle, |window, cx| window.press("escape", cx));
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("backup-status").is_none());
        });
        let lines = log.own_lines();
        assert!(
            lines.contains(&"ERROR rusty_media_scanner::collection_table: the backup couldn't be saved error=the file already exists".into()),
            "{lines:?}"
        );
        assert!(!log.text().contains(&*tmp.path().to_string_lossy()));
    }

    #[gpui_kit::test]
    fn the_backup_dialog_waits_for_the_backup(cx: &mut TestAppContext) {
        let (tmp, data, _) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        let to = tmp.path().join("b.sqlite");
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| app.save_backup(to.clone(), window, cx));
            window.render_frame(cx);
            assert_eq!(
                window.find("backup-status").label(),
                Some("Saving and checking the backup…")
            );
            assert!(window.try_find("backup-done").is_none());
            for id in ["backup-create", "backup-restore"] {
                window.click(id, cx);
            }
            window.render_frame(cx);
            assert!(window.try_find("backup-title").is_some());
            assert!(app.read(cx).import.is_none(), "no restore meanwhile");
        })
        .unwrap();
        assert!(!cx.did_prompt_for_new_path());
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            let said = window.find("backup-status").label().unwrap().to_string();
            assert!(said.starts_with("Backup saved at "), "{said}");
            window.press("escape", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("backup-title").is_none());
        });
    }

    #[gpui_kit::test]
    fn a_backup_can_be_cancelled_and_leaves_no_file(cx: &mut TestAppContext) {
        let (tmp, data, _) = own_library();
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, app) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        let folder = tmp.path().join("to");
        std::fs::create_dir(&folder).unwrap();
        let to = folder.join("b.sqlite");
        for way in ["backup-cancel", "close", "escape"] {
            cx.update_window(handle.into(), |_, window, cx| {
                app.update(cx, |app, cx| app.save_backup(to.clone(), window, cx));
                window.render_frame(cx);
                match way {
                    "escape" => window.press(way, cx),
                    id => window.click(id, cx),
                }
                window.render_frame(cx);
                // The library is still in use, so nothing else can start yet.
                assert_eq!(
                    window.find("backup-status").label(),
                    Some("Stopping the backup…"),
                    "{way}"
                );
                for id in ["backup-create", "backup-restore", "backup-cancel"] {
                    assert_eq!(window.find(id).disabled(), Some(true), "{way}: {id}");
                }
            })
            .unwrap();
            cx.run_until_parked();
            turn(cx, handle, |window, _| {
                assert_eq!(
                    window.find("backup-status").label(),
                    Some("The backup was cancelled. Nothing was saved."),
                    "{way}"
                );
                assert!(window.try_find("backup-error").is_none());
            });
            assert!(names(&folder).is_empty(), "{way}");
        }
        assert!(log.own_lines().contains(
            &"INFO rusty_media_scanner::collection_table: the backup was cancelled".into()
        ));
        assert!(!log.text().contains("ERROR"), "{}", log.text());
        // The next one isn't stopped by the last one's flag.
        back_up(cx, handle, Some(&to));
        turn(cx, handle, |window, cx| {
            let said = window.find("backup-status").label().unwrap().to_string();
            assert!(said.starts_with("Backup saved at "), "{said}");
            window.click("backup-done", cx);
        });
        assert_eq!(names(&folder), ["b.sqlite"]);
    }

    #[gpui_kit::test]
    fn a_cancel_that_comes_too_late_says_that_the_backup_was_saved(cx: &mut TestAppContext) {
        let (tmp, data, _) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        let to = tmp.path().join("b.sqlite");
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| app.save_backup(to.clone(), window, cx));
        })
        .unwrap();
        // The saving runs, but the window hasn't heard yet.
        while !to.exists() {
            assert!(cx.executor().tick(), "it never saved");
        }
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("backup-cancel", cx);
        })
        .unwrap();
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            let said = window.find("backup-status").label().unwrap().to_string();
            assert!(said.starts_with("Backup saved at "), "{said}");
        });
        assert!(to.exists());
    }

    #[gpui_kit::test]
    fn the_backup_dialog_keeps_apart_from_an_edit_and_from_an_import(cx: &mut TestAppContext) {
        let (_tmp, data, _) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        // An edit still being read doesn't open over it.
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| {
                app.table.clone().update(cx, |table, cx| {
                    table.set_selected_row(0, cx);
                });
                app.edit_item(window, cx);
                assert!(app.opening.is_some());
                app.open_backup(window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("form-dialog-title").is_none());
            assert!(window.try_find("backup-title").is_some());
            window.click("backup-done", cx);
        });
        // Nor does it open while a file is being chosen for an import.
        turn(cx, handle, |window, cx| window.click("open-import", cx));
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("backup-title").is_none());
        });
        cx.simulate_path_prompt_response(|_| None);
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("backup-title").is_some());
        });
    }

    #[gpui_kit::test]
    fn a_damaged_library_can_be_replaced_by_a_backup_and_is_kept(cx: &mut TestAppContext) {
        let (tmp, data, _) = own_library();
        let backup = tmp.path().join("mine.sqlite");
        backup_of(&data, &backup);
        let library = data.join("library.sqlite");
        let healthy = bytes(&library);
        // The other refusals have their own way out, and restoring isn't it.
        for harm in ["newer", "foreign", "a folder in its place"] {
            match harm {
                "newer" => newer_schema(&library),
                "foreign" => {
                    std::fs::copy(FLUTTER_27, &library).unwrap();
                }
                _ => {
                    std::fs::remove_file(&library).unwrap();
                    std::fs::create_dir(&library).unwrap();
                }
            }
            let (handle, _) = mount_source(cx, Source::Library(data.clone()));
            cx.run_until_parked();
            turn(cx, handle, |window, _| {
                assert!(window.try_find("library-error").is_some());
                assert!(window.try_find("refused-restore").is_none(), "{harm}");
            });
            if library.is_dir() {
                std::fs::remove_dir(&library).unwrap();
            }
            std::fs::write(&library, &healthy).unwrap();
        }
        let damaged = vec![0xAB; 8192];
        std::fs::write(&library, &damaged).unwrap();
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            let said = window.find("library-error").label().unwrap().to_string();
            assert!(said.contains("Restore a backup to carry on"), "{said}");
            assert!(
                window.try_find("open-backup").is_none(),
                "nothing to back up"
            );
        });
        choose(cx, handle, "refused-restore", Some(&backup));
        turn(cx, handle, |window, cx| {
            assert_eq!(
                value(window, "import-replaces"),
                "This replaces the library that couldn't be opened. It is kept in the previous folder, beside the new one."
            );
            window.click("import-confirm", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("library-error").is_none());
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
        });
        let kept = names(&data.join("previous"));
        assert_eq!(kept.len(), 1);
        assert_eq!(bytes(&data.join("previous").join(&kept[0])), damaged);
    }

    #[gpui_kit::test]
    fn a_restore_that_is_stopped_or_fails_leaves_the_library_and_no_workspace(
        cx: &mut TestAppContext,
    ) {
        let (tmp, data, _) = own_library();
        let backup = tmp.path().join("mine.sqlite");
        backup_of(&data, &backup);
        // What quitting at an earlier preview left goes with the next one.
        std::fs::create_dir_all(data.join("work/restore-0")).unwrap();
        std::fs::write(data.join("work/restore-0/restore.sqlite"), "a library").unwrap();
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        // Cancelled while it is read.
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| {
                app.import = Some(super::Import {
                    kind: super::Kind::Restore,
                    step: super::Step::Choosing,
                    cancel: Default::default(),
                });
                app.read_import(backup.clone(), window, cx);
            });
            window.render_frame(cx);
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!data.join("work").exists());
        // A file where the old library would go stops the swap before anything moves.
        std::fs::write(data.join("previous"), "in the way").unwrap();
        restore(cx, handle, Some(&backup));
        turn(cx, handle, |window, cx| window.click("import-confirm", cx));
        turn(cx, handle, |window, cx| {
            let said = window.find("import-error").label().unwrap().to_string();
            assert!(
                said.starts_with("The restore couldn't be finished."),
                "{said}"
            );
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
            assert!(window.try_find("add-item").is_some(), "it is open again");
            window.click("import-cancel", cx);
        });
        assert!(!data.join("work").exists());
    }

    #[gpui_kit::test]
    fn backup_and_restore_work_from_the_keyboard_in_a_small_window_at_large_text(
        cx: &mut TestAppContext,
    ) {
        let (tmp, data, _) = own_library();
        let backup = tmp.path().join("mine.sqlite");
        let (handle, _) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        turn(cx, handle, |window, cx| {
            tab_to(window, "open-backup", cx);
            assert_eq!(
                window.find("open-backup").label(),
                Some("Backup & restore…")
            );
            assert!(window.find("text-larger").visible());
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            tab_to(window, "backup-create", cx);
            window.press("enter", cx);
        });
        cx.simulate_new_path_selection(|_| Some(backup.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            for id in [
                "backup-title",
                "backup-create",
                "backup-restore",
                "backup-status",
                "backup-done",
            ] {
                let bounds = window.find(id).bounds();
                assert!(
                    window.find(id).visible()
                        && bounds.top() >= px(0.)
                        && bounds.bottom() <= px(500.)
                        && bounds.right() <= px(800.),
                    "{id} {bounds:?}"
                );
            }
            tab_to(window, "backup-restore", cx);
            window.press("enter", cx);
        });
        cx.simulate_path_prompt_response(|_| Some(vec![backup.clone()]));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            tab_to(window, "import-confirm", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("library-notice").is_some());
            window.press("down", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("detail-title").is_some());
        });
    }

    #[gpui_kit::test]
    fn a_backup_is_cancelled_from_the_keyboard_and_the_dialog_still_takes_keys(
        cx: &mut TestAppContext,
    ) {
        let (tmp, data, _) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        let to = tmp.path().join("b.sqlite");
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| app.save_backup(to.clone(), window, cx));
            window.render_frame(cx);
            tab_to(window, "backup-cancel", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!to.exists());
        turn(cx, handle, |window, cx| {
            assert_eq!(
                window.find("backup-status").label(),
                Some("The backup was cancelled. Nothing was saved.")
            );
            tab_to(window, "backup-done", cx);
            window.press("escape", cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("backup-title").is_none());
            window.click("open-backup", cx);
        });
        // And with no Tab in between.
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| app.save_backup(to.clone(), window, cx));
            window.render_frame(cx);
            tab_to(window, "backup-cancel", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.press("escape", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("backup-title").is_none());
        });
    }

    #[gpui_kit::test]
    fn help_offers_only_what_the_window_has(cx: &mut TestAppContext) {
        let (tmp, data, _) = own_library();
        for (folder, open) in [(data, true), (tmp.path().join("fresh"), false)] {
            let (handle, _) = mount_source(cx, Source::Library(folder));
            cx.run_until_parked();
            turn(cx, handle, |window, cx| window.press("f1", cx));
            turn(cx, handle, |window, _| {
                let about = value(window, "help-about");
                assert_eq!(about.contains("Import and Backup are in the sidebar"), open);
                assert_eq!(about.contains("No library is open"), !open);
            });
        }
    }

    #[gpui_kit::test]
    fn the_welcome_and_refusal_restore_buttons_can_be_reached_at_large_text(
        cx: &mut TestAppContext,
    ) {
        let damaged = tempfile::tempdir().unwrap();
        std::fs::write(damaged.path().join("library.sqlite"), vec![0xAB; 8192]).unwrap();
        let fresh = tempfile::tempdir().unwrap();
        for (ix, (folder, button)) in [
            (fresh.path(), "welcome-restore"),
            (damaged.path(), "refused-restore"),
        ]
        .into_iter()
        .enumerate()
        {
            let (handle, _) = mount_source(cx, Source::Library(folder.into()));
            cx.run_until_parked();
            cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
            // The text size is the app's, so the second window has it already.
            for _ in 0..if ix == 0 { 6 } else { 0 } {
                turn(cx, handle, |window, cx| window.click("text-larger", cx));
            }
            turn(cx, handle, |window, cx| tab_to(window, button, cx));
            turn(cx, handle, |window, cx| {
                let bounds = window.find(button).bounds();
                assert!(window.find(button).visible(), "{button} {bounds:?}");
                assert!(bounds.bottom() <= px(500.), "{button} {bounds:?}");
                window.press("enter", cx);
            });
            cx.simulate_path_prompt_response(|_| None);
            cx.run_until_parked();
        }
    }

    /// The library's settings file as JSON, without its version; `None` if there is none.
    fn saved_settings(data: &std::path::Path) -> Option<serde_json::Value> {
        let text = std::fs::read_to_string(data.join("settings.json")).ok()?;
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        Some(file["settings"].take())
    }

    /// Long enough for a change to have been saved.
    fn wait_for_settings(cx: &mut TestAppContext) {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(600));
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn the_view_the_text_size_and_the_window_are_as_you_left_them(cx: &mut TestAppContext) {
        let library = imported_library();
        let data = library.path().join("data");
        let source = Source::Library(data.clone());
        let (handle, _) = mount_source(cx, source.clone());
        cx.run_until_parked();
        // The system reports a window's bounds without a change too.
        cx.simulate_window_resize(handle.into(), size(px(1200.), px(800.)));
        wait_for_settings(cx);
        assert_eq!(
            saved_settings(&data),
            None,
            "opening a library saves nothing"
        );
        let mut title_width = px(0.);
        turn(cx, handle, |window, cx| {
            title_width = window.find(("col-header", 0usize)).bounds().size.width;
            window.click("view-grid", cx);
            window.click("text-larger", cx);
            window.click("text-larger", cx);
        });
        cx.simulate_window_resize(handle.into(), size(px(1000.), px(700.)));
        wait_for_settings(cx);
        let saved = saved_settings(&data).expect("the settings are saved");
        assert_eq!(saved["collection_view_mode"], "grid");
        assert_eq!(saved["text_scale_factor"], 1.2, "not 1.2000000476837158");
        assert_eq!(
            (&saved["window_width"], &saved["window_height"]),
            (&1000.0.into(), &700.0.into())
        );
        let options = cx.update(|cx| Remembered::load(&source).window_options(cx));
        // Test windows open in the corner of a display without a menu bar.
        assert_eq!(
            options.window_bounds.map(|bounds| bounds.get_bounds()),
            Some(gpui_kit::Bounds::new(
                point(px(0.), px(0.)),
                size(px(1000.), px(700.))
            ))
        );
        assert_eq!(options.window_min_size, Some(size(px(800.), px(600.))));
        // The next launch, as another app.
        let mut again = cx.new_app();
        let (handle, _) = mount_source(&mut again, source);
        again.run_until_parked();
        turn(&mut again, handle, |window, cx| {
            assert_eq!(window.find("text-size").label(), Some("Text size 120%"));
            assert_eq!(window.rem_size(), px(19.2));
            assert!(window.try_find("table").is_none(), "the grid is shown");
            assert!(!card_label(window, 0).is_empty());
            window.click("view-table", cx);
        });
        turn(&mut again, handle, |window, _| {
            let width = window.find(("col-header", 0usize)).bounds().size.width;
            assert!(
                (width - title_width * 1.2).abs() < px(0.01),
                "the columns fit the text: {title_width:?}, then {width:?}"
            );
        });
        turn(&mut again, handle, |window, cx| {
            // The steps go on from there.
            window.click("text-smaller", cx);
        });
        turn(&mut again, handle, |window, _| {
            assert_eq!(window.find("text-size").label(), Some("Text size 110%"));
            assert_eq!(window.rem_size(), px(17.6));
        });
        again.quit();
    }

    /// WCAG 2's contrast between two colours, the first drawn over the second.
    fn contrast(text: gpui_kit::Hsla, behind: gpui_kit::Hsla) -> f32 {
        let light = |colour: gpui_kit::Hsla| {
            let rgb = colour.to_rgb();
            let [r, g, b] = [rgb.r, rgb.g, rgb.b].map(|c| {
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (light(behind.blend(text)), light(behind));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[gpui_kit::test]
    fn the_table_headings_can_be_read_in_light_and_in_dark(cx: &mut TestAppContext) {
        let handle = mount(cx);
        for brightness in [Brightness::Light, Brightness::Dark] {
            turn(cx, handle, |window, cx| {
                super::show_brightness(brightness, window, cx);
                let theme = cx.theme();
                let behind = theme.background.blend(theme.table_head);
                let contrast = contrast(theme.table_head_foreground, behind);
                assert!(contrast >= 4.5, "{brightness:?}: {contrast}");
            });
        }
    }

    #[gpui_kit::test]
    fn the_theme_is_the_systems_until_one_is_chosen_and_then_as_you_left_it(
        cx: &mut TestAppContext,
    ) {
        let library = imported_library();
        let data = library.path().join("data");
        let source = Source::Library(data.clone());
        let (handle, _) = mount_source(cx, source.clone());
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            assert!(!cx.theme().is_dark(), "test windows are light");
            window.click("text-larger", cx);
            window.click("toggle-theme", cx);
        });
        turn(cx, handle, |window, cx| {
            let choices = [0usize, 1, 2].map(|ix| {
                let choice = window.find(ix);
                (
                    choice.label().unwrap().to_string(),
                    choice.checked() == Some(true),
                )
            });
            let choice = |label: &str, checked| (label.to_string(), checked);
            assert_eq!(
                choices,
                [
                    choice("System", true),
                    choice("Light", false),
                    choice("Dark", false)
                ]
            );
            window.click(2usize, cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(cx.theme().is_dark());
            assert_eq!(window.find("toggle-theme").label(), Some("Theme: Dark"));
            assert_eq!(window.rem_size(), px(17.6), "the text size stays");
        });
        wait_for_settings(cx);
        assert_eq!(saved_settings(&data).unwrap()["theme_brightness"], "dark");
        // The next launch, as another app.
        let mut again = cx.new_app();
        let (handle, _) = mount_source(&mut again, source);
        turn(&mut again, handle, |window, cx| {
            assert!(cx.theme().is_dark());
            assert_eq!(window.find("toggle-theme").label(), Some("Theme: Dark"));
            assert_eq!(window.rem_size(), px(17.6));
        });
        choose_theme(&mut again, handle, 0);
        turn(&mut again, handle, |window, cx| {
            assert!(!cx.theme().is_dark(), "the system's again");
            assert_eq!(window.find("toggle-theme").label(), Some("Theme: System"));
        });
        wait_for_settings(&mut again);
        assert_eq!(saved_settings(&data).unwrap()["theme_brightness"], "system");
        again.quit();
    }

    fn detail_width(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) -> f32 {
        // Twice, because the panels settle in the frame after the window's size changes.
        turn(cx, handle, |_, _| {});
        let mut width = 0.;
        turn(cx, handle, |window, _| {
            let (panel, room) = (window.find("detail-panel").bounds(), window.viewport_size());
            assert_eq!(panel.right(), room.width, "it ends at the window's edge");
            width = panel.size.width.into();
        });
        width
    }

    #[gpui_kit::test]
    fn the_detail_panel_is_as_wide_as_you_left_it(cx: &mut TestAppContext) {
        let library = imported_library();
        let data = library.path().join("data");
        // Every save so far wrote this default of MyMediaScanner's, so it isn't a choice.
        std::fs::write(
            data.join("settings.json"),
            r#"{"version":1,"settings":{"master_detail_split_ratio":0.45}}"#,
        )
        .unwrap();
        let source = Source::Library(data.clone());
        let (handle, view) = mount_source(cx, source.clone());
        cx.run_until_parked();
        assert_eq!(detail_width(cx, handle), 300.);
        turn(cx, handle, |window, cx| {
            let panel = window.find("detail-panel").bounds();
            let edge = point(panel.left(), panel.center().y);
            drag(window, edge, point(edge.x - px(80.), edge.y), cx);
        });
        assert_eq!(detail_width(cx, handle), 380.);
        wait_for_settings(cx);
        let saved = saved_settings(&data).unwrap();
        assert_eq!(saved["detail_panel_width"], 380.0);
        assert_eq!(saved["master_detail_split_ratio"], 0.45);
        cx.simulate_window_resize(handle.into(), size(px(1000.), px(700.)));
        assert_eq!(detail_width(cx, handle), 380., "the list takes the change");
        // The welcome and refusal screens take the panels' place.
        for hidden in [true, false] {
            view.update(cx, |app, cx| {
                app.table.update(cx, |table, cx| {
                    table.delegate_mut().first_run = hidden;
                    cx.notify();
                })
            });
            turn(cx, handle, |window, _| {
                assert_eq!(window.try_find("detail-panel").is_none(), hidden);
            });
        }
        assert_eq!(detail_width(cx, handle), 380., "shown again");
        wait_for_settings(cx);
        // The next launch, as another app.
        let before = std::fs::read(data.join("settings.json")).unwrap();
        let mut again = cx.new_app();
        let (handle, _) = mount_source(&mut again, source);
        again.run_until_parked();
        assert_eq!(detail_width(&mut again, handle), 380.);
        wait_for_settings(&mut again);
        again.quit();
        assert_eq!(
            std::fs::read(data.join("settings.json")).unwrap(),
            before,
            "a launch changes nothing"
        );
    }

    #[gpui_kit::test]
    fn a_wide_detail_panel_leaves_room_for_the_list(cx: &mut TestAppContext) {
        let library = imported_library();
        let data = library.path().join("data");
        let file = data.join("settings.json");
        for (kept, expected) in [(5000., 600.), (600., 600.), (10., 240.)] {
            let text = serde_json::json!({"version": 1, "settings": {"detail_panel_width": kept}});
            std::fs::write(&file, text.to_string()).unwrap();
            let mut app = cx.new_app();
            let (handle, _) = mount_source(&mut app, Source::Library(data.clone()));
            app.run_until_parked();
            assert_eq!(detail_width(&mut app, handle), expected, "{kept} kept");
            // The smallest window: 200 for the sidebar and 300 for the list.
            app.simulate_window_resize(handle.into(), size(px(800.), px(600.)));
            assert_eq!(detail_width(&mut app, handle), expected.min(300.));
            app.simulate_window_resize(handle.into(), size(px(1200.), px(800.)));
            assert_eq!(detail_width(&mut app, handle), expected, "it comes back");
            wait_for_settings(&mut app);
            app.quit();
            let saved = saved_settings(&data).unwrap()["detail_panel_width"].clone();
            assert_eq!(saved, kept, "only a drag changes it");
        }
    }

    #[gpui_kit::test]
    fn saving_one_thing_chooses_no_view_and_keeps_the_other_settings(cx: &mut TestAppContext) {
        let library = imported_library();
        let data = library.path().join("data");
        std::fs::write(
            data.join("settings.json"),
            r#"{"version":1,"settings":{"theme_brightness":"dark","playback_speed":1.5}}"#,
        )
        .unwrap();
        let source = Source::Library(data.clone());
        let (handle, _) = mount_source(cx, source.clone());
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(window.try_find("table").is_some());
        });
        cx.simulate_window_resize(handle.into(), size(px(1000.), px(700.)));
        wait_for_settings(cx);
        let saved = saved_settings(&data).unwrap();
        assert_eq!(saved["window_width"], 1000.0);
        assert_eq!(
            saved["collection_view_mode"],
            serde_json::Value::Null,
            "no view was chosen"
        );
        assert_eq!(saved["theme_brightness"], "dark");
        assert_eq!(saved["playback_speed"], 1.5);
        assert_eq!(
            Remembered::load(&source).settings.collection_view_mode,
            None
        );
    }

    #[gpui_kit::test]
    fn the_window_opens_on_the_display_it_was_on_or_in_the_middle_of_the_main_one(
        cx: &mut TestAppContext,
    ) {
        let library = imported_library();
        let data = library.path().join("data");
        let second = gpui_kit::DisplayId::new(7);
        cx.simulate_display_added(second, None);
        let uuid = cx.update(|cx| {
            let display = cx.displays().into_iter().find(|d| d.id() == second);
            display.unwrap().uuid().unwrap().to_string()
        });
        let text = serde_json::json!({"version": 1, "settings": {
            "window_display": uuid, "window_x": 140.0, "window_y": 120.0,
            "window_width": 1000.0, "window_height": 700.0,
        }});
        std::fs::write(data.join("settings.json"), text.to_string()).unwrap();
        let source = Source::Library(data);
        let opens = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let options = Remembered::load(&source).window_options(cx);
                let bounds = options.window_bounds.unwrap().get_bounds();
                (options.display_id, bounds.origin, bounds.size)
            })
        };
        let kept = size(px(1000.), px(700.));
        assert_eq!(opens(cx), (Some(second), point(px(140.), px(120.)), kept));
        cx.simulate_display_removed(second);
        let main = cx.update(|cx| cx.primary_display().map(|display| display.id()));
        assert_ne!(main, Some(second));
        assert_eq!(opens(cx), (main, point(px(460.), px(190.)), kept));
    }

    #[gpui_kit::test]
    fn resizing_is_saved_once_it_stops_and_full_screen_is_not(cx: &mut TestAppContext) {
        let library = imported_library();
        let data = library.path().join("data");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        for width in [900., 950., 1000., 1050.] {
            cx.simulate_window_resize(handle.into(), size(px(width), px(700.)));
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(300));
            cx.run_until_parked();
            assert_eq!(saved_settings(&data), None, "still resizing at {width}");
        }
        wait_for_settings(cx);
        assert_eq!(saved_settings(&data).unwrap()["window_width"], 1050.0);
        turn(cx, handle, |window, _| window.toggle_fullscreen());
        cx.simulate_window_resize(handle.into(), size(px(1920.), px(1080.)));
        wait_for_settings(cx);
        assert_eq!(
            saved_settings(&data).unwrap()["window_width"],
            1050.0,
            "the window comes back as it was before full screen"
        );
    }

    #[gpui_kit::test]
    fn quitting_saves_what_was_just_changed(cx: &mut TestAppContext) {
        let library = imported_library();
        let data = library.path().join("data");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("view-grid", cx));
        assert_eq!(saved_settings(&data), None, "not yet");
        cx.update(|cx| cx.shutdown());
        assert_eq!(
            saved_settings(&data).unwrap()["collection_view_mode"],
            "grid"
        );
    }

    /// Whether the window is still there.
    fn is_open(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) -> bool {
        cx.update_window(handle.into(), |_, _, _| {}).is_ok()
    }

    /// Presses the window's close button. The system closes the window only if this says yes.
    fn may_close(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) -> bool {
        gpui_kit::VisualTestContext::from_window(handle.into(), cx).simulate_close()
    }

    #[gpui_kit::test]
    fn the_menu_bar_has_quit_and_the_usual_edit_commands(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            super::bind_keys(cx);
            super::set_menus(cx);
            let menus = cx.get_menus().unwrap();
            let named: Vec<_> = menus
                .iter()
                .map(|menu| {
                    let items = menu.items.iter().filter_map(|item| match item {
                        gpui_kit::OwnedMenuItem::Action { name, .. } => Some(name.to_string()),
                        _ => None,
                    });
                    (menu.name.to_string(), items.collect::<Vec<_>>())
                })
                .collect();
            let expected = [
                ("Rusty Media Scanner", vec!["Quit Rusty Media Scanner"]),
                (
                    "Edit",
                    vec!["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"],
                ),
            ];
            assert_eq!(named.len(), expected.len(), "{named:?}");
            for ((name, items), (wanted, wanted_items)) in named.iter().zip(&expected) {
                assert_eq!((name.as_str(), items.len()), (*wanted, wanted_items.len()));
                assert_eq!(items, wanted_items);
            }
        });
    }

    #[gpui_kit::test]
    fn quit_closes_the_window_from_anywhere_in_it(cx: &mut TestAppContext) {
        for dialog in [None, Some("open-backup"), Some("help")] {
            let (_tmp, data, _) = own_library();
            let (handle, _) = mount_source(cx, Source::Library(data));
            cx.run_until_parked();
            if let Some(dialog) = dialog {
                turn(cx, handle, |window, cx| window.click(dialog, cx));
            }
            turn(cx, handle, |window, cx| window.press("secondary-q", cx));
            assert!(!is_open(cx, handle), "{dialog:?}");
        }
    }

    #[gpui_kit::test]
    fn leaving_during_a_backup_cancels_it_and_waits_until_it_has_stopped(cx: &mut TestAppContext) {
        for quit in [true, false] {
            let (tmp, data, _) = own_library();
            let (handle, app) = mount_source(cx, Source::Library(data));
            cx.run_until_parked();
            turn(cx, handle, |window, cx| window.click("open-backup", cx));
            let folder = tmp.path().join("to");
            std::fs::create_dir(&folder).unwrap();
            let to = folder.join("b.sqlite");
            cx.update_window(handle.into(), |_, window, cx| {
                app.update(cx, |app, cx| app.save_backup(to, window, cx));
                window.render_frame(cx);
                let kept = app.update(cx, |app, cx| !app.may_close(window, cx));
                assert!(kept, "the backup is still being saved");
                window.render_frame(cx);
                assert_eq!(
                    window.find("backup-status").label(),
                    Some("Stopping the backup…")
                );
                if quit {
                    window.press("secondary-q", cx);
                }
            })
            .unwrap();
            cx.run_until_parked();
            assert!(
                !is_open(cx, handle),
                "it closes once the backup has stopped"
            );
            assert!(names(&folder).is_empty(), "no unfinished file is left");
        }
    }

    #[gpui_kit::test]
    fn the_close_button_closes_a_window_that_is_not_saving_a_backup(cx: &mut TestAppContext) {
        let (tmp, data, _) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        assert!(may_close(cx, handle));
        cx.update_window(handle.into(), |_, window, cx| {
            let to = tmp.path().join("b.sqlite");
            app.update(cx, |app, cx| app.save_backup(to, window, cx));
        })
        .unwrap();
        assert!(!may_close(cx, handle));
        cx.run_until_parked();
        assert!(!is_open(cx, handle));
    }

    #[gpui_kit::test]
    fn a_backup_that_fails_as_you_leave_keeps_the_window_to_say_so(cx: &mut TestAppContext) {
        let (tmp, data, _) = own_library();
        let (handle, app) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-backup", cx));
        let taken = tmp.path().join("taken.sqlite");
        std::fs::write(&taken, "mine").unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| app.save_backup(taken, window, cx));
            app.update(cx, |app, cx| app.may_close(window, cx));
        })
        .unwrap();
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(window.try_find("backup-error").is_some());
        });
        // It was told, so leaving again leaves.
        assert!(may_close(cx, handle));
    }

    #[gpui_kit::test]
    fn closing_the_window_loses_nothing(cx: &mut TestAppContext) {
        let library = imported_library();
        let data = library.path().join("data");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("text-larger", cx);
            window.remove_window();
        });
        // The app quits with its last window, which saves at once. This is the timer's save.
        wait_for_settings(cx);
        assert_eq!(saved_settings(&data).unwrap()["text_scale_factor"], 1.1);
    }

    #[gpui_kit::test]
    fn the_demo_and_the_welcome_screen_save_nothing(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("text-larger", cx));
        cx.simulate_window_resize(handle.into(), size(px(1000.), px(700.)));
        wait_for_settings(cx);
        assert!(!data.exists(), "the welcome screen creates nothing");
        // Once there is a library, it keeps what you had set.
        turn(cx, handle, |window, cx| window.click("start-empty", cx));
        cx.run_until_parked();
        wait_for_settings(cx);
        let saved = saved_settings(&data).unwrap();
        assert_eq!(
            (&saved["text_scale_factor"], &saved["window_width"]),
            (&1.1.into(), &1000.0.into())
        );

        let mut demo = cx.new_app();
        let handle = mount(&mut demo);
        demo.run_until_parked();
        turn(&mut demo, handle, |window, cx| {
            assert_eq!(window.find("text-size").label(), Some("Text size 100%"));
            window.click("view-grid", cx);
        });
        wait_for_settings(&mut demo);
        demo.quit();
        assert_eq!(names(tmp.path()), ["data"]);
    }

    #[gpui_kit::test]
    fn a_library_that_did_not_open_gets_no_settings(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("library.sqlite"), b"not a database").unwrap();
        let (handle, _) = mount_source(cx, Source::Library(tmp.path().into()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("text-larger", cx));
        wait_for_settings(cx);
        cx.update(|cx| cx.shutdown());
        assert_eq!(names(tmp.path()), ["library.sqlite"]);
    }

    #[gpui_kit::test]
    fn a_settings_file_it_cannot_read_is_left_alone_and_the_window_says_so(
        cx: &mut TestAppContext,
    ) {
        for (text, says) in [
            (
                r#"{"version":2,"settings":{"collection_view_mode":"grid"}}"#,
                "newer version",
            ),
            ("{ not json", "can't be read"),
        ] {
            let library = imported_library();
            let data = library.path().join("data");
            std::fs::write(data.join("settings.json"), text).unwrap();
            let (log, _guard) = crate::logging::tests::capture();
            let mut cx = cx.new_app();
            let (handle, _) = mount_source(&mut cx, Source::Library(data.clone()));
            cx.run_until_parked();
            turn(&mut cx, handle, |window, cx| {
                let notice = window.find("library-notice").label().unwrap().to_string();
                assert!(notice.contains(says), "{notice}");
                assert!(notice.contains("settings.json"), "{notice}");
                assert_eq!(
                    window.find("collection-status").label(),
                    Some("6 items"),
                    "the library opens all the same"
                );
                assert!(window.try_find("table").is_some());
                window.click("view-grid", cx);
                window.click("dismiss-notice", cx);
            });
            wait_for_settings(&mut cx);
            cx.quit();
            assert_eq!(
                std::fs::read_to_string(data.join("settings.json")).unwrap(),
                text
            );
            let lines = log.own_lines();
            let said = lines.iter().filter(|line| line.contains("settings"));
            assert_eq!(said.count(), 1, "said once, and no save tried: {lines:?}");
            assert!(!log.text().contains(&*library.path().to_string_lossy()));
        }
    }

    type Asked = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

    /// Answers for the services in place of the network, and notes what they are asked.
    fn answer(
        cx: &mut TestAppContext,
        app: &Entity<CatalogueApp>,
        reply: impl Fn(&str) -> Result<Vec<u8>, covers::Failure> + Send + Sync + 'static,
    ) -> Asked {
        let asked = Asked::default();
        let note = asked.clone();
        app.update(cx, |app, cx| {
            app.covers.update(cx, |covers, _| {
                covers.answer_with(std::sync::Arc::new(move |address| {
                    note.lock().unwrap().push(address.to_string());
                    reply(address)
                }))
            })
        });
        asked
    }

    fn a_cover() -> Vec<u8> {
        covers::tests::picture(300, 450, [200, 60, 20])
    }

    /// The addresses asked for since the last look.
    fn asked_now(asked: &Asked) -> Vec<String> {
        std::mem::take(&mut *asked.lock().unwrap())
    }

    /// Every item of a library with a cover of its own.
    fn with_covers(library: &tempfile::TempDir) -> std::path::PathBuf {
        let data = library.path().join("data");
        in_library(
            &data,
            "UPDATE media_items SET cover_url = 'https://covers.example/' || id || '.png'",
        );
        data
    }

    fn turn_covers(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) {
        turn(cx, handle, |window, cx| window.click("open-covers", cx));
        turn(cx, handle, |window, cx| window.click("show-covers", cx));
        turn(cx, handle, |window, cx| window.click("covers-done", cx));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(600));
        cx.run_until_parked();
        turn(cx, handle, |_, _| {});
    }

    #[gpui_kit::test]
    fn a_cover_of_any_shape_fills_its_space_and_leaves_the_text_free(cx: &mut TestAppContext) {
        for (width, height) in [(300, 450), (400, 400), (120, 900), (900, 200)] {
            let library = imported_library();
            let data = with_covers(&library);
            let (handle, app) = mount_source(cx, Source::Library(data));
            answer(cx, &app, move |_| {
                Ok(covers::tests::picture(width, height, [200, 60, 20]))
            });
            cx.run_until_parked();
            turn(cx, handle, |window, cx| window.click("view-grid", cx));
            turn(cx, handle, |window, cx| window.click(("card", 0usize), cx));
            turn_covers(cx, handle);
            turn(cx, handle, |window, _| {
                let shape = format!("{width} × {height}");
                for ix in 0..6usize {
                    let card = window.find(("card", ix)).bounds();
                    let cover = window.find(("cover", ix)).bounds();
                    let text = window.find(("card-text", ix)).bounds();
                    assert_eq!(cover.origin, card.origin + point(px(2.), px(2.)), "{shape}");
                    assert_eq!(cover.size.width, card.size.width - px(4.), "{shape}");
                    let gap = text.top() - cover.bottom();
                    assert!(gap.abs() < px(1.), "{shape}: {gap:?} above the text");
                }
                assert_eq!(
                    window.find("detail-cover-picture").bounds(),
                    window.find("detail-cover").bounds(),
                    "{shape}"
                );
            });
        }
    }

    #[gpui_kit::test]
    fn nobody_is_asked_for_a_cover_until_covers_are_turned_on(cx: &mut TestAppContext) {
        let library = imported_library();
        let data = with_covers(&library);
        let source = Source::Library(data.clone());
        let (handle, app) = mount_source(cx, source.clone());
        let asked = answer(cx, &app, |_| Ok(a_cover()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("view-grid", cx));
        turn(cx, handle, |window, cx| window.click(("card", 0usize), cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("detail-title").is_some());
            assert!(window.try_find("detail-cover").is_none());
            assert!(window.try_find(("cover", 0usize)).is_none());
        });
        assert_eq!(asked_now(&asked), [""; 0], "off until it is turned on");
        assert!(!data.join("covers").exists());

        turn_covers(cx, handle);
        turn(cx, handle, |window, _| {
            assert!((0..6usize).all(|ix| window.try_find(("cover", ix)).is_some()));
            assert!(window.find("detail-cover").visible());
        });
        let mut addresses = asked_now(&asked);
        addresses.sort();
        addresses.dedup();
        assert_eq!(
            addresses.len(),
            6,
            "each once, for both views: {addresses:?}"
        );
        assert!(addresses[0].starts_with("https://covers.example/med-"));
        assert_eq!(names(&data.join("covers")).len(), 6);
        assert_eq!(saved_settings(&data).unwrap()["show_covers"], true);

        // The next launch, as another app: they are here already.
        let mut again = cx.new_app();
        let (handle, app) = mount_source(&mut again, source);
        let asked = answer(&mut again, &app, |_| Err(covers::Failure::Unreachable));
        again.run_until_parked();
        turn(&mut again, handle, |_, _| {});
        turn(&mut again, handle, |window, _| {
            assert!(
                window.try_find(("cover", 5usize)).is_some(),
                "without a network"
            );
        });
        assert_eq!(asked_now(&asked), [""; 0]);
        turn_covers(&mut again, handle);
        turn(&mut again, handle, |window, _| {
            assert!(window.try_find(("cover", 0usize)).is_none(), "off again");
        });
        assert_eq!(saved_settings(&data).unwrap()["show_covers"], false);
        assert_eq!(
            names(&data.join("covers")).len(),
            6,
            "kept for the next time"
        );
        again.quit();
    }

    #[gpui_kit::test]
    fn only_the_covers_on_screen_are_asked_for(cx: &mut TestAppContext) {
        let library = long_library();
        let data = with_covers(&library);
        let (handle, app) = mount_source(cx, Source::Library(data));
        let asked = answer(cx, &app, |_| Ok(a_cover()));
        cx.run_until_parked();
        turn_covers(cx, handle);
        assert_eq!(asked_now(&asked), [""; 0], "the table shows none");
        turn(cx, handle, |window, cx| window.click("view-grid", cx));
        turn(cx, handle, |_, _| {});
        let first = asked_now(&asked);
        let total = app.read_with(cx, |app, cx| app.table.read(cx).delegate().rows.len());
        assert!(
            (4..40).contains(&first.len()) && first.len() < total / 2,
            "{} of {total}",
            first.len()
        );
        // To the end at once: what was passed on the way is never asked for.
        turn(cx, handle, |window, cx| {
            window.click(("card", 0usize), cx);
            window.press("end", cx);
        });
        turn(cx, handle, |_, _| {});
        turn(cx, handle, |window, _| {
            assert!(window.try_find(("cover", total - 1)).is_some());
        });
        let last = asked_now(&asked);
        assert!((1..40).contains(&last.len()), "{}", last.len());
        assert!(last.iter().all(|address| !first.contains(address)));
        // Turned on far down the list, the first row isn't asked for, though the list measures it.
        app.update(cx, |app, cx| {
            app.show_covers(false, cx);
            app.show_covers(true, cx);
        });
        cx.run_until_parked();
        let first = app.read_with(cx, |app, cx| app.covers.read(cx).get(&first[0]));
        assert!(first.is_none(), "the first cards are far away");
        // Drawn again by itself.
        cx.update_window(handle.into(), |_, window, _| {
            assert!(window.try_find(("cover", total - 1)).is_some());
        })
        .unwrap();
        // Back to the table: only the selected item's.
        turn(cx, handle, |window, cx| {
            window.click("view-table", cx);
            window.render_frame(cx);
            window.click("sort-direction", cx);
        });
        turn(cx, handle, |_, _| {});
        assert!(asked_now(&asked).len() <= 1);
    }

    #[gpui_kit::test]
    fn a_cover_that_does_not_come_leaves_the_placeholder_and_no_address_in_the_log(
        cx: &mut TestAppContext,
    ) {
        let (log, _guard) = crate::logging::tests::capture();
        let library = imported_library();
        let data = with_covers(&library);
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        // One is never there; the others can't be reached.
        let asked = answer(cx, &app, |address| {
            Err(if address.contains("med-book-1") {
                covers::Failure::NoCover
            } else {
                covers::Failure::Unreachable
            })
        });
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("view-grid", cx));
        turn_covers(cx, handle);
        turn(cx, handle, |window, _| {
            assert!((0..6usize).all(|ix| window.try_find(("cover", ix)).is_none()));
            assert!(window.find(("card", 0usize)).visible());
        });
        assert_eq!(asked_now(&asked).len(), 6);
        let text = log.lines().join("\n");
        assert!(text.contains("a cover couldn't be loaded"), "{text}");
        assert!(
            !text.contains("covers.example") && !text.contains("med-"),
            "{text}"
        );
        assert!(!data.join("covers").exists());
        turn(cx, handle, |_, _| {});
        assert_eq!(asked_now(&asked).len(), 0, "not again at each draw");
        // A minute later, the ones that may work now are tried again, with nothing drawn meanwhile.
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(61));
        cx.run_until_parked();
        let again = asked_now(&asked);
        assert_eq!(again.len(), 5, "{again:?}");
        assert!(!again.iter().any(|address| address.contains("med-book-1")));
    }

    #[gpui_kit::test]
    fn turning_covers_off_stops_what_is_waiting(cx: &mut TestAppContext) {
        let library = imported_library();
        let data = with_covers(&library);
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        let asked = answer(cx, &app, |_| Ok(a_cover()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("view-grid", cx));
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| app.show_covers(true, cx));
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(handle.into(), |_, _, cx| {
            app.update(cx, |app, cx| {
                assert_eq!(app.covers.read(cx).under_way(), 4, "a few at a time");
                app.show_covers(false, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        turn(cx, handle, |_, _| {});
        assert_eq!(asked_now(&asked), [""; 0]);
        assert!(!data.join("covers").exists());
    }

    #[gpui_kit::test]
    fn leaving_the_grid_leaves_its_covers_and_the_panel_draws_its_own(cx: &mut TestAppContext) {
        let library = long_library();
        let data = with_covers(&library);
        let (handle, app) = mount_source(cx, Source::Library(data));
        let asked = answer(cx, &app, |_| Ok(a_cover()));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            app.update(cx, |app, cx| {
                app.show_covers(true, cx);
                app.show_as_grid(true, window, cx);
            });
            window.render_frame(cx);
            app.update(cx, |app, cx| app.show_as_grid(false, window, cx));
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let first = asked_now(&asked);
        assert!(first.len() <= 4, "only those under way: {}", first.len());
        // The panel shows its cover when it comes, without anything else being drawn.
        turn(cx, handle, |window, cx| {
            window.press("end", cx);
            app.update(cx, |app, cx| {
                app.table
                    .update(cx, |table, cx| table.set_selected_row(300, cx))
            });
        });
        assert_eq!(asked_now(&asked).len(), 1);
        let draws = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = draws.clone();
        let _seen = cx.update(|cx| cx.observe(&app, move |_, _| count.set(count.get() + 1)));
        app.update(cx, |app, cx| app.covers.update(cx, |_, cx| cx.notify()));
        cx.run_until_parked();
        assert!(draws.get() > 0);
    }

    #[gpui_kit::test]
    fn the_demo_and_the_welcome_screen_offer_no_covers(cx: &mut TestAppContext) {
        let (handle, _) = mount_view(cx);
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(window.try_find("open-covers").is_none());
        });
        let tmp = tempfile::tempdir().unwrap();
        let mut first_run = cx.new_app();
        let (handle, _) = mount_source(&mut first_run, Source::Library(tmp.path().join("new")));
        first_run.run_until_parked();
        turn(&mut first_run, handle, |window, _| {
            assert!(window.try_find("welcome-title").is_some());
            assert!(window.try_find("open-covers").is_none());
        });
        first_run.quit();
    }

    #[gpui_kit::test]
    fn covers_can_be_turned_on_from_the_keyboard_in_a_small_window_at_large_text(
        cx: &mut TestAppContext,
    ) {
        let library = imported_library();
        let data = with_covers(&library);
        let (handle, app) = mount_source(cx, Source::Library(data));
        answer(cx, &app, |_| Ok(a_cover()));
        cx.run_until_parked();
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        turn(cx, handle, |window, cx| {
            tab_to(window, "open-covers", cx);
            assert!(window.find("open-covers").visible());
            assert!(window.find("text-larger").visible());
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            for id in ["covers-title", "show-covers", "covers-done"] {
                let bounds = window.find(id).bounds();
                assert!(
                    window.find(id).visible()
                        && bounds.top() >= px(0.)
                        && bounds.bottom() <= px(500.)
                        && bounds.right() <= px(800.),
                    "{id} {bounds:?}"
                );
            }
            tab_to(window, "show-covers", cx);
            window.press("space", cx);
        });
        assert!(app.read_with(cx, |app, cx| app.covers.read(cx).is_on()));
        turn(cx, handle, |window, cx| {
            tab_to(window, "covers-done", cx);
            window.press("enter", cx);
        });
        assert!(
            app.read_with(cx, |app, cx| app.covers.read(cx).is_on()),
            "Enter on Done changes nothing"
        );
    }

    /// A library with its Scan screen open.
    fn scanning(
        cx: &mut TestAppContext,
        data: &std::path::Path,
    ) -> (WindowHandle<base::Root>, Entity<CatalogueApp>) {
        let (handle, app) = mount_source(cx, Source::Library(data.into()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| window.click("open-scan", cx));
        (handle, app)
    }

    /// What a USB scanner does: it types the code and presses Enter, wherever the focus is.
    fn scan(cx: &mut TestAppContext, handle: WindowHandle<base::Root>, code: &str) {
        turn(cx, handle, |window, cx| {
            window.input(code, cx);
            window.press("enter", cx);
        });
    }

    /// The answer, once the field is seen to be ready for the next scan.
    fn answered(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) -> String {
        let mut said = String::new();
        turn(cx, handle, |window, _| {
            let field = window.find("scan-field");
            assert_eq!(field.focused(), Some(true), "ready for the next scan");
            assert_eq!(field.value(), Some(""));
            said = label(window, "scan-answer").unwrap_or_default();
        });
        said
    }

    #[gpui_kit::test]
    fn a_scan_says_whether_the_barcode_is_in_the_library(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = scanning(cx, &tmp.path().join("data"));
        assert_eq!(answered(cx, handle), "", "nothing yet");
        turn(cx, handle, |window, _| {
            assert_eq!(value(window, "main-title"), "Scan");
            assert!(window.try_find("search").is_none());
        });
        for (code, said, item) in [
            (
                "5012345678900",
                "5012345678900 is in your collection.",
                "Fixture Film 千と千尋 Café · Film · 2001",
            ),
            // A scanner that leaves out the first zero.
            (
                "12345678905",
                "012345678905 is in your collection.",
                "Fixture Album Ünïcødé · Music",
            ),
            (
                "0000000000017",
                "0000000000017 is in your collection.",
                "Fixture Game · Game",
            ),
            (
                "5000000000017",
                "5000000000017 is on your wishlist.",
                "Fixture Series 📺 · TV · Wishlist",
            ),
            // In the trash.
            (
                "5012345678917",
                "5012345678917 isn't in your collection.",
                "",
            ),
            (
                "978-0-00-000000-2",
                "9780000000002 is in your collection.",
                "Fixture Novel — Ñandú · Book",
            ),
        ] {
            scan(cx, handle, code);
            assert_eq!(answered(cx, handle), said);
            turn(cx, handle, |window, _| {
                let found = window.try_find(("scan-match", 0usize));
                let found = found.map(|item| item.label().unwrap_or_default().to_string());
                assert_eq!(found.unwrap_or_default(), item);
                assert!(window.try_find(("scan-match", 1usize)).is_none());
            });
        }
    }

    /// Answers lookups in place of the network, and lists what was asked. Nothing waits.
    fn answer_lookups(
        cx: &mut TestAppContext,
        app: &Entity<CatalogueApp>,
        reply: impl Fn(&str) -> Result<Reply, Trouble> + Send + Sync + 'static,
    ) -> Asked {
        let asked = Asked::default();
        let list = asked.clone();
        cx.update(|cx| {
            let scan = app.read(cx).scan.clone();
            scan.update(cx, |scan, cx| {
                let ask = std::sync::Arc::new(move |address: &str| {
                    list.lock().unwrap().push(address.into());
                    reply(address)
                });
                scan.answer_with(ask, cx)
            });
        });
        asked
    }

    fn reply(status: u16, body: &str) -> Result<Reply, Trouble> {
        Ok(Reply {
            status,
            retry_after: None,
            body: body.into(),
        })
    }

    const ONE_RELEASE: &str = r#"{"releases":[{"id":"r-1","title":"Made-up Album","status":"Official",
        "date":"2001-08-27","country":"GB","artist-credit":[{"name":"A Band"}],
        "label-info":[{"catalog-number":"FIX 101","label":{"name":"A Label"}}],
        "media":[{"format":"CD","track-count":9}]}]}"#;

    fn one_release(address: &str) -> Result<Reply, Trouble> {
        if address.contains("/release/?") {
            reply(200, ONE_RELEASE)
        } else if address.contains("musicbrainz.org/ws/2/release/r-1") {
            let release = ONE_RELEASE.trim_start_matches(r#"{"releases":["#);
            reply(200, release.strip_suffix("]}").unwrap())
        } else {
            reply(404, "")
        }
    }

    fn look_up_online(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) {
        turn(cx, handle, |window, cx| window.click("look-up-online", cx));
    }

    fn online(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) -> Vec<String> {
        answered(cx, handle);
        let mut said = Vec::new();
        turn(cx, handle, |window, _| {
            said.extend(label(window, "scan-online"));
            said.extend((0usize..).map_while(|ix| {
                let release = window.try_find(("scan-release", ix))?;
                release.label().map(String::from)
            }));
        });
        said
    }

    #[gpui_kit::test]
    fn nobody_is_asked_about_a_barcode_until_lookups_are_turned_on(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = scanning(cx, &data);
        let asked = answer_lookups(cx, &app, one_release);
        scan(cx, handle, "4006381333931");
        assert_eq!(online(cx, handle), [""; 0]);
        look_up_online(cx, handle);
        assert_eq!(online(cx, handle), [""; 0], "turning it on is not a scan");
        assert!(asked.lock().unwrap().is_empty());
        cx.executor().advance_clock(SECOND);

        scan(cx, handle, "4006381333931");
        assert_eq!(
            online(cx, handle),
            [
                "MusicBrainz has it.",
                "Made-up Album · A Band · 2001 · CD · A Label"
            ]
        );
        assert_eq!(asked.lock().unwrap().len(), 3);
        assert!(asked.lock().unwrap()[0].contains("barcode%3A4006381333931"));
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(saved_settings(&data).unwrap()["look_up_online"], true);

        // It is remembered, and so is the answer.
        let mut again = cx.clone();
        let (handle, app) = scanning(&mut again, &data);
        let asked = answer_lookups(&mut again, &app, |_| Err(Trouble::Unreachable));
        scan(&mut again, handle, "4006381333931");
        assert_eq!(online(&mut again, handle).len(), 2);
        assert!(asked.lock().unwrap().is_empty(), "it was kept");
        look_up_online(&mut again, handle);
        assert_eq!(online(&mut again, handle), [""; 0]);
        scan(&mut again, handle, "4006381333948");
        assert_eq!(online(&mut again, handle), [""; 0]);
        assert!(asked.lock().unwrap().is_empty());
    }

    const ISBN: &str = "9780330258647";
    const ONE_BOOK: &str = r#"{"ISBN:9780330258647":{"title":"Made-up Book","authors":[{"name":"A Writer"},
        {"name":"Another"}],"publishers":[{"name":"A Press"}],"publish_date":"October 12, 1979",
        "number_of_pages":180,"subjects":[{"name":"Humour"}],
        "cover":{"large":"https://covers.example.com/1-L.jpg"},
        "identifiers":{"isbn_10":["0330258648"],"isbn_13":["9780330258647"]}}}"#;

    /// Music and books, each only from its own service.
    fn one_of_each(address: &str) -> Result<Reply, Trouble> {
        if address.starts_with("https://openlibrary.org/api/books?") {
            reply(200, ONE_BOOK)
        } else {
            one_release(address)
        }
    }

    #[gpui_kit::test]
    fn each_barcode_is_asked_of_its_own_service_and_only_if_the_library_does_not_have_it(
        cx: &mut TestAppContext,
    ) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, one_of_each);
        look_up_online(cx, handle);
        for code in ["5012345678900", "5000000000017", "tt0133093", "rubbish"] {
            scan(cx, handle, code);
            assert_eq!(online(cx, handle), [""; 0], "{code}");
        }
        assert!(asked.lock().unwrap().is_empty());
        let art = "coverartarchive.org";
        for (code, services, said) in [
            ("96385074", &[MUSIC, MUSIC, art][..], "MusicBrainz has it."),
            (ISBN, &[BOOKS], "Open Library has it."),
            (
                "0330258648",
                &[BOOKS, SHOPS],
                "Open Library and UPCitemdb don't know it.",
            ),
        ] {
            asked.lock().unwrap().clear();
            scan(cx, handle, code);
            assert_eq!(online(cx, handle)[0], said, "{code}");
            assert_eq!(hosts(&asked), services, "{code}");
        }
    }

    #[gpui_kit::test]
    fn a_book_is_checked_and_saved_and_its_answer_is_kept(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = scanning(cx, &data);
        let asked = answer_lookups(cx, &app, one_of_each);
        look_up_online(cx, handle);
        scan(cx, handle, ISBN);
        let book = [
            "Open Library has it.",
            "Made-up Book · A Writer, Another · 1979 · A Press",
        ];
        assert_eq!(online(cx, handle), book);
        cx.executor().advance_clock(SECOND);
        scan(cx, handle, ISBN);
        assert_eq!(online(cx, handle), book);
        assert_eq!(asked.lock().unwrap().len(), 1, "it was kept");
        assert_eq!(
            stored(
                &data,
                &format!(
                    "SELECT source_api, media_type_hint FROM barcode_cache WHERE barcode = '{ISBN}'"
                )
            ),
            ["open_library", "book"]
        );
        turn(cx, handle, |window, cx| window.click("scan-use", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(
                value(window, "form-source"),
                "Open Library gave these details. Change what isn't right."
            );
            assert_eq!(value(window, "form-subtitle"), "A Writer, Another");
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(
            answered(cx, handle),
            format!("{ISBN} is in your collection.")
        );
        assert_eq!(
            stored(
                &data,
                "SELECT title, subtitle, CAST(year AS TEXT), publisher, barcode_type, media_type,
                 source_apis, genres, cover_url, extra_metadata
                 FROM media_items ORDER BY rowid DESC LIMIT 1"
            ),
            [
                "Made-up Book",
                "A Writer, Another",
                "1979",
                "A Press",
                "isbn13",
                "book",
                r#"["open_library"]"#,
                r#"["Humour"]"#,
                "https://covers.example.com/1-L.jpg",
                r#"{"authors":["A Writer","Another"],"isbn10":"0330258648","isbn13":"9780330258647","page_count":180}"#
            ]
        );
    }

    const UNKNOWN: &str = "4006381333931";

    /// Nobody knows a barcode, and each service has two of every title.
    fn two_of_each_title(address: &str) -> Result<Reply, Trouble> {
        if address.starts_with("https://openlibrary.org/search.json?") {
            reply(
                200,
                r#"{"docs":[{"key":"/works/a","title":"First Book","author_name":["A Writer"],"first_publish_year":1979},
                    {"key":"/works/b","title":"Second Book","author_name":["Another"],"first_publish_year":1980,"cover_i":7}]}"#,
            )
        } else if address.starts_with("https://openlibrary.org/") || address.contains("barcode%3A")
        {
            reply(200, "{}")
        } else {
            two_releases(address)
        }
    }

    /// Scans a code that nobody knows, and searches for a title.
    fn search_title(cx: &mut TestAppContext, handle: WindowHandle<base::Root>, title: &str) {
        turn(cx, handle, |window, cx| {
            replace(window, "scan-title", title, cx);
            window.press("enter", cx);
        });
    }

    #[gpui_kit::test]
    fn a_title_is_searched_for_when_the_barcode_is_not_known(cx: &mut TestAppContext) {
        let (log, _guard) = crate::logging::tests::capture();
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let kept = "SELECT CAST(count(*) AS TEXT) FROM barcode_cache";
        let (handle, app) = scanning(cx, &data);
        let asked = answer_lookups(cx, &app, two_of_each_title);
        look_up_online(cx, handle);
        let before = stored(&data, kept);
        scan(cx, handle, UNKNOWN);
        assert_eq!(
            online(cx, handle),
            ["MusicBrainz and UPCitemdb don't know it."]
        );
        asked.lock().unwrap().clear();
        search_title(cx, handle, "  Made-up Title ");
        assert_eq!(
            online(cx, handle)[0],
            "MusicBrainz offers 2 releases. Choose yours, or change the title."
        );
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert!(asked.lock().unwrap()[0].contains("release%3A%28made%5C-up+title%29"));
        turn(cx, handle, |window, cx| {
            assert_eq!(
                value(window, "scan-title"),
                "  Made-up Title ",
                "to be changed"
            );
            window.click(("scan-release", 1usize), cx);
        });
        assert_eq!(online(cx, handle)[0], "MusicBrainz sent that release.");
        turn(cx, handle, |window, cx| window.click("scan-use", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "form-barcode"), format!("Barcode {UNKNOWN}"));
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(
            answered(cx, handle),
            format!("{UNKNOWN} is in your collection.")
        );
        let last = stored(&data, LAST);
        assert_eq!((&*last[4], &*last[8]), (UNKNOWN, "b"));
        assert_eq!(stored(&data, kept), before, "a guess isn't kept");
        let log = log.text();
        assert!(log.contains("a title was looked up"), "{log}");
        assert!(!log.contains("Made-up") && !log.contains(UNKNOWN), "{log}");
    }

    #[gpui_kit::test]
    fn a_book_is_found_by_its_title_and_not_asked_for_again(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = scanning(cx, &data);
        let asked = answer_lookups(cx, &app, two_of_each_title);
        look_up_online(cx, handle);
        // A book without an ISBN on it. Its barcode was asked of the music service.
        scan(cx, handle, UNKNOWN);
        online(cx, handle);
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("title-kind", 0usize)).checked(), Some(true));
            replace(window, "scan-title", "A Book", cx);
            window.click(("title-kind", 1usize), cx);
        });
        asked.lock().unwrap().clear();
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("title-kind", 1usize)).checked(), Some(true));
            window.click("scan-title-search", cx);
        });
        assert_eq!(
            online(cx, handle),
            [
                "Open Library offers 2 books. Choose yours, or change the title.",
                "First Book · A Writer · 1979",
                "Second Book · Another · 1980"
            ]
        );
        turn(cx, handle, |window, cx| {
            window.click(("scan-release", 1usize), cx)
        });
        assert_eq!(online(cx, handle)[0], "Open Library sent that book.");
        assert_eq!(asked.lock().unwrap().len(), 1);
        turn(cx, handle, |window, cx| window.click("scan-use", cx));
        turn(cx, handle, |window, cx| window.click("form-save", cx));
        cx.executor().advance_clock(SECOND);
        assert_eq!(
            answered(cx, handle),
            format!("{UNKNOWN} is in your collection.")
        );
        assert_eq!(
            stored(
                &data,
                "SELECT title, media_type, source_apis, cover_url, extra_metadata
                 FROM media_items ORDER BY rowid DESC LIMIT 1"
            ),
            [
                "Second Book",
                "book",
                r#"["open_library"]"#,
                "https://covers.openlibrary.org/b/id/7-L.jpg",
                r#"{"authors":["Another"],"isbn10":null,"isbn13":null,"open_library_key":"/works/b"}"#
            ]
        );
        // An ISBN that isn't known is of a book.
        scan(cx, handle, "9780141036137");
        online(cx, handle);
        turn(cx, handle, |window, _| {
            assert_eq!(window.find(("title-kind", 1usize)).checked(), Some(true));
            assert_eq!(
                value(window, "scan-title"),
                "",
                "it was for the scan before"
            );
        });
        scan(cx, handle, "4006381333948");
        online(cx, handle);
        turn(cx, handle, |window, _| {
            assert_eq!(window.find(("title-kind", 0usize)).checked(), Some(true));
        });
    }

    #[gpui_kit::test]
    fn a_title_can_be_searched_for_only_when_a_barcode_is_not_known(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        let offered = |cx: &mut TestAppContext| {
            answered(cx, handle);
            let mut offered = false;
            turn(cx, handle, |window, _| {
                offered = window.try_find("scan-title").is_some();
            });
            offered
        };
        answer_lookups(cx, &app, one_release);
        scan(cx, handle, UNKNOWN);
        assert!(!offered(cx), "lookups are off");
        look_up_online(cx, handle);
        assert!(!offered(cx), "nobody was asked yet");
        cx.executor().advance_clock(SECOND);
        scan(cx, handle, UNKNOWN);
        assert!(!offered(cx), "it is known");
        answer_lookups(cx, &app, |_| Err(Trouble::Unreachable));
        scan(cx, handle, "4006381333948");
        assert!(!offered(cx), "there is nobody to ask");
        let asked = answer_lookups(cx, &app, |_| reply(200, "{}"));
        scan(cx, handle, "4006381333955");
        assert!(offered(cx));
        asked.lock().unwrap().clear();
        search_title(cx, handle, "   ");
        assert_eq!(*asked.lock().unwrap(), [""; 0], "that is no title");
        search_title(cx, handle, "Unheard of");
        assert_eq!(
            online(cx, handle),
            ["MusicBrainz has nothing with that title."]
        );
        assert!(offered(cx), "to try another");
        answer_lookups(cx, &app, |_| Err(Trouble::Unreachable));
        search_title(cx, handle, "Unheard of");
        assert_eq!(
            online(cx, handle),
            [
                "MusicBrainz couldn't be reached. Check the internet connection, then search for it again."
            ]
        );
        assert!(offered(cx), "to search again");
        look_up_online(cx, handle);
        assert!(!offered(cx), "lookups are off");
    }

    #[gpui_kit::test]
    fn a_scan_into_the_title_is_still_a_scan(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, |_| reply(200, "{}"));
        look_up_online(cx, handle);
        for code in [
            "5012345678900",
            "96385074",
            "080442957X",
            "tt0133093",
            "012345",
        ] {
            scan(cx, handle, UNKNOWN);
            online(cx, handle);
            asked.lock().unwrap().clear();
            search_title(cx, handle, code);
            assert!(answered(cx, handle).starts_with(code), "{code}");
            let asked = asked.lock().unwrap();
            assert!(
                !asked.iter().any(|a| a.contains("release%3A")),
                "{code}: {asked:?}"
            );
            drop(asked);
            cx.executor().advance_clock(SECOND);
        }
        // These are titles, and the button always means one.
        for (title, by_button) in [("1984", false), ("90210", false), ("20012010", true)] {
            scan(cx, handle, UNKNOWN);
            online(cx, handle);
            asked.lock().unwrap().clear();
            if by_button {
                turn(cx, handle, |window, cx| {
                    replace(window, "scan-title", title, cx);
                    window.click("scan-title-search", cx);
                });
            } else {
                search_title(cx, handle, title);
            }
            assert!(answered(cx, handle).starts_with(UNKNOWN), "{title}");
            assert!(asked.lock().unwrap()[0].contains(&format!("release%3A%28{title}%29")));
            cx.executor().advance_clock(SECOND);
        }
    }

    #[gpui_kit::test]
    fn a_title_nobody_waits_for_any_more_is_not_asked_about(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        look_up_online(cx, handle);
        for next in ["scan", "switch", "leave"] {
            answer_lookups(cx, &app, |_| reply(200, "{}"));
            cx.executor().advance_clock(SECOND);
            scan(cx, handle, UNKNOWN);
            online(cx, handle);
            let asked = answer_lookups(cx, &app, two_of_each_title);
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                replace(window, "scan-title", "A Title", cx);
                window.press("enter", cx);
            })
            .unwrap();
            assert!(
                cx.read(|cx| app.read(cx).scan.read(cx).is_asking()),
                "{next}"
            );
            turn(cx, handle, |window, cx| match next {
                "scan" => {
                    window.input("5012345678900", cx);
                    window.press("enter", cx);
                }
                "switch" => window.click("look-up-online", cx),
                _ => window.click("filter-all", cx),
            });
            assert_eq!(*asked.lock().unwrap(), [""; 0], "{next}");
            match next {
                "switch" => look_up_online(cx, handle),
                "leave" => turn(cx, handle, |window, cx| window.click("open-scan", cx)),
                _ => {}
            }
            assert_eq!(online(cx, handle), [""; 0], "{next}");
        }
    }

    #[gpui_kit::test]
    fn a_title_is_searched_for_from_the_keyboard_in_a_small_window(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        answer_lookups(cx, &app, two_of_each_title);
        look_up_online(cx, handle);
        scan(cx, handle, UNKNOWN);
        online(cx, handle);
        let reach = |cx: &mut TestAppContext, id: gpui_kit::ElementId| {
            turn(cx, handle, |window, cx| tab_to(window, id.clone(), cx));
            turn(cx, handle, |window, _| {
                let bounds = window.find(id.clone()).bounds();
                assert!(
                    bounds.top() >= px(0.)
                        && bounds.bottom() <= px(500.)
                        && bounds.right() <= px(800.),
                    "{id} {bounds:?}"
                );
            });
        };
        reach(cx, "scan-title".into());
        turn(cx, handle, |window, cx| window.input("A Book", cx));
        reach(cx, ("title-kind", 1usize).into());
        turn(cx, handle, |window, cx| window.press("enter", cx));
        answered(cx, handle);
        reach(cx, "scan-title-search".into());
        turn(cx, handle, |window, cx| window.press("enter", cx));
        assert_eq!(online(cx, handle).len(), 3);
        reach(cx, ("scan-release", 1usize).into());
        turn(cx, handle, |window, cx| window.press("enter", cx));
        assert_eq!(online(cx, handle)[0], "Open Library sent that book.");
        reach(cx, "scan-use".into());
    }

    #[gpui_kit::test]
    fn what_goes_wrong_names_the_service_that_was_asked(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        look_up_online(cx, handle);
        for (trouble, said) in [
            (
                Trouble::Unreachable,
                "Open Library couldn't be reached. Check the internet connection, then scan it again.",
            ),
            (Trouble::Refused, "Open Library refused to answer."),
            (
                Trouble::Busy {
                    again_in: std::time::Duration::from_secs(10),
                },
                "Open Library is busy. Scan it again in 10 seconds.",
            ),
            (
                Trouble::Unreadable,
                "Open Library sent an answer that can't be read.",
            ),
        ] {
            answer_lookups(cx, &app, move |_| Err(trouble));
            cx.executor().advance_clock(SECOND);
            scan(cx, handle, ISBN);
            assert_eq!(online(cx, handle), [said]);
        }
    }

    #[gpui_kit::test]
    fn each_kind_of_answer_is_told_apart(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        look_up_online(cx, handle);
        let two = r#"{"releases":[
            {"id":"b","title":"B","status":"Official","score":90},
            {"id":"a","title":"A","status":"Official","score":100,"country":"US"}]}"#;
        let busy = || {
            Ok(Reply {
                retry_after: Some("61".into()),
                ..reply(503, "").unwrap()
            })
        };
        for (answer, said) in [
            (
                reply(200, r#"{"releases":[]}"#),
                vec!["MusicBrainz and UPCitemdb don't know it."],
            ),
            (
                reply(200, two),
                vec![
                    "MusicBrainz has 2 releases with this barcode. Choose yours.",
                    "A · US",
                    "B",
                ],
            ),
            (
                Err(Trouble::Unreachable),
                vec![
                    "MusicBrainz couldn't be reached. Check the internet connection, then scan it again.",
                ],
            ),
            (
                reply(200, "<html>"),
                vec!["MusicBrainz sent an answer that can't be read."],
            ),
            (reply(403, ""), vec!["MusicBrainz refused to answer."]),
            (
                busy(),
                vec!["MusicBrainz is busy. Scan it again in 2 minutes."],
            ),
            (
                reply(503, ""),
                vec!["MusicBrainz is busy. Scan it again in 10 seconds."],
            ),
        ] {
            answer_lookups(cx, &app, move |_| answer.clone());
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(300));
            scan(cx, handle, "4006381333931");
            assert_eq!(online(cx, handle), said);
            turn(cx, handle, |window, _| {
                let role = window.find("scan-online").role();
                let failed = !said[0].contains("know") && !said[0].contains("releases");
                assert_eq!(role == Some(gpui_kit::Role::Alert), failed, "{role:?}");
                assert!(
                    window.try_find("scan-add").is_some(),
                    "by hand it still can be added"
                );
            });
        }
    }

    #[gpui_kit::test]
    fn an_answer_that_comes_too_late_is_dropped(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, one_release);
        look_up_online(cx, handle);
        cx.update_window(handle.into(), |_, window, cx| {
            window.input("4006381333931", cx);
            window.press("enter", cx);
        })
        .unwrap();
        // All of it has been answered, and nothing done with that yet.
        while asked.lock().unwrap().len() < 3 {
            assert!(cx.executor().tick(), "it was never asked");
        }
        assert!(cx.read(|cx| app.read(cx).scan.read(cx).is_asking()));
        scan(cx, handle, "5012345678900");
        assert_eq!(answered(cx, handle), "5012345678900 is in your collection.");
        assert_eq!(online(cx, handle), [""; 0]);
    }

    #[gpui_kit::test]
    fn a_lookup_nobody_waits_for_any_more_asks_nobody(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        look_up_online(cx, handle);
        // Leaving the screen, turning lookups off, and another scan, before it is asked.
        for (id, code) in [
            ("filter-all", ""),
            ("look-up-online", ""),
            ("", "5012345678900"),
        ] {
            let asked = answer_lookups(cx, &app, one_release);
            cx.executor().advance_clock(SECOND);
            cx.update_window(handle.into(), |_, window, cx| {
                window.input("4006381333931", cx);
                window.press("enter", cx);
            })
            .unwrap();
            while !cx.read(|cx| app.read(cx).scan.read(cx).is_asking()) {
                assert!(cx.executor().tick(), "{id}{code}: it was never asked");
            }
            if code.is_empty() {
                turn(cx, handle, |window, cx| window.click(id, cx));
            } else {
                scan(cx, handle, code);
            }
            assert_eq!(*asked.lock().unwrap(), [""; 0], "{id}{code}");
            if id == "filter-all" {
                turn(cx, handle, |window, cx| window.click("open-scan", cx));
            } else if id == "look-up-online" {
                look_up_online(cx, handle);
            }
            assert_eq!(online(cx, handle), [""; 0], "{id}{code}");
        }
    }

    #[gpui_kit::test]
    fn an_answer_kept_by_mymediascanner_is_used_and_a_damaged_one_is_not(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let conn = scanner_storage::open(&data.join("library.sqlite")).unwrap();
        for (barcode, source, json) in [
            (
                "4006381333931",
                "musicbrainz",
                r#"{"id":"k","title":"Kept","score":null}"#,
            ),
            ("4006381333948", "musicbrainz", "damaged"),
            (
                "4006381333955",
                "discogs",
                r#"{"id":1,"title":"Not ours to read yet"}"#,
            ),
            // Each can be read, but not as what the other service sent.
            (
                "9780141036137",
                "open_library",
                r#"{"title":"Kept Book","authors":null}"#,
            ),
            (
                "9780330258647",
                "google_books",
                r#"{"title":"Not ours to read yet"}"#,
            ),
            ("4006381333962", "open_library", r#"{"title":"A Book"}"#),
        ] {
            let row = format!(
                "INSERT INTO barcode_cache VALUES ('{barcode}', 'music', '{json}', '{source}', {now})"
            );
            conn.execute_batch(&row).unwrap();
        }
        drop(conn);
        let (handle, app) = scanning(cx, &data);
        let asked = answer_lookups(cx, &app, |_| Err(Trouble::Unreachable));
        look_up_online(cx, handle);
        scan(cx, handle, "4006381333931");
        assert_eq!(online(cx, handle), ["MusicBrainz has it.", "Kept"]);
        scan(cx, handle, "9780141036137");
        assert_eq!(online(cx, handle), ["Open Library has it.", "Kept Book"]);
        assert_eq!(asked.lock().unwrap().len(), 0);
        for (ix, code) in [
            "4006381333948",
            "4006381333955",
            "9780330258647",
            "4006381333962",
        ]
        .into_iter()
        .enumerate()
        {
            scan(cx, handle, code);
            assert!(
                online(cx, handle)[0].contains("couldn't be reached"),
                "{code}"
            );
            assert_eq!(asked.lock().unwrap().len(), ix + 1);
        }
        // The damaged one is gone, and another service's isn't ours to drop.
        let left = "SELECT group_concat(source_api, ' ') FROM
            (SELECT * FROM barcode_cache WHERE cached_at = {now} ORDER BY barcode)";
        assert_eq!(
            stored(&data, &left.replace("{now}", &now.to_string())),
            ["musicbrainz discogs open_library open_library google_books"]
        );
    }

    #[gpui_kit::test]
    fn only_a_scan_asks_and_not_a_library_read_again(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, |_| reply(200, r#"{"releases":[]}"#));
        let read_again = |cx: &mut TestAppContext| {
            turn(cx, handle, |window, cx| {
                window.click("add-item", cx);
                window.render_frame(cx);
                window.input("By hand", cx);
                window.click("form-save", cx);
            });
            cx.executor().advance_clock(SECOND);
            answered(cx, handle);
        };
        // Scanned before lookups were turned on.
        scan(cx, handle, "4006381333931");
        look_up_online(cx, handle);
        read_again(cx);
        assert_eq!(asked.lock().unwrap().len(), 0);
        // Turned on while the library is still being searched for a scan.
        look_up_online(cx, handle);
        cx.update_window(handle.into(), |_, window, cx| {
            window.input("4006381333948", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.update_window(handle.into(), |_, window, cx| {
            window.click("look-up-online", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            answered(cx, handle),
            "4006381333948 isn't in your collection."
        );
        assert_eq!(asked.lock().unwrap().len(), 0);
        // Scanned while they were on, and then they were turned off and on.
        scan(cx, handle, "4006381333931");
        assert_eq!(hosts(&asked), [MUSIC, SHOPS]);
        look_up_online(cx, handle);
        look_up_online(cx, handle);
        read_again(cx);
        assert_eq!(hosts(&asked), [MUSIC, SHOPS]);
    }

    #[gpui_kit::test]
    fn a_library_read_again_does_not_ask_again(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, |_| reply(200, r#"{"releases":[]}"#));
        look_up_online(cx, handle);
        scan(cx, handle, "4006381333931");
        assert_eq!(hosts(&asked), [MUSIC, SHOPS]);
        // Something else is added, and so everything is read again.
        turn(cx, handle, |window, cx| {
            window.click("add-item", cx);
            window.render_frame(cx);
            window.input("By hand", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(
            online(cx, handle),
            ["MusicBrainz and UPCitemdb don't know it."]
        );
        assert_eq!(hosts(&asked), [MUSIC, SHOPS]);
        // Once the library has it, what the service said is no longer the point.
        turn(cx, handle, |window, cx| window.click("scan-add", cx));
        turn(cx, handle, |window, cx| {
            window.input("Found it", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(answered(cx, handle), "4006381333931 is in your collection.");
        assert_eq!(online(cx, handle), [""; 0]);
    }

    /// Two releases with one barcode, of which only `b` can be fetched.
    fn two_releases(address: &str) -> Result<Reply, Trouble> {
        if address.contains("/release/?") {
            reply(
                200,
                r#"{"releases":[
                    {"id":"a","title":"Made-up Album","status":"Official","score":100,"country":"GB"},
                    {"id":"b","title":"Made-up Album","status":"Official","score":90,"country":"JP"}]}"#,
            )
        } else if address.contains("musicbrainz.org/ws/2/release/b") {
            reply(
                200,
                r#"{"id":"b","title":"Made-up Album","country":"JP","date":"2002",
                    "release-group":{"id":"g","title":"Made-up Album"}}"#,
            )
        } else if address.contains("coverartarchive.org/release/b") {
            reply(
                200,
                r#"{"images":[{"front":true,"image":"https://example.com/b.jpg"}]}"#,
            )
        } else {
            reply(404, "")
        }
    }

    const LAST: &str = "SELECT title, subtitle, CAST(year AS TEXT), publisher, barcode, media_type,
        source_apis, ownership_status, json_extract(extra_metadata, '$.musicbrainz_release_id')
        FROM media_items ORDER BY rowid DESC LIMIT 1";

    #[gpui_kit::test]
    fn what_was_found_is_checked_and_then_saved(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = scanning(cx, &data);
        answer_lookups(cx, &app, one_release);
        look_up_online(cx, handle);
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| {
            assert!(
                window.try_find("form-title").is_none(),
                "nothing opens by itself"
            );
            window.click("scan-use", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "form-dialog-title"), "Check what was found");
            assert_eq!(value(window, "form-barcode"), "Barcode 4006381333931");
            assert_eq!(
                value(window, "form-source"),
                "MusicBrainz gave these details. Change what isn't right."
            );
            for (id, text) in [
                ("form-title", "Made-up Album"),
                ("form-subtitle", "A Band"),
                ("form-year", "2001"),
                ("form-format", "CD"),
                ("form-publisher", "A Label"),
            ] {
                assert_eq!(value(window, id), text, "{id}");
            }
            assert_eq!(
                label(window, "form-save").as_deref(),
                Some("Save to collection")
            );
            replace(window, "form-title", "Our Album", cx);
            replace(window, "form-publisher", "", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(answered(cx, handle), "4006381333931 is in your collection.");
        assert_eq!(online(cx, handle), [""; 0]);
        assert_eq!(
            stored(&data, LAST),
            [
                "Our Album",
                "A Band",
                "2001",
                "NULL",
                "4006381333931",
                "music",
                r#"["musicbrainz"]"#,
                "owned",
                "r-1"
            ]
        );
    }

    #[gpui_kit::test]
    fn one_of_several_releases_is_chosen_fetched_and_saved(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = scanning(cx, &data);
        let asked = answer_lookups(cx, &app, two_releases);
        look_up_online(cx, handle);
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("scan-use").is_none(), "none is chosen yet");
            window.click(("scan-release", 0usize), cx);
        });
        let releases = ["Made-up Album · GB", "Made-up Album · JP"];
        let said = |first| [&[first], &releases[..]].concat();
        assert_eq!(
            online(cx, handle),
            said("MusicBrainz doesn't have that release any more. Choose another.")
        );
        // The choice is still there, and a scan doesn't make it.
        scan(cx, handle, "4006381333931");
        assert_eq!(asked.lock().unwrap().len(), 2);
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("scan-use").is_none());
            window.click(("scan-release", 1usize), cx);
        });
        assert_eq!(online(cx, handle), said("MusicBrainz sent that release."));
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("scan-release", 0usize)).checked(), Some(false));
            assert_eq!(window.find(("scan-release", 1usize)).checked(), Some(true));
            window.click("scan-use", cx);
        });
        turn(cx, handle, |window, cx| window.click("form-save", cx));
        cx.executor().advance_clock(SECOND);
        assert_eq!(answered(cx, handle), "4006381333931 is in your collection.");
        assert_eq!(stored(&data, LAST)[8], "b");
        let more = "SELECT cover_url, (SELECT external_id FROM series WHERE id = series_id),
            (SELECT CAST(count(*) AS TEXT) FROM barcode_cache WHERE barcode = m.barcode)
            FROM media_items m ORDER BY rowid DESC LIMIT 1";
        // The choice isn't kept for the next time: it may have been the wrong one.
        assert_eq!(
            stored(&data, more),
            ["https://example.com/b.jpg", "mb:g", "0"]
        );
    }

    #[gpui_kit::test]
    fn what_tells_releases_apart_is_never_cut_off(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        answer_lookups(cx, &app, |_| {
            let release = |id: &str| {
                format!(
                    r#"{{"id":"{id}","title":"{}","status":"Official","country":"JP","date":"2001",
                        "label-info":[{{"catalog-number":"FIX-{id}","label":{{"name":"{}"}}}}]}}"#,
                    "A very long title ".repeat(6),
                    "The label with a long name ".repeat(3)
                )
            };
            reply(
                200,
                &format!(r#"{{"releases":[{},{}]}}"#, release("a"), release("b")),
            )
        });
        look_up_online(cx, handle);
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, _| {
            let button = window.find(("scan-release", 0usize)).bounds();
            let title = window.find(("scan-release-title", 0usize)).bounds();
            let details = window.find(("scan-release-details", 0usize)).bounds();
            assert!(button.right() <= px(800.), "{button:?}");
            for line in [title, details] {
                assert!(line.left() >= button.left() && line.right() <= button.right());
                assert!(line.top() >= button.top() && line.bottom() <= button.bottom());
            }
            // The title may be cut. The details take the lines they need.
            assert!(
                details.size.height > title.size.height * 1.5,
                "{title:?} {details:?}"
            );
        });
    }

    #[gpui_kit::test]
    fn a_choice_that_fails_can_be_made_again(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        let offline = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let is_offline = offline.clone();
        let asked = answer_lookups(cx, &app, move |address| {
            if is_offline.load(std::sync::atomic::Ordering::SeqCst) {
                Err(Trouble::Unreachable)
            } else {
                two_releases(address)
            }
        });
        look_up_online(cx, handle);
        scan(cx, handle, "4006381333931");
        offline.store(true, std::sync::atomic::Ordering::SeqCst);
        turn(cx, handle, |window, cx| {
            window.click(("scan-release", 1usize), cx)
        });
        assert_eq!(
            online(cx, handle)[0],
            "MusicBrainz couldn't be reached. Check the internet connection, then choose it again."
        );
        turn(cx, handle, |window, _| {
            assert_eq!(
                window.find("scan-online").role(),
                Some(gpui_kit::Role::Alert)
            );
        });
        offline.store(false, std::sync::atomic::Ordering::SeqCst);
        turn(cx, handle, |window, cx| {
            window.click(("scan-release", 1usize), cx)
        });
        assert_eq!(online(cx, handle)[0], "MusicBrainz sent that release.");
        // It is here already.
        let before = asked.lock().unwrap().len();
        turn(cx, handle, |window, cx| {
            window.click(("scan-release", 1usize), cx)
        });
        assert_eq!(asked.lock().unwrap().len(), before);
    }

    #[gpui_kit::test]
    fn a_choice_nobody_waits_for_any_more_asks_nobody(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        look_up_online(cx, handle);
        for (id, code) in [("look-up-online", ""), ("", "5012345678900")] {
            let asked = answer_lookups(cx, &app, two_releases);
            cx.executor().advance_clock(SECOND);
            scan(cx, handle, "4006381333931");
            assert_eq!(asked.lock().unwrap().len(), 1);
            cx.update_window(handle.into(), |_, window, cx| {
                window.click(("scan-release", 1usize), cx);
            })
            .unwrap();
            assert!(cx.read(|cx| app.read(cx).scan.read(cx).is_asking()));
            if code.is_empty() {
                turn(cx, handle, |window, cx| window.click(id, cx));
                look_up_online(cx, handle);
            } else {
                scan(cx, handle, code);
            }
            assert_eq!(asked.lock().unwrap().len(), 1, "{id}{code}");
            assert_eq!(online(cx, handle), [""; 0], "{id}{code}");
        }
    }

    #[gpui_kit::test]
    fn an_answer_that_comes_during_a_scan_takes_no_key_from_it(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        answer_lookups(cx, &app, one_release);
        look_up_online(cx, handle);
        cx.update_window(handle.into(), |_, window, cx| {
            window.input("4006381333931", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.update_window(handle.into(), |_, window, cx| window.input("501234", cx))
            .unwrap();
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("scan-use").is_some(), "it came");
            window.input("5678900", cx);
            assert_eq!(value(window, "scan-field"), "5012345678900");
            window.press("enter", cx);
        });
        assert_eq!(answered(cx, handle), "5012345678900 is in your collection.");
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none());
        });
    }

    #[gpui_kit::test]
    fn what_is_changed_in_the_form_is_kept_whatever_happens_behind_it(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = scanning(cx, &data);
        answer_lookups(cx, &app, one_release);
        look_up_online(cx, handle);
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| window.click("scan-use", cx));
        turn(cx, handle, |window, cx| {
            replace(window, "form-title", "Our Album", cx);
        });
        turn(cx, handle, |_, cx| {
            app.update(cx, |app, cx| {
                app.scan.update(cx, |scan, cx| scan.set_online(false, cx));
                app.table
                    .update(cx, |table, cx| table.delegate_mut().load(cx));
            });
        });
        // Nor does a scan save it.
        scan(cx, handle, "5012345678900");
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "form-title"), "Our Album5012345678900");
            replace(window, "form-title", "Our Album", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |_, _| {});
        let saved = stored(&data, LAST);
        assert_eq!((saved[0].as_str(), saved[8].as_str()), ("Our Album", "r-1"));
    }

    #[gpui_kit::test]
    fn a_title_that_is_there_already_is_asked_about(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let items = "SELECT CAST(count(*) AS TEXT) FROM media_items";
        let before = stored(&data, items);
        let (handle, _) = scanning(cx, &data);
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| window.click("scan-add", cx));
        turn(cx, handle, |window, cx| {
            window.input("fixture film 千と千尋 CAFÉ", cx);
            replace(window, "form-year", "2001", cx);
            window.click("form-save", cx);
        });
        let asked = "Your library already has this title from the same year. Is this another edition or copy?";
        turn(cx, handle, |window, _| {
            assert_eq!(label(window, "form-duplicate").as_deref(), Some(asked));
            assert_eq!(window.find("form-duplicate").focused(), Some(true));
            assert_eq!(
                window.find(("form-duplicate-item", 0usize)).label(),
                Some("Fixture Film 千と千尋 Café · Film · 2001")
            );
            assert_eq!(label(window, "form-save").as_deref(), Some("Save anyway"));
        });
        assert_eq!(stored(&data, items), before);
        // Neither a scanner nor Enter answers it.
        scan(cx, handle, "5012345678900");
        turn(cx, handle, |window, _| {
            assert_eq!(value(window, "form-title"), "fixture film 千と千尋 CAFÉ");
            assert!(window.try_find("form-duplicate").is_some());
        });
        assert_eq!(stored(&data, items), before);
        // Another title is another question, and here it has another answer.
        turn(cx, handle, |window, cx| {
            replace(window, "form-title", "Fixture Film 千と千尋 Café", cx);
            replace(window, "form-year", "2002", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(answered(cx, handle), "4006381333931 is in your collection.");
        // The one that was asked about is saved once that is what you want.
        scan(cx, handle, "4006381333948");
        turn(cx, handle, |window, cx| window.click("scan-add", cx));
        turn(cx, handle, |window, cx| {
            window.input("Fixture Film 千と千尋 Café", cx);
            replace(window, "form-year", "2001", cx);
            window.click("form-save", cx);
        });
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("form-duplicate").is_some());
            replace(window, "form-year", "2002", cx);
            window.click("form-save", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(
                window.try_find("form-duplicate").is_some(),
                "asked about 2002 too"
            );
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| window.click("form-save", cx));
        cx.executor().advance_clock(SECOND);
        assert_eq!(answered(cx, handle), "4006381333948 is in your collection.");
        // "Add anyway" has answered it already.
        turn(cx, handle, |window, cx| window.click("scan-add", cx));
        turn(cx, handle, |window, cx| {
            window.input("Fixture Film 千と千尋 Café", cx);
            replace(window, "form-year", "2002", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none(), "it was saved");
            assert!(window.try_find(("scan-match", 1usize)).is_some());
        });
    }

    #[gpui_kit::test]
    fn a_double_click_on_save_does_not_answer_the_question_it_brings_up(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let items = "SELECT CAST(count(*) AS TEXT) FROM media_items";
        let before = stored(&data, items);
        let (handle, _) = scanning(cx, &data);
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| window.click("scan-add", cx));
        turn(cx, handle, |window, cx| {
            window.input("Fixture Film 千と千尋 Café", cx);
            replace(window, "form-year", "2001", cx);
            window.click("form-save", cx);
        });
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(400));
        turn(cx, handle, |window, cx| window.click("form-save", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-duplicate").is_some());
        });
        assert_eq!(stored(&data, items), before);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(100));
        turn(cx, handle, |window, cx| window.click("form-save", cx));
        cx.executor().advance_clock(SECOND);
        assert_eq!(answered(cx, handle), "4006381333931 is in your collection.");
    }

    #[gpui_kit::test]
    fn a_title_that_cannot_be_looked_for_saves_nothing_and_says_so(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, _) = scanning(cx, &data);
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| window.click("scan-add", cx));
        in_library(&data, "ALTER TABLE media_items RENAME TO gone");
        turn(cx, handle, |window, cx| {
            window.input("Secret Title", cx);
            window.click("form-save", cx);
        });
        turn(cx, handle, |window, _| {
            let said = label(window, "form-error").unwrap_or_default();
            assert!(
                said.starts_with("The title couldn't be looked for: "),
                "{said}"
            );
            assert_eq!(value(window, "form-title"), "Secret Title");
            assert_eq!(
                label(window, "form-save").as_deref(),
                Some("Save to collection")
            );
        });
        assert!(log.text().contains("a title couldn't be looked for"));
        assert!(!log.text().contains("Secret"), "{}", log.text());
    }

    #[gpui_kit::test]
    fn an_item_can_go_to_the_wishlist_and_it_says_so(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.input("album", cx);
        });
        turn(cx, handle, |window, cx| window.click("open-scan", cx));
        answer_lookups(cx, &app, one_release);
        look_up_online(cx, handle);
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("save-to", 0usize)).checked(), Some(true));
            tab_to(window, ("save-to", 1usize), cx);
            window.press("enter", cx);
        });
        answered(cx, handle);
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("save-to", 1usize)).checked(), Some(true));
            window.click("scan-use", cx);
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(
                label(window, "form-save").as_deref(),
                Some("Save to wishlist")
            );
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(answered(cx, handle), "4006381333931 is on your wishlist.");
        assert_eq!(stored(&data, LAST)[7], "wishlist");
        // The collection doesn't show it, so what was looked for there stays.
        turn(cx, handle, |window, cx| {
            assert_eq!(
                window.find(("save-to", 1usize)).checked(),
                Some(true),
                "for the next one"
            );
            window.click("filter-all", cx);
        });
        turn(cx, handle, |window, _| {
            assert_eq!(value(window, "search"), "album");
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
        });
    }

    #[gpui_kit::test]
    fn a_release_is_chosen_checked_and_saved_from_the_keyboard(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = scanning(cx, &data);
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        answer_lookups(cx, &app, two_releases);
        look_up_online(cx, handle);
        scan(cx, handle, "4006381333931");
        let press = |cx: &mut TestAppContext, id: gpui_kit::ElementId| {
            turn(cx, handle, |window, cx| tab_to(window, id.clone(), cx));
            turn(cx, handle, |window, cx| {
                let bounds = window.find(id.clone()).bounds();
                assert!(
                    bounds.bottom() <= px(500.) && bounds.right() <= px(800.),
                    "{id} {bounds:?}"
                );
                window.press("enter", cx);
            });
        };
        press(cx, ("scan-release", 1usize).into());
        answered(cx, handle);
        press(cx, "scan-use".into());
        // The same title and year, to be asked about.
        for (id, text) in [
            ("form-title", "Fixture Film 千と千尋 Café"),
            ("form-year", "2001"),
        ] {
            turn(cx, handle, |window, cx| {
                tab_to(window, id, cx);
                window.press("secondary-a", cx);
                window.input(text, cx);
            });
        }
        press(cx, "form-save".into());
        turn(cx, handle, |window, _| {
            let asked = window.find("form-duplicate");
            assert!(
                asked.visible() && asked.bounds().bottom() <= px(500.),
                "{:?}",
                asked.bounds()
            );
        });
        cx.executor().advance_clock(SECOND);
        press(cx, "form-save".into());
        cx.executor().advance_clock(SECOND);
        assert_eq!(answered(cx, handle), "4006381333931 is in your collection.");
        assert_eq!(stored(&data, LAST)[8], "b");
    }

    #[gpui_kit::test]
    fn the_log_says_how_a_lookup_went_and_not_of_what(cx: &mut TestAppContext) {
        let (log, _guard) = crate::logging::tests::capture();
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        answer_lookups(cx, &app, one_release);
        look_up_online(cx, handle);
        scan(cx, handle, "4006381333931");
        answer_lookups(cx, &app, |_| reply(200, "<html>"));
        scan(cx, handle, "4006381333948");
        let log = log.text();
        for part in [
            "a barcode was looked up",
            "answer=\"one\"",
            "Unreadable",
            "musicbrainz",
        ] {
            assert!(log.contains(part), "{part}: {log}");
        }
        for private in ["40063813339", "Made-up", "A Band", "https"] {
            assert!(!log.contains(private), "{private}: {log}");
        }
    }

    #[gpui_kit::test]
    fn an_item_added_from_a_scan_keeps_its_barcode(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = scanning(cx, &data);
        scan(cx, handle, "12345678912");
        assert_eq!(
            answered(cx, handle),
            "012345678912 isn't in your collection."
        );
        turn(cx, handle, |window, cx| window.click("scan-add", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "form-barcode"), "Barcode 012345678912");
            window.input("Vespertine", cx);
            window.click(("form-type", 2usize), cx);
            window.render_frame(cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("form-title").is_none());
            assert_eq!(window.find("collection-status").label(), Some("7 items"));
        });
        // The answer follows what was saved, and the next scan can come at once.
        assert_eq!(answered(cx, handle), "012345678912 is in your collection.");
        assert_eq!(
            stored(
                &data,
                "SELECT title, barcode, barcode_type, media_type FROM media_items ORDER BY rowid DESC LIMIT 1"
            ),
            ["Vespertine", "012345678912", "upcA", "music"]
        );
        // Another copy, after a warning by the words on the button.
        turn(cx, handle, |window, cx| {
            assert_eq!(label(window, "scan-add").as_deref(), Some("Add anyway"));
            window.click("scan-add", cx);
        });
        turn(cx, handle, |window, cx| {
            window.input("Vespertine again", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, _| {
            assert!(window.try_find(("scan-match", 1usize)).is_some());
        });
        // An item added without a scan still gets a made-up barcode.
        turn(cx, handle, |window, cx| {
            window.click("add-item", cx);
            window.render_frame(cx);
            assert!(window.try_find("form-barcode").is_none());
            window.input("By hand", cx);
            window.click("form-save", cx);
        });
        cx.executor().advance_clock(SECOND);
        answered(cx, handle);
        let last = stored(
            &data,
            "SELECT barcode_type FROM media_items WHERE title = 'By hand'",
        );
        assert_eq!(last, ["MANUAL"]);
    }

    #[gpui_kit::test]
    fn a_scanner_that_sends_twice_is_heard_once(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        let searches = || {
            let lines = log.own_lines();
            lines.iter().filter(|line| line.contains("barcode")).count()
        };
        // Enter twice, then the whole code twice.
        scan(cx, handle, "5012345678900");
        turn(cx, handle, |window, cx| window.press("enter", cx));
        assert_eq!(searches(), 1);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(299));
        scan(cx, handle, "5012345678900");
        assert_eq!(searches(), 1);
        assert_eq!(answered(cx, handle), "5012345678900 is in your collection.");
        // Another code is never a repeat, however soon.
        scan(cx, handle, "5012345678924");
        assert_eq!(searches(), 2);
        // Nor is the same one, later.
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        scan(cx, handle, "5012345678924");
        assert_eq!(searches(), 3);
        // It is looked for again only when the library has been read again.
        app.update(cx, |app, cx| app.table.update(cx, |_, cx| cx.notify()));
        cx.run_until_parked();
        assert_eq!(searches(), 3);
    }

    #[gpui_kit::test]
    fn the_latest_scan_is_the_one_answered(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = scanning(cx, &tmp.path().join("data"));
        // The second comes before anything is done about the first.
        for code in ["5012345678900", "0000000000017"] {
            cx.update_window(handle.into(), |_, window, cx| {
                window.input(code, cx);
                window.press("enter", cx);
            })
            .unwrap();
        }
        cx.run_until_parked();
        assert_eq!(answered(cx, handle), "0000000000017 is in your collection.");
    }

    #[gpui_kit::test]
    fn a_scan_that_is_no_barcode_is_refused_and_a_wrong_digit_only_warned_of(
        cx: &mut TestAppContext,
    ) {
        let tmp = imported_library();
        let (handle, _) = scanning(cx, &tmp.path().join("data"));
        scan(cx, handle, "https://example.com/5012345678900");
        assert_eq!(
            answered(cx, handle),
            "“https://example.com/5012345678900” isn't a barcode, an ISBN or an IMDb ID."
        );
        turn(cx, handle, |window, _| {
            assert!(window.try_find("scan-add").is_none());
        });
        scan(cx, handle, &"long ".repeat(200));
        assert!(answered(cx, handle).chars().count() < 120);
        // Nothing typed is no answer at all: the last one stays.
        scan(cx, handle, "5012345678901");
        turn(cx, handle, |window, cx| window.press("enter", cx));
        assert_eq!(
            answered(cx, handle),
            "5012345678901 isn't in your collection."
        );
        turn(cx, handle, |window, _| {
            assert_eq!(
                value(window, "scan-warning"),
                "Its last digit doesn't fit the others. If you typed it, check it."
            );
            assert!(window.try_find("scan-add").is_some(), "only a warning");
        });
        scan(cx, handle, "5012345678900");
        turn(cx, handle, |window, _| {
            assert!(window.try_find("scan-warning").is_none());
        });
        // Escape empties the field and keeps it ready.
        turn(cx, handle, |window, cx| {
            window.input("50123", cx);
            window.press("escape", cx);
        });
        answered(cx, handle);
    }

    #[gpui_kit::test]
    fn a_scan_anywhere_else_saves_nothing(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let items = "SELECT CAST(count(*) AS TEXT), CAST(sum(updated_at) AS TEXT) FROM media_items";
        let before = stored(&data, items);
        let (handle, _) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        // The results, and the search box.
        turn(cx, handle, |window, cx| {
            window.click("search", cx);
            window.press("down", cx);
        });
        scan(cx, handle, "5012345678900");
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("collection-status").label(), Some("6 items"));
            window.click("search", cx);
        });
        scan(cx, handle, "5012345678900");
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "search"), "5012345678900", "only text");
            window.click("open-scan", cx);
        });
        // The ordinary form, opened where a scanner is likely to be in hand.
        turn(cx, handle, |window, cx| window.click("add-item", cx));
        scan(cx, handle, "5012345678900");
        turn(cx, handle, |window, cx| window.click("form-cancel", cx));
        cx.executor().advance_clock(SECOND);
        // The form a scan opened: the next two scans land in its title.
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| window.click("scan-add", cx));
        scan(cx, handle, "5012345678900");
        scan(cx, handle, "5012345678924");
        turn(cx, handle, |window, cx| {
            assert_eq!(
                value(window, "form-title"),
                "50123456789005012345678924",
                "to be seen, and not saved"
            );
            window.click("form-cancel", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(
            answered(cx, handle),
            "4006381333931 isn't in your collection."
        );
        assert_eq!(stored(&data, items), before);
    }

    #[gpui_kit::test]
    fn the_scan_screen_is_left_for_the_collection(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = scanning(cx, &tmp.path().join("data"));
        scan(cx, handle, "5012345678900");
        // Down goes to the results only from the search box.
        turn(cx, handle, |window, cx| window.press("down", cx));
        answered(cx, handle);
        turn(cx, handle, |window, cx| window.click("filter-all", cx));
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("detail-title").is_none(), "none selected");
            window.click("open-scan", cx);
        });
        turn(cx, handle, |window, cx| window.click("filter-Music", cx));
        turn(cx, handle, |window, _| {
            assert!(window.try_find("scan-field").is_none());
            assert_eq!(value(window, "main-title"), "Your collection");
            assert_eq!(window.find("collection-status").label(), Some("1 item"));
            assert_eq!(window.find("table").focused(), Some(true));
        });
        turn(cx, handle, |window, cx| window.click("open-scan", cx));
        assert_eq!(answered(cx, handle), "", "a fresh start");
        turn(cx, handle, |window, cx| window.press("secondary-f", cx));
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("search").focused(), Some(true));
            assert!(window.try_find("scan-field").is_none());
        });
    }

    #[gpui_kit::test]
    fn only_an_open_library_offers_a_scan(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let damaged = tmp.path().join("damaged");
        std::fs::create_dir(&damaged).unwrap();
        std::fs::write(damaged.join("library.sqlite"), vec![0xAB; 8192]).unwrap();
        for source in [
            Source::Demo { count: 8 },
            Source::Library(tmp.path().join("fresh")),
            Source::Library(damaged),
        ] {
            let (handle, _) = mount_source(cx, source);
            cx.run_until_parked();
            turn(cx, handle, |window, _| {
                assert!(window.try_find("open-scan").is_none());
            });
        }
    }

    #[gpui_kit::test]
    fn a_library_swapped_in_answers_the_scan_again(cx: &mut TestAppContext) {
        let (_tmp, data, backup) = own_library();
        let (handle, _) = scanning(cx, &data);
        scan(cx, handle, "5012345678900");
        assert_eq!(
            answered(cx, handle),
            "5012345678900 isn't in your collection."
        );
        choose(cx, handle, "open-import", Some(&backup));
        turn(cx, handle, |window, cx| window.click("import-confirm", cx));
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |_, _| {});
        assert_eq!(answered(cx, handle), "5012345678900 is in your collection.");
    }

    #[gpui_kit::test]
    fn a_scan_that_cannot_be_looked_for_says_so_and_the_log_names_no_barcode(
        cx: &mut TestAppContext,
    ) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, _) = scanning(cx, &data);
        scan(cx, handle, "5012345678900");
        in_library(&data, "ALTER TABLE media_items RENAME TO gone");
        scan(cx, handle, "4006381333931");
        let said = answered(cx, handle);
        assert!(
            said.starts_with("The barcode couldn't be looked for: "),
            "{said}"
        );
        assert_eq!(
            log.own_lines()[2..],
            [
                "INFO rusty_media_scanner::collection_table: a barcode was looked for found=1",
                "ERROR rusty_media_scanner::collection_table: a barcode couldn't be looked for error=SQLite error 1 (SQL logic error)",
            ]
        );
        for text in ["5012345678900", "4006381333931", "Fixture"] {
            assert!(!log.text().contains(text), "{text} in {}", log.text());
        }
    }

    #[gpui_kit::test]
    fn no_cover_is_asked_for_behind_another_screen(cx: &mut TestAppContext) {
        for screen in ["open-scan", "open-shelves", "open-locations"] {
            let library = long_library();
            let data = with_covers(&library);
            let (handle, app) = mount_source(cx, Source::Library(data));
            let asked = answer(cx, &app, |_| Ok(a_cover()));
            cx.run_until_parked();
            turn(cx, handle, |window, cx| {
                window.click("view-grid", cx);
                window.render_frame(cx);
                window.click(("card", 0usize), cx);
                window.render_frame(cx);
                window.click(screen, cx);
            });
            turn(cx, handle, |_, cx| {
                app.update(cx, |app, cx| app.show_covers(true, cx));
            });
            turn(cx, handle, |_, _| {});
            assert_eq!(asked_now(&asked), [""; 0], "{screen}");
            // Nor those the grid had begun to ask for, but for the ones under way.
            turn(cx, handle, |window, cx| {
                app.update(cx, |app, cx| app.open_collection(window, cx));
                window.render_frame(cx);
                window.click(screen, cx);
                window.render_frame(cx);
            });
            let begun = asked_now(&asked).len();
            assert!(begun <= 4, "{screen}: {begun}");
            turn(cx, handle, |window, cx| {
                app.update(cx, |app, cx| app.open_collection(window, cx));
            });
            turn(cx, handle, |_, _| {});
            assert!(asked_now(&asked).len() > 4, "there were more to ask for");
        }
    }

    #[gpui_kit::test]
    fn a_scan_works_from_the_keyboard_in_a_small_window_at_large_text(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = mount_source(cx, Source::Library(tmp.path().join("data")));
        cx.run_until_parked();
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        turn(cx, handle, |window, cx| {
            tab_to(window, "open-scan", cx);
            window.press("enter", cx);
        });
        scan(cx, handle, "4006381333932");
        answered(cx, handle);
        for id in ["scan-field", "scan-answer", "scan-warning"] {
            turn(cx, handle, |window, _| {
                let shown = window.find(id);
                let bounds = shown.bounds();
                assert!(
                    shown.visible() && bounds.right() <= px(800.) && bounds.bottom() <= px(500.),
                    "{id} {bounds:?}"
                );
            });
        }
        turn(cx, handle, |window, cx| tab_to(window, "scan-add", cx));
        turn(cx, handle, |window, cx| {
            let button = window.find("scan-add").bounds();
            assert!(button.bottom() <= px(500.), "in view: {button:?}");
            window.press("enter", cx);
        });
        // Changing your mind gives the keys back to the field, not to the button.
        turn(cx, handle, |window, cx| window.press("escape", cx));
        cx.executor().advance_clock(SECOND);
        answered(cx, handle);
        turn(cx, handle, |window, cx| {
            tab_to(window, "scan-add", cx);
            window.press("enter", cx);
        });
        turn(cx, handle, |window, cx| {
            window.input("From the keyboard", cx);
            window.press("enter", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("form-title").is_some(),
                "Enter saves nothing"
            );
            tab_to(window, "form-save", cx);
            window.press("enter", cx);
        });
        cx.executor().advance_clock(SECOND);
        assert_eq!(answered(cx, handle), "4006381333932 is in your collection.");
    }

    #[gpui_kit::test]
    fn lookups_can_be_turned_on_from_the_keyboard_in_a_small_window_at_large_text(
        cx: &mut TestAppContext,
    ) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        answer_lookups(cx, &app, one_release);
        cx.simulate_window_resize(handle.into(), size(px(800.), px(500.)));
        for _ in 0..6 {
            turn(cx, handle, |window, cx| window.click("text-larger", cx));
        }
        // With an answer above it, the switch is further down than the window is tall.
        scan(cx, handle, "4006381333932");
        turn(cx, handle, |window, cx| {
            tab_to(window, "look-up-online", cx)
        });
        turn(cx, handle, |window, cx| {
            let switch = window.find("look-up-online").bounds();
            assert!(
                switch.top() >= px(0.) && switch.bottom() <= px(500.),
                "in view: {switch:?}"
            );
            window.press("space", cx);
        });
        scan(cx, handle, "4006381333931");
        assert_eq!(online(cx, handle).len(), 2);
        turn(cx, handle, |window, _| {
            for id in ["scan-online", "look-up-online"] {
                let bounds = window.find(id).bounds();
                assert!(bounds.right() <= px(800.), "{id} {bounds:?}");
            }
        });
    }

    #[gpui_kit::test]
    fn the_field_keeps_the_focus_whatever_is_clicked_beside_it(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, _) = scanning(cx, &tmp.path().join("data"));
        for (id, opens) in [
            ("help", true),
            ("toggle-theme", true),
            ("open-trash", true),
            ("open-covers", true),
            ("open-backup", true),
            ("add-item", true),
            ("text-larger", false),
            ("text-smaller", false),
        ] {
            turn(cx, handle, |window, cx| window.click(id, cx));
            turn(cx, handle, |window, cx| {
                if opens {
                    window.press("escape", cx);
                }
            });
            cx.executor().advance_clock(SECOND);
            answered(cx, handle);
        }
    }

    #[gpui_kit::test]
    fn nothing_is_looked_for_once_the_scan_screen_is_left(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (log, _guard) = crate::logging::tests::capture();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        scan(cx, handle, "5012345678900");
        turn(cx, handle, |window, cx| window.click("filter-all", cx));
        turn(cx, handle, |_, cx| {
            app.update(cx, |app, cx| {
                app.change(Change::Delete("med-dvd-legacy".into()), cx)
            });
        });
        let lines = log.own_lines();
        assert_eq!(
            lines.last().unwrap(),
            "INFO rusty_media_scanner::collection_table: item deleted item=med-dvd-legacy"
        );
    }

    #[gpui_kit::test]
    fn a_scan_field_still_composing_keeps_enter_for_itself(cx: &mut TestAppContext) {
        use gpui_kit::{ElementInputHandler, test::TestInput};
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        turn(cx, handle, |window, cx| {
            let input = app.read(cx).scan.read(cx).input.clone();
            let bounds = window.find("scan-field").bounds();
            TestInput::new(ElementInputHandler::new(bounds, input.clone()), window)
                .compose_text(None, "せん", None, cx);
            assert!(input.read(cx).is_composing());
            window.press("enter", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("scan-answer").is_none());
            assert_eq!(value(window, "scan-field"), "せん");
        });
    }

    /// A library with its Scan screen open, where scans go into a batch.
    fn batching(
        cx: &mut TestAppContext,
        data: &std::path::Path,
    ) -> (WindowHandle<base::Root>, Entity<CatalogueApp>) {
        let (handle, app) = scanning(cx, data);
        turn(cx, handle, |window, cx| window.click("batch-mode", cx));
        (handle, app)
    }

    /// What the batch shows, in the order it was scanned, once the field is seen to be ready.
    fn batch(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) -> Vec<String> {
        answered(cx, handle);
        let mut said = Vec::new();
        turn(cx, handle, |window, _| {
            said.extend((0usize..).map_while(|ix| {
                let item = window.try_find(("batch-item", ix))?;
                item.label().map(String::from)
            }));
        });
        said
    }

    fn batch_status(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) -> String {
        let mut said = String::new();
        turn(cx, handle, |window, _| {
            said = label(window, "batch-status").unwrap_or_default();
        });
        said
    }

    const BATCH: &str =
        "SELECT group_concat(barcode || ' ' || status, ', ') FROM (SELECT batch_queue_items.* FROM
         batch_queue_items JOIN batch_sessions ON session_id = batch_sessions.id
         WHERE batch_sessions.status = 'active' ORDER BY sort_order)";

    #[gpui_kit::test]
    fn scans_go_into_the_batch_one_after_another(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = batching(cx, &data);
        let asked = answer_lookups(cx, &app, one_release);
        assert_eq!(batch(cx, handle), [""; 0]);
        scan(cx, handle, "4006381333931");
        assert_eq!(
            answered(cx, handle),
            "4006381333931 was added to the batch."
        );
        // The scanner sent it twice.
        scan(cx, handle, "4006381333931");
        scan(cx, handle, "5012345678900");
        scan(cx, handle, "rubbish");
        assert!(answered(cx, handle).contains("isn't a barcode"));
        cx.executor().advance_clock(SECOND);
        scan(cx, handle, "04006381333931");
        assert_eq!(
            answered(cx, handle),
            "04006381333931 was added to the batch, which has it already."
        );
        assert_eq!(
            batch(cx, handle),
            [
                "4006381333931 · Not looked up",
                "5012345678900 · Already in your library, or scanned twice",
                "04006381333931 · Already in the batch",
            ]
        );
        assert_eq!(
            batch_status(cx, handle),
            "3 in the batch: 2 duplicates, 1 without details."
        );
        assert_eq!(
            stored(&data, BATCH),
            ["4006381333931 notFound, 5012345678900 duplicate, 04006381333931 duplicate"]
        );
        assert!(asked.lock().unwrap().is_empty(), "looking up is off");
        turn(cx, handle, |window, _| {
            assert!(window.try_find("scan-add").is_none(), "one at a time");
            let (first, last) = (
                window.find(("batch-item", 0usize)),
                window.find(("batch-item", 2usize)),
            );
            assert!(
                last.bounds().top() < first.bounds().top(),
                "the newest is on top"
            );
        });
        turn(cx, handle, |window, cx| window.click("batch-mode", cx));
        cx.executor().advance_clock(SECOND);
        scan(cx, handle, "4006381333931");
        assert_eq!(
            answered(cx, handle),
            "4006381333931 isn't in your collection."
        );
        assert_eq!(batch(cx, handle), [""; 0]);
        turn(cx, handle, |window, _| {
            assert_eq!(value(window, "batch-waiting"), "3 items wait in the batch.");
        });
        assert_eq!(
            stored(&data, BATCH)[0].matches(',').count(),
            2,
            "it is as it was"
        );
    }

    #[gpui_kit::test]
    fn a_batch_is_there_after_a_restart(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = batching(cx, &data);
        answer_lookups(cx, &app, one_release);
        look_up_online(cx, handle);
        scan(cx, handle, "4006381333931");
        scan(cx, handle, "tt0133093");
        let shown = [
            "Made-up Album · A Band · 2001 · CD · A Label · 4006381333931 · Ready to save",
            "tt0133093 · Not looked up",
        ];
        assert_eq!(batch(cx, handle), shown);

        let mut again = cx.clone();
        let (handle, app) = scanning(&mut again, &data);
        let asked = answer_lookups(&mut again, &app, one_release);
        assert_eq!(batch(&mut again, handle), shown);
        turn(&mut again, handle, |window, _| {
            assert_eq!(window.find("batch-mode").checked(), Some(true));
            assert_eq!(window.find("batch-undo").disabled(), Some(true));
        });
        scan(&mut again, handle, "5012345678900");
        assert_eq!(batch(&mut again, handle).len(), 3);
        assert!(asked.lock().unwrap().is_empty());
        assert_eq!(
            stored(&data, BATCH),
            ["4006381333931 confirmed, tt0133093 notFound, 5012345678900 duplicate"]
        );
    }

    /// A barcode that ends with 1 has one release, with 2 two, and any other none.
    fn by_last_digit(address: &str) -> Result<Reply, Trouble> {
        if address.contains("/release/?") {
            match address
                .split("barcode%3A")
                .nth(1)
                .and_then(|code| code.split('&').next())
            {
                Some(code) if code.ends_with('1') => one_release(address),
                Some(code) if code.ends_with('2') => two_releases(address),
                _ => reply(200, r#"{"releases":[]}"#),
            }
        } else if address.contains("/release/r-1") {
            one_release(address)
        } else {
            two_releases(address)
        }
    }

    /// Scans before anything that a scan starts has had the time to finish.
    fn scan_fast(cx: &mut TestAppContext, handle: WindowHandle<base::Root>, codes: &[&str]) {
        for code in codes {
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.input(code, cx);
                window.press("enter", cx);
            })
            .unwrap();
        }
    }

    const FOUND: &str = "Made-up Album · A Band · 2001 · CD · A Label";

    #[gpui_kit::test]
    fn every_scan_of_a_batch_is_looked_up_however_fast_they_come(cx: &mut TestAppContext) {
        let (log, _guard) = crate::logging::tests::capture();
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = batching(cx, &data);
        let asked = answer_lookups(cx, &app, by_last_digit);
        look_up_online(cx, handle);
        scan_fast(
            cx,
            handle,
            &[
                "4006381333931",
                "3333333333332",
                "5555555555553",
                "4444444444441",
            ],
        );
        assert_eq!(
            batch(cx, handle),
            [
                format!("{FOUND} · 4006381333931 · Ready to save"),
                "3333333333332 · 2 possible matches. Choose yours.".into(),
                "5555555555553 · MusicBrainz and UPCitemdb don't know it".into(),
                format!("{FOUND} · 4444444444441 · Ready to save"),
            ]
        );
        assert_eq!(
            batch_status(cx, handle),
            "4 in the batch: 2 ready to save, 1 to choose, 1 without details."
        );
        assert_eq!(
            stored(&data, BATCH),
            [
                "4006381333931 confirmed, 3333333333332 conflict, 5555555555553 notFound, 4444444444441 confirmed"
            ]
        );
        let searches = |asked: &Asked| {
            let asked = asked.lock().unwrap();
            asked.iter().filter(|a| a.contains("barcode%3A")).count()
        };
        assert_eq!(searches(&asked), 4);
        // What was kept isn't asked for again.
        cx.executor().advance_clock(SECOND);
        turn(cx, handle, |window, cx| {
            tab_to(window, ("batch-remove", 0usize), cx);
            window.press("enter", cx);
        });
        scan(cx, handle, "4006381333931");
        assert_eq!(
            batch(cx, handle)[3],
            format!("{FOUND} · 4006381333931 · Ready to save")
        );
        assert_eq!(searches(&asked), 4);
        let log = log.own_lines().join("\n");
        for private in ["4006381333931", "3333333333332", "Made-up", "A Band"] {
            assert!(!log.contains(private), "{private} is in the log: {log}");
        }
    }

    #[gpui_kit::test]
    fn one_of_several_is_chosen_and_that_can_be_undone(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = batching(cx, &data);
        let asked = answer_lookups(cx, &app, by_last_digit);
        look_up_online(cx, handle);
        scan(cx, handle, "3333333333332");
        let waits = "3333333333332 · 2 possible matches. Choose yours.";
        turn(cx, handle, |window, cx| {
            assert!(window.try_find(("batch-match", 0usize)).is_none());
            tab_to(window, ("batch-choose", 0usize), cx);
            window.press("enter", cx);
        });
        assert_eq!(batch(cx, handle), [waits]);
        turn(cx, handle, |window, cx| {
            let label = |ix: usize| {
                window
                    .find(("batch-match", ix))
                    .label()
                    .unwrap()
                    .to_string()
            };
            assert_eq!(
                [label(0), label(1)],
                ["Made-up Album · GB", "Made-up Album · JP"]
            );
            tab_to(window, ("batch-match", 1usize), cx);
            window.press("enter", cx);
        });
        let ready = "Made-up Album · 2002 · 3333333333332 · Ready to save";
        assert_eq!(batch(cx, handle), [ready]);
        turn(cx, handle, |window, _| {
            assert!(
                window.try_find(("batch-match", 0usize)).is_none(),
                "it is done"
            );
        });
        let metadata = "SELECT json_extract(metadata_json, '$.extraMetadata.musicbrainz_release_id'),
            json_extract(metadata_json, '$.coverUrl') FROM batch_queue_items WHERE barcode = '3333333333332'";
        assert_eq!(stored(&data, metadata), ["b", "https://example.com/b.jpg"]);
        let so_far = asked.lock().unwrap().len();
        for (button, shown, status) in [
            ("batch-undo", vec![waits], "3333333333332 conflict"),
            ("batch-redo", vec![ready], "3333333333332 confirmed"),
            ("batch-undo", vec![waits], "3333333333332 conflict"),
            ("batch-undo", vec![], "NULL"),
            ("batch-redo", vec![waits], "3333333333332 conflict"),
        ] {
            turn(cx, handle, |window, cx| window.click(button, cx));
            assert_eq!(batch(cx, handle), shown, "{button}");
            assert_eq!(stored(&data, BATCH), [status], "{button}");
        }
        assert_eq!(asked.lock().unwrap().len(), so_far, "nobody is asked again");
    }

    #[gpui_kit::test]
    fn a_duplicate_is_asked_about_only_once_it_is_kept(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = batching(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, |address| {
            one_release(&address.replace("5012345678900", "1"))
        });
        look_up_online(cx, handle);
        scan(cx, handle, "5012345678900");
        assert!(asked.lock().unwrap().is_empty());
        turn(cx, handle, |window, cx| {
            window.click(("batch-keep", 0usize), cx)
        });
        let ready = format!("{FOUND} · 5012345678900 · Ready to save");
        assert_eq!(batch(cx, handle), [&*ready]);
        turn(cx, handle, |window, cx| window.click("batch-undo", cx));
        assert_eq!(
            batch(cx, handle),
            ["5012345678900 · Already in your library, or scanned twice"]
        );
        turn(cx, handle, |window, cx| window.click("batch-redo", cx));
        assert_eq!(batch(cx, handle), [&*ready], "with its answer");
    }

    #[gpui_kit::test]
    fn an_item_that_is_removed_comes_back_with_undo(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = batching(cx, &data);
        for code in ["4006381333931", "4006381333948", "4006381333955"] {
            scan(cx, handle, code);
        }
        // With the keyboard, which leaves the focus on what it pressed.
        turn(cx, handle, |window, cx| {
            tab_to(window, ("batch-remove", 1usize), cx);
            window.press("enter", cx);
        });
        let two = [
            "4006381333931 · Not looked up",
            "4006381333955 · Not looked up",
        ];
        assert_eq!(batch(cx, handle), two);
        turn(cx, handle, |window, cx| {
            tab_to(window, "batch-undo", cx);
            window.press("enter", cx);
        });
        assert_eq!(batch(cx, handle).len(), 3);
        let all = "4006381333931 notFound, 4006381333948 notFound, 4006381333955 notFound";
        assert_eq!(stored(&data, BATCH), [all]);
        turn(cx, handle, |window, cx| {
            tab_to(window, "batch-redo", cx);
            window.press("enter", cx);
        });
        assert_eq!(batch(cx, handle), two);
    }

    #[gpui_kit::test]
    fn a_service_that_fails_is_not_asked_for_the_rest(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = batching(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, |_| Err(Trouble::Unreachable));
        look_up_online(cx, handle);
        scan_fast(cx, handle, &["4006381333931", "4444444444441"]);
        let failed = "MusicBrainz couldn't be reached. Check the internet connection, then look it up again.";
        assert_eq!(
            batch(cx, handle),
            [
                format!("4006381333931 · {failed}"),
                format!("4444444444441 · {failed}")
            ]
        );
        assert_eq!(
            asked.lock().unwrap().len(),
            1,
            "the other isn't asked about"
        );
        answer_lookups(cx, &app, by_last_digit);
        turn(cx, handle, |window, cx| {
            assert_eq!(
                window.find("batch-look-up").label(),
                Some("Look up 2 items")
            );
            tab_to(window, "batch-look-up", cx);
            window.press("enter", cx);
        });
        assert_eq!(
            batch(cx, handle),
            [
                format!("{FOUND} · 4006381333931 · Ready to save"),
                format!("{FOUND} · 4444444444441 · Ready to save")
            ]
        );
        turn(cx, handle, |window, _| {
            assert!(
                window.try_find("batch-look-up").is_none(),
                "nothing is left"
            );
        });
    }

    #[gpui_kit::test]
    fn an_item_that_is_removed_or_a_switch_turned_off_ends_the_lookups(cx: &mut TestAppContext) {
        for by_switch in [true, false] {
            let tmp = imported_library();
            let (handle, app) = batching(cx, &tmp.path().join("data"));
            let asked = answer_lookups(cx, &app, by_last_digit);
            look_up_online(cx, handle);
            scan_fast(cx, handle, &["4006381333931", "4444444444441"]);
            while asked.lock().unwrap().is_empty() {
                assert!(cx.executor().tick(), "it was never asked");
            }
            turn(cx, handle, |window, cx| {
                if by_switch {
                    window.click("look-up-online", cx);
                } else {
                    window.click(("batch-remove", 0usize), cx);
                }
            });
            let left = batch(cx, handle);
            let asked = asked.lock().unwrap();
            let of = |code: &str| asked.iter().filter(|a| a.contains(code)).count();
            assert_eq!(of("4006381333931"), 1);
            if by_switch {
                assert_eq!(
                    left,
                    [
                        "4006381333931 · Not looked up",
                        "4444444444441 · Not looked up"
                    ]
                );
                assert_eq!(of("4444444444441"), 0);
            } else {
                assert_eq!(left, [format!("{FOUND} · 4444444444441 · Ready to save")]);
            }
        }
    }

    #[gpui_kit::test]
    fn what_is_looked_up_later_is_looked_for_in_the_library_first(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = batching(cx, &data);
        scan(cx, handle, "4006381333931");
        scan(cx, handle, "4444444444441");
        // It was saved since.
        in_library(
            &data,
            "UPDATE media_items SET barcode = '4006381333931' WHERE barcode = '5012345678900'",
        );
        let asked = answer_lookups(cx, &app, by_last_digit);
        look_up_online(cx, handle);
        turn(cx, handle, |window, cx| window.click("batch-look-up", cx));
        let there = "4006381333931 · Already in your library, or scanned twice";
        assert_eq!(
            batch(cx, handle),
            [there, &format!("{FOUND} · 4444444444441 · Ready to save")]
        );
        let of_first = |asked: &Asked| {
            let asked = asked.lock().unwrap();
            asked.iter().filter(|a| a.contains("4006381333931")).count()
        };
        assert_eq!(of_first(&asked), 0);

        // One that is kept all the same is asked about, and doesn't become a duplicate again.
        answer_lookups(cx, &app, |_| Err(Trouble::Unreachable));
        turn(cx, handle, |window, cx| {
            window.click(("batch-keep", 0usize), cx)
        });
        assert!(batch(cx, handle)[0].contains("couldn't be reached"));
        let asked = answer_lookups(cx, &app, by_last_digit);
        turn(cx, handle, |window, cx| window.click("batch-look-up", cx));
        assert!(batch(cx, handle)[0].ends_with("Ready to save"));
        assert_eq!(of_first(&asked), 1);
    }

    #[gpui_kit::test]
    fn nobody_is_asked_about_what_is_no_longer_wanted(cx: &mut TestAppContext) {
        for (code, undo) in [("4006381333931", false), ("5012345678900", true)] {
            let tmp = imported_library();
            let (handle, app) = batching(cx, &tmp.path().join("data"));
            let asked = answer_lookups(cx, &app, by_last_digit);
            look_up_online(cx, handle);
            if undo {
                scan(cx, handle, code);
                cx.update_window(handle.into(), |_, window, cx| {
                    window.render_frame(cx);
                    window.click(("batch-keep", 0usize), cx);
                })
                .unwrap();
            } else {
                scan_fast(cx, handle, &[code]);
            }
            let mut is_asking = false;
            while !is_asking {
                assert!(cx.executor().tick(), "it was never asked");
                cx.update_window(handle.into(), |_, window, cx| {
                    window.render_frame(cx);
                    let item = window.find(("batch-item", 0usize));
                    is_asking = item.label().unwrap().contains("Asking MusicBrainz…");
                })
                .unwrap();
            }
            turn(cx, handle, |window, cx| {
                if undo {
                    window.click("batch-undo", cx);
                } else {
                    window.click(("batch-remove", 0usize), cx);
                }
            });
            assert_eq!(batch(cx, handle).len(), usize::from(undo));
            assert!(asked.lock().unwrap().is_empty(), "{code}");
        }
    }

    #[gpui_kit::test]
    fn a_batch_from_mymediascanner_goes_on_here(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(
            &data,
            r#"INSERT INTO batch_queue_items
               (id, session_id, barcode, barcode_type, status, scanned_at, metadata_json, scan_result_json, sort_order)
               VALUES
               ('q1', 'bs-active', '111', 'EAN-13', 'confirmed', 1, '{"title":"From Discogs","subtitle":"Someone","mediaType":"music","year":1999,"later":1,"sourceApis":["discogs"]}', NULL, 0),
               ('q2', 'bs-active', '222', 'EAN-13', 'conflict', 2, NULL, '{"type":"multiMatch","barcode":"222","barcodeType":"EAN-13","candidates":[{"sourceApi":"discogs","sourceId":"9","title":"Option A"},{"sourceApi":"discogs","sourceId":"8","title":"Option B"}]}', 1),
               ('q3', 'bs-active', '3333333333332', 'ean13', 'conflict', 3, NULL, '{"type":"multiMatch","barcode":"3333333333332","barcodeType":"ean13","candidates":[{"sourceApi":"musicbrainz","sourceId":"a","title":"One"},{"sourceApi":"musicbrainz","sourceId":"b","title":"Two"}]}', 2);"#,
        );
        // An answer that was kept isn't of the release that is chosen.
        let release = ONE_RELEASE.trim_start_matches(r#"{"releases":["#);
        let release = release.strip_suffix("]}").unwrap();
        in_library(
            &data,
            &format!(
                "INSERT INTO barcode_cache (barcode, media_type_hint, response_json, source_api, cached_at)
                 VALUES ('3333333333332', 'music', '{release}', 'musicbrainz', {})",
                jiff::Timestamp::now().as_millisecond()
            ),
        );
        let (handle, app) = scanning(cx, &data);
        let asked = answer_lookups(cx, &app, by_last_digit);
        assert_eq!(
            batch(cx, handle),
            [
                "From Discogs · Someone · 1999 · 111 · Ready to save",
                "222 · 2 possible matches, but this app can't ask Discogs for them",
                "3333333333332 · 2 possible matches. Choose yours.",
            ]
        );
        turn(cx, handle, |window, _| {
            assert!(window.try_find(("batch-choose", 1usize)).is_none());
        });
        // Choosing asks the service, so not while that is off.
        turn(cx, handle, |window, cx| {
            window.click(("batch-choose", 2usize), cx)
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find(("batch-match", 1usize)).disabled(), Some(true));
            // Not even past the button.
            let batch = app.read(cx).scan.read(cx).batch.clone();
            batch.update(cx, |batch, cx| batch.choose("q3", "b", window, cx));
        });
        assert!(asked.lock().unwrap().is_empty());
        look_up_online(cx, handle);
        turn(cx, handle, |window, cx| {
            window.click(("batch-match", 1usize), cx)
        });
        assert_eq!(
            batch(cx, handle)[2],
            "Made-up Album · 2002 · 3333333333332 · Ready to save"
        );
        let kept = "SELECT metadata_json FROM batch_queue_items WHERE id = 'q1'";
        assert!(
            stored(&data, kept)[0].contains(r#""later":1"#),
            "nothing is lost"
        );
    }

    #[gpui_kit::test]
    fn a_scan_before_the_batch_was_read_joins_it(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = batching(cx, &data);
        scan(cx, handle, "4006381333931");
        let mut again = cx.clone();
        let (handle, app) = mount_source(&mut again, Source::Library(data.clone()));
        while !again.update(|cx| app.read(cx).has_library(cx)) {
            assert!(again.executor().tick(), "it never opened");
        }
        turn(&mut again, handle, |window, cx| {
            window.click("open-scan", cx);
            app.update(cx, |app, cx| {
                app.scan.update(cx, |scan, cx| {
                    scan.batch
                        .update(cx, |batch, cx| batch.scan("4444444444441", cx))
                });
            });
        });
        assert_eq!(batch(&mut again, handle).len(), 2);
        assert_eq!(
            stored(&data, BATCH),
            ["4006381333931 notFound, 4444444444441 notFound"]
        );
    }

    #[gpui_kit::test]
    fn a_batch_that_cannot_be_read_takes_no_scans(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        in_library(&data, "ALTER TABLE batch_queue_items RENAME TO elsewhere");
        let (handle, _) = batching(cx, &data);
        scan(cx, handle, "4006381333931");
        assert_eq!(
            answered(cx, handle),
            "4006381333931 wasn't added to the batch, which couldn't be read."
        );
        turn(cx, handle, |window, _| {
            let said = label(window, "batch-error").unwrap();
            assert!(said.starts_with("The batch couldn't be read: "), "{said}");
        });
    }

    #[gpui_kit::test]
    fn a_batch_that_cannot_be_stored_says_so_until_it_is(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = batching(cx, &data);
        in_library(
            &data,
            "CREATE TRIGGER no BEFORE INSERT ON batch_queue_items BEGIN SELECT raise(ABORT, 'no room'); END",
        );
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, _| {
            let said = label(window, "batch-error").unwrap();
            assert!(said.starts_with("The batch couldn't be saved: "), "{said}");
            assert!(said.contains("no room"), "{said}");
        });
        assert_eq!(
            batch(cx, handle).len(),
            1,
            "it is still there to go on with"
        );
        in_library(&data, "DROP TRIGGER no");
        scan(cx, handle, "4444444444441");
        turn(cx, handle, |window, _| {
            assert!(window.try_find("batch-error").is_none());
        });
        assert_eq!(
            stored(&data, BATCH),
            ["4006381333931 notFound, 4444444444441 notFound"]
        );
    }

    #[gpui_kit::test]
    fn the_window_waits_for_the_last_scan_to_be_stored(cx: &mut TestAppContext) {
        for in_backup in [false, true] {
            let (tmp, data, _) = own_library();
            let (handle, app) = batching(cx, &data);
            cx.update_window(handle.into(), |_, window, cx| {
                if in_backup {
                    let to = tmp.path().join("b.sqlite");
                    app.update(cx, |app, cx| app.save_backup(to, window, cx));
                }
            })
            .unwrap();
            scan_fast(cx, handle, &["4006381333931", "4444444444441"]);
            assert!(!may_close(cx, handle), "the scans aren't stored yet");
            cx.run_until_parked();
            assert!(!is_open(cx, handle), "it closes once they are");
            assert_eq!(
                stored(&data, BATCH),
                ["4006381333931 notFound, 4444444444441 notFound"]
            );
        }
    }

    /// Puts a copy of the library in its place, changed by `sql`.
    fn swap_library(
        cx: &mut TestAppContext,
        app: &Entity<CatalogueApp>,
        data: &std::path::Path,
        sql: &str,
    ) {
        let staged = data.join("work/another/library.sqlite");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        in_library(data, &format!("VACUUM INTO '{}'", staged.display()));
        in_library(staged.parent().unwrap(), sql);
        cx.update(|cx| {
            let table = app.read(cx).table.clone();
            table.update(cx, |table, cx| {
                let swap = table
                    .delegate_mut()
                    .replace_library(staged, "done".into(), cx);
                swap.detach();
            });
        });
        cx.run_until_parked();
        cx.executor().advance_clock(SECOND);
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn a_batch_that_fails_as_you_leave_is_shown_and_then_you_can(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = batching(cx, &data);
        in_library(
            &data,
            "CREATE TRIGGER no BEFORE INSERT ON batch_queue_items BEGIN SELECT raise(ABORT, 'no room'); END",
        );
        scan_fast(cx, handle, &["4006381333931"]);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("filter-all", cx);
        })
        .unwrap();
        assert!(!may_close(cx, handle));
        cx.run_until_parked();
        turn(cx, handle, |window, _| {
            assert!(window.try_find("batch-error").is_some(), "it is in view");
        });
        assert!(may_close(cx, handle));
    }

    #[gpui_kit::test]
    fn another_library_brings_its_own_batch(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = batching(cx, &data);
        scan(cx, handle, "4006381333931");
        let sql =
            "UPDATE batch_queue_items SET barcode = '96385074' WHERE barcode = '4006381333931'";
        swap_library(cx, &app, &data, sql);
        assert_eq!(batch(cx, handle), ["96385074 · Not looked up"]);
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("batch-undo").disabled(), Some(true));
        });
        scan(cx, handle, "4444444444441");
        assert_eq!(
            stored(&data, BATCH),
            ["96385074 notFound, 4444444444441 notFound"]
        );
        swap_library(cx, &app, &data, "DELETE FROM batch_queue_items");
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("batch-mode").checked(), Some(false));
            assert!(window.try_find("batch-waiting").is_none());
        });
    }

    #[gpui_kit::test]
    fn a_long_batch_shows_the_newest_until_more_are_wanted(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let rows = (0..120).map(|ix| {
            format!(
                "INSERT INTO batch_queue_items (id, session_id, barcode, barcode_type, status, scanned_at, sort_order)
                 VALUES ('i{ix}', 'bs-active', '{}', 'ean13', 'notFound', 1, {ix});",
                4_000_000_000_000_u64 + ix
            )
        });
        in_library(&data, &rows.collect::<String>());
        let (handle, _) = scanning(cx, &data);
        let shown = |cx: &mut TestAppContext| {
            let mut shown = Vec::new();
            turn(cx, handle, |window, _| {
                let is_shown = |ix: &usize| window.try_find(("batch-item", *ix)).is_some();
                shown = (0..120).filter(is_shown).collect();
            });
            (shown.first().copied(), shown.len())
        };
        assert_eq!(
            batch_status(cx, handle),
            "120 in the batch: 120 without details."
        );
        assert_eq!(shown(cx), (Some(70), 50));
        for left in [(Some(20), 100), (Some(0), 120)] {
            turn(cx, handle, |window, cx| {
                tab_to(window, "batch-more", cx);
                window.press("enter", cx);
            });
            assert_eq!(shown(cx), left);
            answered(cx, handle);
        }
        turn(cx, handle, |window, _| {
            assert!(window.try_find("batch-more").is_none());
        });
    }

    /// Puts items that are ready to be saved in the unfinished batch, one for each barcode.
    fn ready_batch(data: &std::path::Path, barcodes: &[&str]) {
        let rows = barcodes.iter().enumerate().map(|(ix, code)| {
            format!(
                r#"INSERT INTO batch_queue_items (id, session_id, barcode, barcode_type, status, scanned_at, metadata_json, sort_order)
                VALUES ('r{ix}', 'bs-active', '{code}', 'ean13', 'confirmed', 1,
                '{{"title":"Album {code}","mediaType":"music","year":2000,"sourceApis":["musicbrainz"]}}', {ix});"#
            )
        });
        in_library(data, &rows.collect::<String>());
    }

    /// The items of the library that came from a batch, and the log entries they have.
    const FROM_BATCH: &str = "SELECT group_concat(barcode || ' ' || ownership_status || ' ' ||
        (SELECT count(*) FROM sync_log WHERE entity_id = media_items.id), ', ')
        FROM (SELECT * FROM media_items WHERE title LIKE 'Album %' ORDER BY rowid) AS media_items";

    fn said_of_saving(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) -> String {
        let mut said = String::new();
        turn(cx, handle, |window, _| {
            said = label(window, "batch-saved").unwrap_or_default();
        });
        said
    }

    #[gpui_kit::test]
    fn a_save_that_is_stopped_at_once_says_that_nothing_was_saved(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        // It is there already.
        ready_batch(&data, &["5012345678900", "2222"]);
        let (handle, _) = scanning(cx, &data);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("batch-save", cx);
        })
        .unwrap();
        tick_until(cx, handle, "Saving 1 of 2…");
        turn(cx, handle, |window, cx| window.click("batch-stop", cx));
        assert_eq!(
            said_of_saving(cx, handle),
            "Stopped: nothing was saved to your collection. 1 is in your library already. Press Keep to save it all the same."
        );
    }

    /// Runs until this many of the batch are being saved, or were.
    fn tick_until(cx: &mut TestAppContext, handle: WindowHandle<base::Root>, progress: &str) {
        loop {
            let mut said = None;
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                said = label(window, "batch-saving");
            })
            .unwrap();
            if said.as_deref() == Some(progress) {
                return;
            }
            assert!(
                cx.executor().tick(),
                "it never came to {progress}: {said:?}"
            );
        }
    }

    #[gpui_kit::test]
    fn a_batch_is_saved_and_goes_into_the_history(cx: &mut TestAppContext) {
        let (log, _guard) = crate::logging::tests::capture();
        for (place, button, said, owned) in [
            (
                0,
                "Save 2 items to your collection",
                "2 items were saved to your collection.",
                "owned",
            ),
            (
                1,
                "Save 2 items to your wishlist",
                "2 items were saved to your wishlist.",
                "wishlist",
            ),
        ] {
            let tmp = imported_library();
            let data = tmp.path().join("data");
            ready_batch(&data, &["1111", "2222"]);
            let (handle, app) = scanning(cx, &data);
            let loads = cx.update(|cx| app.read(cx).table.read(cx).delegate().loads());
            turn(cx, handle, |window, cx| {
                window.click(("save-to", place as usize), cx);
            });
            turn(cx, handle, |window, cx| {
                assert_eq!(window.find("batch-save").label(), Some(button));
                tab_to(window, "batch-save", cx);
                window.press("enter", cx);
            });
            assert_eq!(said_of_saving(cx, handle), said);
            assert_eq!(batch(cx, handle), [""; 0], "the next batch is empty");
            assert_eq!(batch_status(cx, handle), "Nothing is in the batch yet.");
            assert_eq!(
                stored(&data, FROM_BATCH),
                [format!("1111 {owned} 1, 2222 {owned} 1")]
            );
            assert_eq!(
                stored(
                    &data,
                    "SELECT status, CAST(completed_at > created_at AS TEXT) FROM batch_sessions WHERE id = 'bs-active'"
                ),
                ["completed", "1"]
            );
            turn(cx, handle, |window, cx| {
                assert!(window.try_find("batch-save").is_none());
                assert_eq!(
                    app.read(cx).table.read(cx).delegate().loads(),
                    loads + 1,
                    "read again once"
                );
                tab_to(window, "batch-history", cx);
                window.press("enter", cx);
            });
            answered(cx, handle);
            turn(cx, handle, |window, cx| {
                let past = window.find(("past", 0usize)).label().unwrap().to_string();
                assert!(past.ends_with(" · Completed · 2 of 2 saved"), "{past}");
                window.click(("past", 0usize), cx);
            });
            turn(cx, handle, |window, _| {
                let item = window
                    .find(("past-item", 1usize))
                    .label()
                    .unwrap()
                    .to_string();
                assert_eq!(item, "Album 2222 · 2000 · 2222 · Saved");
            });
            // The next scan begins another batch.
            scan(cx, handle, "4006381333931");
            assert_eq!(said_of_saving(cx, handle), "", "that was the last one");
            assert_eq!(stored(&data, BATCH), ["4006381333931 notFound"]);
        }
        let log = log.own_lines().join("\n");
        assert!(
            log.contains("an item of the batch was saved item="),
            "{log}"
        );
        for private in ["1111", "Album"] {
            assert!(!log.contains(private), "{private} is in the log: {log}");
        }
    }

    #[gpui_kit::test]
    fn what_the_library_has_by_now_is_left_out_until_it_is_kept(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        // The second is there already.
        ready_batch(&data, &["1111", "5012345678900", "2222"]);
        let (handle, _) = scanning(cx, &data);
        turn(cx, handle, |window, cx| window.click("batch-save", cx));
        assert_eq!(
            said_of_saving(cx, handle),
            "2 of 3 items were saved to your collection. 1 is in your library already. Press Keep to save it all the same."
        );
        let there = "Album 5012345678900 · 2000 · 5012345678900 · Already in your library, or scanned twice";
        assert_eq!(batch(cx, handle)[1], there);
        assert_eq!(
            batch_status(cx, handle),
            "3 in the batch: 1 duplicate, 2 saved."
        );
        turn(cx, handle, |window, _| {
            assert!(window.try_find("batch-save").is_none(), "nothing is ready");
            assert!(
                window.try_find(("batch-remove", 0usize)).is_none(),
                "it is saved"
            );
        });
        turn(cx, handle, |window, cx| {
            window.click(("batch-keep", 1usize), cx)
        });
        turn(cx, handle, |window, cx| {
            assert_eq!(
                window.find("batch-save").label(),
                Some("Save 1 item to your collection")
            );
            window.click("batch-save", cx);
        });
        assert_eq!(
            said_of_saving(cx, handle),
            "1 item was saved to your collection."
        );
        assert_eq!(
            stored(&data, FROM_BATCH),
            ["1111 owned 1, 2222 owned 1, 5012345678900 owned 1"]
        );
        assert_eq!(stored(&data, BATCH), ["NULL"]);
    }

    #[gpui_kit::test]
    fn a_save_that_is_cancelled_or_left_goes_on_after_a_restart(cx: &mut TestAppContext) {
        for leave in [false, true] {
            for stop_at in 1..=3usize {
                let tmp = imported_library();
                let data = tmp.path().join("data");
                ready_batch(&data, &["1111", "2222", "3333"]);
                let (handle, _) = scanning(cx, &data);
                cx.update_window(handle.into(), |_, window, cx| {
                    window.render_frame(cx);
                    window.click("batch-save", cx);
                })
                .unwrap();
                tick_until(cx, handle, &format!("Saving {stop_at} of 3…"));
                if leave {
                    assert!(!may_close(cx, handle), "one is being saved");
                    cx.run_until_parked();
                    assert!(!is_open(cx, handle), "it closes once that is done");
                } else {
                    turn(cx, handle, |window, cx| {
                        assert!(window.try_find("batch-undo").unwrap().disabled().unwrap());
                        assert_eq!(window.find(("batch-remove", 2usize)).disabled(), Some(true));
                        assert_eq!(window.find("batch-discard").disabled(), Some(true));
                        window.click("batch-stop", cx);
                    });
                    let items =
                        ["", "1 of 3 items was", "2 of 3 items were", "3 items were"][stop_at];
                    let stopped = if stop_at < 3 { "Stopped: " } else { "" };
                    assert_eq!(
                        said_of_saving(cx, handle),
                        format!("{stopped}{items} saved to your collection.")
                    );
                }
                let all = ["1111 owned 1", "2222 owned 1", "3333 owned 1"];
                assert_eq!(stored(&data, FROM_BATCH), [all[..stop_at].join(", ")]);

                let mut again = cx.clone();
                let (handle, _) = scanning(&mut again, &data);
                turn(&mut again, handle, |window, cx| {
                    if let Some(save) = window.try_find("batch-save") {
                        assert!(
                            save.label()
                                .unwrap()
                                .starts_with(&format!("Save {}", 3 - stop_at))
                        );
                        window.click("batch-save", cx);
                    }
                });
                assert_eq!(stored(&data, FROM_BATCH), [all.join(", ")], "each once");
                assert_eq!(stored(&data, BATCH), ["NULL"], "the batch is done");
            }
        }
    }

    #[gpui_kit::test]
    fn an_item_that_fails_stops_the_save_and_is_named(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        ready_batch(&data, &["1111", "2222", "3333"]);
        in_library(
            &data,
            "CREATE TRIGGER no BEFORE INSERT ON media_items WHEN new.barcode = '2222' BEGIN SELECT raise(ABORT, 'no room'); END",
        );
        let (handle, app) = scanning(cx, &data);
        turn(cx, handle, |window, cx| window.click("batch-save", cx));
        let said = said_of_saving(cx, handle);
        assert!(
            said.starts_with("“Album 2222” couldn't be saved: "),
            "{said}"
        );
        assert!(said.contains("no room"), "{said}");
        assert!(
            said.ends_with(" 1 of 3 items was saved to your collection."),
            "{said}"
        );
        assert_eq!(
            stored(&data, BATCH),
            ["1111 saved, 2222 confirmed, 3333 confirmed"]
        );
        // The next try saves none.
        turn(cx, handle, |window, cx| window.click("batch-save", cx));
        let said = said_of_saving(cx, handle);
        assert!(
            said.ends_with(" Nothing was saved to your collection."),
            "{said}"
        );
        // As the window closes, it stays to say so.
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("batch-save", cx);
            assert!(!app.update(cx, |app, cx| app.may_close(window, cx)));
        })
        .unwrap();
        cx.run_until_parked();
        assert!(said_of_saving(cx, handle).contains("no room"));
        // The next scans don't take that away, nor does it keep the window open any longer.
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| window.click("batch-undo", cx));
        assert!(said_of_saving(cx, handle).contains("“Album 2222” couldn't be saved: "));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("batch-redo", cx);
            assert!(!app.update(cx, |app, cx| app.may_close(window, cx)));
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!is_open(cx, handle), "the scan is stored");

        in_library(
            &data,
            "DROP TRIGGER no; DELETE FROM batch_queue_items WHERE barcode = '4006381333931'",
        );
        let mut again = cx.clone();
        let cx = &mut again;
        let (handle, _) = scanning(cx, &data);
        turn(cx, handle, |window, cx| window.click("batch-save", cx));
        assert_eq!(
            said_of_saving(cx, handle),
            "2 items were saved to your collection."
        );
        assert_eq!(
            stored(&data, FROM_BATCH),
            ["1111 owned 1, 2222 owned 1, 3333 owned 1"]
        );
    }

    #[gpui_kit::test]
    fn a_scan_during_a_save_joins_the_batch_and_is_not_lost(cx: &mut TestAppContext) {
        for at in ["Saving 1 of 2…", "Saving 2 of 2…"] {
            let tmp = imported_library();
            let data = tmp.path().join("data");
            ready_batch(&data, &["1111", "2222"]);
            let (handle, _) = scanning(cx, &data);
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click("batch-save", cx);
            })
            .unwrap();
            tick_until(cx, handle, at);
            scan(cx, handle, "4006381333931");
            assert_eq!(stored(&data, FROM_BATCH), ["1111 owned 1, 2222 owned 1"]);
            assert_eq!(
                stored(&data, BATCH),
                ["1111 saved, 2222 saved, 4006381333931 notFound"]
            );
            assert_eq!(batch(cx, handle).len(), 3);
        }
    }

    #[gpui_kit::test]
    fn two_presses_save_a_batch_once(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        ready_batch(&data, &["1111", "2222"]);
        let (handle, app) = scanning(cx, &data);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("batch-save", cx);
            // Before the button has gone.
            let batch = app.read(cx).scan.read(cx).batch.clone();
            batch.update(cx, |batch, cx| batch.save_all(window, cx));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            said_of_saving(cx, handle),
            "2 items were saved to your collection."
        );
        assert_eq!(stored(&data, FROM_BATCH), ["1111 owned 1, 2222 owned 1"]);
    }

    #[gpui_kit::test]
    fn a_save_stops_and_says_so_if_the_batch_cannot_be_stored(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        ready_batch(&data, &["1111", "2222", "3333"]);
        in_library(
            &data,
            "CREATE TRIGGER no BEFORE INSERT ON batch_queue_items BEGIN SELECT raise(ABORT, 'no room'); END",
        );
        let (handle, app) = scanning(cx, &data);
        let loads = cx.update(|cx| app.read(cx).table.read(cx).delegate().loads());
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("batch-save", cx);
        })
        .unwrap();
        tick_until(cx, handle, "Saving 1 of 3…");
        scan(cx, handle, "4006381333931");
        assert_eq!(
            said_of_saving(cx, handle),
            "Stopped: 1 of 3 items was saved to your collection."
        );
        turn(cx, handle, |window, cx| {
            assert!(label(window, "batch-error").unwrap().contains("no room"));
            assert!(window.try_find("batch-saving").is_none());
            let table = app.read(cx).table.read(cx);
            assert_eq!(
                table.delegate().loads(),
                loads + 1,
                "the saved one is shown"
            );
        });
        assert_eq!(stored(&data, FROM_BATCH), ["1111 owned 1"]);
        assert_eq!(
            batch(cx, handle).len(),
            4,
            "the scan is still on the screen"
        );
    }

    #[gpui_kit::test]
    fn a_batch_that_was_all_saved_is_ended_at_the_next_start(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        ready_batch(&data, &["1111"]);
        in_library(
            &data,
            "UPDATE batch_queue_items SET status = 'saved' WHERE id = 'r0'",
        );
        let (handle, _) = scanning(cx, &data);
        turn(cx, handle, |window, _| {
            assert_eq!(
                window.find("batch-mode").checked(),
                Some(false),
                "no work is left"
            );
        });
        assert_eq!(
            stored(
                &data,
                "SELECT status FROM batch_sessions WHERE id = 'bs-active'"
            ),
            ["completed"]
        );
    }

    #[gpui_kit::test]
    fn a_scan_as_the_batch_ends_begins_the_next(cx: &mut TestAppContext) {
        // At each step after the last item was saved, until the batch has ended.
        for steps in 0..12 {
            let tmp = imported_library();
            let data = tmp.path().join("data");
            ready_batch(&data, &["1111"]);
            let (handle, _) = scanning(cx, &data);
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click("batch-save", cx);
            })
            .unwrap();
            tick_until(cx, handle, "Saving 1 of 1…");
            for _ in 0..steps {
                cx.executor().tick();
            }
            scan(cx, handle, "4006381333931");
            assert_eq!(stored(&data, FROM_BATCH), ["1111 owned 1"]);
            let shown = batch(cx, handle);
            assert_eq!(
                shown.last().unwrap(),
                "4006381333931 · Not looked up",
                "{steps}"
            );
            let kept = stored(&data, BATCH);
            assert!(
                kept[0].ends_with("4006381333931 notFound"),
                "{steps}: {kept:?}"
            );
        }
    }

    #[gpui_kit::test]
    fn what_is_saved_cannot_be_undone(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = batching(cx, &data);
        answer_lookups(cx, &app, by_last_digit);
        look_up_online(cx, handle);
        scan(cx, handle, "4444444444441");
        scan(cx, handle, "5555555555553");
        turn(cx, handle, |window, cx| window.click("batch-save", cx));
        turn(cx, handle, |window, cx| window.click("batch-undo", cx));
        assert_eq!(
            batch(cx, handle),
            [""; 0],
            "the other scan was undone, and all that is left was saved"
        );
        assert_eq!(stored(&data, BATCH), ["NULL"]);
        assert_eq!(
            stored(
                &data,
                "SELECT CAST(count(*) AS TEXT) FROM media_items WHERE barcode = '4444444444441'"
            ),
            ["1"]
        );
    }

    #[gpui_kit::test]
    fn a_batch_is_discarded_after_a_question(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = batching(cx, &data);
        turn(cx, handle, |window, _| {
            assert!(
                window.try_find("batch-discard").is_none(),
                "there is nothing in it"
            );
        });
        scan(cx, handle, "4006381333931");
        scan(cx, handle, "5012345678900");
        for answer in ["batch-discard-no", "batch-discard-yes"] {
            turn(cx, handle, |window, cx| {
                tab_to(window, "batch-discard", cx);
                window.press("enter", cx);
            });
            // A scan is no answer.
            answered(cx, handle);
            turn(cx, handle, |window, cx| {
                window.press("enter", cx);
                window.render_frame(cx);
                assert_eq!(
                    label(window, "batch-discard-question").as_deref(),
                    Some(
                        "Discard this batch? The 2 items that aren't saved can't be brought back."
                    )
                );
                tab_to(window, answer, cx);
                window.press("enter", cx);
            });
            let left = if answer.ends_with("no") { 2 } else { 0 };
            assert_eq!(batch(cx, handle).len(), left);
            turn(cx, handle, |window, _| {
                assert!(window.try_find("batch-discard-question").is_none());
            });
        }
        turn(cx, handle, |window, cx| {
            assert_eq!(window.find("batch-undo").disabled(), Some(true));
            window.click("batch-history", cx);
        });
        turn(cx, handle, |window, _| {
            let past = window.find(("past", 0usize)).label().unwrap().to_string();
            assert!(past.ends_with(" · Discarded · 0 of 2 saved"), "{past}");
        });
        let mut again = cx.clone();
        let (handle, _) = scanning(&mut again, &data);
        turn(&mut again, handle, |window, _| {
            assert_eq!(window.find("batch-mode").checked(), Some(false));
        });
    }

    #[gpui_kit::test]
    fn a_scan_right_after_discarding_begins_the_next_batch(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, _) = batching(cx, &data);
        scan(cx, handle, "4444444444441");
        scan(cx, handle, "5555555555553");
        turn(cx, handle, |window, cx| window.click("batch-discard", cx));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            // This is still being stored as the batch is discarded, and as the next scan comes.
            window.click(("batch-remove", 0usize), cx);
            window.render_frame(cx);
            window.click("batch-discard-yes", cx);
            window.render_frame(cx);
            window.input("4006381333931", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(batch(cx, handle), ["4006381333931 · Not looked up"]);
        assert_eq!(stored(&data, BATCH), ["4006381333931 notFound"]);
        assert_eq!(
            stored(
                &data,
                "SELECT status FROM batch_sessions WHERE id = 'bs-active'"
            ),
            ["discarded"]
        );
    }

    #[gpui_kit::test]
    fn past_batches_are_shown_as_they_are(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let more = (0..25).map(|ix| {
            format!(
                "INSERT INTO batch_sessions VALUES ('old{ix}', {ix}, 1, 'of a later version', 7);"
            )
        });
        in_library(&data, &more.collect::<String>());
        let (handle, _) = batching(cx, &data);
        turn(cx, handle, |window, cx| window.click("batch-history", cx));
        let shown = |cx: &mut TestAppContext| {
            let mut shown = Vec::new();
            turn(cx, handle, |window, _| {
                shown.extend(
                    (0usize..)
                        .map_while(|ix| Some(window.try_find(("past", ix))?.label()?.to_string())),
                );
            });
            shown
        };
        let first = shown(cx);
        assert_eq!(first.len(), 20);
        assert!(
            first[0].ends_with(" · Completed · 0 of 3 saved"),
            "{first:?}"
        );
        assert!(
            first[1].ends_with(" · of a later version · 0 of 0 saved"),
            "{first:?}"
        );
        turn(cx, handle, |window, cx| window.click(("past", 0usize), cx));
        turn(cx, handle, |window, cx| {
            let item = |ix: usize| window.find(("past-item", ix)).label().unwrap().to_string();
            assert_eq!(
                [item(0), item(1), item(2)],
                [
                    "5012345678900 · Without details",
                    "5099999999987 · Without details",
                    "012345678905 · Duplicate"
                ]
            );
            tab_to(window, "past-more", cx);
            window.press("enter", cx);
        });
        assert_eq!(shown(cx).len(), 26);
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("past-more").is_none());
            window.click("batch-history", cx);
        });
        assert!(shown(cx).is_empty(), "the batch is back");
    }

    #[gpui_kit::test]
    fn another_library_gets_nothing_of_a_save_under_way(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = scanning(cx, &data);
        turn(cx, handle, |window, cx| window.click("filter-all", cx));
        ready_batch(&data, &["1111", "2222"]);
        swap_library(cx, &app, &data, "SELECT 1");
        turn(cx, handle, |window, cx| window.click("open-scan", cx));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("batch-save", cx);
        })
        .unwrap();
        tick_until(cx, handle, "Saving 1 of 2…");
        swap_library(
            cx,
            &app,
            &data,
            "DELETE FROM media_items WHERE title LIKE 'Album %'; UPDATE batch_queue_items SET status = 'confirmed'",
        );
        assert_eq!(stored(&data, FROM_BATCH), ["NULL"]);
        assert_eq!(said_of_saving(cx, handle), "");
        assert_eq!(batch_status(cx, handle), "2 in the batch: 2 ready to save.");
    }

    /// A library where four items have no cover: two albums, a book and a film. The services have one
    /// for `album` and for `book`.
    fn without_covers(library: &tempfile::TempDir) -> std::path::PathBuf {
        let data = with_covers(library);
        in_library(
            &data,
            r#"INSERT INTO media_items (id, barcode, barcode_type, media_type, title, subtitle, extra_metadata, date_added, date_scanned, updated_at, ownership_status) VALUES
            ('album', 'MANUAL-1', 'MANUAL', 'music', 'Private Album', 'A Band', '{"musicbrainz_release_id":"r-1"}', 9000000000004, 1, 1, 'owned'),
            ('bare', 'MANUAL-2', 'MANUAL', 'music', 'Bare', 'A Band', '{"musicbrainz_release_id":"r-2"}', 9000000000003, 1, 1, 'owned'),
            ('book', '9780141036137', 'isbn13', 'book', 'Private Book', NULL, '{}', 9000000000002, 1, 1, 'wishlist'),
            ('film', '5099999999987', 'ean13', 'film', 'Private Film', NULL, '{}', 9000000000001, 1, 1, 'owned');"#,
        );
        data
    }

    fn some_covers(address: &str) -> Result<Reply, Trouble> {
        if address.contains("release/r-1/") {
            reply(
                200,
                r#"{"images":[{"front":true,"image":"https://covers.example/album.png"}]}"#,
            )
        } else if address.contains("bibkeys=ISBN") {
            reply(
                200,
                r#"{"ISBN:9780141036137":{"title":"X","cover":{"large":"https://covers.example/book.png"}}}"#,
            )
        } else {
            reply(404, "")
        }
    }

    /// The cover of each of the four, and how often it was logged.
    const COVERS_NOW: &str = "SELECT group_concat(id || ' ' || coalesce(cover_url, '-') || ' ' ||
        (SELECT count(*) FROM sync_log WHERE entity_id = media_items.id), ', ')
        FROM (SELECT * FROM media_items WHERE date_added > 9000000000000 ORDER BY date_added DESC) AS media_items";

    fn open_missing(cx: &mut TestAppContext, handle: WindowHandle<base::Root>) {
        turn(cx, handle, |window, cx| window.click("open-covers", cx));
        turn(cx, handle, |_, _| {});
    }

    /// Presses a button of the dialog, which may have to be scrolled to.
    fn press(cx: &mut TestAppContext, handle: WindowHandle<base::Root>, id: &'static str) {
        turn(cx, handle, |window, cx| {
            tab_to(window, id, cx);
            window.press("enter", cx);
        });
    }

    fn said(cx: &mut TestAppContext, handle: WindowHandle<base::Root>, id: &'static str) -> String {
        let mut said = String::new();
        turn(cx, handle, |window, _| {
            said = label(window, id).unwrap_or_default();
        });
        said
    }

    fn turn_on_lookups(cx: &mut TestAppContext, app: &Entity<CatalogueApp>) {
        cx.update(|cx| {
            let scan = app.read(cx).scan.clone();
            scan.update(cx, |scan, cx| scan.set_online(true, cx));
        });
    }

    #[gpui_kit::test]
    fn missing_covers_are_looked_for_and_saved(cx: &mut TestAppContext) {
        let (log, _guard) = crate::logging::tests::capture();
        let tmp = imported_library();
        let data = without_covers(&tmp);
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let asked = answer_lookups(cx, &app, some_covers);
        turn_on_lookups(cx, &app);
        let loads = cx.update(|cx| app.read(cx).table.read(cx).delegate().loads());
        open_missing(cx, handle);
        assert_eq!(
            said(cx, handle, "missing-covers"),
            "4 items in your collection and wishlist have no cover. 1 of them can't be looked for yet: only music and books can."
        );
        assert!(asked.lock().unwrap().is_empty(), "to count asks nobody");
        turn(cx, handle, |window, cx| {
            let look = window.find("missing-look");
            assert_eq!(look.label(), Some("Look for 3 covers"));
            // Without scrolling: what comes of it is seen where it was asked for.
            window.click("missing-look", cx);
        });
        turn(cx, handle, |window, _| {
            let body = window.find("covers-body").bounds();
            let said = window.find("missing-said").bounds();
            assert!(
                said.bottom() <= body.bottom(),
                "{said:?} is out of {body:?}"
            );
        });
        assert_eq!(
            said(cx, handle, "missing-said"),
            "2 covers were found. For 1 item there was none."
        );
        assert_eq!(
            stored(&data, COVERS_NOW),
            [
                "album https://covers.example/album.png 1, bare - 0, book https://covers.example/book.png 1, film - 0"
            ]
        );
        assert_eq!(
            said(cx, handle, "missing-covers"),
            "2 items in your collection and wishlist have no cover. 1 of them can't be looked for yet: only music and books can."
        );
        let asked = asked.lock().unwrap().join(" ");
        assert!(
            !asked.contains("5099999999987") && !asked.contains("MANUAL"),
            "{asked}"
        );
        assert!(!asked.contains("Film"), "{asked}");
        let now = cx.update(|cx| app.read(cx).table.read(cx).delegate().loads());
        assert_eq!(now, loads + 1, "read again once");
        let log = log.own_lines().join("\n");
        assert!(
            log.contains("a missing cover was found item=album"),
            "{log}"
        );
        for private in ["Private", "9780141036137", "covers.example", "r-1"] {
            assert!(!log.contains(private), "{private} is in the log: {log}");
        }
    }

    #[gpui_kit::test]
    fn no_cover_is_looked_for_while_lookups_are_off(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = without_covers(&tmp);
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let asked = answer_lookups(cx, &app, some_covers);
        open_missing(cx, handle);
        turn(cx, handle, |window, _| {
            assert!(window.try_find("missing-look").is_none());
            assert_eq!(window.find("missing-online").checked(), Some(false));
        });
        // Not even past the button.
        for only in [None, Some("album".to_string())] {
            cx.update(|cx| {
                let missing = app.read(cx).scan.read(cx).missing.clone();
                missing.update(cx, |missing, cx| missing.look(only, cx));
            });
            cx.run_until_parked();
        }
        assert!(asked.lock().unwrap().is_empty());
        // It is the switch of the Scan screen.
        turn(cx, handle, |window, cx| {
            tab_to(window, "missing-online", cx);
            window.press("space", cx);
        });
        turn(cx, handle, |window, _| {
            assert!(window.try_find("missing-look").is_some());
        });
        assert!(
            asked.lock().unwrap().is_empty(),
            "turning it on asks nobody"
        );
        press(cx, handle, "covers-done");
        turn(cx, handle, |window, cx| window.click("open-scan", cx));
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("look-up-online").checked(), Some(true));
        });
        cx.executor().advance_clock(SECOND);
        cx.run_until_parked();
        let settings = std::fs::read_to_string(data.join("settings.json")).unwrap();
        assert!(settings.contains(r#""look_up_online": true"#), "{settings}");
        // The next launch starts with it on.
        let (handle, _app) = mount_source(cx, Source::Library(data));
        cx.run_until_parked();
        open_missing(cx, handle);
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("missing-online").checked(), Some(true));
            assert!(window.try_find("missing-look").is_some());
        });
    }

    #[gpui_kit::test]
    fn trouble_stops_the_search_and_the_rest_are_asked_about_first_next_time(
        cx: &mut TestAppContext,
    ) {
        let (log, _guard) = crate::logging::tests::capture();
        let tmp = imported_library();
        let data = without_covers(&tmp);
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let asked = answer_lookups(cx, &app, |address| match address {
            address if address.contains("ISBN") => Err(Trouble::Unreachable),
            address => some_covers(address),
        });
        turn_on_lookups(cx, &app);
        open_missing(cx, handle);
        press(cx, handle, "missing-look");
        assert_eq!(
            said(cx, handle, "missing-said"),
            "Open Library couldn't be reached. Check the internet connection, then look for covers again. \
             1 cover was found. For 1 item there was none. 1 item wasn't asked about."
        );
        let before = asked.lock().unwrap().len();
        press(cx, handle, "missing-look");
        let again = asked.lock().unwrap()[before..].to_vec();
        assert_eq!(
            again.len(),
            1,
            "it stopped at the book, which came first: {again:?}"
        );
        assert!(again[0].contains("ISBN"));
        let loads = cx.update(|cx| app.read(cx).table.read(cx).delegate().loads());
        // One answer that can't be read says nothing of the others.
        answer_lookups(cx, &app, |address| match address {
            address if address.contains("ISBN") => reply(200, "<html>"),
            address => some_covers(address),
        });
        press(cx, handle, "missing-look");
        assert_eq!(
            said(cx, handle, "missing-said"),
            "No cover was found. For 1 item there was none. For 1 item the answer couldn't be read."
        );
        assert_eq!(
            stored(&data, COVERS_NOW),
            ["album https://covers.example/album.png 1, bare - 0, book - 0, film - 0"]
        );
        let now = cx.update(|cx| app.read(cx).table.read(cx).delegate().loads());
        let log = log.own_lines().join("\n");
        for said in [
            "no cover could be asked for",
            "the answer about a cover couldn't be read",
        ] {
            assert!(log.contains(said), "{log}");
        }
        for private in ["Private", "Bare", "9780141036137", "covers.example", "r-2"] {
            assert!(!log.contains(private), "{private} is in the log: {log}");
        }
        assert_eq!(now, loads, "there is nothing new to show");
    }

    /// Starts to look, and runs until the first service has been asked but the cover isn't written.
    fn asked_for_the_first(
        cx: &mut TestAppContext,
        handle: WindowHandle<base::Root>,
        app: &Entity<CatalogueApp>,
    ) -> Asked {
        let asked = answer_lookups(cx, app, some_covers);
        turn_on_lookups(cx, app);
        open_missing(cx, handle);
        cx.update_window(handle.into(), |_, window, cx| {
            tab_to(window, "missing-look", cx);
            window.press("enter", cx);
        })
        .unwrap();
        while asked.lock().unwrap().is_empty() {
            assert!(cx.executor().tick(), "nobody was asked");
        }
        asked
    }

    #[gpui_kit::test]
    fn a_cover_that_came_meanwhile_is_kept(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = without_covers(&tmp);
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        asked_for_the_first(cx, handle, &app);
        in_library(
            &data,
            "UPDATE media_items SET cover_url = 'https://mine.example/' WHERE id = 'album'",
        );
        cx.run_until_parked();
        assert!(stored(&data, COVERS_NOW)[0].starts_with("album https://mine.example/ 0, "));
        assert_eq!(
            said(cx, handle, "missing-said"),
            "1 cover was found. For 1 item there was none."
        );
    }

    #[gpui_kit::test]
    fn looking_goes_on_behind_the_dialog_and_can_be_stopped(cx: &mut TestAppContext) {
        for stop in [false, true] {
            let tmp = imported_library();
            let data = without_covers(&tmp);
            let (handle, app) = mount_source(cx, Source::Library(data.clone()));
            cx.run_until_parked();
            let asked = asked_for_the_first(cx, handle, &app);
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(
                    label(window, "missing-progress").as_deref(),
                    Some("Looking for 1 of 3… 0 found.")
                );
                assert!(window.try_find("missing-look").is_none());
                tab_to(
                    window,
                    if stop { "missing-stop" } else { "covers-done" },
                    cx,
                );
                window.press("enter", cx);
            })
            .unwrap();
            cx.run_until_parked();
            if stop {
                assert_eq!(asked.lock().unwrap().len(), 1, "nobody else is asked");
                assert_eq!(
                    said(cx, handle, "missing-said"),
                    "Stopped. No cover was found. 3 items weren't asked about."
                );
                assert!(stored(&data, COVERS_NOW)[0].starts_with("album - 0, "));
            } else {
                open_missing(cx, handle);
                assert_eq!(
                    said(cx, handle, "missing-said"),
                    "2 covers were found. For 1 item there was none."
                );
            }
        }
    }

    #[gpui_kit::test]
    fn turning_lookups_off_ends_the_search_and_a_second_one_doesnt_start(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = without_covers(&tmp);
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let asked = asked_for_the_first(cx, handle, &app);
        cx.update(|cx| {
            let scan = app.read(cx).scan.clone();
            let missing = scan.read(cx).missing.clone();
            missing.update(cx, |missing, cx| missing.look(Some("bare".into()), cx));
            assert!(
                missing.read(cx).said_of("bare").is_none(),
                "the first goes on"
            );
            scan.update(cx, |scan, cx| scan.set_online(false, cx));
        });
        cx.run_until_parked();
        assert_eq!(asked.lock().unwrap().len(), 1, "nobody else is asked");
        assert_eq!(
            said(cx, handle, "missing-said"),
            "Stopped. No cover was found. 3 items weren't asked about."
        );
        assert_eq!(
            stored(&data, COVERS_NOW),
            ["album - 0, bare - 0, book - 0, film - 0"]
        );
    }

    #[gpui_kit::test]
    fn no_cover_is_written_to_another_library(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = without_covers(&tmp);
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let asked = asked_for_the_first(cx, handle, &app);
        swap_library(
            cx,
            &app,
            &data,
            "UPDATE media_items SET cover_url = NULL WHERE id = 'album'",
        );
        assert_eq!(
            stored(&data, COVERS_NOW),
            ["album - 0, bare - 0, book - 0, film - 0"]
        );
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert_eq!(said(cx, handle, "missing-said"), "");
    }

    #[gpui_kit::test]
    fn one_items_cover_is_looked_for_from_its_details(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = without_covers(&tmp);
        let (handle, app) = mount_source(cx, Source::Library(data.clone()));
        cx.run_until_parked();
        let asked = answer_lookups(cx, &app, some_covers);
        turn(cx, handle, |_, cx| select(&app, "film", cx));
        turn(cx, handle, |window, cx| {
            assert!(
                window.try_find("find-cover").is_none(),
                "nobody knows films yet"
            );
            select(&app, "album", cx);
        });
        // While lookups are off, the dialog says what would be sent, and to whom.
        press(cx, handle, "find-cover");
        turn(cx, handle, |window, _| {
            assert_eq!(window.find("missing-online").checked(), Some(false));
        });
        assert!(asked.lock().unwrap().is_empty());
        press(cx, handle, "covers-done");
        turn_on_lookups(cx, &app);
        press(cx, handle, "find-cover");
        assert_eq!(
            said(cx, handle, "find-cover-said"),
            "A cover was found. Turn covers on, under Covers…, to see it."
        );
        assert_eq!(asked.lock().unwrap().len(), 1, "only about this one");
        turn(cx, handle, |window, cx| {
            assert!(window.try_find("find-cover").is_none(), "it has one now");
            assert!(
                app.read(cx).panel_focus.is_focused(window),
                "the focus isn't lost with the button"
            );
            select(&app, "bare", cx);
        });
        assert_eq!(
            said(cx, handle, "find-cover-said"),
            "",
            "that was the other"
        );
        turn(cx, handle, |window, cx| tab_to(window, "find-cover", cx));
        // `turn` draws by itself; the window does only when the view says so.
        let drawn = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = drawn.clone();
        let _drawing = cx.update(|cx| cx.observe(&app, move |_, _| count.set(count.get() + 1)));
        cx.update_window(handle.into(), |_, window, cx| window.press("enter", cx))
            .unwrap();
        let before = drawn.get();
        cx.run_until_parked();
        assert!(drawn.get() > before, "what came of it isn't shown");
        assert_eq!(
            said(cx, handle, "find-cover-said"),
            "No cover that is certainly of this item was found."
        );
        assert_eq!(
            stored(&data, COVERS_NOW),
            ["album https://covers.example/album.png 1, bare - 0, book - 0, film - 0"]
        );
    }
    /// MusicBrainz knows no barcode, and UPCitemdb knows one film.
    fn a_shop_has_it(address: &str) -> Result<Reply, Trouble> {
        if address.starts_with("https://api.upcitemdb.com/prod/trial/lookup?upc=5555555555553") {
            reply(
                200,
                r#"{"items":[{"ean":"5555555555553","title":"Made-up Film (DVD)","brand":"A Studio","category":"Media > DVDs & Videos"}]}"#,
            )
        } else if address.contains("upcitemdb") {
            reply(404, "")
        } else {
            reply(200, r#"{"releases":[]}"#)
        }
    }

    fn hosts(asked: &Asked) -> Vec<String> {
        let host = |address: &String| address.split('/').nth(2).unwrap_or_default().to_string();
        asked.lock().unwrap().iter().map(host).collect()
    }

    const MUSIC: &str = "musicbrainz.org";
    const BOOKS: &str = "openlibrary.org";
    const SHOPS: &str = "api.upcitemdb.com";

    #[gpui_kit::test]
    fn shops_are_asked_what_musicbrainz_doesnt_know(cx: &mut TestAppContext) {
        let (log, _guard) = crate::logging::tests::capture();
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = scanning(cx, &data);
        let asked = answer_lookups(cx, &app, a_shop_has_it);
        look_up_online(cx, handle);
        scan(cx, handle, "5555555555553");
        let found = ["UPCitemdb has it.", "Made-up Film (DVD) · A Studio"];
        assert_eq!(online(cx, handle), found);
        assert_eq!(hosts(&asked), [MUSIC, SHOPS]);
        // It was kept, and is found again under its own service.
        cx.executor().advance_clock(SECOND);
        scan(cx, handle, "5555555555553");
        assert_eq!(online(cx, handle), found);
        assert_eq!(hosts(&asked).len(), 2);
        turn(cx, handle, |window, cx| window.click("scan-use", cx));
        turn(cx, handle, |window, cx| {
            assert_eq!(value(window, "form-title"), "Made-up Film (DVD)");
            window.click("form-save", cx);
        });
        assert_eq!(
            stored(
                &data,
                "SELECT media_type || ' ' || source_apis || ' ' || title FROM media_items WHERE barcode = '5555555555553'"
            ),
            [r#"film ["upcitemdb"] Made-up Film (DVD)"#]
        );
        // Nobody knows this one.
        cx.executor().advance_clock(SECOND);
        scan(cx, handle, UNKNOWN);
        assert_eq!(
            online(cx, handle),
            ["MusicBrainz and UPCitemdb don't know it."]
        );
        let log = log.own_lines().join("\n");
        for private in ["5555555555553", UNKNOWN, "Made-up", "A Studio"] {
            assert!(!log.contains(private), "{private} is in the log: {log}");
        }
    }

    #[gpui_kit::test]
    fn trouble_is_never_taken_for_an_answer_by_the_next_service(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        // Whoever is asked first can't be reached: the shops' name would be kept in place of its answer.
        let asked = answer_lookups(cx, &app, |address| match address {
            address if address.contains("upcitemdb") => a_shop_has_it(address),
            _ => Err(Trouble::Unreachable),
        });
        look_up_online(cx, handle);
        scan(cx, handle, "5555555555553");
        assert_eq!(
            online(cx, handle),
            ["MusicBrainz couldn't be reached. Check the internet connection, then scan it again."]
        );
        assert_eq!(hosts(&asked), [MUSIC]);
        // The shops' limit of the day is reached: the title can be searched for all the same.
        let asked = answer_lookups(cx, &app, |address| match address {
            address if address.contains("upcitemdb") => Ok(Reply {
                retry_after: Some("10000".into()),
                ..reply(429, "").unwrap()
            }),
            address => two_of_each_title(address),
        });
        cx.executor().advance_clock(SECOND);
        scan(cx, handle, UNKNOWN);
        assert_eq!(
            online(cx, handle),
            ["MusicBrainz doesn't know it. UPCitemdb is busy. Scan it again in 3 hours."]
        );
        assert_eq!(hosts(&asked), [MUSIC, SHOPS]);
        search_title(cx, handle, "Made-up Title");
        assert_eq!(
            online(cx, handle)[0],
            "MusicBrainz offers 2 releases. Choose yours, or change the title."
        );
    }

    #[gpui_kit::test]
    fn turning_lookups_off_stops_before_the_next_service(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = scanning(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, a_shop_has_it);
        look_up_online(cx, handle);
        scan_fast(cx, handle, &["5555555555553"]);
        while asked.lock().unwrap().is_empty() {
            assert!(cx.executor().tick(), "nobody was asked");
        }
        turn_off_lookups(cx, &app);
        cx.run_until_parked();
        assert_eq!(hosts(&asked), [MUSIC]);
    }

    fn turn_off_lookups(cx: &mut TestAppContext, app: &Entity<CatalogueApp>) {
        cx.update(|cx| {
            let scan = app.read(cx).scan.clone();
            scan.update(cx, |scan, cx| scan.set_online(false, cx));
        });
    }

    #[gpui_kit::test]
    fn a_batch_asks_the_shops_last(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        let (handle, app) = batching(cx, &data);
        let asked = answer_lookups(cx, &app, |address| match address {
            // Nobody says what kind of thing this is.
            address if address.ends_with("upc=96385074") => {
                reply(200, r#"{"items":[{"title":"Made-up Thing"}]}"#)
            }
            address => a_shop_has_it(address),
        });
        look_up_online(cx, handle);
        scan_fast(cx, handle, &["5555555555553", UNKNOWN, "96385074"]);
        assert_eq!(
            batch(cx, handle),
            [
                "Made-up Film (DVD) · A Studio · 5555555555553 · Ready to save".to_string(),
                format!("{UNKNOWN} · MusicBrainz and UPCitemdb don't know it"),
                "Made-up Thing · 96385074 · Ready to save".into(),
            ]
        );
        assert_eq!(hosts(&asked), [MUSIC, MUSIC, MUSIC, SHOPS, SHOPS, SHOPS]);
        turn(cx, handle, |window, cx| {
            tab_to(window, "batch-save", cx);
            window.press("enter", cx);
        });
        assert_eq!(
            stored(
                &data,
                "SELECT group_concat(media_type || ' ' || source_apis, ', ') FROM (SELECT * FROM media_items WHERE barcode IN ('5555555555553', '96385074') ORDER BY barcode)"
            ),
            [r#"film ["upcitemdb"], unknown ["upcitemdb"]"#]
        );
    }

    #[gpui_kit::test]
    fn a_batch_goes_on_with_the_shops_where_they_failed(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = batching(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, |address| match address {
            address if address.contains("upcitemdb") => Err(Trouble::Unreachable),
            address => a_shop_has_it(address),
        });
        look_up_online(cx, handle);
        scan_fast(cx, handle, &["5555555555553", UNKNOWN]);
        let failed = batch(cx, handle);
        for item in &failed {
            let both = "MusicBrainz doesn't know it. UPCitemdb couldn't be reached.";
            assert!(item.contains(both), "{item}");
        }
        assert_eq!(
            hosts(&asked),
            [MUSIC, MUSIC, SHOPS],
            "the second isn't tried"
        );
        let asked = answer_lookups(cx, &app, a_shop_has_it);
        turn(cx, handle, |window, cx| {
            tab_to(window, "batch-look-up", cx);
            window.press("enter", cx);
        });
        assert_eq!(
            batch(cx, handle)[0],
            "Made-up Film (DVD) · A Studio · 5555555555553 · Ready to save"
        );
        assert_eq!(hosts(&asked), [SHOPS, SHOPS], "MusicBrainz has said it");
    }
    #[gpui_kit::test]
    fn trouble_at_one_service_leaves_those_that_wait_for_the_other(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = batching(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, |address| match address {
            address if address.contains(UNKNOWN) => Err(Trouble::Unreachable),
            address => a_shop_has_it(address),
        });
        look_up_online(cx, handle);
        scan_fast(cx, handle, &["5555555555553", UNKNOWN]);
        while asked.lock().unwrap().len() < 2 {
            assert!(cx.executor().tick(), "the second wasn't asked about");
        }
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let first = window.find(("batch-item", 0usize));
            assert_eq!(
                first.label(),
                Some("5555555555553 · Waiting to be looked up…")
            );
            assert!(
                window.try_find("batch-look-up").is_none(),
                "it waits already"
            );
        })
        .unwrap();
        let batch = batch(cx, handle);
        assert!(batch[0].ends_with("Ready to save"), "{batch:?}");
        assert!(
            batch[1].contains("MusicBrainz couldn't be reached"),
            "{batch:?}"
        );
        assert_eq!(hosts(&asked), [MUSIC, MUSIC, SHOPS]);
    }

    #[gpui_kit::test]
    fn an_item_that_isnt_kept_after_all_is_not_asked_about(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = batching(cx, &tmp.path().join("data"));
        let asked = answer_lookups(cx, &app, a_shop_has_it);
        look_up_online(cx, handle);
        scan(cx, handle, "5012345678900");
        scan_fast(cx, handle, &["5555555555553"]);
        while asked.lock().unwrap().is_empty() {
            assert!(cx.executor().tick(), "nobody was asked");
        }
        for button in ["batch-keep", "batch-undo"] {
            cx.update_window(handle.into(), |_, window, cx| {
                match button {
                    "batch-keep" => tab_to(window, (button, 0usize), cx),
                    _ => tab_to(window, button, cx),
                }
                window.press("enter", cx);
            })
            .unwrap();
        }
        assert!(batch(cx, handle)[0].contains("library"));
        assert_eq!(hosts(&asked), [MUSIC, SHOPS], "only about the other");
    }
    #[gpui_kit::test]
    fn the_undo_keys_are_the_batchs_unless_something_is_typed(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let (handle, app) = batching(cx, &tmp.path().join("data"));
        let press = |cx: &mut TestAppContext, keys: &str| {
            turn(cx, handle, |window, cx| window.press(keys, cx));
        };
        let field = |cx: &mut TestAppContext| {
            let mut typed = String::new();
            turn(cx, handle, |window, _| typed = value(window, "scan-field"));
            typed
        };
        for code in ["4006381333931", "4006381333948"] {
            scan(cx, handle, code);
        }
        press(cx, "secondary-z");
        assert_eq!(batch(cx, handle), ["4006381333931 · Not looked up"]);
        // Its keys aren't the same on every system.
        #[cfg(target_os = "macos")]
        press(cx, "secondary-shift-z");
        #[cfg(not(target_os = "macos"))]
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_action(Box::new(gpui_kit::component::input::Redo), cx);
        })
        .unwrap();
        assert_eq!(batch(cx, handle).len(), 2);
        // What is being typed has its own.
        turn(cx, handle, |window, cx| window.input("40", cx));
        press(cx, "secondary-z");
        assert_eq!(field(cx), "");
        assert_eq!(batch(cx, handle).len(), 2);
        // The menu bar's Undo is the same.
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_action(Box::new(gpui_kit::component::input::Undo), cx);
        })
        .unwrap();
        assert_eq!(batch(cx, handle).len(), 1);
        // Not while the batch isn't shown.
        turn(cx, handle, |window, cx| window.click("batch-mode", cx));
        press(cx, "secondary-z");
        assert_eq!(field(cx), "");
        let held = cx.update(|cx| app.read(cx).scan.read(cx).batch.read(cx).len());
        assert_eq!(held, 1);
    }

    #[gpui_kit::test]
    fn one_item_of_a_batch_is_saved_by_itself(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        ready_batch(&data, &["1111", "2222"]);
        let (handle, _) = scanning(cx, &data);
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| {
            assert!(
                window.try_find(("batch-save-one", 2usize)).is_none(),
                "nothing is known of it"
            );
            tab_to(window, ("batch-save-one", 1usize), cx);
            window.press("enter", cx);
        });
        assert_eq!(
            said_of_saving(cx, handle),
            "1 item was saved to your collection."
        );
        assert_eq!(stored(&data, FROM_BATCH), ["2222 owned 1"]);
        let batch = batch(cx, handle);
        assert!(batch[0].ends_with("Ready to save"), "{batch:?}");
        assert!(batch[1].ends_with("Saved"), "{batch:?}");
        turn(cx, handle, |window, _| {
            assert_eq!(
                window.find("batch-save").label(),
                Some("Save 1 item to your collection")
            );
            assert!(window.try_find(("batch-save-one", 1usize)).is_none());
            assert!(window.try_find(("batch-save-one", 0usize)).is_some());
        });
    }
    #[gpui_kit::test]
    fn the_undo_keys_wait_until_saving_has_ended(cx: &mut TestAppContext) {
        let tmp = imported_library();
        let data = tmp.path().join("data");
        ready_batch(&data, &["1111", "2222"]);
        let (handle, _) = scanning(cx, &data);
        scan(cx, handle, "4006381333931");
        turn(cx, handle, |window, cx| tab_to(window, "batch-save", cx));
        for keys in ["enter", "secondary-z"] {
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.press(keys, cx);
            })
            .unwrap();
        }
        cx.run_until_parked();
        assert_eq!(
            said_of_saving(cx, handle),
            "2 items were saved to your collection."
        );
        assert_eq!(batch(cx, handle).len(), 3, "the scan is still there");
        turn(cx, handle, |window, cx| window.press("secondary-z", cx));
        assert_eq!(batch(cx, handle), [""; 0], "all that is left was saved");
    }
}
