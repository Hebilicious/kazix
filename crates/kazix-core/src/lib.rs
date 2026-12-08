//! Core domain engine for Kazix.

pub mod cascade;
pub mod check;
pub mod config;
pub mod file_commit;
pub mod notes;
pub mod refusals;
pub mod versions;

#[cfg(feature = "native")]
pub mod branch_version;
#[cfg(feature = "native")]
pub mod config_loader;
#[cfg(feature = "native")]
pub mod note_add;
#[cfg(feature = "native")]
pub mod note_drop;
#[cfg(feature = "native")]
pub mod repository;

pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
