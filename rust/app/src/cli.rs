use std::ffi::OsString;

use clap::{Arg, Command, value_parser};

/// The command `units::dispatch` gets when argv names no subcommand.
pub const ROOT: &str = "guazzo";

fn rest() -> Arg {
    Arg::new("args")
        .num_args(0..)
        .trailing_var_arg(true)
        .allow_hyphen_values(true)
        .value_parser(value_parser!(OsString))
}

/// Routes argv to a command. Anything this parser rejects runs the original, so it never
/// has to match every way the original accepts its arguments.
pub fn command() -> Command {
    Command::new(ROOT)
        .disable_help_flag(true)
        .disable_version_flag(true)
        .arg(Arg::new("backend").long("backend").num_args(0..=1).global(true))
        .subcommand(
            Command::new("blend")
                .arg(Arg::new("mode").required(true))
                .arg(Arg::new("src").required(true))
                .arg(Arg::new("dst").required(true))
                .arg(Arg::new("x"))
                .arg(Arg::new("y")),
        )
        .subcommand(
            Command::new("scenario")
                .arg(Arg::new("file").required(true).allow_hyphen_values(true)),
        )
        // Recorded scenario paths are positional tokens; keep them reaching the original.
        .allow_external_subcommands(true)
        .arg(rest())
}