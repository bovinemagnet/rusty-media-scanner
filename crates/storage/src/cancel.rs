//! Stopping a long import or restore part-way (PRD N06).

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::Connection;

/// SQLite's virtual machine steps between two looks: well under a millisecond of most statements.
const STEPS: i32 = 1_000;

/// Says whether a long job should stop. The default never does. Once it has said so, it has to keep
/// saying so: that is how an interrupted statement is told from a damaged file.
#[derive(Clone, Default)]
pub struct Cancel(Option<Arc<dyn Fn() -> bool + Send + Sync>>);

impl Cancel {
    pub fn when(stop: impl Fn() -> bool + Send + Sync + 'static) -> Cancel {
        Cancel(Some(Arc::new(stop)))
    }

    pub fn is_set(&self) -> bool {
        self.0.as_ref().is_some_and(|stop| stop())
    }

    /// Interrupts the connection's statements once this says stop. Only for a job's own connection:
    /// never the open library's.
    pub(crate) fn watch(&self, conn: &mut Connection) -> rusqlite::Result<()> {
        let Some(stop) = self.0.clone() else {
            return Ok(());
        };
        conn.progress_handler(STEPS, Some(move || stop()))
    }

    /// `result`, unless it failed because it was stopped. An interrupted check looks like a damaged
    /// file to the code that made it, so every job asks this last.
    pub(crate) fn or_stopped<T, E>(&self, result: Result<T, E>, stopped: E) -> Result<T, E> {
        result.map_err(|e| if self.is_set() { stopped } else { e })
    }
}

impl From<Arc<AtomicBool>> for Cancel {
    fn from(flag: Arc<AtomicBool>) -> Cancel {
        Cancel::when(move || flag.load(Ordering::SeqCst))
    }
}

impl fmt::Debug for Cancel {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Cancel")
    }
}
