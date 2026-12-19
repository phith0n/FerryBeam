//! Space the browser lets this origin use (`navigator.storage.estimate()`).
//!
//! The browser answers with a promise, the core asks without waiting: the
//! last answer is kept and renewed in the background.

use std::{cell::Cell, path::Path};

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// Space of a volume, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Space {
    /// Bytes this origin may still write.
    pub free: u64,
    /// What the browser grants this origin in all.
    pub total: u64,
}

/// An answer older than this is renewed when asked for.
const FRESH_MS: f64 = 5_000.0;

thread_local! {
    static KNOWN: Cell<Option<(Space, f64)>> = const { Cell::new(None) };
    static ASKING: Cell<bool> = const { Cell::new(false) };
}

/// The space left for this origin, as last reported by the browser. `None`
/// when the browser has not answered (yet, or it cannot tell).
pub(crate) fn space(_path: &Path) -> Option<Space> {
    let known = KNOWN.with(Cell::get);
    let stale = known.is_none_or(|(_, at)| js_sys::Date::now() - at > FRESH_MS);
    if stale && !ASKING.with(|a| a.replace(true)) {
        wasm_bindgen_futures::spawn_local(async {
            refresh().await;
            ASKING.with(|a| a.set(false));
        });
    }
    known.map(|(space, _)| space)
}

/// Asks the browser now (awaited once when the file system is mounted, so
/// the first download has an answer).
pub(crate) async fn refresh() {
    if let Ok(Some(space)) = estimate().await {
        KNOWN.with(|k| k.set(Some((space, js_sys::Date::now()))));
    }
}

async fn estimate() -> Result<Option<Space>, JsValue> {
    let get = |object: &JsValue, name: &str| js_sys::Reflect::get(object, &JsValue::from_str(name));
    let storage = get(&get(&js_sys::global(), "navigator")?, "storage")?;
    let function: js_sys::Function = get(&storage, "estimate")?.dyn_into()?;
    let promise: js_sys::Promise = function.call0(&storage)?.dyn_into()?;
    let answer = JsFuture::from(promise).await?;
    let (Some(quota), Some(usage)) = (
        get(&answer, "quota")?.as_f64(),
        get(&answer, "usage")?.as_f64(),
    ) else {
        return Ok(None);
    };
    Ok(Some(Space {
        free: (quota - usage).max(0.0) as u64,
        total: quota as u64,
    }))
}
