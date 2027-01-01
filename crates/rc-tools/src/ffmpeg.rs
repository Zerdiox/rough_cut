use std::env;
use std::ffi::{OsStr, OsString};
use std::io;
use std::num::NonZeroU32;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};

const FOLDER_VARIABLE: &str = "ROUGHCUT_FFMPEG";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl Tools {
    pub fn from_environment() -> Self {
        Self::found_in(env::var_os(FOLDER_VARIABLE).as_deref())
    }

    pub fn found_in(folder: Option<&OsStr>) -> Self {
        match folder.filter(|folder| !folder.is_empty()).map(Path::new) {
            Some(folder) => Self {
                ffmpeg: folder.join("ffmpeg.exe"),
                ffprobe: folder.join("ffprobe.exe"),
            },
            None => Self {
                ffmpeg: PathBuf::from("ffmpeg"),
                ffprobe: PathBuf::from("ffprobe"),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureSize {
    width: NonZeroU32,
    height: NonZeroU32,
}

impl PictureSize {
    pub fn new(width: u32, height: u32) -> Option<Self> {
        Some(Self {
            width: NonZeroU32::new(width)?,
            height: NonZeroU32::new(height)?,
        })
    }

    pub fn width(self) -> u32 {
        self.width.get()
    }

    pub fn height(self) -> u32 {
        self.height.get()
    }
}

pub fn without_a_console_window(tool: &Path) -> Command {
    let mut command = Command::new(tool);
    command
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    command
}

#[derive(Debug)]
pub struct RunningTool {
    name: &'static str,
    process: Child,
}

impl RunningTool {
    pub fn piping(
        name: &'static str,
        tool: &Path,
        arguments: &[OsString],
    ) -> io::Result<(Self, ChildStdout)> {
        let mut process = without_a_console_window(tool)
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let pipe = process.stdout.take();
        let running = Self { name, process };
        let pipe = pipe.ok_or_else(|| io::Error::other("the tool was started without a pipe"))?;
        Ok((running, pipe))
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn exit_status(&mut self) -> io::Result<ExitStatus> {
        self.process.wait()
    }
}

impl Drop for RunningTool {
    fn drop(&mut self) {
        if let Err(failure) = self.process.kill() {
            eprintln!("{} could not be ended: {failure}", self.name);
        }
        if let Err(failure) = self.process.wait() {
            eprintln!("{} could not be waited for: {failure}", self.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PictureSize, Tools};
    use std::ffi::OsStr;
    use std::path::PathBuf;

    #[test]
    fn the_tools_are_taken_from_the_given_folder() {
        assert_eq!(
            Tools::found_in(Some(OsStr::new("C:/tools/ffmpeg"))),
            Tools {
                ffmpeg: PathBuf::from("C:/tools/ffmpeg").join("ffmpeg.exe"),
                ffprobe: PathBuf::from("C:/tools/ffmpeg").join("ffprobe.exe"),
            }
        );
    }

    #[test]
    fn without_a_folder_the_tools_are_left_to_the_search_path() {
        let on_the_search_path = Tools {
            ffmpeg: PathBuf::from("ffmpeg"),
            ffprobe: PathBuf::from("ffprobe"),
        };
        assert_eq!(Tools::found_in(None), on_the_search_path);
        assert_eq!(Tools::found_in(Some(OsStr::new(""))), on_the_search_path);
    }

    #[test]
    fn a_picture_needs_a_width_and_a_height() {
        assert_eq!(PictureSize::new(0, 240), None);
        assert_eq!(PictureSize::new(320, 0), None);
    }
}
