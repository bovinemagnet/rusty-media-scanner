//! Versioned non-secret settings (P1.6), in `settings.json` beside the database.
//!
//! Keys and defaults follow MyMediaScanner's preferences (docs/SOURCE_AUDIT.md §2). Values are
//! normalised on read as well as write: out-of-range numbers are clamped and unknown choices fall
//! back to their defaults. Secrets never go here; see `scanner_domain::secrets`.

use std::path::Path;

use crate::StorageError;

pub const SETTINGS_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PostgresSettings {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub username: String,
    pub require_tls: bool,
    pub verify_certificate: bool,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub window_x: Option<f64>,
    pub window_y: Option<f64>,
    pub window_width: f64,
    pub window_height: f64,
    /// The display `window_x` and `window_y` are measured on, by its lasting ID. Not one of
    /// MyMediaScanner's keys: GPUI gives a window's place relative to its display.
    pub window_display: Option<String>,
    pub theme_family: String,
    pub theme_brightness: String,
    pub text_scale_factor: f64,
    /// `grid` or `table`; unset until one is chosen, so that saving something else chooses neither.
    /// MyMediaScanner starts with the grid; what an unset view means is the app's to say.
    pub collection_view_mode: Option<String>,
    /// Whether covers may be fetched from the services that supplied them. Off until it is turned
    /// on (owner, 2026-12-23). Not one of MyMediaScanner's keys: it always fetches them.
    pub show_covers: bool,
    /// Whether a scanned barcode may be looked up at the services that know them. Off until it is
    /// turned on (decision record 0006). Not one of MyMediaScanner's keys: it always looks them up.
    pub look_up_online: bool,
    pub rip_view_mode: String,
    pub master_detail_split_ratio: f64,
    /// How wide the detail panel was dragged, in pixels; unset until it is. Not one of
    /// MyMediaScanner's keys: it keeps the list's share of the window, and every file saved so far
    /// has its default for that.
    pub detail_panel_width: Option<f64>,
    pub saved_searches: Vec<serde_json::Value>,
    pub playback_speed: f64,
    pub replay_gain_mode: String,
    pub replay_gain_preamp_db: f64,
    pub replay_gain_prevent_clipping: bool,
    pub rip_library_path: Option<String>,
    pub flac_binary_path: Option<String>,
    pub click_detection_sensitivity: String,
    pub gnudb_username: String,
    /// Unset means sync is not configured. The password is a secret and is stored separately.
    pub postgres: Option<PostgresSettings>,
    pub sync_pull_cursor_txid: Option<i64>,
    pub sync_last_synced_at: Option<i64>,
    pub tmdb_account_sync_enabled: bool,
    pub tmdb_enrich_scans: bool,
    pub tmdb_two_way_sync: bool,
    pub tmdb_mirror_ownership: bool,
    pub tmdb_remote_first_save_enabled: bool,
    pub tmdb_conflict_policy: String,
    pub tmdb_account_id: Option<String>,
    pub tmdb_account_username: Option<String>,
    pub tmdb_list_id: Option<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            window_x: None,
            window_y: None,
            window_width: 1200.0,
            window_height: 800.0,
            window_display: None,
            theme_family: "classic".into(),
            theme_brightness: "system".into(),
            text_scale_factor: 1.0,
            collection_view_mode: None,
            show_covers: false,
            look_up_online: false,
            rip_view_mode: "grid".into(),
            master_detail_split_ratio: 0.45,
            detail_panel_width: None,
            saved_searches: Vec::new(),
            playback_speed: 1.0,
            replay_gain_mode: "off".into(),
            replay_gain_preamp_db: 0.0,
            replay_gain_prevent_clipping: true,
            rip_library_path: None,
            flac_binary_path: None,
            click_detection_sensitivity: "medium".into(),
            gnudb_username: "mymediascanner".into(),
            postgres: None,
            sync_pull_cursor_txid: None,
            sync_last_synced_at: None,
            tmdb_account_sync_enabled: false,
            tmdb_enrich_scans: true,
            tmdb_two_way_sync: true,
            tmdb_mirror_ownership: false,
            tmdb_remote_first_save_enabled: false,
            tmdb_conflict_policy: "preferLatestTimestamp".into(),
            tmdb_account_id: None,
            tmdb_account_username: None,
            tmdb_list_id: None,
        }
    }
}

impl Default for PostgresSettings {
    fn default() -> PostgresSettings {
        PostgresSettings {
            host: String::new(),
            port: 5432,
            database: String::new(),
            username: String::new(),
            require_tls: true,
            verify_certificate: true,
        }
    }
}

impl Settings {
    /// Applies MyMediaScanner's limits: clamps numbers it clamps and resets unknown choices.
    /// (It clamps only on write; the Rust app clamps on read too.) The split ratio is not clamped,
    /// as in MyMediaScanner.
    pub fn normalised(mut self) -> Settings {
        let defaults = Settings::default();
        self.text_scale_factor = self.text_scale_factor.clamp(1.0, 1.6);
        self.playback_speed = self.playback_speed.clamp(0.5, 2.0);
        self.replay_gain_preamp_db = self.replay_gain_preamp_db.clamp(-6.0, 6.0);
        let choose = |value: &mut String, allowed: &[&str], default: &str| {
            if !allowed.contains(&value.as_str()) {
                *value = default.into()
            }
        };
        choose(
            &mut self.theme_brightness,
            &["system", "light", "dark"],
            &defaults.theme_brightness,
        );
        self.collection_view_mode = self
            .collection_view_mode
            .filter(|view| ["grid", "table"].contains(&view.as_str()));
        choose(
            &mut self.rip_view_mode,
            &["grid", "table"],
            &defaults.rip_view_mode,
        );
        choose(
            &mut self.replay_gain_mode,
            &["off", "track", "album"],
            &defaults.replay_gain_mode,
        );
        choose(
            &mut self.click_detection_sensitivity,
            &["low", "medium", "high"],
            &defaults.click_detection_sensitivity,
        );
        // TmdbConflictPolicy.fromName falls back to preferLatestTimestamp.
        choose(
            &mut self.tmdb_conflict_policy,
            &[
                "preferLatestTimestamp",
                "preferLocal",
                "preferTmdb",
                "askUser",
            ],
            &defaults.tmdb_conflict_policy,
        );
        if self.gnudb_username.trim().is_empty() {
            self.gnudb_username = defaults.gnudb_username;
        }
        self
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct File<T> {
    version: u32,
    settings: T,
}

/// Reads settings; a missing file gives the defaults. A newer or unreadable file is an error and is never overwritten.
pub fn load_settings(path: &Path) -> Result<Settings, StorageError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => return Err(e.into()),
    };
    let invalid = |e: serde_json::Error| StorageError::InvalidSettings(e.to_string());
    let file: File<serde_json::Value> = serde_json::from_str(&text).map_err(invalid)?;
    if file.version > SETTINGS_VERSION {
        return Err(StorageError::NewerSettings(file.version));
    }
    Ok(serde_json::from_value::<Settings>(file.settings)
        .map_err(invalid)?
        .normalised())
}

/// Writes settings atomically (a temporary file, synced, then renamed over the old one).
pub fn save_settings(path: &Path, settings: &Settings) -> Result<(), StorageError> {
    let file = File {
        version: SETTINGS_VERSION,
        settings: settings.clone().normalised(),
    };
    let text = serde_json::to_string_pretty(&file)
        .map_err(|e| StorageError::InvalidSettings(e.to_string()))?;
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = std::path::PathBuf::from(temporary);
    {
        let mut out = std::fs::File::create(&temporary)?;
        std::io::Write::write_all(&mut out, text.as_bytes())?;
        out.sync_all()?;
    }
    std::fs::rename(&temporary, path)?;
    Ok(())
}
