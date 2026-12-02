//! Glue from the front door to `blend-rs`: the `blend` command is fully answered
//! in Rust, so it no longer falls back to the original engine.

use std::process::ExitCode;

use clap::ArgMatches;
use serde_json::json;

pub fn run(_command: &str, matches: &ArgMatches) -> ExitCode {
    let mode = matches
        .get_one::<String>("mode")
        .cloned()
        .unwrap_or_default();
    let src_text = matches
        .get_one::<String>("src")
        .map(String::as_str)
        .unwrap_or("[]");
    let dst_text = matches
        .get_one::<String>("dst")
        .map(String::as_str)
        .unwrap_or("[]");
    let src: Vec<f64> = serde_json::from_str(src_text).unwrap_or_default();
    let dst: Vec<f64> = serde_json::from_str(dst_text).unwrap_or_default();
    let x = matches.get_one::<String>("x").and_then(|s| s.parse().ok());
    let y = matches.get_one::<String>("y").and_then(|s| s.parse().ok());

    match blend_rs::port::blend_pixel(json!(mode), src, dst, x, y) {
        Ok(out) => match serde_json::to_string(&out) {
            Ok(text) => {
                println!("blend {mode} {text}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("engine-cli: {e}");
                ExitCode::from(2)
            }
        },
        Err(e) => {
            eprintln!("engine-cli: {e}");
            ExitCode::from(2)
        }
    }
}
