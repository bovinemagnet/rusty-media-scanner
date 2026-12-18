//! The import preview (ARCHITECTURE §6 step 5): what a staged import brings and what needs the
//! user's attention before activation. Read-only; paths stay in memory and never go into the
//! saved import report, which holds counts only.

use std::collections::BTreeSet;
use std::path::{Component, Path};

use rusqlite::{Connection, OpenFlags};

use crate::StorageError;
use crate::snapshot::immutable_uri;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPreview {
    /// `sync_log` rows not yet pushed. They stay pending; sync is paused until the server is verified.
    pub pending_changes: u64,
    pub sync_conflicts: u64,
    pub tmdb_items: u64,
    /// TMDB bridge rows with a local or remote change not yet reconciled.
    pub tmdb_unpushed: u64,
    pub media: MediaCheck,
    pub attention: Vec<Attention>,
}

/// The rip library's files: album folders, CUE sheets and audio files of live albums.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaCheck {
    pub found: u64,
    /// Not found here. A backup can come from another computer, so this is not proof of loss.
    pub not_on_this_computer: Vec<String>,
    /// Exist or not, they couldn't be checked: permissions or the sandbox, or paths never looked up
    /// (network and device paths, and relative paths leading out of the rip library folder).
    pub could_not_check: Vec<String>,
    /// Paths relative to the rip library folder, which isn't in the backup; unchecked without it.
    pub needs_folder: u64,
    /// Covers MyMediaScanner extracted into its own cache; rebuilt by a rescan, not looked for.
    pub cached_covers: u64,
}

/// Something the user has to do; derived from what the database holds, because MyMediaScanner's
/// preferences and secrets aren't in its backups (record 0004, migration inventory).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attention {
    /// Security-scoped bookmarks belong to the app that made them.
    SelectRipLibraryFolder { albums: u64 },
    /// PostgreSQL details and password are re-entered and the server verified before sync resumes.
    SyncStaysPaused { pending_changes: u64, conflicts: u64 },
    /// The TMDB session is re-authorised before the bridge rows are replayed.
    SignInToTmdb { items: u64 },
    PreferencesStartFromDefaults,
    ReenterApiKeys,
}

/// Previews the staged database at `staging`. `rip_library_root`, when given, resolves the paths
/// MyMediaScanner stored relative to its rip library folder.
pub fn preview_import(staging: &Path, rip_library_root: Option<&Path>) -> Result<ImportPreview, StorageError> {
    let conn = Connection::open_with_flags(immutable_uri(staging), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)?;
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).map(|n| n as u64);
    let pending_changes = count("SELECT count(*) FROM sync_log WHERE synced = 0")?;
    let sync_conflicts = count("SELECT count(*) FROM sync_conflicts")?;
    let tmdb_items = count("SELECT count(*) FROM tmdb_account_sync_items")?;
    let tmdb_unpushed = count("SELECT count(*) FROM tmdb_account_sync_items WHERE local_dirty = 1 OR remote_dirty = 1")?;
    let albums = count("SELECT count(*) FROM rip_albums WHERE deleted = 0")?;
    let cached_covers = count("SELECT count(*) FROM rip_albums WHERE deleted = 0 AND cover_path IS NOT NULL")?;

    let paths: BTreeSet<String> = conn.prepare(
        "SELECT library_path FROM rip_albums WHERE deleted = 0
         UNION SELECT cue_file_path FROM rip_albums WHERE deleted = 0 AND cue_file_path IS NOT NULL
         UNION SELECT t.file_path FROM rip_tracks t JOIN rip_albums a ON a.id = t.rip_album_id WHERE a.deleted = 0")?
        .query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut media = MediaCheck { cached_covers, ..MediaCheck::default() };
    for stored in paths {
        if !safe_to_look_up(&stored) {
            media.could_not_check.push(stored);
            continue;
        }
        let resolved = if is_absolute(&stored) { Path::new(&stored).to_path_buf() } else if let Some(root) = rip_library_root { root.join(&stored) } else {
            media.needs_folder += 1;
            continue;
        };
        match std::fs::metadata(&resolved) {
            Ok(_) => media.found += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => media.not_on_this_computer.push(stored),
            Err(_) => media.could_not_check.push(stored),
        }
    }

    let mut attention = Vec::new();
    if albums > 0 { attention.push(Attention::SelectRipLibraryFolder { albums }); }
    if pending_changes > 0 || sync_conflicts > 0 { attention.push(Attention::SyncStaysPaused { pending_changes, conflicts: sync_conflicts }); }
    if tmdb_items > 0 { attention.push(Attention::SignInToTmdb { items: tmdb_items }); }
    attention.extend([Attention::PreferencesStartFromDefaults, Attention::ReenterApiKeys]);
    Ok(ImportPreview { pending_changes, sync_conflicts, tmdb_items, tmdb_unpushed, media, attention })
}

/// An allowlist: only local absolute paths (`/…`, `\…`, `X:\…`, `X:/…`) and relative paths of plain
/// names are looked up. A backup may come from anywhere, and looking up a network path
/// (`\\server\share`, `//server/share`, `\??\UNC\…`, `\\?\UNC\…`) makes Windows sign in to that server,
/// sending the user's credentials to whoever wrote the backup. `..` could leave the rip library
/// folder, and `C:name` would replace the folder when joined on Windows.
fn safe_to_look_up(stored: &str) -> bool {
    let b = stored.as_bytes();
    let separator = |c: u8| c == b'/' || c == b'\\';
    let names = if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && separator(b[2]) { &stored[3..] }
        else if b.first().copied().is_some_and(separator) { &stored[1..] }
        else { stored };
    if names.split(['/', '\\']).any(|c| c.is_empty() || c == "." || c == ".." || c.contains([':', '?', '*'])) { return false }
    // The platform's own parse must agree: on Windows a prefix other than a drive is refused.
    Path::new(stored).components().all(|c| match c {
        Component::Prefix(p) => matches!(p.kind(), std::path::Prefix::Disk(_)),
        Component::ParentDir => false,
        _ => true,
    })
}

/// Absolute by the stored text, whatever platform reads it: MyMediaScanner may have run on macOS,
/// Windows or Linux (`/…`, `\…`, `C:\…` or `C:/…`).
fn is_absolute(stored: &str) -> bool {
    let b = stored.as_bytes();
    b.first().is_some_and(|c| *c == b'/' || *c == b'\\') || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\'))
}
