use std::env;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::num::NonZeroU32;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::time::Duration;

const FOLDER_VARIABLE: &str = "ROUGHCUT_FFMPEG";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BYTES_IN_A_PIXEL: usize = 4;
const HEIGHT_DIVISOR: u64 = 2;
const KEEP_THE_STORED_ORIENTATION: &str = "-noautorotate";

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

    pub fn scaled_to_width(self, width: u32) -> Option<Self> {
        let source_width = u64::from(self.width());
        let source_height = u64::from(self.height());
        let rounding_divisor = source_width * HEIGHT_DIVISOR;
        let rounded_units = (u64::from(width) * source_height + source_width) / rounding_divisor;
        let height = rounded_units.checked_mul(HEIGHT_DIVISOR)?;
        Self::new(width, u32::try_from(height).ok()?)
    }

    pub fn rgba_byte_count(self) -> Option<usize> {
        usize::try_from(self.width())
            .ok()?
            .checked_mul(usize::try_from(self.height()).ok()?)?
            .checked_mul(BYTES_IN_A_PIXEL)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoding {
    Software,
    Hardware,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundFormat {
    pub sample_rate: NonZeroU32,
    pub channels: u16,
}

pub fn seconds(time: Duration) -> String {
    format!("{}.{:06}", time.as_secs(), time.subsec_micros())
}

pub fn video_arguments(
    recording: &Path,
    from: Duration,
    picture: PictureSize,
    decoding: Decoding,
) -> Vec<OsString> {
    let mut arguments = picture_arguments(recording, from, picture, decoding);
    arguments.extend(raw_video_to_the_pipe());
    arguments
}

pub fn single_frame_arguments(
    recording: &Path,
    at: Duration,
    picture: PictureSize,
    decoding: Decoding,
) -> Vec<OsString> {
    let mut arguments = picture_arguments(recording, at, picture, decoding);
    arguments.extend(words(&["-frames:v", "1"]));
    arguments.extend(raw_video_to_the_pipe());
    arguments
}

pub fn sound_arguments(recording: &Path, from: Duration, format: SoundFormat) -> Vec<OsString> {
    let mut arguments = input_arguments(recording, from, &[]);
    arguments.extend(words(&[
        "-map",
        "0:a:0",
        "-ac",
        &format.channels.to_string(),
        "-ar",
        &format.sample_rate.to_string(),
        "-f",
        "f32le",
        "pipe:1",
    ]));
    arguments
}

fn picture_arguments(
    recording: &Path,
    from: Duration,
    picture: PictureSize,
    decoding: Decoding,
) -> Vec<OsString> {
    let decoded: &[&str] = match decoding {
        Decoding::Software => &[KEEP_THE_STORED_ORIENTATION],
        Decoding::Hardware => &["-hwaccel", "auto", KEEP_THE_STORED_ORIENTATION],
    };
    let mut arguments = input_arguments(recording, from, decoded);
    arguments.extend(words(&[
        "-map",
        "0:v:0",
        "-vf",
        &format!("scale={}:{}", picture.width(), picture.height()),
        "-pix_fmt",
        "rgba",
        "-fps_mode",
        "passthrough",
    ]));
    arguments
}

fn input_arguments(recording: &Path, from: Duration, decoding: &[&str]) -> Vec<OsString> {
    let mut arguments = words(&[
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-ss",
        &seconds(from),
    ]);
    arguments.extend(words(decoding));
    arguments.extend(words(&["-i"]));
    arguments.push(recording.into());
    arguments
}

fn raw_video_to_the_pipe() -> Vec<OsString> {
    words(&["-f", "rawvideo", "pipe:1"])
}

pub fn words(arguments: &[&str]) -> Vec<OsString> {
    arguments.iter().map(OsString::from).collect()
}

pub fn read_until_full_or_end(pipe: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while let Some(free) = buffer.get_mut(filled..).filter(|free| !free.is_empty()) {
        match pipe.read(free) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(interruption) if interruption.kind() == io::ErrorKind::Interrupted => {}
            Err(failure) => return Err(failure),
        }
    }
    Ok(filled)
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
    use super::{
        Decoding, PictureSize, SoundFormat, Tools, read_until_full_or_end, seconds,
        single_frame_arguments, sound_arguments, video_arguments,
    };
    use crate::sample;
    use rc_player::timing::FrameRate;
    use std::ffi::{OsStr, OsString};
    use std::io::{self, Read};
    use std::num::NonZeroU32;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    const BYTES_IN_A_SAMPLE: usize = 4;

    fn words(arguments: &[&str]) -> Vec<OsString> {
        arguments.iter().map(OsString::from).collect()
    }

    fn size(width: u32, height: u32) -> PictureSize {
        PictureSize::new(width, height).unwrap()
    }

    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let Some((first, rest)) = self.0.split_first() else {
                return Ok(0);
            };
            let Some(slot) = buffer.first_mut() else {
                return Ok(0);
            };
            *slot = *first;
            self.0 = rest;
            Ok(1)
        }
    }

    struct Broken;

    impl Read for Broken {
        fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    struct InterruptedOnce<'a> {
        interrupted: bool,
        rest: &'a [u8],
    }

    impl Read for InterruptedOnce<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.interrupted {
                self.rest.read(buffer)
            } else {
                self.interrupted = true;
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        }
    }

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

    #[test]
    fn scaling_keeps_the_shape_and_makes_the_height_even() {
        assert_eq!(size(2720, 1530).scaled_to_width(960), Some(size(960, 540)));
        assert_eq!(size(320, 240).scaled_to_width(250), Some(size(250, 188)));
        assert_eq!(size(320, 240).scaled_to_width(101), Some(size(101, 76)));
    }

    #[test]
    fn a_height_halfway_between_two_even_numbers_goes_up() {
        assert_eq!(size(320, 240).scaled_to_width(1236), Some(size(1236, 928)));
        assert_eq!(size(320, 240).scaled_to_width(4), Some(size(4, 4)));
    }

    #[test]
    fn a_picture_scaled_to_nothing_is_no_picture() {
        assert_eq!(size(320, 240).scaled_to_width(0), None);
        assert_eq!(size(10000, 10).scaled_to_width(100), None);
    }

    #[test]
    fn a_scaled_height_too_large_to_hold_is_no_picture() {
        assert_eq!(size(1, u32::MAX).scaled_to_width(u32::MAX), None);
    }

    #[test]
    fn a_frame_takes_four_bytes_for_each_pixel() {
        assert_eq!(size(960, 540).rgba_byte_count(), Some(2_073_600));
        assert_eq!(size(1, 1).rgba_byte_count(), Some(4));
    }

    #[test]
    fn a_time_is_given_to_ffmpeg_as_seconds_with_microseconds() {
        assert_eq!(seconds(Duration::ZERO), "0.000000");
        assert_eq!(seconds(Duration::from_nanos(83_333_333)), "0.083333");
        assert_eq!(seconds(Duration::from_millis(6_845_650)), "6845.650000");
    }

    #[test]
    fn video_is_piped_as_raw_rgba_scaled_to_the_viewer() {
        assert_eq!(
            video_arguments(
                Path::new("E:/clip.mp4"),
                Duration::from_millis(1500),
                size(960, 540),
                Decoding::Software
            ),
            words(&[
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                "1.500000",
                "-noautorotate",
                "-i",
                "E:/clip.mp4",
                "-map",
                "0:v:0",
                "-vf",
                "scale=960:540",
                "-pix_fmt",
                "rgba",
                "-fps_mode",
                "passthrough",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
        );
    }

    #[test]
    fn a_single_frame_is_the_video_stopped_after_one_frame() {
        assert_eq!(
            single_frame_arguments(
                Path::new("E:/clip.mp4"),
                Duration::from_millis(1500),
                size(960, 540),
                Decoding::Software
            ),
            words(&[
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                "1.500000",
                "-noautorotate",
                "-i",
                "E:/clip.mp4",
                "-map",
                "0:v:0",
                "-vf",
                "scale=960:540",
                "-pix_fmt",
                "rgba",
                "-fps_mode",
                "passthrough",
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
        );
    }

    #[test]
    fn hardware_decoding_is_asked_for_before_the_recording_is_named() {
        let in_hardware = words(&[
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            "1.500000",
            "-hwaccel",
            "auto",
            "-noautorotate",
            "-i",
            "E:/clip.mp4",
            "-map",
            "0:v:0",
            "-vf",
            "scale=960:540",
            "-pix_fmt",
            "rgba",
            "-fps_mode",
            "passthrough",
        ]);
        let played = video_arguments(
            Path::new("E:/clip.mp4"),
            Duration::from_millis(1500),
            size(960, 540),
            Decoding::Hardware,
        );
        let fetched = single_frame_arguments(
            Path::new("E:/clip.mp4"),
            Duration::from_millis(1500),
            size(960, 540),
            Decoding::Hardware,
        );

        assert_eq!(
            played,
            [in_hardware.clone(), words(&["-f", "rawvideo", "pipe:1"])].concat()
        );
        assert_eq!(
            fetched,
            [
                in_hardware,
                words(&["-frames:v", "1", "-f", "rawvideo", "pipe:1"])
            ]
            .concat()
        );
    }

    #[test]
    fn sound_is_piped_as_floats_in_the_format_the_device_plays() {
        let device = SoundFormat {
            sample_rate: NonZeroU32::new(44100).unwrap(),
            channels: 6,
        };
        assert_eq!(
            sound_arguments(Path::new("E:/clip.mp4"), Duration::from_secs(2), device),
            words(&[
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                "2.000000",
                "-i",
                "E:/clip.mp4",
                "-map",
                "0:a:0",
                "-ac",
                "6",
                "-ar",
                "44100",
                "-f",
                "f32le",
                "pipe:1",
            ])
        );
    }

    #[test]
    fn a_buffer_is_filled_from_a_pipe_that_gives_little_at_a_time() {
        let mut buffer = [0; 4];
        let mut pipe = Trickle(&[1, 2, 3, 4, 5]);

        assert_eq!(read_until_full_or_end(&mut pipe, &mut buffer).unwrap(), 4);
        assert_eq!(buffer, [1, 2, 3, 4]);
    }

    #[test]
    fn a_pipe_that_ends_early_fills_only_part_of_the_buffer() {
        let mut buffer = [0; 4];

        assert_eq!(
            read_until_full_or_end(&mut Trickle(&[1, 2]), &mut buffer).unwrap(),
            2
        );
        assert_eq!(buffer, [1, 2, 0, 0]);
        assert_eq!(
            read_until_full_or_end(&mut Trickle(&[]), &mut buffer).unwrap(),
            0
        );
    }

    #[test]
    fn an_interrupted_read_is_tried_again() {
        let mut buffer = [0; 2];
        let mut pipe = InterruptedOnce {
            interrupted: false,
            rest: &[8, 9],
        };

        assert_eq!(read_until_full_or_end(&mut pipe, &mut buffer).unwrap(), 2);
        assert_eq!(buffer, [8, 9]);
    }

    #[test]
    fn a_broken_pipe_is_an_error() {
        let mut buffer = [0; 2];

        let failure = read_until_full_or_end(&mut Broken, &mut buffer).unwrap_err();

        assert_eq!(failure.kind(), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn the_real_ffmpeg_pipes_exactly_the_bytes_of_a_scaled_frame() {
        for (name, source, widths) in [
            ("four-by-three", size(320, 240), [250, 101, 1236, 4, 320]),
            (
                "sixteen-by-nine",
                size(320, 180),
                [960, 936, 1936, 16, 1001],
            ),
        ] {
            let clip = sample::clip(name, source, 30, 1);
            for width in widths {
                let scaled = source.scaled_to_width(width).unwrap();

                for decoding in [Decoding::Software, Decoding::Hardware] {
                    let frame = sample::piped(&single_frame_arguments(
                        &clip,
                        Duration::ZERO,
                        scaled,
                        decoding,
                    ));

                    assert_eq!(
                        Some(frame.len()),
                        scaled.rgba_byte_count(),
                        "{name} scaled to a width of {width}, decoding in {decoding:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_real_ffmpeg_pipes_a_recording_marked_as_turned_the_way_it_is_stored() {
        let stored = size(320, 240);
        let clip =
            sample::clip_red_on_the_left_blue_on_the_right_marked_as_turned("turned", stored);
        let scaled = stored.scaled_to_width(160).unwrap();

        let frame = sample::piped(&single_frame_arguments(
            &clip,
            Duration::ZERO,
            scaled,
            Decoding::Software,
        ));

        assert_eq!(Some(frame.len()), scaled.rgba_byte_count());
        let top_left = &frame[..4];
        let top_right = &frame[159 * 4..160 * 4];
        let (red, blue) = (0, 2);
        assert!(top_left[red] > 200, "the top left is {top_left:?}");
        assert!(top_right[blue] > 200, "the top right is {top_right:?}");
    }

    #[test]
    fn the_real_ffmpeg_pipes_each_frame_once_also_from_a_seek_half_a_frame_early() {
        let rate = FrameRate::new(30, 1).unwrap();
        let clip = sample::clip("sixty-frames", size(320, 240), 30, 2);
        let frame_bytes = size(160, 120).rgba_byte_count().unwrap();

        let from_the_start = sample::piped(&video_arguments(
            &clip,
            Duration::ZERO,
            size(160, 120),
            Decoding::Software,
        ));
        let from_frame_45 = sample::piped(&video_arguments(
            &clip,
            rate.seek_time_for_frame(45),
            size(160, 120),
            Decoding::Software,
        ));

        assert_eq!(from_the_start.len(), 60 * frame_bytes);
        assert_eq!(from_frame_45.len(), 15 * frame_bytes);
    }

    #[test]
    fn the_real_ffmpeg_pipes_sound_at_the_rate_and_channels_asked_for() {
        let clip = sample::clip("one-second-of-sound", size(320, 240), 30, 1);
        let samples_piped = |from: Duration, sample_rate: u32, channels: u16| {
            let format = SoundFormat {
                sample_rate: NonZeroU32::new(sample_rate).unwrap(),
                channels,
            };
            let sound = sample::piped(&sound_arguments(&clip, from, format));
            assert_eq!(sound.len() % BYTES_IN_A_SAMPLE, 0);
            sound.len() / BYTES_IN_A_SAMPLE
        };

        let mono = samples_piped(Duration::ZERO, 44100, 1);
        let stereo = samples_piped(Duration::ZERO, 44100, 2);
        let second_half = samples_piped(Duration::from_millis(500), 48000, 1);

        assert!((43_000..=45_500).contains(&mono), "{mono} samples");
        assert_eq!(stereo, mono * 2);
        assert!(
            (23_000..=25_000).contains(&second_half),
            "{second_half} samples"
        );
    }
}
