//! What the worker's script calls: the node behind JSON.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use ferrybeam_core::{
    Error, ErrorCode, EventStream, FileState, ItemContent, ItemId, Node, NodeConfig, Platform,
    RelayChoice, MAX_TIMELINE_PAGE,
};
use wasm_bindgen::{prelude::*, JsCast};
use zeroize::Zeroizing;

use crate::{
    boot::{self, DATA_DIR, INBOX_DIR},
    kek,
    protector::Sealed,
    wire::{self, Args, StartOptions},
};

thread_local! {
    static NODE: RefCell<Option<Arc<Node>>> = const { RefCell::new(None) };
    static EVENTS: RefCell<Option<Rc<tokio::sync::Mutex<EventStream>>>> = const { RefCell::new(None) };
}

/// An `Error` with the core's error code as `code`: what a failed call
/// rejects with.
pub(crate) fn failure(code: ErrorCode, message: &str) -> JsValue {
    let error = js_sys::Error::new(message);
    let _ = js_sys::Reflect::set(&error, &"code".into(), &code.as_str().into());
    error.into()
}

fn fail(e: Error) -> JsValue {
    failure(e.code(), &e.to_string())
}

fn json(value: &impl serde::Serialize) -> Result<String, JsValue> {
    serde_json::to_string(value).map_err(|e| failure(ErrorCode::Protocol, &e.to_string()))
}

const NOTHING: &str = "null";

fn node() -> Result<Arc<Node>, JsValue> {
    NODE.with(|n| n.borrow().clone())
        .ok_or_else(|| failure(ErrorCode::Shutdown, "the node is not running"))
}

/// The key-encryption key of this worker's profile. A new one is made only
/// for a device that has no identity yet: an identity whose key is gone
/// must fail to start, not be given a key that cannot open it.
async fn key_encryption_key() -> Result<Zeroizing<Vec<u8>>, JsValue> {
    let unavailable = |why: String| {
        failure(
            ErrorCode::KeyProtector,
            &format!("the key that protects this device's identity is not available: {why}"),
        )
    };
    let profile = boot::held_profile()
        .ok_or_else(|| failure(ErrorCode::InvalidState, "the worker is not prepared"))?;
    let new_device = !Node::is_initialized(Path::new(DATA_DIR));
    let key = kek::kek_load(&boot::storage_name(profile), new_device)
        .await
        .map_err(|e| {
            unavailable(
                js_sys::Reflect::get(&e, &"message".into())
                    .ok()
                    .and_then(|m| m.as_string())
                    .unwrap_or_else(|| format!("{e:?}")),
            )
        })?;
    match key.dyn_into::<js_sys::Uint8Array>() {
        Ok(bytes) => {
            let key = Zeroizing::new(bytes.to_vec());
            // The browser's copy is not needed any more.
            bytes.fill(0, 0, bytes.length());
            Ok(key)
        }
        Err(_) => Err(unavailable(
            "it is missing from the browser's storage".into(),
        )),
    }
}

/// Starts the node of this worker's profile (after `boot`). `options` is
/// `{"device_name": .., "official_services": bool, "relay"?: ..,
/// "server_url"?: ..}`; see [`StartOptions`]. Does nothing when the node
/// runs already.
#[wasm_bindgen]
pub async fn start(options: String) -> Result<(), JsValue> {
    if NODE.with(|n| n.borrow().is_some()) {
        return Ok(());
    }
    if !boot::booted() {
        return Err(failure(
            ErrorCode::InvalidState,
            "the worker is not prepared",
        ));
    }
    let options = StartOptions::parse(&options).map_err(fail)?;
    let kek = key_encryption_key().await?;
    let protector = Sealed::new(&kek).map_err(|e| failure(ErrorCode::KeyProtector, &e))?;
    drop(kek);

    let mut config = NodeConfig::new(DATA_DIR, options.device_name, Platform::Web);
    config.official_services = options.official_services;
    config.key_protector = Arc::new(protector);
    // A browser has neither; said here so nobody wonders.
    config.enable_mdns = false;
    config.enable_portmapper = false;
    let node = Node::start(config).await.map_err(fail)?;

    if !options.official_services {
        // A build that is not for users may name its relay and server. They
        // are settings of the node, so they are made to agree at each start.
        let mut settings = node.settings();
        let relay = options
            .relay
            .map(RelayChoice::Custom)
            .unwrap_or(RelayChoice::Official);
        if settings.relay != relay || settings.server_url != options.server_url {
            settings.relay = relay;
            settings.server_url = options.server_url;
            if let Err(e) = node.set_settings(settings).await {
                node.shutdown().await;
                return Err(fail(e));
            }
        }
    }

    EVENTS.with(|e| *e.borrow_mut() = Some(Rc::new(tokio::sync::Mutex::new(node.events()))));
    NODE.with(|n| *n.borrow_mut() = Some(Arc::new(node)));
    Ok(())
}

/// Stops the node (it can be started again).
#[wasm_bindgen]
pub async fn shutdown() {
    EVENTS.with(|e| e.borrow_mut().take());
    if let Some(node) = NODE.with(|n| n.borrow_mut().take()) {
        node.shutdown().await;
    }
}

/// Gives the device up: stops the node and marks everything the browser
/// keeps for it for removal. The worker must be ended after this; the next
/// worker's `boot` removes the data, and its `start` makes a new device.
#[wasm_bindgen]
pub async fn reset() -> Result<(), JsValue> {
    shutdown().await;
    ferrybeam_core::web::settle().await;
    boot::begin_reset().await
}

/// The next event of the running node as JSON; `undefined` when the node
/// stops (or none runs).
#[wasm_bindgen]
pub async fn next_event() -> Result<Option<String>, JsValue> {
    let Some(events) = EVENTS.with(|e| e.borrow().clone()) else {
        return Ok(None);
    };
    let event = events.lock().await.recv().await;
    // A node that was stopped meanwhile still has its last events queued.
    if !EVENTS.with(|e| {
        e.borrow()
            .as_ref()
            .is_some_and(|now| Rc::ptr_eq(now, &events))
    }) {
        return Ok(None);
    }
    event.as_ref().map(json).transpose()
}

/// One call on the node. `method` is the name of the `Node` method, `args`
/// a JSON array of its arguments (the JSON of the core's types). Returns
/// the result as JSON, `null` for none. One is this crate's own:
/// `forward_files(items, to)` sends files this device holds as new messages.
#[wasm_bindgen]
pub async fn call(method: String, args: String) -> Result<String, JsValue> {
    let node = node()?;
    let args = Args::parse(&args).map_err(fail)?;
    dispatch(&node, &method, &args).await.map_err(|e| match e {
        Failed::Core(e) => fail(e),
        Failed::Js(e) => e,
    })
}

enum Failed {
    Core(Error),
    Js(JsValue),
}

impl From<Error> for Failed {
    fn from(e: Error) -> Self {
        Failed::Core(e)
    }
}

impl From<JsValue> for Failed {
    fn from(e: JsValue) -> Self {
        Failed::Js(e)
    }
}

async fn dispatch(node: &Node, method: &str, args: &Args) -> Result<String, Failed> {
    Ok(match method {
        "device" => json(&node.device()?)?,
        "relay_connected" => json(&node.relay_connected())?,
        "circle" => json(&node.circle()?)?,
        "check_presence" => {
            node.check_presence();
            NOTHING.into()
        }
        "plan" => json(&node.plan())?,
        "redeem_code" => json(&node.redeem_code(args.string(0)?).await?)?,
        "create_pairing_ticket" => json(&node.create_pairing_ticket(args.ticket_kind(0)?).await?)?,
        "void_pairing_tickets" => {
            node.void_pairing_tickets();
            NOTHING.into()
        }
        "pair" => {
            node.pair(args.string(0)?).await?;
            NOTHING.into()
        }
        "pending_pairing_requests" => json(&node.pending_pairing_requests())?,
        "respond_pairing" => {
            node.respond_pairing(args.u64(0)?, args.bool(1)?)?;
            NOTHING.into()
        }
        "remove_member" => {
            node.remove_member(args.device(0)?).await?;
            NOTHING.into()
        }
        "rename" => {
            node.rename(args.string(0)?)?;
            NOTHING.into()
        }
        "leave_circle" => {
            node.leave_circle().await?;
            NOTHING.into()
        }
        "send_text" => json(&node.send_text(args.string(0)?, args.send_to(1)?)?)?,
        "forward_files" => {
            let paths = args
                .items(0)?
                .into_iter()
                .map(|item| kept_path(node, item))
                .collect::<Result<Vec<_>, _>>()?;
            json(&node.send_files(paths, args.send_to(1)?).await?)?
        }
        "timeline" => {
            let limit = args.opt_u64(2)?.unwrap_or(MAX_TIMELINE_PAGE as u64) as usize;
            json(&node.timeline(args.scope(0)?, args.opt_item(1)?, limit)?)?
        }
        "item" => json(&node.item(args.item(0)?)?)?,
        "conversations" => json(&node.conversations()?)?,
        "set_pinned" => {
            node.set_pinned(args.scope(0)?, args.bool(1)?)?;
            NOTHING.into()
        }
        "uploads" => json(&node.uploads())?,
        "download" => {
            node.download(args.item(0)?)?;
            NOTHING.into()
        }
        "cancel" => {
            node.cancel(args.item(0)?)?;
            NOTHING.into()
        }
        "confirm_relay" => {
            node.confirm_relay(args.item(0)?, args.bool(1)?)?;
            NOTHING.into()
        }
        "delete" => {
            node.delete(args.item(0)?)?;
            NOTHING.into()
        }
        "delete_everywhere" => {
            node.delete_everywhere(args.item(0)?)?;
            NOTHING.into()
        }
        "mark_exported" => {
            node.mark_exported(args.items(0)?)?;
            NOTHING.into()
        }
        "delete_stored" => json(&node.delete_stored(args.items(0)?)?)?,
        "cleanup" => json(&node.cleanup(args.cleanup_rule(0)?, args.bool(1)?)?)?,
        "storage_usage" => json(&node.storage_usage()?)?,
        "settings" => json(&node.settings())?,
        "set_settings" => {
            node.set_settings(args.settings(0)?).await?;
            NOTHING.into()
        }
        _ => {
            return Err(Failed::Core(Error::InvalidArgument(format!(
                "no such call: {method}"
            ))))
        }
    })
}

/// Sends files the user picked (`files`: an array of `File`) to `to` (the
/// JSON of `SendTo`): copies each into the device's own storage, then hands
/// them to the node, which moves them into its data directory
/// (`Node::send_files_moving`). Returns the item ids as JSON.
#[wasm_bindgen]
pub async fn send_files(files: js_sys::Array, to: String) -> Result<String, JsValue> {
    let node = node()?;
    let malformed = || failure(ErrorCode::InvalidArgument, "malformed call: recipients");
    let to = wire::send_to(&serde_json::from_str(&to).map_err(|_| malformed())?).map_err(fail)?;
    if files.length() == 0 {
        return Err(failure(ErrorCode::InvalidArgument, "no files given"));
    }
    let folder = PathBuf::from(INBOX_DIR).join(format!("{:016x}", rand::random::<u64>()));
    let sent = async {
        let mut paths = Vec::new();
        for (index, file) in files.iter().enumerate() {
            let file: web_sys::File = file
                .dyn_into()
                .map_err(|_| failure(ErrorCode::InvalidArgument, "not a file"))?;
            // Each in a folder of its own: two files may have one name.
            let name = ferrybeam_core::sanitize::sanitize_file_name(&file.name());
            let path = folder.join(index.to_string()).join(name);
            ferrybeam_core::web::import_blob(&path, &file)
                .await
                .map_err(|e| fail(e.into()))?;
            paths.push(path);
        }
        node.send_files_moving(paths, to).await.map_err(fail)
    }
    .await;
    // The files have moved into the node's data directory (or the send
    // failed): what was made for them goes either way.
    let _ = ferrybeam_core::web::remove(&folder);
    let ids: Vec<String> = sent?.iter().map(ToString::to_string).collect();
    json(&ids)
}

fn none_here() -> Error {
    Error::InvalidState("this device does not hold the file".into())
}

/// Where this device keeps the file of `item` (`done`, or `local` for one
/// it sent). `InvalidState` when it does not hold it.
fn kept_path(node: &Node, item: ItemId) -> Result<PathBuf, Error> {
    let entry = node
        .item(item)?
        .ok_or_else(|| Error::NotFound("no such item".into()))?;
    match entry.content {
        ItemContent::File(file) if matches!(file.state, FileState::Done | FileState::Local) => {
            file.local_path.ok_or_else(none_here)
        }
        _ => Err(none_here()),
    }
}

/// The bytes of a file this device holds (`done`, or `local` for one it
/// sent), as the browser's `File` under the name the core stored it with.
/// Rejects with `invalid_state` when there are none here.
#[wasm_bindgen]
pub async fn open_file(item: String) -> Result<web_sys::File, JsValue> {
    let node = node()?;
    let path = kept_path(&node, item.parse().map_err(fail)?).map_err(fail)?;
    ferrybeam_core::web::export_file(&path)
        .await
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => fail(none_here()),
            _ => fail(e.into()),
        })
}

/// Sends the core's log (level `info` and above) to the worker's console.
#[cfg(feature = "dev-tools")]
#[wasm_bindgen]
pub fn log_to_console() {
    struct Console;
    impl std::io::Write for Console {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let line = String::from_utf8_lossy(buf);
            web_sys::console::log_1(&line.trim_end().into());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .without_time()
        .with_ansi(false)
        .with_writer(|| Console)
        .try_init();
}

/// The core's check of the browser file system (after `boot`): one line
/// per step, starting with `ok` or `FAILED`.
#[cfg(feature = "dev-tools")]
#[wasm_bindgen]
pub async fn fs_self_test() -> String {
    ferrybeam_core::web::self_test().await.join("\n")
}

/// Panics are reported in the console (they end the module).
#[wasm_bindgen(start)]
fn on_load() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&format!("FerryBeam core panic: {info}").into());
    }));
}
