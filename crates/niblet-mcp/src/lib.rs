pub fn server_name() -> String {
    format!("{}-mcp", niblet_core::APP_NAME)
}

pub fn server_version() -> &'static str {
    niblet_core::version()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_identity_matches_core() {
        assert_eq!(server_name(), "niblet-mcp");
        assert_eq!(server_version(), niblet_core::version());
    }
}
