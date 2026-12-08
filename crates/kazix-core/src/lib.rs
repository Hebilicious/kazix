//! Core domain engine for Kazix.

pub mod config;

#[cfg(feature = "native")]
pub mod config_loader;

pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
