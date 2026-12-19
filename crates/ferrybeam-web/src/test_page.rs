//! What the test page (`www/`) drives: one node behind a handful of calls
//! that take and return strings (JSON where there is structure). Enough to
//! pair, exchange texts and files with another device, and to check the
//! file system. Feature `test-page`; the page's real interface is not this.

use std::{path::PathBuf, sync::Arc};

use ferrybeam_core::{
    Event, ItemId, Node, NodeConfig, Platform, Scope, SendTo, TicketKind, MAX_TIMELINE_PAGE,
};
use wasm_bindgen::prelude::*;

use crate::{DATA_DIR, INBOX_DIR};

fn err(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

fn json(value: &impl serde::Serialize) -> Result<String, JsError> {
    serde_json::to_string(value).map_err(err)
}

/// Sends the core's log (level `info` and above) to the console of the
/// worker, and panics too.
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
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&format!("panic: {info}").into());
    }));
}

/// The file system self-test of the core: one line per step.
#[wasm_bindgen]
pub async fn fs_self_test() -> String {
    ferrybeam_core::web::self_test().await.join("\n")
}

/// A running node.
#[wasm_bindgen]
pub struct TestNode {
    node: Arc<Node>,
    events: tokio::sync::Mutex<ferrybeam_core::EventStream>,
}

/// Starts the node of this worker's profile (after `boot`). `name` is used
/// when the device is new. It never uses the official services: an unset
/// relay means iroh's public relays.
#[wasm_bindgen]
pub async fn start_node(name: String) -> Result<TestNode, JsError> {
    let mut config = NodeConfig::new(DATA_DIR, name, Platform::Web);
    config.official_services = false;
    let node = Node::start(config).await.map_err(err)?;
    let events = tokio::sync::Mutex::new(node.events());
    Ok(TestNode {
        node: Arc::new(node),
        events,
    })
}

#[wasm_bindgen]
impl TestNode {
    /// This device, as JSON.
    pub fn device(&self) -> Result<String, JsError> {
        json(&self.node.device().map_err(err)?)
    }

    /// The circle, as JSON.
    pub fn circle(&self) -> Result<String, JsError> {
        json(&self.node.circle().map_err(err)?)
    }

    /// Whether the relay is connected.
    pub fn relay_connected(&self) -> bool {
        self.node.relay_connected()
    }

    /// A pairing code to type on another device.
    pub async fn create_ticket(&self) -> Result<String, JsError> {
        self.node
            .create_pairing_ticket(TicketKind::Text)
            .await
            .map_err(err)
    }

    /// Joins the device that showed `ticket`.
    pub async fn pair(&self, ticket: String) -> Result<(), JsError> {
        self.node.pair(&ticket).await.map_err(err)
    }

    /// Join requests waiting for an answer, as JSON.
    pub fn pairing_requests(&self) -> Result<String, JsError> {
        json(&self.node.pending_pairing_requests())
    }

    /// Answers a join request.
    pub async fn respond_pairing(&self, request_id: f64, accept: bool) -> Result<(), JsError> {
        self.node
            .respond_pairing_wait(request_id as u64, accept)
            .await
            .map_err(err)
    }

    /// Sends a text to every other device; returns the item id.
    pub fn send_text(&self, text: String) -> Result<String, JsError> {
        let id = self.node.send_text(&text, SendTo::All).map_err(err)?;
        Ok(id.to_string())
    }

    /// Sends a file the user picked to every other device: writes it into
    /// the inbox, then hands it to the node. Returns the item ids as JSON.
    pub async fn send_blob(&self, name: String, blob: web_sys::Blob) -> Result<String, JsError> {
        if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
            return Err(JsError::new("not a file name"));
        }
        let folder =
            PathBuf::from(INBOX_DIR).join(format!("{:016x}", js_sys::Math::random().to_bits()));
        let path = folder.join(name);
        let sent = async {
            ferrybeam_core::web::import_blob(&path, &blob).await?;
            self.node
                .send_files_moving(vec![path.clone()], SendTo::All)
                .await
        }
        .await;
        // The file has moved into the node's data directory (or the send
        // failed): the folder made for it goes either way.
        let _ = ferrybeam_core::web::remove(&folder);
        let ids = sent.map_err(err)?;
        json(&ids.iter().map(ItemId::to_string).collect::<Vec<_>>())
    }

    /// The newest messages (all conversations), as JSON.
    pub fn timeline(&self) -> Result<String, JsError> {
        json(
            &self
                .node
                .timeline(Scope::Everything, None, MAX_TIMELINE_PAGE)
                .map_err(err)?,
        )
    }

    /// Starts (or retries) the download of a file item.
    pub fn download(&self, item: String) -> Result<(), JsError> {
        let item: ItemId = item.parse().map_err(err)?;
        self.node.download(item).map_err(err)
    }

    /// Uses the server at `url` (`scheme://host[:port]`) for registration,
    /// the mailbox and wake-ups.
    pub async fn set_server(&self, url: String) -> Result<(), JsError> {
        let mut settings = self.node.settings();
        settings.server_url = Some(url);
        self.node.set_settings(settings).await.map_err(err)
    }

    /// State of the server client, as JSON.
    pub fn server_status(&self) -> Result<String, JsError> {
        json(&self.node.server_status())
    }

    /// Storage used, as JSON.
    pub fn storage(&self) -> Result<String, JsError> {
        json(&self.node.storage_usage().map_err(err)?)
    }

    /// A file the node keeps (the `local_path` of a file item), as the
    /// browser's `File`.
    pub async fn file(&self, path: String) -> Result<web_sys::File, JsError> {
        ferrybeam_core::web::export_file(std::path::Path::new(&path))
            .await
            .map_err(err)
    }

    /// The next event as JSON; `undefined` once the node is gone.
    pub async fn next_event(&self) -> Result<Option<String>, JsError> {
        let event: Option<Event> = self.events.lock().await.recv().await;
        event.as_ref().map(json).transpose()
    }

    /// Stops the node.
    pub async fn shutdown(&self) {
        self.node.shutdown().await;
    }
}
