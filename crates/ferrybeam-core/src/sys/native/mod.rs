//! The platform layer on desktop and phone systems: Tokio for time and
//! tasks, `std::fs` and `tokio::fs` for files.

pub(crate) mod db;
pub(crate) mod disk;
pub(crate) mod fs;
pub(crate) mod logfile;
pub(crate) mod quarantine;
pub(crate) mod task;
pub(crate) mod time;
