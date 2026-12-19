//! The key-encryption key (KEK) at rest in a browser.
//!
//! A browser has no keychain a page can use. The closest it has is a
//! `CryptoKey` marked non-extractable: script can use it, but can never
//! read its bytes, and it can be kept in IndexedDB as an object. So:
//!
//! * the **wrapping key** is an AES-256-GCM `CryptoKey`, generated
//!   non-extractable, stored in IndexedDB;
//! * the **KEK** is 32 random bytes, stored next to it encrypted by the
//!   wrapping key (12 byte random IV);
//! * at start both are read, the KEK is decrypted and handed to
//!   [`crate::protector::Sealed`].
//!
//! Both records are written in one transaction, with `add`: either both
//! exist or neither, and a second writer fails instead of replacing them.
//! A KEK that does not decrypt is an error, never a reason to make a new
//! one.
//!
//! The browser's calls here are promises on objects that JavaScript
//! handles in a few lines each; they are written as such below.

use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = r#"
const STORE = 'keys';

function open(name) {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(name, 1);
    request.onupgradeneeded = () => request.result.createObjectStore(STORE);
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

function transact(db, mode, run) {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(STORE, mode);
    const out = run(tx.objectStore(STORE));
    tx.oncomplete = () => resolve(out.map((request) => request.result));
    tx.onerror = () => reject(tx.error);
    tx.onabort = () => reject(tx.error || new Error('the transaction was aborted'));
  });
}

// The KEK as a Uint8Array; `undefined` when there is none and `create` is
// false. Throws when the stored one cannot be decrypted.
export async function kek_load(name, create) {
  const db = await open(name);
  try {
    const [wrapping, sealed] = await transact(db, 'readonly', (store) => [
      store.get('wrapping-key'),
      store.get('kek'),
    ]);
    if (wrapping && sealed) {
      const plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: sealed.iv }, wrapping, sealed.data);
      return new Uint8Array(plain);
    }
    if (wrapping || sealed) throw new Error('the stored key is incomplete');
    if (!create) return undefined;
    const key = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
    const kek = crypto.getRandomValues(new Uint8Array(32));
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const data = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, key, kek);
    await transact(db, 'readwrite', (store) => [
      store.add(key, 'wrapping-key'),
      store.add({ iv, data }, 'kek'),
    ]);
    return kek;
  } finally {
    db.close();
  }
}

export function kek_delete(name) {
  return new Promise((resolve, reject) => {
    const request = indexedDB.deleteDatabase(name);
    request.onsuccess = () => resolve();
    request.onerror = () => reject(request.error);
    // Another connection is open (it should not be: one worker runs the
    // device): the deletion goes ahead when it closes.
    request.onblocked = () => {};
  });
}
"#)]
extern "C" {
    /// The KEK of the database `name`; made if there is none and `create`.
    #[wasm_bindgen(catch)]
    pub(crate) async fn kek_load(name: &str, create: bool) -> Result<JsValue, JsValue>;

    /// Deletes the database `name` (a missing one is not an error).
    #[wasm_bindgen(catch)]
    pub(crate) async fn kek_delete(name: &str) -> Result<(), JsValue>;
}
