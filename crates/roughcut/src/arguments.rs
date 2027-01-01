use rc_player::volume::Volume;
use std::ffi::OsString;
use std::path::PathBuf;

const VOLUME_OPTION: &str = "--volume";
const MPV_VERSION_OPTION: &str = "--mpv-version";

#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    Show(Arguments),
    MpvVersion,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arguments {
    pub recording: Option<PathBuf>,
    pub volume: Volume,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("only one recording can be played, but a second one was given: {0:?}")]
    SecondRecording(OsString),
    #[error("--volume needs a number from 0.0 to 1.0")]
    NoVolume,
    #[error("the volume must be a number from 0.0 to 1.0, not {0:?}")]
    VolumeUnusable(OsString),
    #[error("unknown option {0:?}")]
    UnknownOption(OsString),
    #[error("--mpv-version takes no other argument, but {0:?} was given")]
    MpvVersionTakesNothingElse(OsString),
}

pub fn parse(given: impl IntoIterator<Item = OsString>) -> Result<Asked, Error> {
    let given: Vec<OsString> = given.into_iter().collect();
    if given.iter().any(|argument| argument == MPV_VERSION_OPTION) {
        return match anything_but(MPV_VERSION_OPTION, given) {
            Some(something_else) => Err(Error::MpvVersionTakesNothingElse(something_else)),
            None => Ok(Asked::MpvVersion),
        };
    }
    let mut given = given.into_iter();
    let mut recording = None;
    let mut volume = None;
    while let Some(argument) = given.next() {
        if argument == VOLUME_OPTION {
            let level = given.next().ok_or(Error::NoVolume)?;
            volume = Some(volume_from(level)?);
        } else if argument.to_string_lossy().starts_with("--") {
            return Err(Error::UnknownOption(argument));
        } else {
            recording = Some(the_only(recording.is_some(), argument)?);
        }
    }
    Ok(Asked::Show(Arguments {
        recording,
        volume: volume.unwrap_or(Volume::FULL),
    }))
}

fn anything_but(option: &str, given: Vec<OsString>) -> Option<OsString> {
    given.into_iter().find(|argument| argument != option)
}

fn the_only(one_is_given_already: bool, recording: OsString) -> Result<PathBuf, Error> {
    if one_is_given_already {
        Err(Error::SecondRecording(recording))
    } else {
        Ok(PathBuf::from(recording))
    }
}

fn volume_from(level: OsString) -> Result<Volume, Error> {
    let Some(volume) = level
        .to_str()
        .and_then(|level| level.parse().ok())
        .and_then(Volume::new)
    else {
        return Err(Error::VolumeUnusable(level));
    };
    Ok(volume)
}

#[cfg(test)]
mod tests {
    use super::{Arguments, Asked, Error, parse};
    use rc_player::volume::Volume;
    use std::ffi::OsString;
    use std::path::PathBuf;

    fn parsed(given: &[&str]) -> Result<Asked, Error> {
        parse(given.iter().map(OsString::from))
    }

    fn shown(recording: &str, volume: Volume) -> Arguments {
        Arguments {
            recording: Some(PathBuf::from(recording)),
            volume,
        }
    }

    #[test]
    fn a_recording_alone_plays_at_full_volume() {
        assert_eq!(
            parsed(&["clip.mp4"]),
            Ok(Asked::Show(shown("clip.mp4", Volume::FULL)))
        );
    }

    #[test]
    fn the_volume_can_be_given_before_or_after_the_recording() {
        let silent = Asked::Show(shown("clip.mp4", Volume::SILENT));
        assert_eq!(parsed(&["clip.mp4", "--volume", "0"]), Ok(silent.clone()));
        assert_eq!(parsed(&["--volume", "0.0", "clip.mp4"]), Ok(silent));
    }

    #[test]
    fn without_a_recording_the_window_opens_with_nothing_in_it() {
        assert_eq!(
            parsed(&[]),
            Ok(Asked::Show(Arguments {
                recording: None,
                volume: Volume::FULL
            }))
        );
        assert_eq!(
            parsed(&["--volume", "0.5"]),
            Ok(Asked::Show(Arguments {
                recording: None,
                volume: Volume::new(0.5).unwrap()
            }))
        );
    }

    #[test]
    fn a_second_recording_is_refused() {
        assert_eq!(
            parsed(&["a.mp4", "b.mp4"]),
            Err(Error::SecondRecording("b.mp4".into()))
        );
    }

    #[test]
    fn the_volume_must_be_a_number_from_zero_to_one() {
        assert_eq!(parsed(&["a.mp4", "--volume"]), Err(Error::NoVolume));
        for unusable in ["loud", "1.5", "-0.1", "NaN", "inf"] {
            assert_eq!(
                parsed(&["a.mp4", "--volume", unusable]),
                Err(Error::VolumeUnusable(unusable.into()))
            );
        }
    }

    #[test]
    fn an_unknown_option_is_refused() {
        assert_eq!(
            parsed(&["a.mp4", "--loud"]),
            Err(Error::UnknownOption("--loud".into()))
        );
    }

    #[test]
    fn the_choices_of_the_pipe_player_are_unknown_options_now() {
        for gone in [
            "--player",
            "--hwaccel",
            "--measure",
            "--make-measuring-clips",
        ] {
            assert_eq!(
                parsed(&["a.mp4", gone]),
                Err(Error::UnknownOption(gone.into()))
            );
        }
    }

    #[test]
    fn the_version_of_libmpv_is_printed_when_nothing_else_is_asked() {
        assert_eq!(parsed(&["--mpv-version"]), Ok(Asked::MpvVersion));
    }

    #[test]
    fn printing_the_version_of_libmpv_takes_no_other_argument() {
        assert_eq!(
            parsed(&["--mpv-version", "clip.mp4"]),
            Err(Error::MpvVersionTakesNothingElse("clip.mp4".into()))
        );
        assert_eq!(
            parsed(&["--volume", "--mpv-version"]),
            Err(Error::MpvVersionTakesNothingElse("--volume".into()))
        );
    }
}
