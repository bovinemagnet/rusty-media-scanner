//! Makes a library of made-up items for `tests/performance/measure.py` (decision record 0005, item 19):
//!
//! ```sh
//! cargo run --release -p scanner-storage --example make_library -- DIR COUNT
//! ```
//!
//! Beside the library it leaves two backups of the same items for timing how fast an import and a
//! restore stop: `import.sqlite`, in MyMediaScanner's format, and `restore.sqlite`, this app's own at
//! schema 1.
//!
//! Every item has a cover address, under a name that can never exist; the desktop app's `covers` job
//! makes the pictures.
//!
//! The folder has to be named, and must not hold a library, so this never adds to a real one.

use std::path::Path;

use scanner_storage::{DataDir, media_items};

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [folder, count] if count.parse::<usize>().is_ok() => {
            make(count.parse().expect("just checked"), Path::new(folder));
        }
        _ => {
            eprintln!("usage: make_library DIR COUNT");
            std::process::exit(2);
        }
    }
}

const ADJECTIVES: [&str; 20] = [
    "Silent", "Golden", "Broken", "Distant", "Hidden", "Burning", "Quiet", "Electric", "Winter",
    "Crimson", "Lost", "Endless", "Hollow", "Midnight", "Paper", "Glass", "Northern", "Restless",
    "Velvet", "Échoing",
];
const NOUNS: [&str; 24] = [
    "Harbour",
    "River",
    "Garden",
    "Machine",
    "Orchard",
    "Signal",
    "Mountain",
    "Letter",
    "Station",
    "Mirror",
    "Voyage",
    "Shadow",
    "Bridge",
    "Island",
    "Lantern",
    "Forest",
    "Clock",
    "Harvest",
    "Compass",
    "Tower",
    "Horizon",
    "Engine",
    "Archive",
    "千の海",
];
const FIRST: [&str; 12] = [
    "Ada", "Björk", "Carlos", "Dalia", "Edwin", "Farah", "Goran", "Hana", "Ines", "Jonas", "Kofi",
    "Leila",
];
const LAST: [&str; 16] = [
    "Almeida",
    "Brandt",
    "Costa",
    "Dubois",
    "Eriksen",
    "Fischer",
    "García",
    "Hughes",
    "Ito",
    "Jensen",
    "Kowalski",
    "Lindqvist",
    "Moreau",
    "Novak",
    "Okafor",
    "Petrov",
];

/// Writes the library through the storage crate, so the index is filled as it is for a real one.
pub fn make(count: usize, folder: &Path) {
    let folder = DataDir::new(folder);
    assert!(!folder.has_library(), "the folder has a library already");
    let database = folder.open().expect("the library opens");
    database
        .call(move |conn| {
            // Only for making the file: a crash here costs nothing.
            conn.execute_batch("PRAGMA synchronous = OFF; PRAGMA journal_mode = MEMORY")?;
            // A fixed sequence, so every run measures the same library.
            let mut seed = 20_261_223_u64;
            let mut pick = |from: usize| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (seed >> 33) as usize % from
            };
            for ix in 0..count {
                let kind = ["music", "film", "book", "game", "tv"][pick(5)];
                let words: Vec<_> = (0..24)
                    .map(|_| match pick(3) {
                        0 => ADJECTIVES[pick(ADJECTIVES.len())],
                        1 => NOUNS[pick(NOUNS.len())],
                        _ => ["and", "the", "of", "a", "in", "with"][pick(6)],
                    })
                    .collect();
                let item = media_items::NewMediaItem {
                    barcode: format!("MEASURE{ix:07}"),
                    barcode_type: "MANUAL".into(),
                    media_type: kind.into(),
                    title: format!(
                        "{} {} {}",
                        ADJECTIVES[pick(ADJECTIVES.len())],
                        NOUNS[pick(NOUNS.len())],
                        pick(900) + 1
                    ),
                    subtitle: Some(format!(
                        "{} {}",
                        FIRST[pick(FIRST.len())],
                        LAST[pick(LAST.len())]
                    )),
                    year: Some(1950 + pick(76) as i64),
                    description: Some(format!("Synthetic entry. {}.", words.join(" "))),
                    publisher: Some("Synthetic Press".into()),
                    format: Some(["CD", "Blu-ray", "Paperback", "Switch"][pick(4)].into()),
                    ..Default::default()
                };
                let added = 1_796_083_200_000 - pick(1_000_000_000) as i64 * 60;
                media_items::add(conn, &item, added)?;
            }
            conn.execute(
                r#"UPDATE media_items SET
                     user_rating = iif(rowid % 3 = 0, NULL, (rowid % 11) / 2.0),
                     genres = CASE rowid % 5 WHEN 0 THEN '["Drama","Science fiction"]'
                       WHEN 1 THEN '["Jazz"]' WHEN 2 THEN '["Fantasy","Adventure"]'
                       WHEN 3 THEN '["Electronic","Ambient"]' ELSE '[]' END,
                     cover_url = 'https://covers.invalid/' || (rowid % 2500)"#,
                [],
            )?;
            // Three items of four have a tag, and half have two.
            conn.execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 39)
                 INSERT INTO tags (id, name, updated_at)
                   SELECT 'measure-tag-' || i, 'Made-up tag ' || i, 1 FROM n;
                 INSERT INTO media_item_tags (media_item_id, tag_id, updated_at)
                   SELECT id, 'measure-tag-' || (rowid % 40), 1 FROM media_items
                   WHERE rowid % 4 <> 0;
                 INSERT OR IGNORE INTO media_item_tags (media_item_id, tag_id, updated_at)
                   SELECT id, 'measure-tag-' || ((rowid / 2) % 40), 1 FROM media_items
                   WHERE rowid % 2 = 0;",
            )
        })
        .expect("the items are written");
    database.close().expect("the library closes");
    make_backup(&folder.active(), "import.sqlite", {
        "DROP TABLE schema_migrations; PRAGMA application_id = 0; PRAGMA user_version = 27"
    });
    // The triggers that schema 2 replaced.
    let first = include_str!("../migrations/0001_initial.sql");
    let from = first.find("CREATE TRIGGER media_items_fts_update");
    let to = first.find("CREATE TRIGGER media_items_fts_delete");
    let triggers = &first[from.expect("it is there")..to.expect("it is there")];
    make_backup(
        &folder.active(),
        "restore.sqlite",
        &format!(
            "DROP TRIGGER media_items_fts_update; {triggers}
             DELETE FROM schema_migrations WHERE version = 2; PRAGMA user_version = 1"
        ),
    );
}

/// Copies the closed library and changes the copy.
fn make_backup(library: &Path, name: &str, changes: &str) {
    let backup = library.with_file_name(name);
    std::fs::copy(library, &backup).expect("the library is copied");
    rusqlite::Connection::open(&backup)
        .and_then(|conn| conn.execute_batch(changes))
        .expect("the backup is changed");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_made_library_is_searchable_and_the_same_each_time() {
        let titles = || {
            let tmp = tempfile::tempdir().unwrap();
            make(50, tmp.path());
            let database = DataDir::new(tmp.path()).open().unwrap();
            let all = database
                .call(|conn| media_items::search_ids(conn, "synthetic"))
                .unwrap();
            assert_eq!(all.len(), 50);
            let items = database.call(|conn| media_items::summaries(conn)).unwrap();
            assert!(items.iter().any(|item| !item.genres.is_empty()));
            assert!(items.iter().all(|item| item.cover_url.is_some()));
            assert!(items.iter().any(|item| item.tags.len() == 2));
            database.close().unwrap();
            items.into_iter().map(|item| item.title).collect::<Vec<_>>()
        };
        assert_eq!(titles(), titles());
    }

    #[test]
    fn its_two_backups_can_be_imported_and_restored() {
        let tmp = tempfile::tempdir().unwrap();
        make(20, tmp.path());
        let data = DataDir::new(tmp.path().join("data"));
        let report = data
            .import(&tmp.path().join("import.sqlite"), "import-1")
            .unwrap();
        assert_eq!(report.snapshot.flutter_schema, 27);
        let items = scanner_storage::preview_import(&report.staging, None).unwrap();
        assert_eq!(items.items.collection, 20);
        let backup = tmp.path().join("restore.sqlite");
        let info = scanner_storage::validate_backup(&backup).unwrap();
        assert_eq!(
            info.schema_version, 1,
            "so a restore has to bring it up to date"
        );
        let staged = data.stage_restore(&backup, "restore-1").unwrap();
        let items = scanner_storage::preview_restore(&staged).unwrap();
        assert_eq!(items.collection, 20);
    }

    #[test]
    #[should_panic(expected = "the folder has a library already")]
    fn a_folder_with_a_library_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        make(1, tmp.path());
        make(1, tmp.path());
    }
}
