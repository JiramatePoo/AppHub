//! Maintenance steps (docs/PLAN.md C5.2), one file per step, each an `apphub_engine::Step`. Ported from the
//! reviewed `maintenance.ps1` (2026-11-15) with the same decisions; differences are noted in each file.
#![forbid(unsafe_code)]

mod cleanup;
mod crashes;
mod defender;
mod dism;
mod do_cache;
mod drive_health;
pub mod page;
mod restore_point;
pub mod run_state;
pub mod runner;
pub mod settings;
mod store;
mod util;
mod volume;
mod windows_update;
mod winget_apps;

pub use util::{Config, format_size};

use apphub_engine::Step;
use std::sync::Arc;

/// Every maintenance step in display order (the engine orders the run by locks and `after` rules).
pub fn all_steps(cfg: &Config) -> Vec<Arc<dyn Step>> {
    vec![
        Arc::new(restore_point::RestorePoint {
            keep: cfg.max_restore_points,
        }),
        Arc::new(drive_health::DriveHealth { cfg: cfg.clone() }),
        Arc::new(crashes::Crashes { cfg: cfg.clone() }),
        Arc::new(volume::Volume {
            target: cfg.target_volume,
        }),
        Arc::new(windows_update::WindowsUpdate),
        Arc::new(store::Store),
        Arc::new(winget_apps::WingetApps {
            excluded: cfg.excluded_apps.clone(),
        }),
        Arc::new(defender::Defender),
        Arc::new(cleanup::Cleanup {
            temp_age_days: cfg.temp_age_days,
        }),
        Arc::new(do_cache::DoCache),
        Arc::new(dism::Dism),
    ]
}

/// Titles by id (history and What changed show titles).
pub fn title_of(id: &str) -> String {
    all_steps(&Config::default())
        .iter()
        .find(|s| s.id() == id)
        .map(|s| s.title())
        .unwrap_or_else(|| id.to_string())
}

pub use store::parse_store_output;
