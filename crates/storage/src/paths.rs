//! Application identity and configuration paths (P1.1), separate from MyMediaScanner's.

use std::path::PathBuf;

/// Rusty Media Scanner's bundle ID (PRD §10). MyMediaScanner's is `com.paulsnow.mymediascanner`.
pub const BUNDLE_ID: &str = "com.paulsnow.rustymediascanner";

/// The default data directory, or `None` if the platform gives no home or data directory.
///
/// - macOS: `~/Library/Application Support/com.paulsnow.rustymediascanner`
/// - Windows: `%APPDATA%\\Rusty Media Scanner`
/// - Linux and others: `$XDG_DATA_HOME/rusty-media-scanner`, else `~/.local/share/rusty-media-scanner`
///
/// Inside the macOS sandbox, `~` is the app's container, so the same path lands there.
pub fn default_data_dir() -> Option<PathBuf> {
    let env = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support").join(BUNDLE_ID))
    } else if cfg!(windows) {
        env("APPDATA").map(|a| a.join("Rusty Media Scanner"))
    } else {
        env("XDG_DATA_HOME")
            .or_else(|| env("HOME").map(|h| h.join(".local/share")))
            .map(|d| d.join("rusty-media-scanner"))
    }
}
