use rc_platform::mpv::Format;
use std::path::{Path, PathBuf};

pub mod property {
    pub const POSITION: &str = "time-pos";
    pub const PAUSE: &str = "pause";
    pub const END_REACHED: &str = "eof-reached";
    pub const FRAMES_DROPPED: &str = "frame-drop-count";
    pub const SEEKING: &str = "seeking";
    pub const ENTRY_JUST_LOADED: &str = "playlist/0/id";
    pub const WIDTH_OF_THE_DECODED_PICTURE: &str = "video-dec-params/w";
    pub const NEWEST_SEEK: &str = "user-data/roughcut-newest-seek";
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToLibmpv {
    Pause(bool),
    Command {
        name: &'static str,
        arguments: Vec<String>,
    },
    Observe(Observation),
    NumberTheNewestSeek(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    pub property: &'static str,
    pub told_as: Format,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("libmpv takes names as UTF-8, which the name of {} is not", .0.display())]
pub struct NameNotUtf8(pub PathBuf);

pub fn to_load(recording: &Path) -> Result<ToLibmpv, NameNotUtf8> {
    let name = recording
        .to_str()
        .ok_or_else(|| NameNotUtf8(recording.to_path_buf()))?;
    Ok(ToLibmpv::Command {
        name: "loadfile",
        arguments: vec![name.to_owned()],
    })
}

pub fn to_unload() -> ToLibmpv {
    ToLibmpv::Command {
        name: "stop",
        arguments: Vec::new(),
    }
}

pub fn to_quit() -> ToLibmpv {
    ToLibmpv::Command {
        name: "quit",
        arguments: Vec::new(),
    }
}

pub fn observations_the_window_needs() -> [Observation; 6] {
    let told_as = |property, told_as| Observation { property, told_as };
    [
        told_as(property::POSITION, Format::Double),
        told_as(property::PAUSE, Format::String),
        told_as(property::END_REACHED, Format::String),
        told_as(property::FRAMES_DROPPED, Format::Int64),
        told_as(property::NEWEST_SEEK, Format::Int64),
        told_as(property::SEEKING, Format::String),
    ]
}

pub mod transport {
    use super::ToLibmpv;
    use std::time::Duration;

    const EXACTLY: &str = "absolute+exact";
    const TO_A_KEYFRAME: &str = "absolute+keyframes";
    const ONE_FRAME_FORWARD: &str = "1";
    const ONE_FRAME_BACK: &str = "-1";
    const BY_SEEKING: &str = "seek";

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Transport {
        Play,
        Pause,
        SeekExactly(Duration),
        SeekFast(Duration),
        StepForward,
        StepBack,
    }

    pub fn for_transport(asked: Transport) -> ToLibmpv {
        match asked {
            Transport::Play => ToLibmpv::Pause(false),
            Transport::Pause => ToLibmpv::Pause(true),
            Transport::SeekExactly(to) => seek(to, EXACTLY),
            Transport::SeekFast(to) => seek(to, TO_A_KEYFRAME),
            Transport::StepForward => step(ONE_FRAME_FORWARD),
            Transport::StepBack => step(ONE_FRAME_BACK),
        }
    }

    fn seek(to: Duration, how: &str) -> ToLibmpv {
        ToLibmpv::Command {
            name: "seek",
            arguments: vec![seconds_to_the_nanosecond(to), how.to_owned()],
        }
    }

    fn step(frames: &str) -> ToLibmpv {
        ToLibmpv::Command {
            name: "frame-step",
            arguments: vec![frames.to_owned(), BY_SEEKING.to_owned()],
        }
    }

    fn seconds_to_the_nanosecond(time: Duration) -> String {
        format!("{}.{:09}", time.as_secs(), time.subsec_nanos())
    }
}

#[cfg(test)]
mod tests {
    use super::transport::{Transport, for_transport};
    use super::{
        NameNotUtf8, Observation, ToLibmpv, observations_the_window_needs, to_load, to_quit,
        to_unload,
    };
    use rc_platform::mpv::Format;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    const HALF_OF_A_SURROGATE_PAIR: u16 = 0xD800;

    fn command(name: &'static str, arguments: &[&str]) -> ToLibmpv {
        ToLibmpv::Command {
            name,
            arguments: arguments
                .iter()
                .map(|argument| (*argument).to_owned())
                .collect(),
        }
    }

    #[test]
    fn play_and_pause_set_the_pause_of_libmpv() {
        assert_eq!(for_transport(Transport::Play), ToLibmpv::Pause(false));
        assert_eq!(for_transport(Transport::Pause), ToLibmpv::Pause(true));
    }

    #[test]
    fn an_exact_seek_goes_to_the_time_itself() {
        assert_eq!(
            for_transport(Transport::SeekExactly(Duration::from_micros(3_422_826_500))),
            command("seek", &["3422.826500000", "absolute+exact"])
        );
    }

    #[test]
    fn a_fast_seek_goes_to_a_keyframe_near_the_time() {
        assert_eq!(
            for_transport(Transport::SeekFast(Duration::from_micros(3_422_826_500))),
            command("seek", &["3422.826500000", "absolute+keyframes"])
        );
    }

    #[test]
    fn a_seek_names_its_time_in_seconds_to_the_nanosecond() {
        assert_eq!(
            for_transport(Transport::SeekExactly(Duration::ZERO)),
            command("seek", &["0.000000000", "absolute+exact"])
        );
        assert_eq!(
            for_transport(Transport::SeekExactly(Duration::new(7, 1))),
            command("seek", &["7.000000001", "absolute+exact"])
        );
        assert_eq!(
            for_transport(Transport::SeekFast(Duration::new(86_400, 999_999_999))),
            command("seek", &["86400.999999999", "absolute+keyframes"])
        );
    }

    #[test]
    fn a_step_goes_one_frame_forward_or_back_by_seeking() {
        assert_eq!(
            for_transport(Transport::StepForward),
            command("frame-step", &["1", "seek"])
        );
        assert_eq!(
            for_transport(Transport::StepBack),
            command("frame-step", &["-1", "seek"])
        );
    }

    #[test]
    fn a_recording_is_loaded_by_its_name() {
        assert_eq!(
            to_load(Path::new(r"E:\Training\Output\Untitled.mp4")),
            Ok(command("loadfile", &[r"E:\Training\Output\Untitled.mp4"]))
        );
    }

    #[test]
    fn a_recording_whose_name_is_not_utf_8_is_not_loaded() {
        let name = PathBuf::from(OsString::from_wide(&[
            u16::from(b'a'),
            HALF_OF_A_SURROGATE_PAIR,
            u16::from(b'.'),
        ]));

        assert_eq!(to_load(&name), Err(NameNotUtf8(name)));
    }

    #[test]
    fn libmpv_is_asked_to_tell_the_position_and_the_dropped_frames_as_numbers() {
        let observed = observations_the_window_needs();

        assert!(observed.contains(&Observation {
            property: "time-pos",
            told_as: Format::Double,
        }));
        assert!(observed.contains(&Observation {
            property: "frame-drop-count",
            told_as: Format::Int64,
        }));
    }

    #[test]
    fn pausing_and_reaching_the_end_are_asked_for_as_text_and_never_as_a_flag() {
        let observed = observations_the_window_needs();

        assert!(observed.contains(&Observation {
            property: "pause",
            told_as: Format::String,
        }));
        assert!(observed.contains(&Observation {
            property: "eof-reached",
            told_as: Format::String,
        }));
        assert!(observed.contains(&Observation {
            property: "seeking",
            told_as: Format::String,
        }));
        assert_eq!(observed.len(), 6);
    }

    #[test]
    fn libmpv_is_asked_to_tell_the_number_of_the_newest_seek_back_as_a_whole_number() {
        assert!(observations_the_window_needs().contains(&Observation {
            property: "user-data/roughcut-newest-seek",
            told_as: Format::Int64,
        }));
    }

    #[test]
    fn a_recording_is_unloaded_by_stopping_it() {
        assert_eq!(to_unload(), command("stop", &[]));
    }

    #[test]
    fn libmpv_is_told_to_quit_without_an_exit_code() {
        assert_eq!(to_quit(), command("quit", &[]));
    }
}
