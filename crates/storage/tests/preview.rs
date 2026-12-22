//! P1.4 import preview (the owner's Phase 1 exit item): what an import brings and what needs
//! attention before activation. Read-only on the staging database.

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use scanner_storage::{Attention, import_snapshot, preview_import};

const SNAPSHOT_26: &str = "../../tests/fixtures/flutter-schema-26-populated/snapshot.sqlite";

fn staging(dir: &Path) -> PathBuf {
    let backup = dir.join("backup.sqlite");
    std::fs::copy(SNAPSHOT_26, &backup).unwrap();
    import_snapshot(&backup, &dir.join("migration"))
        .unwrap()
        .staging
}

#[test]
fn the_preview_reports_pending_work_and_what_needs_attention() {
    let dir = tempfile::tempdir().unwrap();
    let staging = staging(dir.path());
    let before = std::fs::read(&staging).unwrap();
    let preview = preview_import(&staging, None).unwrap();

    // The fixture: 35 unsynced sync_log rows, 2 field conflicts, 2 TMDB rows with nothing unpushed.
    assert_eq!(
        (
            preview.pending_changes,
            preview.sync_conflicts,
            preview.tmdb_items,
            preview.tmdb_unpushed
        ),
        (35, 2, 2, 0)
    );
    assert_eq!(
        preview.attention,
        [
            Attention::SelectRipLibraryFolder { albums: 2 },
            Attention::SyncStaysPaused {
                pending_changes: 35,
                conflicts: 2
            },
            Attention::SignInToTmdb { items: 2 },
            Attention::PreferencesStartFromDefaults,
            Attention::ReenterApiKeys,
        ]
    );
    assert_eq!(
        std::fs::read(&staging).unwrap(),
        before,
        "the preview never writes"
    );
}

#[test]
fn absolute_media_paths_are_checked_and_missing_ones_are_named() {
    let dir = tempfile::tempdir().unwrap();
    let preview = preview_import(&staging(dir.path()), None).unwrap();
    // The fixture's rip paths are absolute `/fixtures/...` paths that no computer has: two album
    // folders, one CUE sheet and three distinct audio files (three CUE tracks share one file).
    let media = &preview.media;
    assert_eq!(
        (media.found, media.needs_folder, media.could_not_check.len()),
        (0, 0, 0)
    );
    assert_eq!(
        media.not_on_this_computer.len(),
        6,
        "{:?}",
        media.not_on_this_computer
    );
    assert!(media.not_on_this_computer.contains(
        &"/fixtures/library/Fixture Artist/Fixture Album Ünïcødé/album.flac".to_string()
    ));
    assert_eq!(
        media.cached_covers, 1,
        "covers MyMediaScanner extracted into its own cache are rebuilt, not looked for"
    );
}

/// MyMediaScanner's own scan stores album and CUE paths relative to the rip library folder.
fn make_album_paths_relative(staging: &Path) {
    let conn = Connection::open(staging).unwrap();
    conn.execute_batch("
        UPDATE rip_albums SET library_path = substr(library_path, length('/fixtures/library/') + 1),
                              cue_file_path = substr(cue_file_path, length('/fixtures/library/') + 1);").unwrap();
}

#[test]
fn relative_paths_need_the_rip_library_folder_and_are_resolved_against_it() {
    let dir = tempfile::tempdir().unwrap();
    let staging = staging(dir.path());
    make_album_paths_relative(&staging);

    let without = preview_import(&staging, None).unwrap();
    assert_eq!(
        without.media.needs_folder, 3,
        "two album folders and one CUE sheet"
    );
    assert_eq!(
        without.media.not_on_this_computer.len(),
        3,
        "the absolute track paths are still checked"
    );

    let root = dir.path().join("Rips");
    std::fs::create_dir_all(root.join("Fixture Artist/Fixture Album Ünïcødé")).unwrap();
    std::fs::write(
        root.join("Fixture Artist/Fixture Album Ünïcødé/album.cue"),
        "",
    )
    .unwrap();
    let with = preview_import(&staging, Some(&root)).unwrap();
    assert_eq!(with.media.needs_folder, 0);
    assert_eq!(with.media.found, 2, "one album folder and its CUE sheet");
    assert!(
        with.media
            .not_on_this_computer
            .contains(&"Fixture Various/Fixture Double Album".to_string()),
        "{:?}",
        with.media.not_on_this_computer
    );
}

#[cfg(unix)]
#[test]
fn a_path_that_cannot_be_checked_is_not_reported_as_missing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let staging = staging(dir.path());
    make_album_paths_relative(&staging);
    let root = dir.path().join("Rips");
    let locked = root.join("Fixture Artist");
    std::fs::create_dir_all(locked.join("Fixture Album Ünïcødé")).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let preview = preview_import(&staging, Some(&root));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    let media = preview.unwrap().media;
    assert_eq!(
        media.could_not_check.len(),
        2,
        "the album folder and its CUE sheet: {:?}",
        media.could_not_check
    );
}

#[test]
fn the_saved_import_report_holds_no_paths() {
    let dir = tempfile::tempdir().unwrap();
    staging(dir.path());
    let report = std::fs::read_to_string(dir.path().join("migration/import-report.json")).unwrap();
    assert!(
        !report.contains("/fixtures/"),
        "the report promises counts only"
    );
}

#[test]
fn network_paths_and_paths_leaving_the_rip_library_are_never_touched() {
    // A backup may come from anywhere. Looking up `\\server\share\...` makes Windows sign in to that
    // server (leaking the user's NTLM credentials), so network and device paths are never looked up.
    let dir = tempfile::tempdir().unwrap();
    let staging = staging(dir.path());
    let escape = format!("../{}", dir.path().file_name().unwrap().to_str().unwrap());
    {
        let conn = Connection::open(&staging).unwrap();
        conn.execute(
            "UPDATE rip_albums SET library_path = ?1, cue_file_path = ?2 WHERE id = 'rip-a1'",
            [
                r"\\attacker.example\share\album",
                "//attacker.example/share/album.cue",
            ],
        )
        .unwrap();
        conn.execute(
            "UPDATE rip_albums SET library_path = ?1, cue_file_path = ?2 WHERE id = 'rip-a2'",
            [&escape, r"\??\UNC\attacker.example\share\b.cue"],
        )
        .unwrap();
        conn.execute(
            "UPDATE rip_tracks SET file_path = ?1 WHERE rip_album_id = 'rip-a2'",
            [r"\\?\UNC\attacker.example\share\01.flac"],
        )
        .unwrap();
        conn.execute(
            "UPDATE rip_tracks SET file_path = ?1 WHERE rip_album_id = 'rip-a1'",
            ["C:attacker"],
        )
        .unwrap();
    }
    let root = dir.path().join("Rips");
    std::fs::create_dir_all(&root).unwrap();
    let media = preview_import(&staging, Some(&root)).unwrap().media;
    // `\??\` is an NT path prefix Windows accepts; `C:attacker` would replace the folder when joined.
    for path in [
        r"\\attacker.example\share\album",
        "//attacker.example/share/album.cue",
        escape.as_str(),
        r"\??\UNC\attacker.example\share\b.cue",
        r"\\?\UNC\attacker.example\share\01.flac",
        "C:attacker",
    ] {
        assert!(
            media.could_not_check.contains(&path.to_string()),
            "{path} in {:?}",
            media.could_not_check
        );
    }
    assert_eq!(
        media.found, 0,
        "the escaping path exists, but it is outside the rip library folder"
    );
}

#[cfg(unix)]
#[test]
fn names_legal_on_this_platform_are_looked_up() {
    // `?`, `:` and `*` are fine in macOS and Linux names (album titles use them), and MyMediaScanner
    // stores an empty `library_path` for an album in the rip library folder itself.
    let dir = tempfile::tempdir().unwrap();
    let staging = staging(dir.path());
    {
        let conn = Connection::open(&staging).unwrap();
        conn.execute("UPDATE rip_albums SET library_path = 'The Who/Who''s Next?: Deluxe *', cue_file_path = NULL WHERE id = 'rip-a1'", []).unwrap();
        conn.execute(
            "UPDATE rip_albums SET library_path = '' WHERE id = 'rip-a2'",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM rip_tracks", []).unwrap();
    }
    let root = dir.path().join("Rips");
    std::fs::create_dir_all(root.join("The Who/Who's Next?: Deluxe *")).unwrap();
    let media = preview_import(&staging, Some(&root)).unwrap().media;
    assert_eq!(
        (
            media.found,
            media.could_not_check.len(),
            media.not_on_this_computer.len()
        ),
        (2, 0, 0),
        "{media:?}"
    );
}

#[test]
fn an_absolute_path_from_the_other_platform_is_not_on_this_computer() {
    let dir = tempfile::tempdir().unwrap();
    let staging = staging(dir.path());
    let foreign = if cfg!(windows) {
        "/Volumes/Music/Album"
    } else {
        r"C:\Music\Album"
    };
    Connection::open(&staging)
        .unwrap()
        .execute(
            "UPDATE rip_albums SET library_path = ?1 WHERE id = 'rip-a1'",
            [foreign],
        )
        .unwrap();
    let media = preview_import(&staging, None).unwrap().media;
    assert!(
        media.not_on_this_computer.contains(&foreign.to_string()),
        "{media:?}"
    );
}

#[test]
fn the_preview_counts_what_the_window_will_show() {
    let tmp = tempfile::tempdir().unwrap();
    let staged = staging(tmp.path());
    let items = preview_import(&staged, None).unwrap().items;
    // The backup's eight rows, as the collection, the wishlist and Trash divide them.
    assert_eq!((items.collection, items.wishlist, items.trash), (6, 1, 1));
    let conn = scanner_storage::open(&staged).unwrap();
    assert_eq!(
        scanner_storage::media_items::summaries(&conn)
            .unwrap()
            .len() as u64,
        items.collection
    );
    assert_eq!(
        scanner_storage::media_items::trash(&conn).unwrap().len() as u64,
        items.trash
    );
}
