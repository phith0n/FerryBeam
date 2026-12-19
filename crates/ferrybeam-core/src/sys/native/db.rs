//! Where the SQLite database lives: a file in the data directory.

use std::path::Path;

use rusqlite::Connection;

/// Opens (creating if needed) the database file at `path`.
pub(crate) fn open(path: &Path) -> rusqlite::Result<Connection> {
    Connection::open(path)
}

/// Whether a database exists at `path`.
pub(crate) fn exists(path: &Path) -> bool {
    path.exists()
}
