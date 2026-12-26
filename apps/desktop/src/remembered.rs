//! What the window keeps between launches: its place and size, the view, the text size (decision
//! record 0005, item 20), the theme and the detail panel's width (item 25), and whether covers are
//! shown (item 23). They are in the library folder's `settings.json`, as MyMediaScanner keeps
//! them in its preferences.
//!
//! Only a library that opened has settings saved: never the demo, the welcome screen, or a folder
//! that was refused. A settings file that can't be read is left as it is.

use std::mem;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui_kit::{
    App, Bounds, Context, Pixels, Task, Window, WindowBounds, WindowOptions, point, px, size,
};
use scanner_storage::{DataDir, Settings, StorageError, load_settings, save_settings};

use crate::collection_table::Source;

/// MyMediaScanner's: a window being resized is saved once it stops.
const SAVE_AFTER: Duration = Duration::from_millis(500);
/// MyMediaScanner's smallest window.
const SMALLEST: (f32, f32) = (800., 600.);
/// How much of the title bar has to be on the display for the window to be moved by it.
const REACH: (f32, f32) = (100., 32.);

pub struct Remembered {
    /// As they were read when the window opened.
    pub settings: Settings,
    /// Why there are no settings to use, for the window to say.
    pub refused: Option<String>,
    /// Where they are saved; `None` if they never are.
    file: Option<PathBuf>,
    /// The library has opened, so its folder may be written to.
    opened: bool,
    place: Option<Place>,
    /// What to save, taken by whoever saves next.
    changes: Arc<Mutex<Changes>>,
    /// Held while saving, so that two never write at once and the later one has the last word.
    saving: Arc<Mutex<()>>,
    timer: Option<Task<()>>,
}

/// Where the window is, on its own display.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    display: Option<String>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// MyMediaScanner's choices of light or dark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Brightness {
    System,
    Light,
    Dark,
}

impl Brightness {
    pub const ALL: [Brightness; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn of(settings: &Settings) -> Brightness {
        Self::ALL
            .into_iter()
            .find(|choice| choice.key() == settings.theme_brightness)
            .unwrap_or(Self::System)
    }

    fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

/// What has changed since the last save. The rest of the file stays as it is.
#[derive(Debug, Default, PartialEq)]
struct Changes {
    place: Option<Place>,
    view: Option<&'static str>,
    text_scale: Option<f64>,
    covers: Option<bool>,
    lookups: Option<bool>,
    brightness: Option<Brightness>,
    detail_width: Option<f64>,
}

impl Changes {
    fn apply(self, settings: &mut Settings) {
        if let Some(place) = self.place {
            settings.window_display = place.display;
            settings.window_x = Some(place.x);
            settings.window_y = Some(place.y);
            settings.window_width = place.width;
            settings.window_height = place.height;
        }
        if let Some(view) = self.view {
            settings.collection_view_mode = Some(view.into());
        }
        if let Some(scale) = self.text_scale {
            settings.text_scale_factor = scale;
        }
        if let Some(show) = self.covers {
            settings.show_covers = show;
        }
        if let Some(on) = self.lookups {
            settings.look_up_online = on;
        }
        if let Some(brightness) = self.brightness {
            settings.theme_brightness = brightness.key().into();
        }
        if let Some(width) = self.detail_width {
            settings.detail_panel_width = Some(width);
        }
    }
}

impl Remembered {
    /// Reads the library's settings. Writes nothing; no file means MyMediaScanner's defaults.
    pub fn load(source: &Source) -> Remembered {
        let file = match source {
            Source::Demo { .. } => None,
            Source::Library(folder) => Some(DataDir::new(folder).settings()),
        };
        let (settings, refused) = match file.as_deref().map(load_settings) {
            None => (Settings::default(), None),
            Some(Ok(settings)) => (settings, None),
            Some(Err(e)) => {
                tracing::warn!(error = %e.for_log(), "the settings couldn't be read, so none are saved");
                (Settings::default(), Some(refusal(&e)))
            }
        };
        Remembered {
            settings,
            file: file.filter(|_| refused.is_none()),
            refused,
            opened: false,
            place: None,
            changes: Arc::default(),
            saving: Arc::default(),
            timer: None,
        }
    }

    /// Opens the window where it was.
    pub fn window_options(&self, cx: &App) -> WindowOptions {
        let was_on = self.settings.window_display.as_deref();
        let display = was_on.and_then(|was_on| {
            cx.displays()
                .into_iter()
                .find(|display| display.uuid().is_ok_and(|id| id.to_string() == was_on))
        });
        let same_display = display.is_some();
        let display = display.or_else(|| cx.primary_display());
        WindowOptions {
            // Wayland names no display and places the window itself, so only the size counts there.
            window_bounds: Some(WindowBounds::Windowed(match &display {
                Some(display) => placed(&self.settings, display.visible_bounds(), same_display),
                None => Bounds::new(Default::default(), saved_size(&self.settings)),
            })),
            display_id: display.map(|display| display.id()),
            window_min_size: Some(size(px(SMALLEST.0), px(SMALLEST.1))),
            ..Default::default()
        }
    }

    pub fn is_opened(&self) -> bool {
        self.opened
    }

    /// The library has opened, so what was changed before then can be saved too.
    pub fn library_opened(&mut self, cx: &mut Context<Self>) {
        self.opened = true;
        self.save_soon(cx);
    }

    pub fn keep_view(&mut self, grid: bool, cx: &mut Context<Self>) {
        self.change(|changes| changes.view = Some(if grid { "grid" } else { "table" }));
        self.save_soon(cx);
    }

    pub fn keep_text_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        // 1.1 as an `f32` isn't quite 1.1 as an `f64`.
        let scale = (f64::from(scale) * 100.).round() / 100.;
        self.change(|changes| changes.text_scale = Some(scale));
        self.save_soon(cx);
    }

    pub fn keep_covers(&mut self, show: bool, cx: &mut Context<Self>) {
        self.change(|changes| changes.covers = Some(show));
        self.save_soon(cx);
    }

    pub fn keep_lookups(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change(|changes| changes.lookups = Some(on));
        self.save_soon(cx);
    }

    pub fn keep_brightness(&mut self, brightness: Brightness, cx: &mut Context<Self>) {
        self.change(|changes| changes.brightness = Some(brightness));
        self.save_soon(cx);
    }

    pub fn keep_detail_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        self.change(|changes| changes.detail_width = Some(f64::from(width).round()));
        self.save_soon(cx);
    }

    /// Notes where the window has opened, so that only moving or resizing it is a change.
    pub fn opened_at(&mut self, window: &Window, cx: &App) {
        self.place = Place::of(window, cx);
    }

    pub fn keep_place(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Not full screen or maximised: the window comes back as it was before.
        let Some(place) = Place::of(window, cx) else {
            return;
        };
        if self.place.as_ref() != Some(&place) {
            self.place = Some(place.clone());
            self.change(|changes| changes.place = Some(place));
            self.save_soon(cx);
        }
    }

    fn change(&self, change: impl FnOnce(&mut Changes)) {
        change(&mut self.changes.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn save_soon(&mut self, cx: &mut Context<Self>) {
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            if let Ok(save) = this.update(cx, |this, cx| this.save(cx)) {
                save.await;
            }
        }));
    }

    /// Saves what is waiting before it returns, for quitting: GPUI gives a task only 200 ms then, and
    /// a slow disk may take longer.
    pub fn save_now(&self) {
        if let Some(file) = self.file.as_deref().filter(|_| self.opened) {
            save(file, &self.changes, &self.saving);
        }
    }

    /// Saves at once what is waiting, off the UI thread.
    fn save(&self, cx: &App) -> Task<()> {
        let Some(file) = self.file.clone().filter(|_| self.opened) else {
            return Task::ready(());
        };
        let (changes, saving) = (self.changes.clone(), self.saving.clone());
        cx.background_executor()
            .spawn(async move { save(&file, &changes, &saving) })
    }
}

/// Reads the file again, so that whatever else changed in it stays.
fn save(file: &Path, changes: &Mutex<Changes>, saving: &Mutex<()>) {
    let _saving = saving.lock().unwrap_or_else(PoisonError::into_inner);
    let changes = mem::take(&mut *changes.lock().unwrap_or_else(PoisonError::into_inner));
    if changes == Changes::default() {
        return;
    }
    let saved = load_settings(file).and_then(|mut settings| {
        changes.apply(&mut settings);
        save_settings(file, &settings)
    });
    if let Err(e) = saved {
        tracing::warn!(error = %e.for_log(), "the settings couldn't be saved");
    }
}

impl Place {
    fn of(window: &Window, cx: &App) -> Option<Place> {
        let WindowBounds::Windowed(bounds) = window.window_bounds() else {
            return None;
        };
        if window.is_fullscreen() {
            return None;
        }
        // macOS gives the size with the title bar and opens a window by its size without, so the
        // window would grow at each launch.
        let size = if cfg!(target_os = "macos") {
            window.viewport_size()
        } else {
            bounds.size
        };
        let display = window.display(cx).and_then(|display| display.uuid().ok());
        Some(Place {
            display: display.map(|id| id.to_string()),
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: size.width.into(),
            height: size.height.into(),
        })
    }
}

fn saved_size(settings: &Settings) -> gpui_kit::Size<Pixels> {
    size(
        px(settings.window_width as f32).max(px(SMALLEST.0)),
        px(settings.window_height as f32).max(px(SMALLEST.1)),
    )
}

/// The window's bounds on a display whose usable part is `room`: where it was, if that was on this
/// display and its title bar can be reached there, and otherwise in the middle.
fn placed(settings: &Settings, room: Bounds<Pixels>, same_display: bool) -> Bounds<Pixels> {
    let wanted = saved_size(settings);
    let size = size(
        wanted.width.min(room.size.width).max(px(SMALLEST.0)),
        wanted.height.min(room.size.height).max(px(SMALLEST.1)),
    );
    let was_at = settings
        .window_x
        .zip(settings.window_y)
        .map(|(x, y)| point(px(x as f32), px(y as f32)));
    let reachable = |at: &gpui_kit::Point<Pixels>| {
        let shown = (at.x + size.width).min(room.right()) - at.x.max(room.left());
        shown >= px(REACH.0) && at.y >= room.top() && at.y <= room.bottom() - px(REACH.1)
    };
    match was_at.filter(|at| same_display && reachable(at)) {
        Some(at) => Bounds::new(at, size),
        None => Bounds::centered_at(room.center(), size),
    }
}

fn refusal(e: &StorageError) -> String {
    let why = match e {
        StorageError::NewerSettings(_) => {
            "The window's settings (settings.json in the library's folder) are from a newer version of Rusty Media Scanner"
        }
        _ => "The window's settings (settings.json in the library's folder) can't be read",
    };
    format!(
        "{why}, so the usual ones are used, and changes to the window, the view, the text size, the theme, the detail panel's width, covers and looking barcodes up online won't be kept. The file wasn't changed."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px, size};

    fn at(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn a_window_opens_where_it_was_if_it_can_be_reached_there() {
        // A display with a 40-pixel menu bar.
        let room = at(0., 40., 1920., 1040.);
        let was = |x: f64, y: f64, width: f64, height: f64| Settings {
            window_x: Some(x),
            window_y: Some(y),
            window_width: width,
            window_height: height,
            ..Default::default()
        };
        let place = |settings: &Settings| placed(settings, room, true);
        assert_eq!(
            place(&was(100., 60., 900., 700.)),
            at(100., 60., 900., 700.)
        );
        // Partly off the display, as you may leave it, with its title bar still in reach.
        assert_eq!(
            place(&was(-700., 900., 900., 700.)),
            at(-700., 900., 900., 700.)
        );
        assert_eq!(
            place(&was(1800., 60., 900., 700.)),
            at(1800., 60., 900., 700.)
        );
        // Out of reach: centred.
        let centred = at(510., 210., 900., 700.);
        for (x, y) in [
            (-850., 60.),
            (1900., 60.),
            (100., 0.),
            (100., 1070.),
            (5000., 5000.),
        ] {
            assert_eq!(place(&was(x, y, 900., 700.)), centred, "{x}, {y}");
        }
        // Another display's coordinates mean nothing on this one.
        assert_eq!(
            placed(&was(100., 60., 900., 700.), room, false),
            centred,
            "its display is gone"
        );
        // Never saved: MyMediaScanner's size, centred.
        assert_eq!(
            placed(&Settings::default(), room, false),
            at(360., 160., 1200., 800.)
        );
    }

    #[test]
    fn a_saved_size_fits_the_display_and_mymediascanners_smallest_window() {
        let room = at(0., 0., 1280., 720.);
        let sized = |width, height| {
            let settings = Settings {
                window_width: width,
                window_height: height,
                ..Default::default()
            };
            placed(&settings, room, false).size
        };
        assert_eq!(sized(3000., 2000.), size(px(1280.), px(720.)));
        assert_eq!(sized(10., -5.), size(px(800.), px(600.)));
        assert_eq!(sized(1000., 650.), size(px(1000.), px(650.)));
        // Even where the display is smaller still.
        let settings = Settings::default();
        assert_eq!(
            placed(&settings, at(0., 0., 640., 480.), false).size,
            size(px(800.), px(600.))
        );
    }
}
