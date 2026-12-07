//! App shell: modes and the strict argument allow-list, logging, install/uninstall, task XML, opening admin pages.
#![forbid(unsafe_code)]

pub mod action;
pub mod admin;
pub mod install;
pub mod json;
pub mod layout;
pub mod log;
pub mod mode;
pub mod names;
pub mod settings;
pub mod task_xml;
pub mod time;

/// AppHub version: the release workflow sets `APPHUB_VERSION` from the tag; local builds use Cargo.toml.
pub const VERSION: &str = match option_env!("APPHUB_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
