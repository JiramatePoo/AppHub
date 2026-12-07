//! One winget adapter shared by the Apps, Updates and Maintenance modules (ADR 0005).
//!
//! v1 uses the winget CLI for everything, search included: the WinGet COM API has no Rust bindings in the `windows`
//! crate (they would have to be generated from App Installer's winmd), and the CLI table parser below is tested on
//! real captured outputs. The interface is kept narrow so a COM backend can be added behind it later.
#![forbid(unsafe_code)]

pub mod args;
pub mod arp;
pub mod codes;
pub mod rows;
pub mod run;
pub mod table;
pub mod text;

pub use codes::{Outcome, classify};
pub use rows::{PinRow, PinType, SearchRow, UpgradeList, UpgradeRow};
