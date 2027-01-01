use rc_tools::ffmpeg::{Tools, without_a_console_window, words};
use serde::Deserialize;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

const FRAMES_A_SECOND: u64 = 60;
const FRAMES_BETWEEN_SPARSE_KEYFRAMES: u64 = 250;
const THE_LENGTH_MAY_BE_OFF_BY: Duration = Duration::from_millis(100);
const KEYFRAMES_NAMED_AT_MOST: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasuringClip {
    FiveMinutes,
    SparseKeyframes,
}

impl MeasuringClip {
    pub const BOTH: [Self; 2] = [Self::FiveMinutes, Self::SparseKeyframes];

    pub fn file_name(self) -> &'static str {
        match self {
            Self::FiveMinutes => "measuring-1080p60-5-minutes.mp4",
            Self::SparseKeyframes => "measuring-1080p60-60-seconds-keyframe-every-250.mp4",
        }
    }

    fn seconds(self) -> u64 {
        match self {
            Self::FiveMinutes => 300,
            Self::SparseKeyframes => 60,
        }
    }

    fn frames(self) -> u64 {
        self.seconds() * FRAMES_A_SECOND
    }

    pub fn frames_between_keyframes(self) -> Option<u64> {
        match self {
            Self::FiveMinutes => None,
            Self::SparseKeyframes => Some(FRAMES_BETWEEN_SPARSE_KEYFRAMES),
        }
    }
}

pub fn generation_arguments(clip: MeasuringClip, unfinished: &Path) -> Vec<OsString> {
    let seconds = clip.seconds();
    let mut arguments = words(&[
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        &format!("testsrc2=size=1920x1080:rate={FRAMES_A_SECOND}:duration={seconds}"),
        "-f",
        "lavfi",
        "-i",
        &format!("sine=frequency=440:sample_rate=48000:duration={seconds}"),
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-pix_fmt",
        "yuv420p",
    ]);
    if let Some(spacing) = clip.frames_between_keyframes() {
        let spacing = spacing.to_string();
        arguments.extend(words(&[
            "-g",
            &spacing,
            "-keyint_min",
            &spacing,
            "-sc_threshold",
            "0",
        ]));
    }
    arguments.extend(words(&["-c:a", "aac"]));
    arguments.push(unfinished.into());
    arguments
}

pub fn facts_arguments(clip: &Path) -> Vec<OsString> {
    let mut arguments = words(&[
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,codec_name,width,height,r_frame_rate,avg_frame_rate,nb_frames:format=duration",
        "-of",
        "json",
    ]);
    arguments.push(clip.into());
    arguments
}

pub fn packet_arguments(clip: &Path) -> Vec<OsString> {
    let mut arguments = words(&[
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "packet=pts,flags",
        "-of",
        "csv=p=0",
    ]);
    arguments.push(clip.into());
    arguments
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Video {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate: String,
    pub average_frame_rate: String,
    pub frames: Option<u64>,
}

impl fmt::Display for Video {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            line,
            "{} {}x{} at {} frames a second ({} on average) with ",
            self.codec, self.width, self.height, self.frame_rate, self.average_frame_rate
        )?;
        match self.frames {
            Some(frames) => write!(line, "{frames} frames"),
            None => write!(line, "an unknown number of frames"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub video: Option<Video>,
    pub has_sound: bool,
    pub length: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyframes {
    pub frames: u64,
    pub at: Vec<u64>,
}

impl fmt::Display for Keyframes {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        let named: Vec<String> = self
            .at
            .iter()
            .take(KEYFRAMES_NAMED_AT_MOST)
            .map(u64::to_string)
            .collect();
        write!(
            line,
            "{} keyframes in {} frames, at frames {}",
            self.at.len(),
            self.frames,
            named.join(", ")
        )?;
        match self.at.len().saturating_sub(KEYFRAMES_NAMED_AT_MOST) {
            0 => Ok(()),
            unnamed => write!(line, " and {unnamed} more"),
        }
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unfit {
    #[error("ffprobe's answer could not be read: {0}")]
    AnswerUnreadable(String),
    #[error("it has no video")]
    NoVideo,
    #[error("its video is {found}, where {expected} is needed")]
    VideoDiffers {
        found: Box<Video>,
        expected: Box<Video>,
    },
    #[error("it has no sound track")]
    NoSound,
    #[error("it is {found:?} long, where {expected:?} is needed")]
    LengthDiffers { found: Duration, expected: Duration },
    #[error("ffprobe's packet line {0:?} could not be read")]
    PacketUnreadable(String),
    #[error("it has {found}, where a keyframe exactly every {every} frames is needed")]
    KeyframesDiffer { found: Keyframes, every: u64 },
}

#[derive(Deserialize)]
struct Answer {
    streams: Vec<Stream>,
    format: Container,
}

#[derive(Deserialize)]
struct Stream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    r_frame_rate: Option<String>,
    avg_frame_rate: Option<String>,
    nb_frames: Option<String>,
}

#[derive(Deserialize)]
struct Container {
    duration: String,
}

impl Stream {
    fn is_of_type(&self, wanted: &str) -> bool {
        self.codec_type.as_deref() == Some(wanted)
    }

    fn video(self) -> Video {
        Video {
            codec: self.codec_name.unwrap_or_default(),
            width: self.width.unwrap_or_default(),
            height: self.height.unwrap_or_default(),
            frame_rate: self.r_frame_rate.unwrap_or_default(),
            average_frame_rate: self.avg_frame_rate.unwrap_or_default(),
            frames: self.nb_frames.and_then(|frames| frames.parse().ok()),
        }
    }
}

pub fn facts_from(answer: &str) -> Result<Facts, Unfit> {
    let answer: Answer = serde_json::from_str(answer)
        .map_err(|unreadable| Unfit::AnswerUnreadable(unreadable.to_string()))?;
    let length = answer
        .format
        .duration
        .parse()
        .ok()
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .ok_or_else(|| {
            Unfit::AnswerUnreadable(format!("a length of {:?}", answer.format.duration))
        })?;
    let has_sound = answer
        .streams
        .iter()
        .any(|stream| stream.is_of_type("audio"));
    let video = answer
        .streams
        .into_iter()
        .find(|stream| stream.is_of_type("video"))
        .map(Stream::video);
    Ok(Facts {
        video,
        has_sound,
        length,
    })
}

pub fn check_facts(clip: MeasuringClip, facts: &Facts) -> Result<(), Unfit> {
    let expected = Video {
        codec: "h264".to_owned(),
        width: 1920,
        height: 1080,
        frame_rate: format!("{FRAMES_A_SECOND}/1"),
        average_frame_rate: format!("{FRAMES_A_SECOND}/1"),
        frames: Some(clip.frames()),
    };
    let found = facts.video.as_ref().ok_or(Unfit::NoVideo)?;
    if *found != expected {
        return Err(Unfit::VideoDiffers {
            found: Box::new(found.clone()),
            expected: Box::new(expected),
        });
    }
    if !facts.has_sound {
        return Err(Unfit::NoSound);
    }
    let expected = Duration::from_secs(clip.seconds());
    if facts.length.abs_diff(expected) > THE_LENGTH_MAY_BE_OFF_BY {
        return Err(Unfit::LengthDiffers {
            found: facts.length,
            expected,
        });
    }
    Ok(())
}

pub fn keyframes_from(packets: &str) -> Result<Keyframes, Unfit> {
    let mut shown_at_and_is_keyframe = packets
        .lines()
        .map(str::trim)
        .filter(|packet| !packet.is_empty())
        .map(|packet| {
            let mut fields = packet.split(',');
            let shown_at: Option<i64> = fields.next().and_then(|shown_at| shown_at.parse().ok());
            let is_keyframe = fields.next().map(|flags| flags.contains('K'));
            shown_at
                .zip(is_keyframe)
                .ok_or_else(|| Unfit::PacketUnreadable(packet.to_owned()))
        })
        .collect::<Result<Vec<(i64, bool)>, Unfit>>()?;
    shown_at_and_is_keyframe.sort_unstable();
    let at = (0..)
        .zip(&shown_at_and_is_keyframe)
        .filter(|(_frame, (_shown_at, is_keyframe))| *is_keyframe)
        .map(|(frame, _packet)| frame)
        .collect();
    Ok(Keyframes {
        frames: u64::try_from(shown_at_and_is_keyframe.len()).unwrap_or(u64::MAX),
        at,
    })
}

pub fn check_keyframes(every: u64, keyframes: &Keyframes) -> Result<(), Unfit> {
    let spacing = usize::try_from(every).unwrap_or(usize::MAX).max(1);
    let expected = (0..keyframes.frames).step_by(spacing);
    if keyframes.at.is_empty() || !keyframes.at.iter().copied().eq(expected) {
        return Err(Unfit::KeyframesDiffer {
            found: keyframes.clone(),
            every,
        });
    }
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the folder {} for the measuring clips could not be made: {source}", .folder.display())]
    NoFolder { folder: PathBuf, source: io::Error },
    #[error("{tool} could not be run: {source}")]
    NotRun {
        tool: &'static str,
        source: io::Error,
    },
    #[error("FFmpeg could not generate {}: {said}", .clip.display())]
    NotGenerated { clip: PathBuf, said: String },
    #[error("the generated clip could not be renamed to {}: {source}", .clip.display())]
    NotRenamed { clip: PathBuf, source: io::Error },
    #[error("ffprobe could not read {}: {said}", .clip.display())]
    NotProbed { clip: PathBuf, said: String },
    #[error("the size of {} could not be read: {source}", .clip.display())]
    SizeUnknown { clip: PathBuf, source: io::Error },
    #[error(
        "{} is not the clip the measuring needs: {unfit}; delete it to have it generated again",
        .clip.display()
    )]
    Unfit { clip: PathBuf, unfit: Unfit },
}

pub fn present_or_generated(
    clip: &Path,
    generate: impl FnOnce(&Path) -> Result<(), Error>,
) -> Result<Option<Duration>, Error> {
    if clip.exists() {
        return Ok(None);
    }
    let unfinished = clip.with_extension("unfinished.mp4");
    let began = Instant::now();
    generate(&unfinished)?;
    fs::rename(&unfinished, clip).map_err(|source| Error::NotRenamed {
        clip: clip.to_path_buf(),
        source,
    })?;
    Ok(Some(began.elapsed()))
}

pub fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join("test-samples")
}

#[derive(Debug)]
pub struct Made {
    pub clip: PathBuf,
    pub bytes: u64,
    pub generated_in: Option<Duration>,
    pub facts: Facts,
    pub keyframes: Option<Keyframes>,
}

impl fmt::Display for Made {
    fn fmt(&self, lines: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.generated_in {
            Some(took) => writeln!(
                lines,
                "{}: generated in {:.1} s, {} bytes",
                self.clip.display(),
                took.as_secs_f64(),
                self.bytes
            )?,
            None => writeln!(
                lines,
                "{}: already there, {} bytes",
                self.clip.display(),
                self.bytes
            )?,
        }
        if let Some(video) = &self.facts.video {
            writeln!(lines, "  ffprobe: {video}")?;
        }
        write!(
            lines,
            "  ffprobe: {:.3} s long, {}",
            self.facts.length.as_secs_f64(),
            if self.facts.has_sound {
                "with a sound track"
            } else {
                "without a sound track"
            }
        )?;
        match &self.keyframes {
            Some(keyframes) => write!(lines, "\n  ffprobe: {keyframes}"),
            None => Ok(()),
        }
    }
}

pub fn make(tools: &Tools, folder: &Path, clip: MeasuringClip) -> Result<Made, Error> {
    fs::create_dir_all(folder).map_err(|source| Error::NoFolder {
        folder: folder.to_path_buf(),
        source,
    })?;
    let path = folder.join(clip.file_name());
    let generated_in = present_or_generated(&path, |unfinished| {
        eprintln!("generating {} ...", unfinished.display());
        let ran = output_of(
            "FFmpeg",
            &tools.ffmpeg,
            &generation_arguments(clip, unfinished),
        )?;
        if ran.status.success() {
            Ok(())
        } else {
            Err(Error::NotGenerated {
                clip: unfinished.to_path_buf(),
                said: complaint_of(&ran),
            })
        }
    })?;
    let unfit = |unfit| Error::Unfit {
        clip: path.clone(),
        unfit,
    };
    let facts = facts_from(&probed(tools, &path, &facts_arguments(&path))?).map_err(unfit)?;
    check_facts(clip, &facts).map_err(unfit)?;
    let keyframes = match clip.frames_between_keyframes() {
        Some(every) => {
            let keyframes =
                keyframes_from(&probed(tools, &path, &packet_arguments(&path))?).map_err(unfit)?;
            check_keyframes(every, &keyframes).map_err(unfit)?;
            Some(keyframes)
        }
        None => None,
    };
    let bytes = fs::metadata(&path)
        .map_err(|source| Error::SizeUnknown {
            clip: path.clone(),
            source,
        })?
        .len();
    Ok(Made {
        clip: path,
        bytes,
        generated_in,
        facts,
        keyframes,
    })
}

fn probed(tools: &Tools, clip: &Path, arguments: &[OsString]) -> Result<String, Error> {
    let ran = output_of("ffprobe", &tools.ffprobe, arguments)?;
    if ran.status.success() {
        Ok(String::from_utf8_lossy(&ran.stdout).into_owned())
    } else {
        Err(Error::NotProbed {
            clip: clip.to_path_buf(),
            said: complaint_of(&ran),
        })
    }
}

fn output_of(name: &'static str, tool: &Path, arguments: &[OsString]) -> Result<Output, Error> {
    without_a_console_window(tool)
        .args(arguments)
        .output()
        .map_err(|source| Error::NotRun { tool: name, source })
}

fn complaint_of(ran: &Output) -> String {
    format!(
        "{}: {}",
        ran.status,
        String::from_utf8_lossy(&ran.stderr).trim()
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Error, Facts, Keyframes, MeasuringClip, Unfit, Video, check_facts, check_keyframes,
        facts_arguments, facts_from, generation_arguments, keyframes_from, packet_arguments,
        present_or_generated,
    };
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    const FIVE_MINUTES_AS_FFPROBE_TELLS_IT: &str = r#"{
        "programs": [],
        "streams": [
            {
                "codec_name": "h264",
                "codec_type": "video",
                "width": 1920,
                "height": 1080,
                "r_frame_rate": "60/1",
                "avg_frame_rate": "60/1",
                "nb_frames": "18000"
            },
            {
                "codec_name": "aac",
                "codec_type": "audio",
                "r_frame_rate": "0/0",
                "avg_frame_rate": "0/0",
                "nb_frames": "14063"
            }
        ],
        "format": {
            "duration": "300.011000"
        }
    }"#;

    fn words(arguments: &[&str]) -> Vec<OsString> {
        arguments.iter().map(OsString::from).collect()
    }

    fn video_of_1080p60_with(frames: u64) -> Video {
        Video {
            codec: "h264".to_owned(),
            width: 1920,
            height: 1080,
            frame_rate: "60/1".to_owned(),
            average_frame_rate: "60/1".to_owned(),
            frames: Some(frames),
        }
    }

    fn five_minutes_as_generated() -> Facts {
        Facts {
            video: Some(video_of_1080p60_with(18_000)),
            has_sound: true,
            length: Duration::from_millis(300_011),
        }
    }

    fn a_minute_as_generated() -> Facts {
        Facts {
            video: Some(video_of_1080p60_with(3_600)),
            has_sound: true,
            length: Duration::from_millis(60_011),
        }
    }

    fn packets_with_keyframes_at(keyframes: &[u64], frames: u64) -> String {
        let packets: Vec<String> = (0..frames)
            .map(|frame| {
                let flags = if keyframes.contains(&frame) {
                    "K__"
                } else {
                    "___"
                };
                format!("{},{flags}", frame * 256)
            })
            .collect();
        packets.join("\n")
    }

    fn empty_folder_for(test: &str) -> PathBuf {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join("test-samples")
            .join(test);
        if folder.exists() {
            fs::remove_dir_all(&folder).unwrap();
        }
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn the_five_minute_clip_is_300_seconds_of_a_moving_pattern_at_1080p60_with_a_tone() {
        assert_eq!(
            generation_arguments(
                MeasuringClip::FiveMinutes,
                Path::new("target/five.unfinished.mp4")
            ),
            words(&[
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=1920x1080:rate=60:duration=300",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=300",
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "target/five.unfinished.mp4",
            ])
        );
    }

    #[test]
    fn the_sparse_keyframe_clip_is_60_seconds_with_a_keyframe_only_every_250_frames() {
        assert_eq!(
            generation_arguments(
                MeasuringClip::SparseKeyframes,
                Path::new("target/sparse.unfinished.mp4")
            ),
            words(&[
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=1920x1080:rate=60:duration=60",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=60",
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-pix_fmt",
                "yuv420p",
                "-g",
                "250",
                "-keyint_min",
                "250",
                "-sc_threshold",
                "0",
                "-c:a",
                "aac",
                "target/sparse.unfinished.mp4",
            ])
        );
    }

    #[test]
    fn the_two_clips_have_names_of_their_own() {
        assert_eq!(
            MeasuringClip::BOTH.map(MeasuringClip::file_name),
            [
                "measuring-1080p60-5-minutes.mp4",
                "measuring-1080p60-60-seconds-keyframe-every-250.mp4"
            ]
        );
    }

    #[test]
    fn only_the_sparse_keyframe_clip_has_its_keyframes_checked() {
        assert_eq!(
            MeasuringClip::BOTH.map(MeasuringClip::frames_between_keyframes),
            [None, Some(250)]
        );
    }

    #[test]
    fn ffprobe_is_asked_for_every_streams_kind_size_rates_and_frames_and_for_the_length() {
        assert_eq!(
            facts_arguments(Path::new("target/five.mp4")),
            words(&[
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type,codec_name,width,height,r_frame_rate,avg_frame_rate,nb_frames:format=duration",
                "-of",
                "json",
                "target/five.mp4",
            ])
        );
    }

    #[test]
    fn ffprobe_is_asked_when_each_packet_of_the_video_is_shown_and_whether_it_is_a_keyframe() {
        assert_eq!(
            packet_arguments(Path::new("target/sparse.mp4")),
            words(&[
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "packet=pts,flags",
                "-of",
                "csv=p=0",
                "target/sparse.mp4",
            ])
        );
    }

    #[test]
    fn the_facts_are_read_from_ffprobes_answer() {
        assert_eq!(
            facts_from(FIVE_MINUTES_AS_FFPROBE_TELLS_IT),
            Ok(five_minutes_as_generated())
        );
    }

    #[test]
    fn an_answer_without_a_video_stream_or_a_sound_stream_says_so() {
        let sound_only = r#"{"streams": [{"codec_name": "aac", "codec_type": "audio"}],
            "format": {"duration": "2.5"}}"#;
        let picture_only = r#"{"streams": [{"codec_name": "h264", "codec_type": "video",
            "width": 320, "height": 240, "r_frame_rate": "30/1", "avg_frame_rate": "30/1"}],
            "format": {"duration": "2.5"}}"#;

        assert_eq!(
            facts_from(sound_only),
            Ok(Facts {
                video: None,
                has_sound: true,
                length: Duration::from_millis(2_500),
            })
        );
        assert_eq!(
            facts_from(picture_only),
            Ok(Facts {
                video: Some(Video {
                    codec: "h264".to_owned(),
                    width: 320,
                    height: 240,
                    frame_rate: "30/1".to_owned(),
                    average_frame_rate: "30/1".to_owned(),
                    frames: None,
                }),
                has_sound: false,
                length: Duration::from_millis(2_500),
            })
        );
    }

    #[test]
    fn an_answer_that_is_not_what_was_asked_for_cannot_be_read() {
        for unreadable in [
            "",
            "not json",
            r#"{"streams": []}"#,
            r#"{"streams": [], "format": {"duration": "long"}}"#,
            r#"{"streams": [], "format": {"duration": "-1"}}"#,
        ] {
            assert!(
                matches!(facts_from(unreadable), Err(Unfit::AnswerUnreadable(_))),
                "{unreadable:?} gave {:?}",
                facts_from(unreadable)
            );
        }
    }

    #[test]
    fn both_clips_pass_as_they_are_generated() {
        assert_eq!(
            check_facts(MeasuringClip::FiveMinutes, &five_minutes_as_generated()),
            Ok(())
        );
        assert_eq!(
            check_facts(MeasuringClip::SparseKeyframes, &a_minute_as_generated()),
            Ok(())
        );
    }

    #[test]
    fn a_clip_of_the_other_length_does_not_pass() {
        assert_eq!(
            check_facts(MeasuringClip::FiveMinutes, &a_minute_as_generated()),
            Err(Unfit::VideoDiffers {
                found: Box::new(video_of_1080p60_with(3_600)),
                expected: Box::new(video_of_1080p60_with(18_000)),
            })
        );
    }

    #[test]
    fn a_clip_at_another_frame_rate_does_not_pass() {
        let mut at_30_frames_a_second = five_minutes_as_generated();
        let mut video = video_of_1080p60_with(18_000);
        video.frame_rate = "30/1".to_owned();
        at_30_frames_a_second.video = Some(video.clone());

        assert_eq!(
            check_facts(MeasuringClip::FiveMinutes, &at_30_frames_a_second),
            Err(Unfit::VideoDiffers {
                found: Box::new(video),
                expected: Box::new(video_of_1080p60_with(18_000)),
            })
        );
    }

    #[test]
    fn a_clip_whose_average_frame_rate_is_not_60_does_not_pass() {
        let mut uneven = five_minutes_as_generated();
        let mut video = video_of_1080p60_with(18_000);
        video.average_frame_rate = "5999/100".to_owned();
        uneven.video = Some(video);

        assert!(matches!(
            check_facts(MeasuringClip::FiveMinutes, &uneven),
            Err(Unfit::VideoDiffers { .. })
        ));
    }

    #[test]
    fn a_clip_without_video_or_without_sound_does_not_pass() {
        let mut without_video = five_minutes_as_generated();
        without_video.video = None;
        let mut without_sound = five_minutes_as_generated();
        without_sound.has_sound = false;

        assert_eq!(
            check_facts(MeasuringClip::FiveMinutes, &without_video),
            Err(Unfit::NoVideo)
        );
        assert_eq!(
            check_facts(MeasuringClip::FiveMinutes, &without_sound),
            Err(Unfit::NoSound)
        );
    }

    #[test]
    fn the_length_may_be_a_tenth_of_a_second_off_and_no_more() {
        let lasting = |milliseconds| {
            let mut facts = five_minutes_as_generated();
            facts.length = Duration::from_millis(milliseconds);
            check_facts(MeasuringClip::FiveMinutes, &facts)
        };

        assert_eq!(lasting(300_000), Ok(()));
        assert_eq!(lasting(300_100), Ok(()));
        assert_eq!(lasting(299_900), Ok(()));
        assert_eq!(
            lasting(300_101),
            Err(Unfit::LengthDiffers {
                found: Duration::from_millis(300_101),
                expected: Duration::from_secs(300),
            })
        );
        assert_eq!(
            lasting(299_899),
            Err(Unfit::LengthDiffers {
                found: Duration::from_millis(299_899),
                expected: Duration::from_secs(300),
            })
        );
    }

    #[test]
    fn keyframes_are_numbered_by_the_order_in_which_the_frames_are_shown() {
        let stored_out_of_order =
            "0,K__\n768,___\n256,___\n512,___\n1024,K__\n1536,___\n1280,___\n";

        assert_eq!(
            keyframes_from(stored_out_of_order),
            Ok(Keyframes {
                frames: 7,
                at: vec![0, 4],
            })
        );
    }

    #[test]
    fn a_packet_line_may_carry_more_than_was_asked_for_and_end_in_a_carriage_return() {
        assert_eq!(
            keyframes_from("0,K__,side\r\n512,___\r\n\r\n"),
            Ok(Keyframes {
                frames: 2,
                at: vec![0],
            })
        );
    }

    #[test]
    fn a_packet_line_without_a_time_or_without_flags_cannot_be_read() {
        assert_eq!(
            keyframes_from("0,K__\nN/A,___\n"),
            Err(Unfit::PacketUnreadable("N/A,___".to_owned()))
        );
        assert_eq!(
            keyframes_from("0,K__\n512\n"),
            Err(Unfit::PacketUnreadable("512".to_owned()))
        );
    }

    #[test]
    fn keyframes_exactly_every_250_frames_pass() {
        let every_250th: Vec<u64> = (0..3_600).step_by(250).collect();
        let keyframes = keyframes_from(&packets_with_keyframes_at(&every_250th, 3_600)).unwrap();

        assert_eq!(keyframes.at.len(), 15);
        assert_eq!(check_keyframes(250, &keyframes), Ok(()));
    }

    #[test]
    fn a_keyframe_one_frame_early_an_extra_one_or_a_missing_one_does_not_pass() {
        let every_250th: Vec<u64> = (0..3_600).step_by(250).collect();
        let mut one_early = every_250th.clone();
        one_early[3] = 749;
        let mut one_extra = every_250th.clone();
        one_extra.push(3_599);
        let mut one_missing = every_250th.clone();
        one_missing.pop();

        for wrong in [one_early, one_extra, one_missing, Vec::new()] {
            let keyframes = Keyframes {
                frames: 3_600,
                at: wrong,
            };
            assert_eq!(
                check_keyframes(250, &keyframes),
                Err(Unfit::KeyframesDiffer {
                    found: keyframes.clone(),
                    every: 250,
                })
            );
        }
    }

    #[test]
    fn the_numbered_clips_keyframes_every_120_frames_do_not_pass_for_every_250() {
        let every_120th: Vec<u64> = (0..3_600).step_by(120).collect();
        let keyframes = keyframes_from(&packets_with_keyframes_at(&every_120th, 3_600)).unwrap();

        assert!(matches!(
            check_keyframes(250, &keyframes),
            Err(Unfit::KeyframesDiffer { every: 250, .. })
        ));
    }

    #[test]
    fn what_was_found_is_told_in_words() {
        assert_eq!(
            video_of_1080p60_with(18_000).to_string(),
            "h264 1920x1080 at 60/1 frames a second (60/1 on average) with 18000 frames"
        );
        let mut uncounted = video_of_1080p60_with(0);
        uncounted.frames = None;
        assert_eq!(
            uncounted.to_string(),
            "h264 1920x1080 at 60/1 frames a second (60/1 on average) with an unknown number of frames"
        );
        assert_eq!(
            Keyframes {
                frames: 600,
                at: vec![0, 250, 500],
            }
            .to_string(),
            "3 keyframes in 600 frames, at frames 0, 250, 500"
        );
    }

    #[test]
    fn of_many_keyframes_only_the_first_twenty_are_named() {
        let told = Keyframes {
            frames: 3_600,
            at: (0..3_600).step_by(120).collect(),
        }
        .to_string();

        assert!(
            told.starts_with("30 keyframes in 3600 frames, at frames 0, 120, 240, "),
            "{told}"
        );
        assert!(told.ends_with(", 2160, 2280 and 10 more"), "{told}");
    }

    #[test]
    fn a_clip_that_does_not_pass_is_named_with_what_is_wrong_and_what_to_do_about_it() {
        let failure = Error::Unfit {
            clip: PathBuf::from("target/sparse.mp4"),
            unfit: Unfit::KeyframesDiffer {
                found: Keyframes {
                    frames: 600,
                    at: vec![0, 120],
                },
                every: 250,
            },
        };

        assert_eq!(
            failure.to_string(),
            "target/sparse.mp4 is not the clip the measuring needs: it has 2 keyframes in 600 \
             frames, at frames 0, 120, where a keyframe exactly every 250 frames is needed; delete \
             it to have it generated again"
        );
    }

    #[test]
    fn a_clip_that_is_already_there_is_not_generated_again() {
        let clip = empty_folder_for("measuring-clip-already-there").join("clip.mp4");
        fs::write(&clip, "generated earlier").unwrap();
        let mut generated = false;

        let took = present_or_generated(&clip, |_unfinished| {
            generated = true;
            Ok(())
        })
        .unwrap();

        assert_eq!(took, None);
        assert!(!generated);
        assert_eq!(fs::read_to_string(&clip).unwrap(), "generated earlier");
    }

    #[test]
    fn a_missing_clip_is_generated_under_another_name_and_renamed_once_complete() {
        let folder = empty_folder_for("measuring-clip-missing");
        let clip = folder.join("clip.mp4");
        let mut written_to = None;

        let took = present_or_generated(&clip, |unfinished| {
            assert!(!clip.exists());
            fs::write(unfinished, "generated now").unwrap();
            written_to = Some(unfinished.to_path_buf());
            Ok(())
        })
        .unwrap();

        assert!(took.is_some());
        assert_eq!(written_to, Some(folder.join("clip.unfinished.mp4")));
        assert_eq!(fs::read_to_string(&clip).unwrap(), "generated now");
        assert!(!folder.join("clip.unfinished.mp4").exists());
    }

    #[test]
    fn a_generation_that_fails_leaves_no_clip_behind() {
        let clip = empty_folder_for("measuring-clip-not-generated").join("clip.mp4");

        let failed = present_or_generated(&clip, |unfinished| {
            fs::write(unfinished, "half a clip").unwrap();
            Err(Error::NotGenerated {
                clip: unfinished.to_path_buf(),
                said: "no space left".to_owned(),
            })
        });

        assert!(
            matches!(&failed, Err(Error::NotGenerated { said, .. }) if said == "no space left"),
            "{failed:?}"
        );
        assert!(!clip.exists());
    }

    #[test]
    fn a_generation_that_writes_nothing_cannot_be_renamed() {
        let clip = empty_folder_for("measuring-clip-not-written").join("clip.mp4");

        let failed = present_or_generated(&clip, |_unfinished| Ok(()));

        assert!(
            matches!(&failed, Err(Error::NotRenamed { clip: named, .. }) if *named == clip),
            "{failed:?}"
        );
    }
}
