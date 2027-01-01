//! The dashboard inside ultron.exe, written in Rust and compiled to WebAssembly.
//! The page (index.html, style.css) loads it; it talks to ultron.exe through Tauri's `call` command.
mod api;
mod app;
mod bind;
mod crystal;
mod code;
mod demo;
mod face;
mod faceid;
mod hud;
mod coach;
mod home;
mod lattice;
mod learn;
mod lock;
mod phrases;
mod prompt;
mod render;
mod show;
mod tools;
mod skin;
mod slots;
mod talk;
mod util;
mod wake;

use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub fn main() {
    app::start();
}
