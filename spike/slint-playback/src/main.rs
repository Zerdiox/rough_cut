#[forbid(unsafe_code)]
mod app;
#[forbid(unsafe_code)]
mod arguments;
#[forbid(unsafe_code)]
mod clips;
#[forbid(unsafe_code)]
mod clock;
#[forbid(unsafe_code)]
mod coordinator;
#[forbid(unsafe_code)]
mod ffmpeg;
#[forbid(unsafe_code)]
mod measure;
#[forbid(unsafe_code)]
mod measuring_clips;
#[forbid(unsafe_code)]
mod mpv;
#[expect(
    unsafe_code,
    reason = "Windows loads libmpv-2.dll from a folder of our choosing only through LoadLibraryW, a foreign function; libmpv draws through OpenGL, whose functions are foreign ones that need the window's context current, and each is called only with the proof that Slint made it current for its rendering notifier; Slint cannot check the texture it is lent; and libmpv2 takes the lookup of OpenGL functions only as a value that outlives the borrow Slint gives, so it is lent as a raw pointer for the one call that uses it"
)]
mod mpv_platform;
#[forbid(unsafe_code)]
mod playback;
#[forbid(unsafe_code)]
mod probe;
#[cfg(test)]
#[forbid(unsafe_code)]
mod sample;
#[forbid(unsafe_code)]
mod schedule;
#[forbid(unsafe_code)]
mod sound;
#[forbid(unsafe_code)]
mod timing;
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
#[forbid(unsafe_code)]
mod worker;

use arguments::Asked;
use ffmpeg::Tools;
use measuring_clips::MeasuringClip;
use mpv::Library;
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
