use super::commands::property;
use rc_platform::mpv::{self, EndOfFile, Event, PlaylistEntry, PropertyData};
use std::time::Duration;

const YES: &str = "yes";
const NO: &str = "no";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    Started(PlaylistEntry),
    Position(Duration),
    Paused(bool),
    EndReached(bool),
    FramesDropped(u64),
    PlaybackRestarted,
    BeganTheSeeksUpTo(i64),
    Seeking(bool),
    EventsLost,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    ShutDown,
    TheFileFailed(PlaylistEntry, mpv::Error),
    Reported(mpv::Error),
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Unread {
    #[error("{}", super::meaning(.0))]
    Refused(mpv::Error),
    #[error("libmpv answered {0:?}, which is neither {YES} nor {NO}")]
    NeitherYesNorNo(String),
    #[error("libmpv answered {0} seconds, which is no time in a recording")]
    NoTime(f64),
}

pub fn told_by(event: Option<Result<Event, mpv::Error>>) -> Result<Option<News>, Trouble> {
    match event {
        None => Ok(None),
        Some(Ok(Event::Shutdown)) => Err(Trouble::ShutDown),
        Some(Err(reported)) => Err(Trouble::Reported(reported)),
        Some(Ok(Event::EndFile(entry, EndOfFile::Failed(why)))) => {
            Err(Trouble::TheFileFailed(entry, why))
        }
        Some(Ok(Event::StartFile(entry))) => Ok(Some(News::Started(entry))),
        Some(Ok(Event::PlaybackRestart)) => Ok(Some(News::PlaybackRestarted)),
        Some(Ok(Event::QueueOverflow)) => Ok(Some(News::EventsLost)),
        Some(Ok(Event::PropertyChange { name, change })) => Ok(Some(changed(&name, &change))),
        Some(Ok(_)) => Ok(Some(News::Other)),
    }
}

fn changed(name: &str, change: &PropertyData) -> News {
    let told = match (name, change) {
        (property::POSITION, PropertyData::Double(seconds)) => {
            time_of(*seconds).map(News::Position)
        }
        (property::PAUSE, PropertyData::Str(said)) => yes_or_no(said).map(News::Paused),
        (property::END_REACHED, PropertyData::Str(said)) => yes_or_no(said).map(News::EndReached),
        (property::SEEKING, PropertyData::Str(said)) => yes_or_no(said).map(News::Seeking),
        (property::FRAMES_DROPPED, PropertyData::Int64(so_far)) => {
            u64::try_from(*so_far).ok().map(News::FramesDropped)
        }
        (property::NEWEST_SEEK, PropertyData::Int64(newest)) => {
            Some(News::BeganTheSeeksUpTo(*newest))
        }
        _ => None,
    };
    told.unwrap_or(News::Other)
}

pub fn yes_or_no(said: &str) -> Option<bool> {
    match said {
        YES => Some(true),
        NO => Some(false),
        _ => None,
    }
}

pub fn said(yes: bool) -> &'static str {
    if yes { YES } else { NO }
}

pub fn time_of(seconds: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(seconds).ok()
}

#[cfg(test)]
mod tests {
    use super::{News, Trouble, Unread, said, time_of, told_by, yes_or_no};
    use rc_platform::mpv::{self, EndOfFile, PlaylistEntry, code};
    use rc_platform::mpv::{Event, PropertyData};
    use std::time::Duration;

    const AN_ENTRY: PlaylistEntry = PlaylistEntry(3);

    fn told_by_a_change_of(name: &str, change: PropertyData) -> Result<Option<News>, Trouble> {
        told_by(Some(Ok(Event::PropertyChange {
            name: name.to_owned(),
            change,
        })))
    }

    #[test]
    fn no_event_is_no_news() {
        assert_eq!(told_by(None), Ok(None));
    }

    #[test]
    fn a_new_position_is_told_as_a_time_to_the_nanosecond() {
        assert_eq!(
            told_by_a_change_of("time-pos", PropertyData::Double(3422.8194)),
            Ok(Some(News::Position(Duration::new(3422, 819_400_000))))
        );
    }

    #[test]
    fn the_time_libmpv_tells_while_it_seeks_is_the_very_time_it_was_asked_to_seek_to() {
        let asked_as_text: f64 = "3422.802716666".parse().unwrap();

        assert_eq!(
            told_by_a_change_of("time-pos", PropertyData::Double(asked_as_text)),
            Ok(Some(News::Position(Duration::new(3422, 802_716_666))))
        );
    }

    #[test]
    fn a_position_that_is_not_known_or_is_no_time_is_no_position() {
        assert_eq!(
            told_by_a_change_of("time-pos", PropertyData::None),
            Ok(Some(News::Other))
        );
        assert_eq!(
            told_by_a_change_of("time-pos", PropertyData::Double(-1.0)),
            Ok(Some(News::Other))
        );
        assert_eq!(
            told_by_a_change_of("time-pos", PropertyData::Double(f64::NAN)),
            Ok(Some(News::Other))
        );
    }

    #[test]
    fn pausing_and_playing_are_told_from_the_text_libmpv_gives() {
        assert_eq!(
            told_by_a_change_of("pause", PropertyData::Str("yes".to_owned())),
            Ok(Some(News::Paused(true)))
        );
        assert_eq!(
            told_by_a_change_of("pause", PropertyData::Str("no".to_owned())),
            Ok(Some(News::Paused(false)))
        );
    }

    #[test]
    fn reaching_and_leaving_the_end_are_told_from_the_text_libmpv_gives() {
        assert_eq!(
            told_by_a_change_of("eof-reached", PropertyData::Str("yes".to_owned())),
            Ok(Some(News::EndReached(true)))
        );
        assert_eq!(
            told_by_a_change_of("eof-reached", PropertyData::Str("no".to_owned())),
            Ok(Some(News::EndReached(false)))
        );
    }

    #[test]
    fn a_pause_or_an_end_that_is_not_known_or_not_told_as_text_changes_nothing() {
        for name in ["pause", "eof-reached"] {
            assert_eq!(
                told_by_a_change_of(name, PropertyData::None),
                Ok(Some(News::Other))
            );
            assert_eq!(
                told_by_a_change_of(name, PropertyData::Str("maybe".to_owned())),
                Ok(Some(News::Other))
            );
            assert_eq!(
                told_by_a_change_of(name, PropertyData::OfAnotherKind),
                Ok(Some(News::Other))
            );
        }
    }

    #[test]
    fn the_frames_libmpv_dropped_are_told_as_a_count() {
        assert_eq!(
            told_by_a_change_of("frame-drop-count", PropertyData::Int64(7)),
            Ok(Some(News::FramesDropped(7)))
        );
        assert_eq!(
            told_by_a_change_of("frame-drop-count", PropertyData::Int64(0)),
            Ok(Some(News::FramesDropped(0)))
        );
    }

    #[test]
    fn a_count_of_dropped_frames_that_is_not_known_or_below_nothing_changes_nothing() {
        assert_eq!(
            told_by_a_change_of("frame-drop-count", PropertyData::None),
            Ok(Some(News::Other))
        );
        assert_eq!(
            told_by_a_change_of("frame-drop-count", PropertyData::Int64(-1)),
            Ok(Some(News::Other))
        );
    }

    #[test]
    fn the_number_of_the_newest_seek_told_back_says_libmpv_began_the_seeks_up_to_it() {
        assert_eq!(
            told_by_a_change_of("user-data/roughcut-newest-seek", PropertyData::Int64(12)),
            Ok(Some(News::BeganTheSeeksUpTo(12)))
        );
    }

    #[test]
    fn a_number_of_the_newest_seek_that_is_not_there_yet_or_no_whole_number_changes_nothing() {
        assert_eq!(
            told_by_a_change_of("user-data/roughcut-newest-seek", PropertyData::None),
            Ok(Some(News::Other))
        );
        assert_eq!(
            told_by_a_change_of("user-data/roughcut-newest-seek", PropertyData::Double(1.0)),
            Ok(Some(News::Other))
        );
    }

    #[test]
    fn a_change_of_anything_else_changes_nothing() {
        assert_eq!(
            told_by_a_change_of("volume", PropertyData::Double(50.0)),
            Ok(Some(News::Other))
        );
        assert_eq!(
            told_by_a_change_of("pause", PropertyData::Double(1.0)),
            Ok(Some(News::Other))
        );
        assert_eq!(
            told_by_a_change_of("time-pos", PropertyData::Str("12".to_owned())),
            Ok(Some(News::Other))
        );
    }

    #[test]
    fn playback_that_started_again_after_a_seek_or_a_load_is_told() {
        assert_eq!(
            told_by(Some(Ok(Event::PlaybackRestart))),
            Ok(Some(News::PlaybackRestarted))
        );
    }

    #[test]
    fn the_start_of_a_file_is_told_with_its_entry_in_the_playlist() {
        assert_eq!(
            told_by(Some(Ok(Event::StartFile(AN_ENTRY)))),
            Ok(Some(News::Started(AN_ENTRY)))
        );
    }

    #[test]
    fn the_other_events_of_a_file_being_played_change_nothing() {
        assert_eq!(told_by(Some(Ok(Event::FileLoaded))), Ok(Some(News::Other)));
        assert_eq!(told_by(Some(Ok(Event::Seek))), Ok(Some(News::Other)));
        assert_eq!(
            told_by(Some(Ok(Event::EndFile(AN_ENTRY, EndOfFile::ReachedItsEnd)))),
            Ok(Some(News::Other))
        );
    }

    #[test]
    fn libmpv_shutting_down_is_trouble() {
        assert_eq!(told_by(Some(Ok(Event::Shutdown))), Err(Trouble::ShutDown));
    }

    #[test]
    fn an_event_that_carries_an_error_is_trouble_with_that_error() {
        let loading_failed = mpv::Error::Code(code::LOADING_FAILED);

        assert_eq!(
            told_by(Some(Err(loading_failed.clone()))),
            Err(Trouble::Reported(loading_failed))
        );
    }

    #[test]
    fn libmpv_says_yes_or_no_and_is_told_the_same_way() {
        assert_eq!(yes_or_no("yes"), Some(true));
        assert_eq!(yes_or_no("no"), Some(false));
        assert_eq!(yes_or_no(""), None);
        assert_eq!(yes_or_no("Yes"), None);
        assert_eq!(said(true), "yes");
        assert_eq!(said(false), "no");
    }

    #[test]
    fn seconds_from_libmpv_are_a_time_when_they_are_a_number_from_nothing_upwards() {
        assert_eq!(time_of(0.0), Some(Duration::ZERO));
        assert_eq!(
            time_of(6_845.605_433_333_333),
            Some(Duration::new(6845, 605_433_333))
        );
        assert_eq!(time_of(-0.001), None);
        assert_eq!(time_of(f64::INFINITY), None);
        assert_eq!(time_of(f64::NAN), None);
    }

    #[test]
    fn what_could_not_be_read_says_why_in_one_line() {
        assert_eq!(
            Unread::Refused(mpv::Error::Code(code::PROPERTY_UNAVAILABLE)).to_string(),
            "libmpv error -10"
        );
        assert_eq!(
            Unread::NeitherYesNorNo("maybe".to_owned()).to_string(),
            "libmpv answered \"maybe\", which is neither yes nor no"
        );
        assert_eq!(
            Unread::NoTime(-2.5).to_string(),
            "libmpv answered -2.5 seconds, which is no time in a recording"
        );
    }

    #[test]
    fn a_file_that_ended_in_failure_names_its_entry_and_is_told_apart_from_other_failures() {
        let unknown_format = mpv::Error::Code(code::UNKNOWN_FORMAT);

        assert_eq!(
            told_by(Some(Ok(Event::EndFile(
                AN_ENTRY,
                EndOfFile::Failed(unknown_format.clone())
            )))),
            Err(Trouble::TheFileFailed(AN_ENTRY, unknown_format.clone()))
        );
        assert_eq!(
            told_by(Some(Err(unknown_format.clone()))),
            Err(Trouble::Reported(unknown_format))
        );
    }

    #[test]
    fn libmpv_telling_whether_it_seeks_and_that_it_lost_events_are_news() {
        assert_eq!(
            told_by_a_change_of("seeking", PropertyData::Str("no".to_owned())),
            Ok(Some(News::Seeking(false)))
        );
        assert_eq!(
            told_by_a_change_of("seeking", PropertyData::Str("yes".to_owned())),
            Ok(Some(News::Seeking(true)))
        );
        assert_eq!(
            told_by(Some(Ok(Event::QueueOverflow))),
            Ok(Some(News::EventsLost))
        );
    }
}
