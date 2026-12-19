//! Preparing a worker for a node, and giving a device up.
//!
//! Everything a device keeps in a browser belongs to its **profile**:
//!
//! ```text
//! origin private file system
//!   ferrybeam/<profile>/files/     the core's file system (`/`): /data, /inbox
//!   ferrybeam/<profile>/sqlite/    SQLite's store
//!   ferrybeam/<profile>.reset      present while a reset is under way
//! IndexedDB
//!   ferrybeam/<profile>            the key that protects the identity key
//! Web Locks
//!   ferrybeam/<profile>            held by the worker that runs the device
//! ```

use std::cell::Cell;

use ferrybeam_core::ErrorCode;
use wasm_bindgen::{closure::Closure, prelude::*, JsCast};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    FileSystemDirectoryHandle, FileSystemGetDirectoryOptions, FileSystemGetFileOptions,
    FileSystemRemoveOptions, WorkerGlobalScope,
};

use crate::{api::failure, kek};

/// Data directory of the node, in the file system [`boot`] mounts.
pub const DATA_DIR: &str = "/data";
/// Where files the user picked are put before they are handed to the node
/// (which moves them into the data directory).
pub const INBOX_DIR: &str = "/inbox";

thread_local! {
    /// The profile this worker holds the lock of.
    static HELD: Cell<Option<&'static str>> = const { Cell::new(None) };
    static BOOTED: Cell<bool> = const { Cell::new(false) };
}

/// The profile this worker has locked, if any.
pub(crate) fn held_profile() -> Option<&'static str> {
    HELD.with(Cell::get)
}

/// Whether [`boot`] has completed in this worker.
pub(crate) fn booted() -> bool {
    BOOTED.with(Cell::get)
}

/// Name of the profile's lock, IndexedDB database and folder.
pub(crate) fn storage_name(profile: &str) -> String {
    format!("ferrybeam/{profile}")
}

fn message(e: &JsValue) -> String {
    js_sys::Reflect::get(e, &"message".into())
        .ok()
        .and_then(|m| m.as_string())
        .or_else(|| e.as_string())
        .unwrap_or_else(|| format!("{e:?}"))
}

fn storage_failure(what: &str) -> impl Fn(JsValue) -> JsValue + '_ {
    move |e| failure(ErrorCode::Storage, &format!("{what}: {}", message(&e)))
}

async fn subdirectory(
    parent: &FileSystemDirectoryHandle,
    name: &str,
) -> Result<FileSystemDirectoryHandle, JsValue> {
    let create = FileSystemGetDirectoryOptions::new();
    create.set_create(true);
    Ok(
        JsFuture::from(parent.get_directory_handle_with_options(name, &create))
            .await?
            .unchecked_into(),
    )
}

/// `ferrybeam/` in the origin private file system.
async fn home(scope: &WorkerGlobalScope) -> Result<FileSystemDirectoryHandle, JsValue> {
    let root: FileSystemDirectoryHandle =
        JsFuture::from(scope.navigator().storage().get_directory())
            .await?
            .unchecked_into();
    subdirectory(&root, "ferrybeam").await
}

fn reset_marker(profile: &str) -> String {
    format!("{profile}.reset")
}

/// Prepares this worker to run the device of `profile` (letters, digits,
/// `-` and `_`):
///
/// 1. takes the profile's **Web Lock** and keeps it for as long as the
///    worker lives, so the same device never runs twice (two tabs). Fails
///    with `data_dir_locked` when another worker holds it;
/// 2. finishes a reset that was begun (see [`begin_reset`]);
/// 3. mounts the profile's folder as the core's file system and sets up
///    SQLite's store.
///
/// Called once per worker, before `start`.
#[wasm_bindgen]
pub async fn boot(profile: String) -> Result<(), JsValue> {
    if profile.is_empty()
        || !profile
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(failure(ErrorCode::InvalidArgument, "invalid profile name"));
    }
    if held_profile().is_some() {
        return Err(failure(
            ErrorCode::InvalidState,
            "this worker is prepared already",
        ));
    }
    let scope: WorkerGlobalScope = js_sys::global().dyn_into().map_err(|_| {
        failure(
            ErrorCode::Unsupported,
            "FerryBeam must run in a dedicated Web Worker",
        )
    })?;

    hold_lock(&scope.navigator(), &storage_name(&profile)).await?;
    let profile: &'static str = profile.leak();
    HELD.with(|h| h.set(Some(profile)));

    let home = home(&scope)
        .await
        .map_err(storage_failure("cannot open the browser's storage"))?;
    if exists(&home, &reset_marker(profile)).await {
        finish_reset(&home, profile)
            .await
            .map_err(storage_failure("cannot remove the device's data"))?;
    }

    let folder = subdirectory(&home, profile)
        .await
        .map_err(storage_failure("cannot open the device's storage"))?;
    let files = subdirectory(&folder, "files")
        .await
        .map_err(storage_failure("cannot open the device's storage"))?;
    ferrybeam_core::web::mount(files).await.map_err(|e| {
        failure(
            ErrorCode::Storage,
            &format!("cannot read the stored files: {e}"),
        )
    })?;
    // What an earlier run left in the inbox was never handed to the node.
    let _ = ferrybeam_core::web::remove(std::path::Path::new(INBOX_DIR));
    ferrybeam_core::web::install_database(&format!("ferrybeam/{profile}/sqlite"))
        .await
        .map_err(|e| {
            failure(
                ErrorCode::Storage,
                &format!("cannot open the database store: {e}"),
            )
        })?;
    BOOTED.with(|b| b.set(true));
    Ok(())
}

async fn exists(dir: &FileSystemDirectoryHandle, file: &str) -> bool {
    JsFuture::from(dir.get_file_handle(file)).await.is_ok()
}

/// Marks the profile this worker holds for removal. Nothing is removed
/// here: this worker has the files open. The page ends the worker; the
/// next worker's [`boot`] sees the mark and removes everything before it
/// opens anything, under the lock. A reset that is interrupted at any
/// point is therefore finished by the next start, and a device is never
/// started from half of its data.
pub(crate) async fn begin_reset() -> Result<(), JsValue> {
    let Some(profile) = held_profile() else {
        return Err(failure(
            ErrorCode::DataDirLocked,
            "this tab does not run the device",
        ));
    };
    let scope: WorkerGlobalScope = js_sys::global().unchecked_into();
    let mark = async {
        let home = home(&scope).await?;
        let create = FileSystemGetFileOptions::new();
        create.set_create(true);
        JsFuture::from(home.get_file_handle_with_options(&reset_marker(profile), &create)).await
    };
    mark.await
        .map(|_| ())
        .map_err(storage_failure("cannot mark the device's data for removal"))
}

/// Removes everything of `profile`: the key first (without it nothing else
/// can be read as this device), then the files and the database, the mark
/// last.
async fn finish_reset(home: &FileSystemDirectoryHandle, profile: &str) -> Result<(), JsValue> {
    kek::kek_delete(&storage_name(profile)).await?;
    let recursive = FileSystemRemoveOptions::new();
    recursive.set_recursive(true);
    // The worker that ran the device has just ended; the browser may need a
    // moment to let go of the files it had open.
    let mut tries = 0;
    while let Err(e) = remove(home, profile, &recursive).await {
        tries += 1;
        if tries == 20 {
            return Err(e);
        }
        pause(150).await;
    }
    remove(
        home,
        &reset_marker(profile),
        &FileSystemRemoveOptions::new(),
    )
    .await
}

async fn pause(ms: i32) {
    let wait = js_sys::Promise::new(&mut |resolve, _| {
        let set_timeout: Option<js_sys::Function> =
            js_sys::Reflect::get(&js_sys::global(), &"setTimeout".into())
                .ok()
                .and_then(|f| f.dyn_into().ok());
        match set_timeout {
            Some(f) => {
                let _ = f.call2(&JsValue::UNDEFINED, &resolve, &ms.into());
            }
            None => {
                let _ = resolve.call0(&JsValue::UNDEFINED);
            }
        }
    });
    let _ = JsFuture::from(wait).await;
}

async fn remove(
    dir: &FileSystemDirectoryHandle,
    name: &str,
    options: &FileSystemRemoveOptions,
) -> Result<(), JsValue> {
    match JsFuture::from(dir.remove_entry_with_options(name, options)).await {
        Ok(_) => Ok(()),
        Err(e) => {
            let missing = js_sys::Reflect::get(&e, &"name".into())
                .ok()
                .and_then(|n| n.as_string())
                .is_some_and(|n| n == "NotFoundError");
            if missing {
                Ok(())
            } else {
                Err(e)
            }
        }
    }
}

/// Takes the Web Lock `name` without waiting and never gives it back: the
/// browser releases it when the worker ends.
async fn hold_lock(navigator: &JsValue, name: &str) -> Result<(), JsValue> {
    let (granted_tx, granted_rx) = tokio::sync::oneshot::channel::<bool>();
    let mut granted_tx = Some(granted_tx);
    let callback = Closure::<dyn FnMut(JsValue) -> JsValue>::new(move |lock: JsValue| {
        let granted = !lock.is_null() && !lock.is_undefined();
        if let Some(tx) = granted_tx.take() {
            let _ = tx.send(granted);
        }
        if granted {
            // The lock is held until this promise settles: never.
            js_sys::Promise::new(&mut |_, _| {}).into()
        } else {
            JsValue::UNDEFINED
        }
    });
    // `navigator.locks.request(name, { ifAvailable: true }, callback)`.
    let unsupported = |_| failure(ErrorCode::Unsupported, "this browser has no Web Locks");
    let locks = js_sys::Reflect::get(navigator, &"locks".into()).map_err(unsupported)?;
    let request: js_sys::Function = js_sys::Reflect::get(&locks, &"request".into())
        .map_err(unsupported)?
        .dyn_into()
        .map_err(unsupported)?;
    let options = js_sys::Object::new();
    js_sys::Reflect::set(&options, &"ifAvailable".into(), &JsValue::TRUE).map_err(unsupported)?;
    request
        .call3(&locks, &name.into(), &options, callback.as_ref())
        .map_err(unsupported)?;
    // Called once; kept for the life of the worker with the lock.
    callback.forget();
    match granted_rx.await {
        Ok(true) => Ok(()),
        Ok(false) => Err(failure(
            ErrorCode::DataDirLocked,
            "FerryBeam is open in another tab",
        )),
        Err(_) => Err(failure(
            ErrorCode::Unsupported,
            "the browser did not answer the lock request",
        )),
    }
}
