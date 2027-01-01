#![forbid(unsafe_code)]

mod check_deps;
mod fetch_tools;
mod gate;
mod notices;
mod pack_tools;
mod workspace;

use std::env;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask <gate | check-deps | fetch-tools | pack-tools | notices>";

fn main() -> anyhow::Result<ExitCode> {
    let asked: Vec<String> = env::args().skip(1).collect();
    match asked.first().map(String::as_str) {
        Some("gate") => gate::run(),
        Some("check-deps") => check_deps::run(),
        Some("fetch-tools") => fetch_tools::run(),
        Some("pack-tools") => pack_tools::run(),
        Some("notices") => notices::run(),
        _ => {
            eprintln!("{USAGE}");
            Ok(ExitCode::FAILURE)
        }
    }
}
