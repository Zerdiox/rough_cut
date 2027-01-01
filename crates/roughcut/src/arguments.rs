use crate::measure::{Options, Part};
use crate::sound::Volume;
use rc_tools::ffmpeg::Decoding;
use std::ffi::OsString;
use std::path::PathBuf;

const VOLUME_OPTION: &str = "--volume";
const HARDWARE_DECODING_OPTION: &str = "--hwaccel";
const MEASURE_OPTION: &str = "--measure";
const MAKE_CLIPS_OPTION: &str = "--make-measuring-clips";
const MPV_VERSION_OPTION: &str = "--mpv-version";
const PLAYER_OPTION: &str = "--player";
const PIPE_PLAYER: &str = "pipes";
const LIBMPV_PLAYER: &str = "mpv";

#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    Show(Arguments),
    MakeMeasuringClips,
    MpvVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Player {
    Pipes,
    Mpv,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arguments {
    pub recording: PathBuf,
    pub volume: Volume,
    pub decoding: Decoding,
    pub measuring: Option<Options>,
    pub player: Player,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error(
        "usage: slint-playback <recording> [--volume <0.0..1.0>] [--hwaccel] [--player <pipes|mpv>]\n   \
         or: slint-playback \
         --measure <recording> [--play-seconds <n>] [--starts <n>] [--seeks <n>] [--drag-seconds <n>] \
         [--hwaccel]\n   or: slint-playback --make-measuring-clips\n   or: slint-playback --mpv-version"
    )]
    NoRecording,
    #[error("only one recording can be played, but a second one was given: {0:?}")]
    SecondRecording(OsString),
    #[error("--volume needs a number from 0.0 to 1.0")]
    NoVolume,
    #[error("the volume must be a number from 0.0 to 1.0, not {0:?}")]
    VolumeUnusable(OsString),
    #[error("unknown option {0:?}")]
    UnknownOption(OsString),
    #[error("--measure needs the recording to measure")]
    NoRecordingToMeasure,
    #[error("{0} needs a whole number")]
    NoNumber(&'static str),
    #[error("{option} needs a whole number from 0 to 4294967295, not {given:?}")]
    NumberUnusable {
        option: &'static str,
        given: OsString,
    },
    #[error("{0} can only be given together with --measure")]
    OnlyWhenMeasuring(&'static str),
    #[error("--measure plays without sound, so --volume cannot be given with it")]
    VolumeWhileMeasuring,
    #[error("--make-measuring-clips takes no other argument, but {0:?} was given")]
    MakingClipsTakesNothingElse(OsString),
    #[error("--mpv-version takes no other argument, but {0:?} was given")]
    MpvVersionTakesNothingElse(OsString),
    #[error("--player needs {PIPE_PLAYER} or {LIBMPV_PLAYER}")]
    NoPlayer,
    #[error("the player must be {PIPE_PLAYER} or {LIBMPV_PLAYER}, not {0:?}")]
    PlayerUnknown(OsString),
    #[error(
        "--measure only measures the pipe player so far, so --player mpv cannot be given with it"
    )]
    MeasuringNeedsThePipePlayer,
    #[error("--hwaccel is an option of the pipe player, so --player mpv cannot be given with it")]
    HardwareDecodingNeedsThePipePlayer,
}

pub fn parse(given: impl IntoIterator<Item = OsString>) -> Result<Asked, Error> {
    let given: Vec<OsString> = given.into_iter().collect();
    if given.iter().any(|argument| argument == MAKE_CLIPS_OPTION) {
        return match anything_but(MAKE_CLIPS_OPTION, given) {
            Some(something_else) => Err(Error::MakingClipsTakesNothingElse(something_else)),
            None => Ok(Asked::MakeMeasuringClips),
        };
    }
    if given.iter().any(|argument| argument == MPV_VERSION_OPTION) {
        return match anything_but(MPV_VERSION_OPTION, given) {
            Some(something_else) => Err(Error::MpvVersionTakesNothingElse(something_else)),
            None => Ok(Asked::MpvVersion),
        };
    }
    let mut given = given.into_iter();
    let mut recording = None;
    let mut volume = None;
    let mut decoding = Decoding::Software;
    let mut player = Player::Pipes;
    let mut measured = false;
    let mut options = Options::default();
    let mut first_part_given = None;
    while let Some(argument) = given.next() {
        if argument == VOLUME_OPTION {
            let level = given.next().ok_or(Error::NoVolume)?;
            volume = Some(volume_from(level)?);
        } else if argument == HARDWARE_DECODING_OPTION {
            decoding = Decoding::Hardware;
        } else if argument == PLAYER_OPTION {
            player = player_from(given.next().ok_or(Error::NoPlayer)?)?;
        } else if argument == MEASURE_OPTION {
            let measured_recording = given.next().ok_or(Error::NoRecordingToMeasure)?;
            recording = Some(the_only(recording.is_some(), measured_recording)?);
            measured = true;
        } else if let Some(part) = Part::ALL.into_iter().find(|part| argument == part.option()) {
            let number = given.next().ok_or(Error::NoNumber(part.option()))?;
            options = options.with(part, number_from(part.option(), number)?);
            first_part_given.get_or_insert(part);
        } else if argument.to_string_lossy().starts_with("--") {
            return Err(Error::UnknownOption(argument));
        } else {
            recording = Some(the_only(recording.is_some(), argument)?);
        }
    }
    let recording = recording.ok_or(Error::NoRecording)?;
    match (player, measured, decoding) {
        (Player::Mpv, true, _) => return Err(Error::MeasuringNeedsThePipePlayer),
        (Player::Mpv, false, Decoding::Hardware) => {
            return Err(Error::HardwareDecodingNeedsThePipePlayer);
        }
        (Player::Mpv, false, Decoding::Software) | (Player::Pipes, _, _) => {}
    }
    let (volume, measuring) = match (measured, volume, first_part_given) {
        (true, Some(_), _) => return Err(Error::VolumeWhileMeasuring),
        (true, None, _) => (Volume::SILENT, Some(options)),
        (false, _, Some(part)) => return Err(Error::OnlyWhenMeasuring(part.option())),
        (false, volume, None) => (volume.unwrap_or(Volume::FULL), None),
    };
    Ok(Asked::Show(Arguments {
        recording,
        volume,
        decoding,
        measuring,
        player,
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

fn number_from(option: &'static str, given: OsString) -> Result<u32, Error> {
    match given.to_str().and_then(|number| number.parse().ok()) {
        Some(number) => Ok(number),
        None => Err(Error::NumberUnusable { option, given }),
    }
}

fn player_from(name: OsString) -> Result<Player, Error> {
    if name == PIPE_PLAYER {
        Ok(Player::Pipes)
    } else if name == LIBMPV_PLAYER {
        Ok(Player::Mpv)
    } else {
        Err(Error::PlayerUnknown(name))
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
    use super::{Arguments, Asked, Error, Player, parse};
    use crate::measure::Options;
    use crate::sound::Volume;
    use rc_tools::ffmpeg::Decoding;
    use std::ffi::OsString;
    use std::path::PathBuf;

    fn parsed(given: &[&str]) -> Result<Asked, Error> {
        parse(given.iter().map(OsString::from))
    }

    fn shown(recording: &str, volume: Volume) -> Arguments {
        Arguments {
            recording: PathBuf::from(recording),
            volume,
            decoding: Decoding::Software,
            measuring: None,
            player: Player::Pipes,
        }
    }

    fn measured(recording: &str, options: Options) -> Arguments {
        Arguments {
            recording: PathBuf::from(recording),
            volume: Volume::SILENT,
            decoding: Decoding::Software,
            measuring: Some(options),
            player: Player::Pipes,
        }
    }

    fn shown_by_libmpv(recording: &str, volume: Volume) -> Arguments {
        Arguments {
            player: Player::Mpv,
            ..shown(recording, volume)
        }
    }

    #[test]
    fn a_recording_alone_plays_at_full_volume_decoded_in_software_and_unmeasured() {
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
    fn a_recording_is_needed() {
        assert_eq!(parsed(&[]), Err(Error::NoRecording));
        assert_eq!(parsed(&["--volume", "0.5"]), Err(Error::NoRecording));
        assert_eq!(parsed(&["--hwaccel"]), Err(Error::NoRecording));
    }

    #[test]
    fn a_second_recording_is_refused() {
        assert_eq!(
            parsed(&["a.mp4", "b.mp4"]),
            Err(Error::SecondRecording("b.mp4".into()))
        );
        assert_eq!(
            parsed(&["--measure", "a.mp4", "b.mp4"]),
            Err(Error::SecondRecording("b.mp4".into()))
        );
        assert_eq!(
            parsed(&["b.mp4", "--measure", "a.mp4"]),
            Err(Error::SecondRecording("a.mp4".into()))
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
    fn hardware_decoding_can_be_asked_for_with_or_without_measuring() {
        let mut shown_in_hardware = shown("clip.mp4", Volume::FULL);
        shown_in_hardware.decoding = Decoding::Hardware;
        let mut measured_in_hardware = measured("clip.mp4", Options::default());
        measured_in_hardware.decoding = Decoding::Hardware;

        assert_eq!(
            parsed(&["clip.mp4", "--hwaccel"]),
            Ok(Asked::Show(shown_in_hardware))
        );
        assert_eq!(
            parsed(&["--hwaccel", "--measure", "clip.mp4"]),
            Ok(Asked::Show(measured_in_hardware))
        );
    }

    #[test]
    fn the_pipe_player_shows_the_recording_unless_another_is_asked_for() {
        let by_pipes = Asked::Show(shown("clip.mp4", Volume::FULL));
        assert_eq!(parsed(&["clip.mp4"]), Ok(by_pipes.clone()));
        assert_eq!(parsed(&["clip.mp4", "--player", "pipes"]), Ok(by_pipes));
    }

    #[test]
    fn libmpv_can_be_asked_to_show_the_recording_before_or_after_it_is_named() {
        let by_libmpv = Asked::Show(shown_by_libmpv("clip.mp4", Volume::FULL));
        assert_eq!(
            parsed(&["clip.mp4", "--player", "mpv"]),
            Ok(by_libmpv.clone())
        );
        assert_eq!(parsed(&["--player", "mpv", "clip.mp4"]), Ok(by_libmpv));
    }

    #[test]
    fn libmpv_takes_the_volume_the_pipe_player_takes() {
        assert_eq!(
            parsed(&["clip.mp4", "--player", "mpv", "--volume", "0"]),
            Ok(Asked::Show(shown_by_libmpv("clip.mp4", Volume::SILENT)))
        );
    }

    #[test]
    fn the_player_must_be_one_of_the_two() {
        assert_eq!(parsed(&["clip.mp4", "--player"]), Err(Error::NoPlayer));
        for unknown in ["vlc", "MPV", "", "--volume"] {
            assert_eq!(
                parsed(&["clip.mp4", "--player", unknown]),
                Err(Error::PlayerUnknown(unknown.into()))
            );
        }
    }

    #[test]
    fn the_player_alone_names_no_recording() {
        assert_eq!(parsed(&["--player", "mpv"]), Err(Error::NoRecording));
    }

    #[test]
    fn measuring_is_refused_with_libmpv_because_only_the_pipe_player_is_measured_so_far() {
        assert_eq!(
            parsed(&["--measure", "clip.mp4", "--player", "mpv"]),
            Err(Error::MeasuringNeedsThePipePlayer)
        );
        assert_eq!(
            parsed(&["--player", "mpv", "--measure", "clip.mp4"]),
            Err(Error::MeasuringNeedsThePipePlayer)
        );
        assert_eq!(
            parsed(&["--player", "pipes", "--measure", "clip.mp4"]),
            Ok(Asked::Show(measured("clip.mp4", Options::default())))
        );
    }

    #[test]
    fn hardware_decoding_by_ffmpeg_is_refused_with_libmpv() {
        assert_eq!(
            parsed(&["clip.mp4", "--hwaccel", "--player", "mpv"]),
            Err(Error::HardwareDecodingNeedsThePipePlayer)
        );
        assert_eq!(
            parsed(&["--player", "mpv", "--hwaccel", "clip.mp4"]),
            Err(Error::HardwareDecodingNeedsThePipePlayer)
        );
    }

    #[test]
    fn the_usage_names_the_choice_of_player() {
        let usage = Error::NoRecording.to_string();
        assert!(usage.contains("[--player <pipes|mpv>]"), "{usage}");
    }

    #[test]
    fn measuring_plays_silently_and_by_default_as_long_and_as_often_as_the_thresholds_ask() {
        assert_eq!(
            parsed(&["--measure", "clip.mp4"]),
            Ok(Asked::Show(measured(
                "clip.mp4",
                Options {
                    play_seconds: 300,
                    starts: 20,
                    seeks: 50,
                    drag_seconds: 10,
                }
            )))
        );
    }

    #[test]
    fn each_part_of_the_measuring_can_be_made_shorter_or_left_out() {
        assert_eq!(
            parsed(&[
                "--play-seconds",
                "10",
                "--measure",
                "clip.mp4",
                "--starts",
                "3",
                "--seeks",
                "5",
                "--drag-seconds",
                "0",
            ]),
            Ok(Asked::Show(measured(
                "clip.mp4",
                Options {
                    play_seconds: 10,
                    starts: 3,
                    seeks: 5,
                    drag_seconds: 0,
                }
            )))
        );
    }

    #[test]
    fn measuring_needs_a_recording() {
        assert_eq!(parsed(&["--measure"]), Err(Error::NoRecordingToMeasure));
    }

    #[test]
    fn a_part_of_the_measuring_needs_a_whole_number() {
        for option in ["--play-seconds", "--starts", "--seeks", "--drag-seconds"] {
            assert_eq!(
                parsed(&["--measure", "clip.mp4", option]),
                Err(Error::NoNumber(option))
            );
            for unusable in ["ten", "-1", "1.5", "", "4294967296"] {
                assert_eq!(
                    parsed(&["--measure", "clip.mp4", option, unusable]),
                    Err(Error::NumberUnusable {
                        option,
                        given: unusable.into(),
                    })
                );
            }
        }
    }

    #[test]
    fn a_part_of_the_measuring_is_refused_when_nothing_is_measured() {
        for option in ["--play-seconds", "--starts", "--seeks", "--drag-seconds"] {
            assert_eq!(
                parsed(&["clip.mp4", option, "3"]),
                Err(Error::OnlyWhenMeasuring(option))
            );
        }
    }

    #[test]
    fn a_volume_is_refused_while_measuring() {
        assert_eq!(
            parsed(&["--measure", "clip.mp4", "--volume", "0.5"]),
            Err(Error::VolumeWhileMeasuring)
        );
        assert_eq!(
            parsed(&["--volume", "0", "--measure", "clip.mp4"]),
            Err(Error::VolumeWhileMeasuring)
        );
    }

    #[test]
    fn the_measuring_clips_are_made_when_nothing_else_is_asked() {
        assert_eq!(
            parsed(&["--make-measuring-clips"]),
            Ok(Asked::MakeMeasuringClips)
        );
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
            parsed(&["--hwaccel", "--mpv-version"]),
            Err(Error::MpvVersionTakesNothingElse("--hwaccel".into()))
        );
        assert_eq!(
            parsed(&["--measure", "clip.mp4", "--mpv-version"]),
            Err(Error::MpvVersionTakesNothingElse("--measure".into()))
        );
    }

    #[test]
    fn making_the_measuring_clips_and_printing_the_version_of_libmpv_cannot_be_asked_together() {
        assert_eq!(
            parsed(&["--make-measuring-clips", "--mpv-version"]),
            Err(Error::MakingClipsTakesNothingElse("--mpv-version".into()))
        );
        assert_eq!(
            parsed(&["--mpv-version", "--make-measuring-clips"]),
            Err(Error::MakingClipsTakesNothingElse("--mpv-version".into()))
        );
    }

    #[test]
    fn making_the_measuring_clips_takes_no_other_argument() {
        assert_eq!(
            parsed(&["--make-measuring-clips", "clip.mp4"]),
            Err(Error::MakingClipsTakesNothingElse("clip.mp4".into()))
        );
        assert_eq!(
            parsed(&["--hwaccel", "--make-measuring-clips"]),
            Err(Error::MakingClipsTakesNothingElse("--hwaccel".into()))
        );
        assert_eq!(
            parsed(&["--measure", "clip.mp4", "--make-measuring-clips"]),
            Err(Error::MakingClipsTakesNothingElse("--measure".into()))
        );
    }
}
