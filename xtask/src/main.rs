#![forbid(unsafe_code)]

mod check_deps;
mod dist;
mod fetch_tools;
mod gate;
mod notices;
mod pack_tools;
mod workspace;

use std::env;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask <gate | check-deps | fetch-tools | pack-tools | notices | dist | check-imports <exe>>";

fn main() -> anyhow::Result<ExitCode> {
    let asked: Vec<String> = env::args().skip(1).collect();
    match asked.first().map(String::as_str) {
        Some("gate") => gate::run(),
        Some("check-deps") => check_deps::run(),
        Some("fetch-tools") => fetch_tools::run(),
        Some("pack-tools") => pack_tools::run(),
        Some("notices") => notices::run(),
        Some("dist") => dist::run(),
        Some("check-imports") if asked.len() == 2 => match asked.get(1) {
            Some(exe) => dist::check_imports(Path::new(exe)),
            None => Ok(ExitCode::FAILURE),
        },
        _ => {
            eprintln!("{USAGE}");
            Ok(ExitCode::FAILURE)
        }
    }
}
