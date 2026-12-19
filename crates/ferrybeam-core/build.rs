//! Defines the cfg `wasm_browser` (a wasm target without an operating
//! system: the core running in a browser), under the name iroh and
//! n0-future use for it. It selects the platform layer in `src/sys`.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(wasm_browser)");
    let family = std::env::var("CARGO_CFG_TARGET_FAMILY").unwrap_or_default();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if family.split(',').any(|f| f == "wasm") && os == "unknown" {
        println!("cargo::rustc-cfg=wasm_browser");
    }
    println!("cargo::rerun-if-changed=build.rs");
}
