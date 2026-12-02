//! Glue from the front door to `scenario-rs`: the `scenario` command is fully
//! answered in Rust, so it no longer falls back to the original engine.

use std::io::Write;
use std::process::ExitCode;

use clap::ArgMatches;

pub fn run(_command: &str, matches: &ArgMatches) -> ExitCode {
    let path = matches.get_one::<String>("file").cloned().unwrap_or_default();
    // trycmd keeps `@name` in argv; the original driver strips it to find the staged file.
    let path = path.strip_prefix('@').unwrap_or(&path);
    let scenario = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("engine-cli: {e}");
            return ExitCode::from(2);
        }
    };
    match scenario_rs::port::run_scenario(scenario) {
        Ok(out) => {
            let mut stdout = std::io::stdout().lock();
            if let Err(e) = stdout.write_all(out.as_bytes()) {
                eprintln!("engine-cli: {e}");
                return ExitCode::from(2);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("engine-cli: {e}");
            ExitCode::from(2)
        }
    }
}