//! Core domain engine for Kazix.

pub mod app_module;
pub mod blocks;
pub mod cascade;
pub mod changelog;
pub mod check;
pub mod config;
pub mod conventional;
pub mod file_commit;
pub mod media_size;
pub mod notes;
pub mod pkl;
pub mod publication;
pub mod refusals;
pub mod release;
pub mod template;
pub mod versions;

#[cfg(feature = "native")]
pub mod app_module_files;
#[cfg(feature = "native")]
pub mod branch_version;
#[cfg(feature = "native")]
pub mod config_loader;
#[cfg(feature = "native")]
pub mod note_add;
#[cfg(feature = "native")]
pub mod note_drop;
#[cfg(feature = "native")]
pub mod release_acceptance;
#[cfg(feature = "native")]
pub mod repository;

pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
