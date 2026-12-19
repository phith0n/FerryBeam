//! Marks on received files: a browser's private file system has none, and
//! what the host saves for the user is marked by the browser itself.

use std::path::Path;

/// Nothing to do.
pub(crate) fn mark(_path: &Path) {}
