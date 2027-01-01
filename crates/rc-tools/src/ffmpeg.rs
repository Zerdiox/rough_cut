use std::ffi::OsString;
use std::io;
use std::num::NonZeroU32;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl Tools {
    pub fn in_folder(folder: &Path) -> Self {
        Self {
            ffmpeg: folder.join("ffmpeg.exe"),
            ffprobe: folder.join("ffprobe.exe"),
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
    use std::path::{Path, PathBuf};

    #[test]
    fn the_tools_are_taken_from_the_given_folder() {
        assert_eq!(
            Tools::in_folder(Path::new("C:/tools/ffmpeg")),
            Tools {
                ffmpeg: PathBuf::from("C:/tools/ffmpeg").join("ffmpeg.exe"),
                ffprobe: PathBuf::from("C:/tools/ffmpeg").join("ffprobe.exe"),
            }
        );
    }

    #[test]
    fn a_picture_needs_a_width_and_a_height() {
        assert_eq!(PictureSize::new(0, 240), None);
        assert_eq!(PictureSize::new(320, 0), None);
    }
}
