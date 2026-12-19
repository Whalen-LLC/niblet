pub const APP_NAME: &str = "niblet";

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_non_empty() {
        assert_eq!(APP_NAME, "niblet");
        assert!(!version().is_empty());
    }
}
