//! Harbor's GUI-independent backup engine, scheduler and local catalogue.
#![forbid(unsafe_code)]

mod audit;
pub mod config;
mod context;
mod control;
mod filter;
mod fsops;
mod history;
mod index;
mod integrations;
mod ledger;
mod model;
pub mod paths;
mod planner;
mod rate;
mod run;
mod scan;
mod scheduler;
mod storage;
mod store;
mod transfer;
mod updates;
pub use scheduler::{Scheduler, SchedulerStatus, WatchStatus};

pub use storage::{RestorePolicy, Version, VersionRecord};
pub use updates::{DEFAULT_UPDATE_URL, Release, check_cli_update, check_update};

pub const HARBOR_VERSION: &str = match option_env!("HARBOR_RELEASE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

pub use config::{Config, Job, Options, Preferences};
pub use control::Control;
pub use harbor_platform::{Volume, volume, volumes};
pub use history::HistoryFilter;
pub use ledger::{Busy, Request};
pub use model::*;
pub use paths::Roots;
pub use store::Home;
pub use uuid::Uuid;
