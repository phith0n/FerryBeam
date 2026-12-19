//! Where the SQLite database lives in a browser: in SQLite's own store in
//! the origin private file system (the "sync access handle pool" VFS of
//! `sqlite-wasm-vfs`), not among the files of [`super::fs`]. The pool keeps
//! every file it may need open, which is what lets SQLite stay synchronous.
//! Paths are names inside that store.

use std::path::Path;

use rusqlite::{Connection, OpenFlags};
use sqlite_wasm_vfs::sahpool::{self, OpfsSAHPoolCfgBuilder};

/// Name the pool is registered under with SQLite.
const VFS: &str = "ferrybeam-opfs";

/// Installs the store in `directory` (a path from the root of the origin
/// private file system, used for nothing else). Awaited once per worker,
/// before a node starts.
pub(crate) async fn install(directory: &str) -> Result<(), String> {
    let cfg = OpfsSAHPoolCfgBuilder::new()
        .vfs_name(VFS)
        .directory(directory)
        .build();
    sahpool::install::<sqlite_wasm_rs::WasmOsCallback>(&cfg, false)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Opens (creating if needed) the database named `path`.
pub(crate) fn open(path: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags_and_vfs(path, OpenFlags::default(), VFS)
}

/// Whether a database named `path` exists.
pub(crate) fn exists(path: &Path) -> bool {
    Connection::open_with_flags_and_vfs(path, OpenFlags::SQLITE_OPEN_READ_ONLY, VFS).is_ok()
}
