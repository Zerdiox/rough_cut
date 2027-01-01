#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[forbid(unsafe_code)]
mod about;
#[forbid(unsafe_code)]
mod app;
#[forbid(unsafe_code)]
mod arguments;
#[forbid(unsafe_code)]
mod embedded;
#[forbid(unsafe_code)]
mod messages;
#[forbid(unsafe_code)]
mod picture;
#[forbid(unsafe_code)]
mod ready;
#[forbid(unsafe_code)]
mod source;
#[expect(
    clippy::indexing_slicing,
    clippy::let_underscore_must_use,
    clippy::panic,
    clippy::todo,
    clippy::unwrap_used,
    reason = "the code Slint generates from ui/main.slint uses these, and it allows only clippy's all, pedantic and nursery groups for itself"
)]
mod ui;
#[cfg(test)]
#[forbid(unsafe_code)]
mod without_a_window;

use arguments::Asked;
use rc_player::{self as mpv, Library};
use std::env;
use std::fmt::Display;
use std::process::ExitCode;

fn main() -> ExitCode {
    match arguments::parse(env::args_os().skip(1)) {
        Ok(Asked::Show(arguments)) => told(app::run(arguments)),
        Ok(Asked::MpvVersion) => told(print_the_version_of_libmpv()),
        Err(unusable) => told(Err::<(), _>(unusable)),
    }
}

fn told(done: Result<(), impl Display>) -> ExitCode {
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("{failure}");
            ExitCode::FAILURE
        }
    }
}

fn print_the_version_of_libmpv() -> Result<(), String> {
    let tools = ready::tools(&mut |_share_that_is_ready| {})
        .map_err(|unready| messages::could_not_get_ready(&unready))?;
    let version = mpv::version(&Library::in_folder(&tools)).map_err(|untold| untold.to_string())?;
    println!("{version}");
    println!(
        "RoughCut is built for {}",
        mpv::version_roughcut_is_built_for()
    );
    Ok(())
}
