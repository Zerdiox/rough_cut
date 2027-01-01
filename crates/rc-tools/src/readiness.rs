use crate::ffmpeg::{Tools, without_a_console_window};
use std::path::Path;
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

const LONGEST_WAIT_FOR_A_VERSION: Duration = Duration::from_secs(15);
const TIME_BETWEEN_LOOKS_AT_A_PROGRAM: Duration = Duration::from_millis(20);

pub fn version_in<'a>(banner: &'a str, program: &str) -> Option<&'a str> {
    banner
        .lines()
        .next()?
        .strip_prefix(program)?
        .strip_prefix(" version ")?
        .split_whitespace()
        .next()
}

pub fn both_programs_report_a_version(folder: &Path) -> Result<(), String> {
    let tools = Tools::in_folder(folder);
    for (program, file) in [("ffmpeg", &tools.ffmpeg), ("ffprobe", &tools.ffprobe)] {
        let banner = what_it_says_of_its_version(file)?;
        if version_in(&banner, program).is_none() {
            return Err(format!("{} reported no version", file.display()));
        }
    }
    Ok(())
}

fn what_it_says_of_its_version(program: &Path) -> Result<String, String> {
    let mut started = without_a_console_window(program)
        .args(["-hide_banner", "-version"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|unstarted| format!("{} could not be started: {unstarted}", program.display()))?;
    let waited_until = Instant::now() + LONGEST_WAIT_FOR_A_VERSION;
    loop {
        match started.try_wait() {
            Ok(Some(_ended)) => break,
            Ok(None) if Instant::now() < waited_until => {
                thread::sleep(TIME_BETWEEN_LOOKS_AT_A_PROGRAM);
            }
            Ok(None) => {
                if let Err(unended) = started.kill() {
                    eprintln!("{} could not be ended: {unended}", program.display());
                }
                return Err(format!(
                    "{} did not answer within {} s",
                    program.display(),
                    LONGEST_WAIT_FOR_A_VERSION.as_secs()
                ));
            }
            Err(unwaited) => {
                return Err(format!(
                    "{} could not be waited for: {unwaited}",
                    program.display()
                ));
            }
        }
    }
    let said = started
        .wait_with_output()
        .map_err(|unread| format!("{} could not be read: {unread}", program.display()))?;
    Ok(String::from_utf8_lossy(&said.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::{both_programs_report_a_version, version_in};
    use crate::folder;

    #[test]
    fn the_version_is_the_word_after_the_programs_name_in_the_first_line() {
        let banner = "ffmpeg version 9.0.2-essentials_build-www.gyan.dev Copyright (c) 2000-2026 the FFmpeg developers\nbuilt with gcc";

        assert_eq!(
            version_in(banner, "ffmpeg"),
            Some("9.0.2-essentials_build-www.gyan.dev")
        );
    }

    #[test]
    fn what_another_program_says_or_what_is_no_banner_tells_no_version() {
        assert_eq!(
            version_in("ffprobe version 9.0.2 Copyright", "ffmpeg"),
            None
        );
        assert_eq!(version_in("This program cannot be run", "ffmpeg"), None);
        assert_eq!(version_in("ffmpeg version ", "ffmpeg"), None);
        assert_eq!(version_in("", "ffmpeg"), None);
    }

    #[test]
    fn the_fetched_programs_both_report_a_version() {
        assert_eq!(
            both_programs_report_a_version(&folder::in_development()),
            Ok(())
        );
    }

    #[test]
    fn a_folder_without_the_programs_says_which_one_did_not_start() {
        let empty = tempfile::tempdir().unwrap();

        let unready = both_programs_report_a_version(empty.path()).unwrap_err();

        assert!(unready.contains("ffmpeg.exe"), "{unready}");
        assert!(unready.contains("could not be started"), "{unready}");
    }
}
