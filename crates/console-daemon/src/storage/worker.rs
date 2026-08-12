//! Dedicated SQLite connection worker.

use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
};

use rusqlite::Connection;
use tokio::sync::oneshot;

use super::{StorageError, StorageResult, migrations};

type Job = Box<dyn FnOnce(&mut Connection) + Send + 'static>;

struct StorageInner {
    sender: Mutex<Option<mpsc::Sender<Job>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for StorageInner {
    fn drop(&mut self) {
        if let Ok(sender) = self.sender.get_mut() {
            sender.take();
        }
        if let Ok(worker) = self.worker.get_mut()
            && let Some(worker) = worker.take()
            && worker.thread().id() != thread::current().id()
        {
            let _ = worker.join();
        }
    }
}

/// Cloneable handle to the daemon's single SQLite connection worker.
#[derive(Clone)]
pub struct Storage {
    inner: Arc<StorageInner>,
}

impl Storage {
    /// Opens, configures, and migrates a database before starting its worker thread.
    pub fn open(path: impl AsRef<Path>) -> StorageResult<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut connection = Connection::open(path)?;
        migrations::initialize(&mut connection)?;
        Self::from_connection(connection)
    }

    #[cfg(test)]
    pub(crate) fn open_in_memory() -> StorageResult<Self> {
        let mut connection = Connection::open_in_memory()?;
        migrations::initialize(&mut connection)?;
        Self::from_connection(connection)
    }

    fn from_connection(connection: Connection) -> StorageResult<Self> {
        let (sender, receiver) = mpsc::channel::<Job>();
        let worker = thread::Builder::new()
            .name("project-console-sqlite".to_owned())
            .spawn(move || {
                let mut connection = connection;
                while let Ok(job) = receiver.recv() {
                    job(&mut connection);
                }
            })?;

        Ok(Self {
            inner: Arc::new(StorageInner {
                sender: Mutex::new(Some(sender)),
                worker: Mutex::new(Some(worker)),
            }),
        })
    }

    /// Returns the currently applied schema version.
    pub async fn schema_version(&self) -> StorageResult<i64> {
        self.execute(|connection| migrations::schema_version(connection))
            .await
    }

    pub(crate) async fn execute<T, F>(&self, operation: F) -> StorageResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> StorageResult<T> + Send + 'static,
    {
        let (result_sender, result_receiver) = oneshot::channel();
        let sender = self
            .inner
            .sender
            .lock()
            .map_err(|_| StorageError::WorkerStopped)?
            .as_ref()
            .cloned()
            .ok_or(StorageError::WorkerStopped)?;

        sender
            .send(Box::new(move |connection| {
                let _ = result_sender.send(operation(connection));
            }))
            .map_err(|_| StorageError::WorkerStopped)?;

        result_receiver
            .await
            .map_err(|_| StorageError::WorkerStopped)?
    }
}
