//! `rms-storage`: a command-line harness over the storage layer (the Phase 1 exit gate).
//!
//! Every command opens the data directory through `DataDir`, so each run is a restart: it recovers
//! any interrupted activation before doing anything else. Usage:
//!
//! ```text
//! rms-storage [--data-dir DIR] import <mymediascanner-backup> [--rip-library DIR]
//!                              list | search <text> | check
//!                              add <media-type> <title> | rename <id> <title> | delete <id>
//!                              backup <dest> | restore <rusty-backup>
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use scanner_storage::{
    Attention, DataDir, ImportPreview, MediaItemRow, NewMediaItem, backup_to, default_data_dir,
    media_items, preview_import,
};

type Failure = Box<dyn std::error::Error>;

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let data_dir = match args.iter().position(|a| a == "--data-dir") {
        Some(i) if i + 1 < args.len() => {
            let dir = PathBuf::from(args.remove(i + 1));
            args.remove(i);
            Some(dir)
        }
        Some(_) => return usage("--data-dir needs a directory"),
        None => default_data_dir(),
    };
    let Some(data_dir) = data_dir else {
        return usage("no data directory: pass --data-dir");
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&DataDir::new(data_dir), &args) {
        Ok(Some(output)) => {
            print!("{output}");
            ExitCode::SUCCESS
        }
        Ok(None) => usage("unknown command"),
        Err(e) => {
            eprintln!("rms-storage: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage(problem: &str) -> ExitCode {
    eprintln!(
        "rms-storage: {problem}\nusage: rms-storage [--data-dir DIR] import|list|search|check|add|rename|delete|backup|restore …"
    );
    ExitCode::from(2)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn preview_lines(p: &ImportPreview) -> String {
    let m = &p.media;
    let mut out = format!(
        "media\tfound {}, not on this computer {}, could not check {}, need the rip library folder {}, cached covers {}\n",
        m.found,
        m.not_on_this_computer.len(),
        m.could_not_check.len(),
        m.needs_folder,
        m.cached_covers
    );
    for path in &m.not_on_this_computer {
        out += &format!("media\tnot on this computer\t{path}\n");
    }
    for path in &m.could_not_check {
        out += &format!("media\tcould not check\t{path}\n");
    }
    for a in &p.attention {
        out += "attention\t";
        out += &match a {
            Attention::SelectRipLibraryFolder { albums } => {
                format!("select the rip library folder ({albums} albums)")
            }
            Attention::SyncStaysPaused {
                pending_changes,
                conflicts,
            } => format!(
                "sync stays paused ({pending_changes} pending changes, {conflicts} conflicts)"
            ),
            Attention::SignInToTmdb { items } => format!("sign in to TMDB again ({items} items)"),
            Attention::PreferencesStartFromDefaults => "preferences start from defaults".into(),
            Attention::ReenterApiKeys => "re-enter API keys".into(),
        };
        out += "\n";
    }
    out
}

fn rows(rows: Vec<MediaItemRow>) -> String {
    rows.into_iter()
        .map(|r| format!("{}\t{}\t{}\n", r.id, r.title, r.media_type))
        .collect()
}

/// Runs one command. `Ok(None)` means the command was not recognised.
fn run(dir: &DataDir, args: &[&str]) -> Result<Option<String>, Failure> {
    let output = match *args {
        ["import", backup] | ["import", backup, "--rip-library", _] => {
            std::fs::create_dir_all(dir.active().parent().unwrap_or(dir.active().as_path()))?;
            dir.recover()?;
            let report = dir.import(backup.as_ref(), &format!("import-{}", now_ms()))?;
            let preview = preview_import(&report.staging, args.get(3).map(std::path::Path::new))?;
            dir.activate(&report.staging, None)?;
            let mut out = format!(
                "imported MyMediaScanner schema {} (sha256 {})\n",
                report.snapshot.flutter_schema, report.snapshot.sha256
            );
            for t in &report.tables {
                out += &format!("{}\t{}\n", t.name, t.rows);
            }
            for w in report
                .snapshot
                .warnings
                .iter()
                .chain(&report.relationship_warnings)
            {
                out += &format!("warning\t{w}\n");
            }
            out + &preview_lines(&preview)
        }
        ["restore", backup] => {
            std::fs::create_dir_all(dir.active().parent().unwrap_or(dir.active().as_path()))?;
            dir.recover()?;
            let staged = dir.stage_restore(backup.as_ref(), &format!("restore-{}", now_ms()))?;
            dir.activate(&staged, None)?;
            "restored\n".into()
        }
        _ => {
            let db = dir.open()?;
            let output = match *args {
                ["list"] => rows(db.call(|c| media_items::list(c))?),
                ["search", text] => {
                    let text = text.to_owned();
                    rows(db.call(move |c| media_items::search(c, &text))?)
                }
                ["add", media_type, title] => {
                    let item = NewMediaItem {
                        media_type: media_type.into(),
                        title: title.into(),
                        barcode: String::new(),
                        barcode_type: "unknown".into(),
                        ..Default::default()
                    };
                    db.call(move |c| media_items::add(c, &item, now_ms()))? + "\n"
                }
                ["rename", id, title] => {
                    let (id, title) = (id.to_owned(), title.to_owned());
                    if !db.call(move |c| media_items::rename(c, &id, &title, now_ms()))? {
                        return Err("no such live item".into());
                    }
                    String::new()
                }
                ["delete", id] => {
                    let id = id.to_owned();
                    if !db.call(move |c| media_items::soft_delete(c, &id, now_ms()))? {
                        return Err("no such live item".into());
                    }
                    String::new()
                }
                ["backup", dest] => {
                    let dest = PathBuf::from(dest);
                    let info = db.call(move |c| backup_to(c, &dest))?;
                    format!(
                        "backed up {} media items (sha256 {})\n",
                        info.media_items, info.sha256
                    )
                }
                ["check"] => db.call(|c| -> Result<String, rusqlite::Error> {
                    let integrity: String =
                        c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
                    let live: i64 = c.query_row(
                        "SELECT count(*) FROM media_items WHERE deleted = 0",
                        [],
                        |r| r.get(0),
                    )?;
                    let pending: i64 =
                        c.query_row("SELECT count(*) FROM sync_log WHERE synced = 0", [], |r| {
                            r.get(0)
                        })?;
                    Ok(format!(
                        "{integrity}\nlive items\t{live}\npending changes\t{pending}\n"
                    ))
                })?,
                _ => {
                    db.close()?;
                    return Ok(None);
                }
            };
            db.close()?;
            output
        }
    };
    Ok(Some(output))
}
