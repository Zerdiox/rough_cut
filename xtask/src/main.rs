#![forbid(unsafe_code)]

mod check_deps;
mod gate;
mod workspace;

use std::env;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask <gate | check-deps>";

fn main() -> anyhow::Result<ExitCode> {
    let asked: Vec<String> = env::args().skip(1).collect();
    match asked.first().map(String::as_str) {
        Some("gate") => gate::run(),
        Some("check-deps") => check_deps::run(),
        _ => {
            eprintln!("{USAGE}");
            Ok(ExitCode::FAILURE)
        }
    }
}
