//! Ultron's core, in Rust: everything except the window. Shared data with the Python version
//! (data\ultron.db, data\prefs.json, config\settings.yaml), so you can switch back and forth.
pub mod coder;
pub mod autostart;
pub mod blender;
pub mod blender_things;
pub mod brain;
pub mod calm;
pub mod briefing;
pub mod cloud;
pub mod coach;
pub mod devices;
pub mod docs;
pub mod gcal;
pub mod failsafe;
pub mod guard;
pub mod hands;
#[cfg(windows)]
mod hands_win;
pub mod platform;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "linux")]
mod hands_linux;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "macos")]
mod hands_mac;
#[cfg(target_os = "macos")]
mod camera_mac;
pub mod i18n;
pub mod learn;
pub mod library;
pub mod link;
pub mod listen;
pub mod motion;
pub mod net;
pub mod oauth;
pub mod pc;
pub mod camera;
pub mod faceid;
pub mod film;
pub mod picture;
pub mod weights;
pub mod prefs;
pub mod router;
pub mod sculptor;
pub mod settings;
pub mod setup;
pub mod boxes;
pub mod mcp;
pub mod show;
pub mod skin;
pub mod sound;
pub mod specs;
pub mod spotify;
pub mod storage;
pub mod studio;
pub mod sync;
pub mod telegram;
pub mod ultron;
pub mod voice;
pub mod weather;
pub mod web;

pub use ultron::Ultron;
