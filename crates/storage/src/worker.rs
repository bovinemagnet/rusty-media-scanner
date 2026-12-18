//! The database worker: one thread owns the connection, and callers send it work.
//!
//! SQLite connections are not shared between threads here. Every call runs on the worker, one at a
//! time and in arrival order, so writes are serialised. Dropping the `Database` lets queued work
//! finish, then closes the connection and joins the thread.

use std::path::Path;
use std::sync::mpsc;
use std::thread::JoinHandle;

use rusqlite::Connection;

use crate::StorageError;

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

pub struct Database {
    jobs: Option<mpsc::Sender<Job>>,
    thread: Option<JoinHandle<Result<(), rusqlite::Error>>>,
}

impl Database {
    /// Opens (or creates) the database, then hands the connection to a new worker thread.
    /// Opening happens on the caller's thread, so a refused file is reported here.
    pub fn open(path: &Path) -> Result<Database, StorageError> {
        let mut conn = crate::open(path)?;
        let (jobs, queue) = mpsc::channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("database".into())
            .spawn(move || {
                for job in queue {
                    job(&mut conn);
                }
                conn.close().map_err(|(_, e)| e)
            })
            .map_err(|e| StorageError::Worker(e.to_string()))?;
        Ok(Database {
            jobs: Some(jobs),
            thread: Some(thread),
        })
    }

    /// Runs `work` on the worker thread and waits for its result. Calls run one at a time, in order.
    ///
    /// Panics if the worker has died, which only happens if earlier work panicked.
    pub fn call<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> R + Send + 'static,
    ) -> R {
        let (reply, result) = mpsc::sync_channel(1);
        let job: Job = Box::new(move |conn| {
            let _ = reply.send(work(conn));
        });
        self.jobs
            .as_ref()
            .expect("worker open")
            .send(job)
            .expect("database worker stopped");
        result.recv().expect("database worker stopped")
    }
}

impl Database {
    /// Finishes queued work, closes the connection and joins the worker, reporting whether the
    /// connection really closed. Use this, not `drop`, before moving or replacing the file.
    pub fn close(mut self) -> Result<(), StorageError> {
        self.shut_down()
    }

    fn shut_down(&mut self) -> Result<(), StorageError> {
        drop(self.jobs.take());
        match self.thread.take() {
            None => Ok(()),
            Some(thread) => match thread.join() {
                Ok(closed) => closed.map_err(StorageError::from),
                Err(_) => Err(StorageError::Worker("the worker panicked".into())),
            },
        }
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let _ = self.shut_down();
    }
}
