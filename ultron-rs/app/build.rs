//! Before ultron.exe is compiled: build the dashboard (the `ultron-ui` crate) for WebAssembly and write it,
//! with its small loader, to app/ui/pkg/, which Tauri then puts inside ultron.exe with the page.
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    build_dashboard();
    if std::env::var_os("CARGO_FEATURE_CARD").is_some() && std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        // Vulkan comes with the graphics card's driver: a PC without it must still start Ultron
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:vulkan-1.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    tauri_build::build()
}

fn build_dashboard() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let workspace = manifest.parent().expect("app is in the workspace").to_path_buf();
    let ui = workspace.join("ui");
    let out = workspace.join("../app/ui/pkg");
    println!("cargo:rerun-if-changed={}", ui.join("src").display());
    println!("cargo:rerun-if-changed={}", ui.join("Cargo.toml").display());
    println!("cargo:rerun-if-changed={}", workspace.join("../app/ui/style.css").display()); // read by ui/src/skin.rs
    println!("cargo:rerun-if-changed={}", out.join("ultron_ui_bg.wasm").display());

    // its own target folder: the outer cargo holds a lock on the workspace's
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| workspace.join("target")).join("ui-wasm");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.current_dir(&workspace)
        .args(["build", "-p", "ultron-ui", "--lib", "--release", "--target", "wasm32-unknown-unknown", "--target-dir"])
        .arg(&target_dir);
    // the outer build's settings are for the PC, not for WebAssembly
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy().to_string();
        if k == "CARGO_ENCODED_RUSTFLAGS" || k == "RUSTFLAGS" || k == "CARGO_MAKEFLAGS" || k.starts_with("CARGO_TARGET_") || k.starts_with("CARGO_BUILD_")
            || k.starts_with("CARGO_PROFILE_") || k == "RUSTC_WORKSPACE_WRAPPER" {
            cmd.env_remove(&k);
        }
    }
    let status = cmd.status().expect("running cargo for the dashboard");
    if !status.success() {
        panic!("The dashboard (ultron-ui) didn't build for WebAssembly. If the error says the target is missing, run: rustup target add wasm32-unknown-unknown");
    }
    let wasm = target_dir.join("wasm32-unknown-unknown/release/ultron_ui.wasm");
    bindgen(&wasm, &out);
}

/// wasm-bindgen: the .wasm plus the JavaScript glue the browser needs to load it (generated, not written by hand).
fn bindgen(wasm: &Path, out: &Path) {
    std::fs::create_dir_all(out).expect("making app/ui/pkg");
    wasm_bindgen_cli_support::Bindgen::new()
        .input_path(wasm)
        .web(true)
        .expect("web output")
        .typescript(false)
        .omit_default_module_path(false)
        .generate(out)
        .expect("wasm-bindgen on the dashboard");
}
