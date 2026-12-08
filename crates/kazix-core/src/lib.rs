//! Core domain engine for Kazix.

pub mod cascade;
pub mod config;
pub mod file_commit;
pub mod versions;

#[cfg(feature = "native")]
pub mod config_loader;

pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
