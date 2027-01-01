#[forbid(unsafe_code)]
mod app;
#[forbid(unsafe_code)]
mod arguments;
#[forbid(unsafe_code)]
mod clock;
#[forbid(unsafe_code)]
mod coordinator;
#[forbid(unsafe_code)]
mod measure;
#[forbid(unsafe_code)]
mod measuring_clips;
#[forbid(unsafe_code)]
mod picture;
#[forbid(unsafe_code)]
mod playback;
#[forbid(unsafe_code)]
mod schedule;
#[forbid(unsafe_code)]
mod sound;
#[expect(
    clippy::indexing_slicing,
    clippy::let_underscore_must_use,
    clippy::panic,
    clippy::todo,
    clippy::unwrap_used,
    reason = "the code Slint generates from ui/main.slint uses these, and it allows only clippy's all, pedantic and nursery groups for itself"
)]
mod ui;
#[forbid(unsafe_code)]
mod video;
#[cfg(test)]
#[forbid(unsafe_code)]
mod without_a_window;
#[forbid(unsafe_code)]
mod worker;

use arguments::Asked;
use measuring_clips::MeasuringClip;
use rc_player::{self as mpv, Library};
use rc_tools::ffmpeg::Tools;
use std::env;
use std::fmt::Display;
use std::process::ExitCode;

fn main() -> ExitCode {
    match arguments::parse(env::args_os().skip(1)) {
        Ok(Asked::Show(arguments)) => told(app::run(arguments)),
        Ok(Asked::MakeMeasuringClips) => told(make_the_measuring_clips()),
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

fn make_the_measuring_clips() -> Result<(), measuring_clips::Error> {
    let tools = Tools::from_environment();
    let folder = measuring_clips::folder();
    for clip in MeasuringClip::BOTH {
        println!("{}", measuring_clips::make(&tools, &folder, clip)?);
    }
    Ok(())
}

fn print_the_version_of_libmpv() -> Result<(), mpv::Error> {
    println!("{}", mpv::version(&Library::from_environment())?);
    println!("{}", mpv::binding_written_for());
    Ok(())
}
