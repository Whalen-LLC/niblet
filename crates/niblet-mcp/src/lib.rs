mod server;
mod tools;

use std::path::PathBuf;

pub use niblet_core::{MAX_SQL_RESPONSE_BYTES, MAX_SQL_ROWS, MAX_SQL_TIMEOUT_MS};
pub use server::{McpServer, SUPPORTED_PROTOCOL_VERSIONS};
pub use tools::tool_definitions;

pub const DEFAULT_DATA_DIR: &str = "./data";

pub fn server_name() -> String {
    format!("{}-mcp", niblet_core::APP_NAME)
}

pub fn server_version() -> &'static str {
    niblet_core::version()
}

pub fn resolve_data_dir(cli_value: Option<&str>, env_value: Option<&str>) -> PathBuf {
    let raw = cli_value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .or_else(|| env_value.map(str::trim).filter(|v| !v.is_empty()))
        .unwrap_or(DEFAULT_DATA_DIR);
    PathBuf::from(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_identity_matches_core() {
        assert_eq!(server_name(), "niblet-mcp");
        assert_eq!(server_version(), niblet_core::version());
    }

    #[test]
    fn resolve_data_dir_prefers_cli_then_env_then_default() {
        assert_eq!(
            resolve_data_dir(None, None),
            PathBuf::from(DEFAULT_DATA_DIR)
        );
        assert_eq!(
            resolve_data_dir(None, Some("/env/data")),
            PathBuf::from("/env/data")
        );
        assert_eq!(
            resolve_data_dir(Some("/cli/data"), Some("/env/data")),
            PathBuf::from("/cli/data")
        );
        assert_eq!(
            resolve_data_dir(Some("  "), Some("/env/data")),
            PathBuf::from("/env/data")
        );
    }
}
