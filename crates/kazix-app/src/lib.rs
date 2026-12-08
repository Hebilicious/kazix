//! Cloudflare Worker GitHub App for Kazix.

pub fn app_core_version() -> &'static str {
    kazix_core::crate_version()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_portable_core() {
        assert!(!app_core_version().is_empty());
    }
}
