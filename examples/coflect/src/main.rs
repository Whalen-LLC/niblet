use std::env;
use std::process::ExitCode;

use coflect_example::{DEMO_KEY_NAME, SeedOptions, SeedReport, seed_coflect};
use niblet_mcp::resolve_data_dir;
use serde_json::Value;

#[derive(Debug, PartialEq, Eq)]
struct CliArgs {
    data_dir: Option<String>,
    mint_keys: bool,
    show_help: bool,
}

fn parse_cli_args(args: &[String]) -> Result<CliArgs, String> {
    let mut parsed = CliArgs {
        data_dir: None,
        mint_keys: false,
        show_help: false,
    };

    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--data-dir" {
            let val = iter
                .next()
                .ok_or_else(|| "--data-dir requires a path value".to_string())?;
            parsed.data_dir = Some(val.clone());
        } else if let Some(val) = arg.strip_prefix("--data-dir=") {
            parsed.data_dir = Some(val.to_string());
        } else if arg == "--mint-keys" {
            parsed.mint_keys = true;
        } else if arg == "-h" || arg == "--help" {
            parsed.show_help = true;
            return Ok(parsed);
        } else {
            return Err(format!("unknown argument: {arg}"));
        }
    }

    Ok(parsed)
}

fn print_usage() {
    println!("Usage: coflect-seed [--data-dir <path>] [--mint-keys]");
    println!();
    println!("Seed the Coflect reference example smart docs into a Niblet data directory.");
    println!();
    println!("Options:");
    println!("  --data-dir <path>  Store directory (defaults to NIBLET_DATA_DIR or ./data)");
    println!(
        "  --mint-keys        Revoke active '{DEMO_KEY_NAME}' keys and mint fresh local demo keys"
    );
    println!("  -h, --help         Show this help message");
}

fn print_sql_summary(label: &str, result: &Value) {
    println!("  {label}:");
    let cols = result["columns"].as_array().cloned().unwrap_or_default();
    let col_names: Vec<&str> = cols.iter().filter_map(Value::as_str).collect();
    if let Some(rows) = result["rows"].as_array() {
        if rows.is_empty() {
            println!("    (no rows)");
        } else {
            for row in rows {
                if let Some(vals) = row.as_array() {
                    let pairs: Vec<String> = col_names
                        .iter()
                        .zip(vals.iter())
                        .map(|(c, v)| format!("{c}={v}"))
                        .collect();
                    println!("    {}", pairs.join(", "));
                }
            }
        }
    }
}

fn print_report(data_dir: &std::path::Path, report: &SeedReport) {
    println!("Coflect seed complete (data_dir={})", data_dir.display());
    println!();
    println!("Smart Docs:");
    for doc in &report.docs {
        let state = if doc.created { "created" } else { "existing" };
        println!(
            "  - {} ({state}): table={}, events_appended={}, rows_inserted={}",
            doc.slug, doc.table, doc.events_appended, doc.rows_inserted
        );
    }

    println!();
    println!("Read-Only SQL Summaries:");
    print_sql_summary(
        "blood-pressure (averages)",
        &report.summaries.blood_pressure,
    );
    print_sql_summary("medications (recent doses)", &report.summaries.medications);
    print_sql_summary(
        "inbox-triage (routes by target_doc)",
        &report.summaries.inbox_triage,
    );

    println!();
    let minted: Vec<(&str, &str)> = report
        .docs
        .iter()
        .filter_map(|doc| Some((doc.slug.as_str(), doc.minted_token.as_deref()?)))
        .collect();
    if minted.is_empty() {
        println!(
            "Local dev API keys: existing active '{DEMO_KEY_NAME}' keys preserved \
             (plaintext tokens are shown only once; pass --mint-keys to mint fresh local dev keys)."
        );
    } else {
        println!(
            "Local dev API keys (DEMO ONLY — shown once, scopes: read, write, sql; for local curl testing):"
        );
        for (slug, token) in minted {
            println!("  {slug}: {token}");
        }
    }

    println!();
    println!("Next steps:");
    println!("  1. Start Niblet locally: just dev");
    println!("  2. Open the workbench:   http://127.0.0.1:5173");
    println!("  3. Try the scoped API:   see examples/coflect/README.md");
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let cli = match parse_cli_args(&args) {
        Ok(parsed) => parsed,
        Err(msg) => {
            eprintln!("coflect-seed: {msg}");
            eprintln!("Try 'coflect-seed --help' for usage.");
            return ExitCode::FAILURE;
        }
    };

    if cli.show_help {
        print_usage();
        return ExitCode::SUCCESS;
    }

    let env_dir = env::var("NIBLET_DATA_DIR").ok();
    let data_dir = resolve_data_dir(cli.data_dir.as_deref(), env_dir.as_deref());

    match seed_coflect(
        &data_dir,
        SeedOptions {
            mint_keys: cli.mint_keys,
        },
    )
    .await
    {
        Ok(report) => {
            print_report(&data_dir, &report);
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("coflect-seed: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags_and_rejects_unknown_args() {
        let none = vec!["coflect-seed".to_string()];
        assert_eq!(
            parse_cli_args(&none).unwrap(),
            CliArgs {
                data_dir: None,
                mint_keys: false,
                show_help: false,
            }
        );

        let split = vec![
            "coflect-seed".to_string(),
            "--data-dir".to_string(),
            "/tmp/coflect".to_string(),
            "--mint-keys".to_string(),
        ];
        assert_eq!(
            parse_cli_args(&split).unwrap(),
            CliArgs {
                data_dir: Some("/tmp/coflect".to_string()),
                mint_keys: true,
                show_help: false,
            }
        );

        let eq = vec![
            "coflect-seed".to_string(),
            "--data-dir=/tmp/coflect2".to_string(),
        ];
        assert_eq!(
            parse_cli_args(&eq).unwrap().data_dir.as_deref(),
            Some("/tmp/coflect2")
        );

        let help = vec!["coflect-seed".to_string(), "--help".to_string()];
        assert!(parse_cli_args(&help).unwrap().show_help);

        let missing = vec!["coflect-seed".to_string(), "--data-dir".to_string()];
        assert!(parse_cli_args(&missing).is_err());

        let unknown = vec!["coflect-seed".to_string(), "--unknown".to_string()];
        assert!(parse_cli_args(&unknown).is_err());
    }
}
