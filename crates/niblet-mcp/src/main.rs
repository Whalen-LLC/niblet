use std::env;
use std::process::ExitCode;

use niblet_core::Store;
use niblet_mcp::{McpServer, resolve_data_dir};

fn parse_cli_data_dir(args: &[String]) -> Result<Option<String>, String> {
    let mut data_dir = None;
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--data-dir" {
            let val = iter
                .next()
                .ok_or_else(|| "--data-dir requires a path value".to_string())?;
            data_dir = Some(val.clone());
        } else if let Some(val) = arg.strip_prefix("--data-dir=") {
            data_dir = Some(val.to_string());
        } else if arg == "-h" || arg == "--help" {
            eprintln!("Usage: niblet-mcp [--data-dir <path>]");
            return Err(String::new());
        } else {
            return Err(format!("unknown argument: {arg}"));
        }
    }
    Ok(data_dir)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let cli_dir = match parse_cli_data_dir(&args) {
        Ok(dir) => dir,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("niblet-mcp: {msg}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        }
    };

    let env_dir = env::var("NIBLET_DATA_DIR").ok();
    let data_dir = resolve_data_dir(cli_dir.as_deref(), env_dir.as_deref());

    let store = match Store::open(&data_dir) {
        Ok(store) => store,
        Err(err) => {
            eprintln!(
                "niblet-mcp: failed to open store at {}: {err}",
                data_dir.display()
            );
            return ExitCode::FAILURE;
        }
    };

    let server = McpServer::new(store);
    if let Err(err) = server.run_stdio() {
        eprintln!("niblet-mcp: stdio error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_data_dir_flags() {
        let none = vec!["niblet-mcp".to_string()];
        assert_eq!(parse_cli_data_dir(&none).unwrap(), None);

        let split = vec![
            "niblet-mcp".to_string(),
            "--data-dir".to_string(),
            "/tmp/niblet".to_string(),
        ];
        assert_eq!(
            parse_cli_data_dir(&split).unwrap().as_deref(),
            Some("/tmp/niblet")
        );

        let eq = vec![
            "niblet-mcp".to_string(),
            "--data-dir=/tmp/niblet2".to_string(),
        ];
        assert_eq!(
            parse_cli_data_dir(&eq).unwrap().as_deref(),
            Some("/tmp/niblet2")
        );

        let missing_val = vec!["niblet-mcp".to_string(), "--data-dir".to_string()];
        assert!(parse_cli_data_dir(&missing_val).is_err());

        let unknown = vec!["niblet-mcp".to_string(), "--bogus".to_string()];
        assert!(parse_cli_data_dir(&unknown).is_err());
    }
}
