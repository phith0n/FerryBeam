//! What the host (the worker that runs the node) does with the platform
//! layer itself: mounting the file system before a node starts, and moving
//! file bytes between the page and the files the core keeps. Public as
//! `ferrybeam_core::web`.

use std::{io, path::Path};

use tokio::io::AsyncWriteExt;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

#[cfg(feature = "web-self-test")]
pub use super::selftest::self_test;
use super::{db, disk, fs};

/// Makes `root`, a directory of the origin private file system, the file
/// system of the core in this worker (as `/`). Await it once, before
/// [`crate::Node::start`]; the node's data directory and the files handed
/// to it are paths below `/`. Nothing else may write below `root` while
/// the worker lives.
pub async fn mount(root: web_sys::FileSystemDirectoryHandle) -> io::Result<()> {
    fs::mount(root).await?;
    disk::refresh().await;
    Ok(())
}

/// Sets up the store of the node's database in `directory`, a path from
/// the root of the origin private file system that nothing else uses (not
/// below the directory given to [`mount`]). Await it once, before
/// [`crate::Node::start`].
pub async fn install_database(directory: &str) -> io::Result<()> {
    db::install(directory).await.map_err(io::Error::other)
}

/// Waits until every change the core made to its files is applied to the
/// origin private file system.
pub async fn settle() {
    fs::settle().await
}

/// Writes `blob` (a file the user picked) to a new file at `path`,
/// creating the folders above it. Fails with `AlreadyExists` when the name
/// is taken. Returns the number of bytes written. Meant for the files
/// given to [`crate::Node::send_files_moving`]: put them outside the
/// node's data directory.
pub async fn import_blob(path: &Path, blob: &web_sys::Blob) -> io::Result<u64> {
    const CHUNK: f64 = 1024.0 * 1024.0;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await?;
    let js = |e: wasm_bindgen::JsValue| io::Error::other(format!("{e:?}"));
    let size = blob.size();
    let mut at = 0.0;
    while at < size {
        let end = (at + CHUNK).min(size);
        let part = blob.slice_with_f64_and_f64(at, end).map_err(js)?;
        let bytes = JsFuture::from(part.array_buffer()).await.map_err(js)?;
        let bytes = js_sys::Uint8Array::new(&bytes).to_vec();
        file.write_all(&bytes).await?;
        at = end;
    }
    file.sync_all().await?;
    Ok(size as u64)
}

/// The file at `path` as the browser has it (a `File`, which is a `Blob`):
/// what the host gives the user to save, or shows. Waits for the core's
/// pending changes first. The core must not have the file open for
/// writing.
pub async fn export_file(path: &Path) -> io::Result<web_sys::File> {
    let handle = fs::real_file(path).await?;
    let file = JsFuture::from(handle.get_file())
        .await
        .map_err(|e| io::Error::other(format!("{e:?}")))?;
    Ok(file.unchecked_into())
}

/// Removes a file or a folder with everything in it (the host's own
/// temporary files; never the node's data directory while a node runs).
pub fn remove(path: &Path) -> io::Result<()> {
    if fs::is_dir(path) {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}
