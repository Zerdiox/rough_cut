use crate::ffmpeg::{PictureSize, Tools, without_a_console_window};
use rc_player::timing::FrameRate;
use serde::Deserialize;
use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recording {
    pub picture: PictureSize,
    pub frame_rate: FrameRate,
    pub frame_rate_is_constant: bool,
    pub length: Duration,
    pub frame_count: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("ffprobe could not be run: {0}")]
    NotRun(#[from] io::Error),
    #[error("ffprobe could not read the recording: {0}")]
    Refused(String),
    #[error("ffprobe did not answer what was asked: {0}")]
    AnswerUnreadable(#[from] serde_json::Error),
    #[error("the recording has no video")]
    NoVideo,
    #[error("the recording's picture has no size")]
    NoPictureSize,
    #[error("the frame rate {0:?} cannot be used")]
    FrameRateUnusable(String),
    #[error("the length {0:?} cannot be used")]
    LengthUnusable(String),
}

#[derive(Deserialize)]
struct Answer {
    streams: Vec<VideoStream>,
    format: Container,
}

#[derive(Deserialize)]
struct VideoStream {
    width: u32,
    height: u32,
    r_frame_rate: String,
    avg_frame_rate: String,
    nb_frames: Option<String>,
}

#[derive(Deserialize)]
struct Container {
    duration: String,
}

pub fn arguments(recording: &Path) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = [
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height,r_frame_rate,avg_frame_rate,nb_frames:format=duration",
        "-of",
        "json",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    arguments.push(recording.into());
    arguments
}

pub fn parse(answer: &str) -> Result<Recording, Error> {
    let answer: Answer = serde_json::from_str(answer)?;
    let video = answer.streams.first().ok_or(Error::NoVideo)?;
    let frame_rate = FrameRate::parse(&video.r_frame_rate)
        .ok_or_else(|| Error::FrameRateUnusable(video.r_frame_rate.clone()))?;
    let length = length_from(&answer.format.duration)
        .ok_or(Error::LengthUnusable(answer.format.duration))?;
    let counted_by_the_container = video
        .nb_frames
        .as_deref()
        .and_then(|count| count.parse().ok());
    Ok(Recording {
        picture: PictureSize::new(video.width, video.height).ok_or(Error::NoPictureSize)?,
        frame_rate,
        frame_rate_is_constant: FrameRate::parse(&video.avg_frame_rate)
            .is_some_and(|average| average.equals(frame_rate)),
        length,
        frame_count: counted_by_the_container.unwrap_or_else(|| frame_rate.frame_nearest(length)),
    })
}

pub fn probe(tools: &Tools, recording: &Path) -> Result<Recording, Error> {
    let answered = without_a_console_window(&tools.ffprobe)
        .args(arguments(recording))
        .output()?;
    if !answered.status.success() {
        return Err(Error::Refused(
            String::from_utf8_lossy(&answered.stderr).trim().to_owned(),
        ));
    }
    parse(&String::from_utf8_lossy(&answered.stdout))
}

fn length_from(seconds: &str) -> Option<Duration> {
    Duration::try_from_secs_f64(seconds.parse().ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::{Error, Recording, arguments, parse, probe};
    use crate::ffmpeg::PictureSize;
    use crate::sample;
    use rc_player::timing::FrameRate;
    use std::ffi::OsString;
    use std::path::Path;
    use std::time::Duration;

    const EXPORTED_RECORDING: &str = r#"{
        "programs": [],
        "stream_groups": [
            {
                "streams": [
                    {
                        "width": 2720,
                        "height": 1530,
                        "r_frame_rate": "30000/1001",
                        "avg_frame_rate": "30000/1001"
                    }
                ]
            }
        ],
        "streams": [
            {
                "width": 2720,
                "height": 1530,
                "r_frame_rate": "30000/1001",
                "avg_frame_rate": "30000/1001"
            }
        ],
        "format": {
            "duration": "6845.653333"
        }
    }"#;

    fn answer(width: u32, height: u32, rate: &str, average: &str, duration: &str) -> String {
        format!(
            r#"{{"streams": [{{"width": {width}, "height": {height},
                "r_frame_rate": "{rate}", "avg_frame_rate": "{average}"}}],
                "format": {{"duration": "{duration}"}}}}"#
        )
    }

    #[test]
    fn ffprobe_is_asked_for_size_rates_and_length_of_the_first_video_stream() {
        let asked: Vec<OsString> = [
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,r_frame_rate,avg_frame_rate,nb_frames:format=duration",
            "-of",
            "json",
            "E:/clip.mp4",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        assert_eq!(arguments(Path::new("E:/clip.mp4")), asked);
    }

    #[test]
    fn size_rate_and_length_are_read_from_the_answer() {
        assert_eq!(
            parse(EXPORTED_RECORDING).unwrap(),
            Recording {
                picture: PictureSize::new(2720, 1530).unwrap(),
                frame_rate: FrameRate::new(30000, 1001).unwrap(),
                frame_rate_is_constant: true,
                length: Duration::from_micros(6_845_653_333),
                frame_count: 205_164,
            }
        );
    }

    #[test]
    fn two_different_rates_mean_the_frame_rate_is_not_constant() {
        let recording = parse(&answer(1920, 1080, "60/1", "359/6", "10.0")).unwrap();

        assert_eq!(recording.frame_rate, FrameRate::new(60, 1).unwrap());
        assert!(!recording.frame_rate_is_constant);
    }

    #[test]
    fn the_same_rate_written_differently_is_still_constant() {
        let recording = parse(&answer(1920, 1080, "30/1", "60/2", "10.0")).unwrap();

        assert!(recording.frame_rate_is_constant);
    }

    #[test]
    fn an_average_rate_that_is_no_rate_means_not_constant() {
        let recording = parse(&answer(1920, 1080, "25/1", "0/0", "10.0")).unwrap();

        assert!(!recording.frame_rate_is_constant);
    }

    #[test]
    fn the_frame_count_is_the_one_the_container_gives() {
        let counted = r#"{"streams": [{"width": 1920, "height": 1080, "r_frame_rate": "60/1",
            "avg_frame_rate": "60/1", "nb_frames": "3600"}], "format": {"duration": "60.021"}}"#;

        assert_eq!(parse(counted).unwrap().frame_count, 3600);
    }

    #[test]
    fn without_a_usable_frame_count_it_is_estimated_from_the_length() {
        let uncounted = parse(&answer(1920, 1080, "60/1", "60/1", "60.021")).unwrap();
        let count_unknown = r#"{"streams": [{"width": 1920, "height": 1080, "r_frame_rate": "60/1",
            "avg_frame_rate": "60/1", "nb_frames": "N/A"}], "format": {"duration": "60.021"}}"#;

        assert_eq!(uncounted.frame_count, 3601);
        assert_eq!(parse(count_unknown).unwrap().frame_count, 3601);
    }

    #[test]
    fn a_frame_rate_of_nothing_is_refused() {
        assert!(matches!(
            parse(&answer(1920, 1080, "0/0", "0/0", "10.0")),
            Err(Error::FrameRateUnusable(rate)) if rate == "0/0"
        ));
    }

    #[test]
    fn a_picture_without_size_is_refused() {
        assert!(matches!(
            parse(&answer(0, 1080, "30/1", "30/1", "10.0")),
            Err(Error::NoPictureSize)
        ));
    }

    #[test]
    fn a_recording_without_video_is_refused() {
        assert!(matches!(
            parse(r#"{"streams": [], "format": {"duration": "10.0"}}"#),
            Err(Error::NoVideo)
        ));
    }

    #[test]
    fn a_length_that_is_no_time_is_refused() {
        for unusable in ["N/A", "-1.0", "inf"] {
            assert!(matches!(
                parse(&answer(1920, 1080, "30/1", "30/1", unusable)),
                Err(Error::LengthUnusable(length)) if length == unusable
            ));
        }
    }

    #[test]
    fn a_recording_of_no_length_is_read() {
        let recording = parse(&answer(1920, 1080, "30/1", "30/1", "0.000000")).unwrap();

        assert_eq!(recording.length, Duration::ZERO);
        assert_eq!(recording.frame_count, 0);
    }

    #[test]
    fn an_answer_without_what_was_asked_is_refused() {
        assert!(matches!(
            parse(r#"{"streams": [{"width": 1920}], "format": {}}"#),
            Err(Error::AnswerUnreadable(_))
        ));
        assert!(matches!(parse("not json"), Err(Error::AnswerUnreadable(_))));
    }

    #[test]
    fn a_generated_clip_is_probed_with_the_real_ffprobe() {
        let clip = sample::clip("probed", PictureSize::new(320, 240).unwrap(), 30, 1);

        let recording = probe(&sample::tools(), &clip).unwrap();

        assert_eq!(recording.picture, PictureSize::new(320, 240).unwrap());
        assert_eq!(recording.frame_rate, FrameRate::new(30, 1).unwrap());
        assert!(recording.frame_rate_is_constant);
        assert!(recording.length >= Duration::from_millis(950));
        assert!(recording.length <= Duration::from_millis(1100));
        assert_eq!(recording.frame_count, 30);
    }

    #[test]
    fn the_numbered_clip_is_probed_as_3600_frames_at_60_a_second() {
        let recording = probe(&sample::tools(), &sample::numbered_frames_clip()).unwrap();

        assert_eq!(recording.picture, PictureSize::new(1920, 1080).unwrap());
        assert_eq!(recording.frame_rate, FrameRate::new(60, 1).unwrap());
        assert!(recording.frame_rate_is_constant);
        assert_eq!(recording.frame_count, sample::NUMBERED_FRAMES);
    }

    #[test]
    fn a_recording_whose_video_cannot_be_decoded_is_probed_like_any_other() {
        for clip in [
            sample::clip_whose_video_no_decoder_knows("probed-video-no-decoder-knows"),
            sample::clip_whose_video_is_noise_to_its_decoder("probed-video-of-noise"),
        ] {
            let recording = probe(&sample::tools(), &clip).unwrap();

            assert_eq!(recording.picture, PictureSize::new(320, 240).unwrap());
            assert_eq!(recording.frame_rate, FrameRate::new(30, 1).unwrap());
            assert_eq!(recording.frame_count, 60);
        }
    }

    #[test]
    fn a_file_that_is_no_recording_is_refused_by_the_real_ffprobe() {
        let empty = sample::folder().join("empty.mp4");
        std::fs::write(&empty, []).unwrap();

        assert!(matches!(
            probe(&sample::tools(), &empty),
            Err(Error::Refused(_))
        ));
    }
}
