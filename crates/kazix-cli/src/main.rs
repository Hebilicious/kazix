//! Kazix CLI entry point.

fn main() {
    println!("kazix {}", kazix_core::crate_version());
}

#[cfg(test)]
mod tests {
    #[test]
    fn binary_links_core() {
        assert!(!kazix_core::crate_version().is_empty());
    }
}
