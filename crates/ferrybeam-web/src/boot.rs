//! Preparing a worker for a node.

use std::cell::Cell;

use wasm_bindgen::{closure::Closure, prelude::*, JsCast};
use wasm_bindgen_futures::JsFuture;
use web_sys::{FileSystemDirectoryHandle, FileSystemGetDirectoryOptions, WorkerGlobalScope};

/// Data directory of the node, in the file system [`boot`] mounts.
pub const DATA_DIR: &str = "/data";
/// Where the host puts files the user picked before it hands them to the
/// node (`Node::send_files_moving` moves them into the data directory).
pub const INBOX_DIR: &str = "/inbox";

thread_local! {
    static BOOTED: Cell<bool> = const { Cell::new(false) };
}

fn js_error(e: JsValue) -> JsError {
    let text = js_sys::Reflect::get(&e, &"message".into())
        .ok()
        .and_then(|m| m.as_string())
        .or_else(|| e.as_string())
        .unwrap_or_else(|| format!("{e:?}"));
    JsError::new(&text)
}

/// Prepares this worker to run the node of `profile` (a name made of
/// letters, digits, `-` and `_`; one profile is one device):
///
/// 1. takes the profile's **Web Lock** and keeps it for as long as the
///    worker lives, so the same device never runs twice (two tabs). Fails
///    with "already running" when another worker holds it;
/// 2. mounts the profile's folder of the origin private file system as the
///    core's file system (`/`, with [`DATA_DIR`] and [`INBOX_DIR`] in it);
/// 3. sets up SQLite's store next to it.
///
/// Call it once, before starting a node. Storage of a profile:
/// `ferrybeam/<profile>/files` and `ferrybeam/<profile>/sqlite` in the
/// origin private file system.
#[wasm_bindgen]
pub async fn boot(profile: String) -> Result<(), JsError> {
    if profile.is_empty()
        || !profile
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(JsError::new("invalid profile name"));
    }
    if BOOTED.with(Cell::get) {
        return Err(JsError::new("this worker is prepared already"));
    }
    let scope: WorkerGlobalScope = js_sys::global()
        .dyn_into()
        .map_err(|_| JsError::new("FerryBeam must run in a Web Worker"))?;
    let navigator = scope.navigator();

    hold_lock(&navigator, &format!("ferrybeam/{profile}")).await?;

    let create = FileSystemGetDirectoryOptions::new();
    create.set_create(true);
    let mut dir: FileSystemDirectoryHandle = JsFuture::from(navigator.storage().get_directory())
        .await
        .map_err(js_error)?
        .unchecked_into();
    for name in ["ferrybeam", profile.as_str(), "files"] {
        dir = JsFuture::from(dir.get_directory_handle_with_options(name, &create))
            .await
            .map_err(js_error)?
            .unchecked_into();
    }
    ferrybeam_core::web::mount(dir)
        .await
        .map_err(|e| JsError::new(&format!("cannot read the stored files: {e}")))?;
    // What an earlier run left in the inbox was never handed to the node.
    let _ = ferrybeam_core::web::remove(std::path::Path::new(INBOX_DIR));
    ferrybeam_core::web::install_database(&format!("ferrybeam/{profile}/sqlite"))
        .await
        .map_err(|e| JsError::new(&format!("cannot open the database store: {e}")))?;
    BOOTED.with(|b| b.set(true));
    Ok(())
}

/// Takes the Web Lock `name` without waiting and never gives it back: the
/// browser releases it when the worker ends.
async fn hold_lock(navigator: &JsValue, name: &str) -> Result<(), JsError> {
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
    let locks = js_sys::Reflect::get(navigator, &"locks".into()).map_err(js_error)?;
    let request: js_sys::Function = js_sys::Reflect::get(&locks, &"request".into())
        .map_err(js_error)?
        .dyn_into()
        .map_err(|_| JsError::new("this browser has no Web Locks"))?;
    let options = js_sys::Object::new();
    js_sys::Reflect::set(&options, &"ifAvailable".into(), &JsValue::TRUE).map_err(js_error)?;
    request
        .call3(&locks, &name.into(), &options, callback.as_ref())
        .map_err(js_error)?;
    // Called once; kept for the life of the worker with the lock.
    callback.forget();
    match granted_rx.await {
        Ok(true) => Ok(()),
        Ok(false) => Err(JsError::new(
            "already running: FerryBeam is open in another tab",
        )),
        Err(_) => Err(JsError::new("the browser did not answer the lock request")),
    }
}
