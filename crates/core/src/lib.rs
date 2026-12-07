//! App shell: modes and the strict argument allow-list, logging, install/uninstall, task XML, opening admin pages.
#![forbid(unsafe_code)]

pub mod admin;
pub mod install;
pub mod json;
pub mod layout;
pub mod log;
pub mod mode;
pub mod settings;
pub mod task_xml;
pub mod time;

/// AppHub version from Cargo.toml.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
