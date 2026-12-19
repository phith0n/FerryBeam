//! Background tasks and blocking sections, on a Tokio runtime.

use std::{future::Future, io, sync::Mutex};

use tokio::{
    runtime::{Handle, Runtime},
    task::JoinHandle,
};

/// Where a node runs its background tasks: the Tokio runtime it was started
/// on. Kept by the node, because its synchronous methods start tasks from
/// threads that are not inside any runtime.
#[derive(Clone, Debug)]
pub(crate) struct Spawner(Handle);

static SHARED_RUNTIME: Mutex<Option<&'static Runtime>> = Mutex::new(None);

impl Spawner {
    /// The runtime of the calling task; `None` outside a runtime.
    pub(crate) fn current() -> Option<Self> {
        Handle::try_current().ok().map(Self)
    }

    /// The runtime this library owns, for hosts that have none. Created on
    /// first use and kept for the lifetime of the process.
    pub(crate) fn shared() -> io::Result<Self> {
        let mut slot = SHARED_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rt) = *slot {
            return Ok(Self(rt.handle().clone()));
        }
        let workers = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 4))
            .unwrap_or(2);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .thread_name("ferrybeam")
            .build()?;
        // Intentionally leaked: the shared node lives as long as the process.
        let rt: &'static Runtime = Box::leak(Box::new(rt));
        *slot = Some(rt);
        Ok(Self(rt.handle().clone()))
    }

    /// Starts a background task. May be called from any thread.
    #[track_caller]
    pub(crate) fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.0.spawn(future)
    }

    /// Runs a short blocking section (signature checks, database work; no
    /// file is opened) off the threads that run tasks.
    #[track_caller]
    pub(crate) fn spawn_blocking<F, R>(&self, section: F) -> JoinHandle<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        self.0.spawn_blocking(section)
    }

    /// Runs a long blocking section that reads or writes files (hashing,
    /// copying) off the threads that run tasks.
    ///
    /// The section is a future so that it can await what a system with one
    /// thread cannot do at once: opening a file ([`crate::sys::fs::open_blocking`])
    /// and making room for other tasks ([`breathe`]). Here both complete at
    /// once, and the section runs from start to end on one thread of the
    /// blocking pool, as a closure given to `spawn_blocking` would. Between
    /// those points it may block (plain `std::io` reads and writes).
    #[track_caller]
    pub(crate) fn spawn_blocking_io<F>(&self, section: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let rt = self.0.clone();
        self.0.spawn_blocking(move || rt.block_on(section))
    }

    /// Runs `future` to completion on the calling thread, which must not be
    /// inside an async runtime.
    #[track_caller]
    pub(crate) fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.0.block_on(future)
    }
}

/// A point in a long blocking section ([`Spawner::spawn_blocking_io`]) at
/// which other tasks may run. Reached once per piece of work (a chunk read,
/// hashed or copied). A blocking section has a thread of its own here, so
/// this does nothing.
pub(crate) async fn breathe() {}
