//! Core domain engine for Kazix.

pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_package_version() {
        assert_eq!(crate_version(), env!("CARGO_PKG_VERSION"));
    }
}
