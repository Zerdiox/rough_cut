use crate::Error;
use crate::arrivals::Arrivals;
use crate::clips::Marks;
use crate::coordinator::{
    self, Arrived, Carried, FramesDropped, Libmpv, Recording, Served, ShownFirst, ViewUpdate,
};
use crate::counted::Counted;
use crate::ended::{Closing, Stopped};
use crate::news::Trouble;
use crate::picture;
use crate::timing::Timeline;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

pub trait Playable {
    fn file(&self) -> &Path;
    fn timeline(&self) -> Timeline;
    fn marks_when_opened(&self) -> Marks;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told<'a, R> {
    Opens(&'a R),
    GoesBackTo(&'a R),
    CouldNotBeOpened(&'a R),
    NothingIsOpen,
    Shown(ViewUpdate),
}

#[derive(Debug, Clone, Copy)]
pub struct LastServed {
    pub closing: Closing,
    pub frames_dropped: FramesDropped,
    pub counted: Counted,
}

#[derive(Debug)]
pub struct Finished<W> {
    pub ended: Result<(), W>,
    pub last_served: Option<LastServed>,
}

struct ToServe<R> {
    recording: R,
    marks: Marks,
    shown_first: ShownFirst,
}

impl<R: Playable> ToServe<R> {
    fn newly_opened(recording: R) -> Self {
        Self {
            marks: recording.marks_when_opened(),
            recording,
            shown_first: ShownFirst::ItsFirstFrame,
        }
    }

    fn once_shown(
        recording: R,
        marks: Marks,
        stood_at: Option<Duration>,
        was_to_show_first: ShownFirst,
    ) -> Option<Self> {
        let shown_first = match (stood_at, was_to_show_first) {
            (Some(stood_at), _) => ShownFirst::TheFrameAt(stood_at),
            (None, ShownFirst::TheFrameAt(stood_at_before)) => {
                ShownFirst::TheFrameAt(stood_at_before)
            }
            (None, ShownFirst::ItsFirstFrame) => return None,
        };
        Some(Self {
            recording,
            marks,
            shown_first,
        })
    }

    fn told(&self) -> Told<'_, R> {
        match self.shown_first {
            ShownFirst::ItsFirstFrame => Told::Opens(&self.recording),
            ShownFirst::TheFrameAt(_) => Told::GoesBackTo(&self.recording),
        }
    }
}

pub fn serve_one_after_another<R: Playable, W>(
    libmpv: &impl Libmpv,
    picture_can_be_drawn: &Receiver<Result<(), picture::Error>>,
    arrivals: &Arrivals,
    newest_recording: impl FnMut() -> Option<R>,
    tell: impl FnMut(Told<'_, R>) -> Result<(), W>,
) -> Finished<W> {
    let mut last_served = None;
    let ended = serve_until_the_window_closes(
        libmpv,
        picture_can_be_drawn,
        arrivals,
        newest_recording,
        tell,
        &mut last_served,
    );
    Finished { ended, last_served }
}

fn serve_until_the_window_closes<R: Playable, W>(
    libmpv: &impl Libmpv,
    picture_can_be_drawn: &Receiver<Result<(), picture::Error>>,
    arrivals: &Arrivals,
    mut newest_recording: impl FnMut() -> Option<R>,
    mut tell: impl FnMut(Told<'_, R>) -> Result<(), W>,
    last_served: &mut Option<LastServed>,
) -> Result<(), W> {
    let mut the_first_waits_for_the_picture = Some(picture_can_be_drawn);
    let mut carried_from_one_recording_to_the_next = Carried::default();
    let mut open_before = None;
    let mut next = None;
    loop {
        let Some(to_serve) = next.take().or_else(|| {
            wait_for_a_recording(arrivals, &mut newest_recording).map(ToServe::newly_opened)
        }) else {
            return Ok(());
        };
        tell(to_serve.told())?;
        let ToServe {
            recording,
            marks,
            shown_first,
        } = to_serve;
        let drawn_since_the_first = a_picture_that_can_be_drawn();
        let ran = coordinator::run(
            libmpv,
            Recording {
                file: recording.file(),
                timeline: recording.timeline(),
                marks,
                shown_first,
            },
            the_first_waits_for_the_picture
                .take()
                .unwrap_or(&drawn_since_the_first),
            arrivals,
            &mut carried_from_one_recording_to_the_next,
            &mut newest_recording,
            |update| tell(Told::Shown(update)),
        );
        *last_served = Some(LastServed {
            closing: ran.closing,
            frames_dropped: ran.frames_dropped,
            counted: ran.counted,
        });
        match ran.ended {
            Ok(Served::UntilTheWindowClosed) => return Ok(()),
            Ok(Served::UntilAnotherWasAskedFor(another)) => {
                open_before = ToServe::once_shown(recording, ran.marks, ran.stood_at, shown_first)
                    .or(open_before);
                next = Some(ToServe::newly_opened(another));
            }
            Err(Stopped::Window(unreachable)) => return Err(unreachable),
            Err(Stopped::Playback(unplayed)) => {
                eprintln!("{unplayed}");
                let was_shown = ran.stood_at.is_some();
                let going_back_failed = shown_first != ShownFirst::ItsFirstFrame && !was_shown;
                if !going_back_failed {
                    tell(Told::CouldNotBeOpened(&recording))?;
                }
                next = open_before
                    .take()
                    .filter(|_before| !was_shown && !matches!(unplayed, Error::ShutDown));
                if next.is_none() {
                    tell(Told::NothingIsOpen)?;
                }
            }
        }
    }
}

fn wait_for_a_recording<R>(
    arrivals: &Arrivals,
    mut newest_recording: impl FnMut() -> Option<R>,
) -> Option<R> {
    loop {
        match arrivals.wait_for_the_next() {
            Arrived::Open => {
                if let Some(newest) = newest_recording() {
                    return Some(newest);
                }
            }
            Arrived::Troubled(trouble) => eprintln!(
                "libmpv told of trouble while no recording was open: {}",
                in_words(trouble)
            ),
            Arrived::Asked(_) | Arrived::Heard(_) => {}
            Arrived::TheWindowCloses => return None,
        }
    }
}

fn in_words(trouble: Trouble) -> String {
    match trouble {
        Trouble::ShutDown => Error::ShutDown.to_string(),
        Trouble::TheFileFailed(_, why) | Trouble::Reported(why) => crate::meaning(&why),
    }
}

fn a_picture_that_can_be_drawn() -> Receiver<Result<(), picture::Error>> {
    let (tell, told) = mpsc::sync_channel(1);
    if tell.send(Ok(())).is_err() {
        eprintln!("nobody waits to hear that the picture can be drawn");
    }
    told
}

#[cfg(test)]
mod tests {
    use super::{Finished, Playable, Told, serve_one_after_another};
    use crate::arrivals::{self, WAITING_AT_MOST};
    use crate::asked::{Command, Sought};
    use crate::clips::{Clip, Marks};
    use crate::commands::ToLibmpv;
    use crate::coordinator::{Arrived, Libmpv, ViewUpdate};
    use crate::news::{News, Trouble, Unread};
    use crate::timing::{FrameRate, Timeline};
    use rc_platform::mpv::{self, PlaylistEntry, code};
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::Duration;

    const THE_FIRST: AMinuteOfVideo = AMinuteOfVideo(r"D:\clips\the first.mp4");
    const THE_SECOND: AMinuteOfVideo = AMinuteOfVideo(r"D:\clips\the second.mp4");
    const THE_THIRD: AMinuteOfVideo = AMinuteOfVideo(r"D:\clips\the third.mp4");
    const FRAMES_IN_A_MINUTE: u64 = 1800;
    const FRAMES_A_SECOND: f64 = 30.0;
    const HALF_A_FRAME_BEFORE_50_SECONDS: &str = "49.983333333";

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct AMinuteOfVideo(&'static str);

    impl Playable for AMinuteOfVideo {
        fn file(&self) -> &Path {
            Path::new(self.0)
        }

        fn timeline(&self) -> Timeline {
            Timeline {
                frame_rate: FrameRate::new(30, 1).unwrap(),
                last_frame: FRAMES_IN_A_MINUTE - 1,
            }
        }

        fn marks_when_opened(&self) -> Marks {
            Marks::new(
                Duration::from_secs(60),
                Vec::new(),
                vec![the_clip_ending_at(20)],
            )
        }
    }

    const fn the_clip_ending_at(end: u64) -> Clip {
        Clip {
            marker: Duration::from_secs(15),
            start: Duration::from_secs(10),
            end: Duration::from_secs(end),
        }
    }

    #[derive(Default)]
    struct LibmpvThatLandsAtOnce {
        sent: RefCell<Vec<ToLibmpv>>,
        files_loaded: Cell<i64>,
        stands_at: Cell<Duration>,
    }

    impl LibmpvThatLandsAtOnce {
        fn loads_and_seeks(&self) -> Vec<(&'static str, String)> {
            self.sent
                .borrow()
                .iter()
                .filter_map(|sent| match sent {
                    ToLibmpv::Command { name, arguments } => {
                        Some((*name, arguments.first().cloned().unwrap_or_default()))
                    }
                    _ => None,
                })
                .collect()
        }
    }

    fn the_first_frame_from(seconds: f64) -> Duration {
        Duration::from_secs_f64((seconds * FRAMES_A_SECOND).ceil() / FRAMES_A_SECOND)
    }

    impl Libmpv for LibmpvThatLandsAtOnce {
        fn send(&self, instruction: &ToLibmpv) -> Result<(), mpv::Error> {
            self.sent.borrow_mut().push(instruction.clone());
            if let ToLibmpv::Command { name, arguments } = instruction {
                match *name {
                    "loadfile" => {
                        self.files_loaded.set(self.files_loaded.get() + 1);
                        self.stands_at.set(Duration::ZERO);
                    }
                    "seek" => self
                        .stands_at
                        .set(the_first_frame_from(arguments[0].parse().unwrap())),
                    _ => {}
                }
            }
            Ok(())
        }

        fn is_seeking(&self) -> Result<bool, Unread> {
            Ok(false)
        }

        fn position(&self) -> Result<Duration, Unread> {
            Ok(self.stands_at.get())
        }

        fn entry_it_was_told_to_load(&self) -> Result<PlaylistEntry, Unread> {
            Ok(PlaylistEntry(self.files_loaded.get()))
        }

        fn has_a_picture(&self) -> Result<bool, Unread> {
            Ok(true)
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Seen {
        Opens(AMinuteOfVideo),
        GoesBackTo(AMinuteOfVideo),
        CouldNotBeOpened(AMinuteOfVideo),
        NothingIsOpen,
        Shown(ViewUpdate),
    }

    impl From<Told<'_, AMinuteOfVideo>> for Seen {
        fn from(told: Told<'_, AMinuteOfVideo>) -> Self {
            match told {
                Told::Opens(recording) => Self::Opens(*recording),
                Told::GoesBackTo(recording) => Self::GoesBackTo(*recording),
                Told::CouldNotBeOpened(recording) => Self::CouldNotBeOpened(*recording),
                Told::NothingIsOpen => Self::NothingIsOpen,
                Told::Shown(update) => Self::Shown(update),
            }
        }
    }

    struct Outcome {
        finished: Finished<&'static str>,
        libmpv: LibmpvThatLandsAtOnce,
        seen: Vec<Seen>,
        never_served: Vec<Arrived>,
    }

    impl Outcome {
        fn seen_of_what_is_open(&self) -> Vec<Seen> {
            self.seen
                .iter()
                .filter(|seen| !matches!(seen, Seen::Shown(_)))
                .cloned()
                .collect()
        }

        fn shown_since_it_went_back(&self) -> Vec<ViewUpdate> {
            self.seen
                .iter()
                .skip_while(|seen| !matches!(seen, Seen::GoesBackTo(_)))
                .filter_map(|seen| match seen {
                    Seen::Shown(update) => Some(update.clone()),
                    _ => None,
                })
                .collect()
        }
    }

    enum Happens {
        IsAskedFor(AMinuteOfVideo),
        Arrives(Arrived),
        TheCloseIsTold,
    }

    fn what_happens(happenings: impl IntoIterator<Item = Vec<Happens>>) -> Outcome {
        what_happens_to_a_window_that(happenings, |_seen| Ok(()))
    }

    fn what_happens_to_a_window_that(
        happenings: impl IntoIterator<Item = Vec<Happens>>,
        answers: impl Fn(&Seen) -> Result<(), &'static str>,
    ) -> Outcome {
        let libmpv = LibmpvThatLandsAtOnce::default();
        let (put, close, arrivals) = arrivals::queue();
        let mut asked_for = VecDeque::new();
        for happening in happenings.into_iter().flatten() {
            match happening {
                Happens::IsAskedFor(recording) => {
                    asked_for.push_back(recording);
                    put.try_send(Arrived::Open).unwrap();
                }
                Happens::Arrives(arrived) => put.try_send(arrived).unwrap(),
                Happens::TheCloseIsTold => close.tell(),
            }
        }
        drop((put, close));
        let (tell, picture_can_be_drawn) = mpsc::sync_channel(1);
        tell.send(Ok(())).unwrap();
        let mut seen = Vec::new();
        let finished = serve_one_after_another(
            &libmpv,
            &picture_can_be_drawn,
            &arrivals,
            || asked_for.pop_front(),
            |told| {
                let told = Seen::from(told);
                let answer = answers(&told);
                seen.push(told);
                answer
            },
        );
        Outcome {
            finished,
            libmpv,
            seen,
            never_served: arrivals.queue_for_tests().try_iter().collect(),
        }
    }

    fn asked_for(recording: AMinuteOfVideo) -> Vec<Happens> {
        vec![Happens::IsAskedFor(recording)]
    }

    fn arrives(arrived: Arrived) -> Vec<Happens> {
        vec![Happens::Arrives(arrived)]
    }

    fn the_window_closes() -> Vec<Happens> {
        arrives(Arrived::TheWindowCloses)
    }

    fn its_first_frame_lands(file: i64) -> Vec<Happens> {
        vec![
            Happens::Arrives(Arrived::Heard(News::Started(PlaylistEntry(file)))),
            Happens::Arrives(Arrived::Heard(News::PlaybackRestarted)),
        ]
    }

    fn the_seek_lands(number: i64) -> Vec<Happens> {
        arrives(Arrived::Heard(News::BeganTheSeeksUpTo(number)))
    }

    fn is_sought_to_50_seconds_and_its_clip_dragged_to_30() -> Vec<Happens> {
        let mut happens = arrives(Arrived::Asked(Command::Seek {
            to: Duration::from_secs(50),
            sought: Sought::ToRestThere,
        }));
        happens.extend(the_seek_lands(1));
        happens.extend(arrives(Arrived::Asked(Command::DragClipEnd {
            clip: 0,
            to: Duration::from_secs(30),
        })));
        happens
    }

    fn cannot_be_played(file: i64) -> Vec<Happens> {
        arrives(Arrived::Troubled(Trouble::TheFileFailed(
            PlaylistEntry(file),
            mpv::Error::Code(code::UNKNOWN_FORMAT),
        )))
    }

    fn load(recording: AMinuteOfVideo) -> (&'static str, String) {
        ("loadfile", recording.0.to_owned())
    }

    fn seek(seconds: &str) -> (&'static str, String) {
        ("seek", seconds.to_owned())
    }

    #[test]
    fn a_second_recording_asked_for_is_served_after_the_first() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            its_first_frame_lands(1),
            asked_for(THE_SECOND),
            its_first_frame_lands(2),
            arrives(Arrived::Asked(Command::Play)),
            the_window_closes(),
        ]);

        assert_eq!(outcome.finished.ended, Ok(()));
        assert_eq!(
            outcome.seen_of_what_is_open(),
            [Seen::Opens(THE_FIRST), Seen::Opens(THE_SECOND)]
        );
        assert_eq!(
            outcome.libmpv.loads_and_seeks(),
            [load(THE_FIRST), load(THE_SECOND)]
        );
        assert_eq!(
            outcome.libmpv.sent.borrow().last(),
            Some(&ToLibmpv::Pause(false))
        );
        let counted = outcome.finished.last_served.unwrap().counted.to_string();
        assert!(counted.starts_with("received: play=1 "), "{counted}");
    }

    #[test]
    fn a_third_recording_is_served_as_the_second_was() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            asked_for(THE_SECOND),
            asked_for(THE_THIRD),
            its_first_frame_lands(3),
            arrives(Arrived::Asked(Command::Play)),
            the_window_closes(),
        ]);

        assert_eq!(
            outcome.libmpv.loads_and_seeks(),
            [load(THE_FIRST), load(THE_SECOND), load(THE_THIRD)]
        );
        assert_eq!(
            outcome.libmpv.sent.borrow().last(),
            Some(&ToLibmpv::Pause(false))
        );
    }

    #[test]
    fn the_window_closing_ends_the_loop_while_a_recording_is_served() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            its_first_frame_lands(1),
            the_window_closes(),
            asked_for(THE_SECOND),
        ]);

        assert_eq!(outcome.finished.ended, Ok(()));
        assert!(outcome.finished.last_served.is_some());
        assert_eq!(outcome.seen_of_what_is_open(), [Seen::Opens(THE_FIRST)]);
        assert_eq!(outcome.never_served.len(), 1);
    }

    #[test]
    fn the_window_closing_ends_the_loop_while_nothing_is_open() {
        let outcome = what_happens([
            arrives(Arrived::Asked(Command::Play)),
            the_window_closes(),
            asked_for(THE_FIRST),
        ]);

        assert_eq!(outcome.finished.ended, Ok(()));
        assert!(outcome.finished.last_served.is_none());
        assert_eq!(outcome.seen, []);
        assert_eq!(outcome.libmpv.loads_and_seeks(), []);
    }

    #[test]
    fn a_close_told_while_the_queue_is_full_ends_the_loop_while_nothing_is_open() {
        let mut fill_the_queue = asked_for(THE_FIRST);
        fill_the_queue.resize_with(WAITING_AT_MOST, || {
            Happens::Arrives(Arrived::Asked(Command::Play))
        });

        let outcome = what_happens([fill_the_queue, vec![Happens::TheCloseIsTold]]);

        assert_eq!(outcome.finished.ended, Ok(()));
        assert_eq!(outcome.seen, []);
        assert_eq!(outcome.libmpv.loads_and_seeks(), []);
    }

    #[test]
    fn a_recording_that_fails_with_nothing_before_it_leaves_nothing_open_and_names_the_file() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            cannot_be_played(1),
            asked_for(THE_SECOND),
            its_first_frame_lands(2),
            the_window_closes(),
        ]);

        assert_eq!(outcome.finished.ended, Ok(()));
        assert_eq!(
            outcome.seen_of_what_is_open(),
            [
                Seen::Opens(THE_FIRST),
                Seen::CouldNotBeOpened(THE_FIRST),
                Seen::NothingIsOpen,
                Seen::Opens(THE_SECOND),
            ]
        );
    }

    #[test]
    fn a_recording_that_fails_after_another_brings_that_one_back_where_it_stood_with_its_marks() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            its_first_frame_lands(1),
            is_sought_to_50_seconds_and_its_clip_dragged_to_30(),
            asked_for(THE_SECOND),
            cannot_be_played(2),
            its_first_frame_lands(3),
            the_seek_lands(2),
            the_window_closes(),
        ]);

        assert_eq!(outcome.finished.ended, Ok(()));
        assert_eq!(
            outcome.seen_of_what_is_open(),
            [
                Seen::Opens(THE_FIRST),
                Seen::Opens(THE_SECOND),
                Seen::CouldNotBeOpened(THE_SECOND),
                Seen::GoesBackTo(THE_FIRST),
            ]
        );
        assert_eq!(
            outcome.libmpv.loads_and_seeks(),
            [
                load(THE_FIRST),
                seek(HALF_A_FRAME_BEFORE_50_SECONDS),
                load(THE_SECOND),
                load(THE_FIRST),
                seek(HALF_A_FRAME_BEFORE_50_SECONDS),
            ]
        );
        assert_eq!(
            outcome.shown_since_it_went_back(),
            [
                ViewUpdate::Marks {
                    markers: Vec::new(),
                    clips: vec![the_clip_ending_at(30)],
                },
                ViewUpdate::Transport { playing: false },
                ViewUpdate::Position {
                    time: Duration::from_secs(50),
                    a_newer_one_is_wanted: false,
                },
            ]
        );
    }

    #[test]
    fn a_recording_that_was_shown_and_fails_later_does_not_bring_the_one_before_it_back() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            its_first_frame_lands(1),
            asked_for(THE_SECOND),
            its_first_frame_lands(2),
            cannot_be_played(2),
            the_window_closes(),
        ]);

        assert_eq!(outcome.finished.ended, Ok(()));
        assert_eq!(
            outcome.seen_of_what_is_open(),
            [
                Seen::Opens(THE_FIRST),
                Seen::Opens(THE_SECOND),
                Seen::CouldNotBeOpened(THE_SECOND),
                Seen::NothingIsOpen,
            ]
        );
        assert_eq!(
            outcome.libmpv.loads_and_seeks(),
            [load(THE_FIRST), load(THE_SECOND)]
        );
    }

    #[test]
    fn a_return_that_fails_too_leaves_nothing_open_and_is_not_tried_twice() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            its_first_frame_lands(1),
            asked_for(THE_SECOND),
            cannot_be_played(2),
            cannot_be_played(3),
            asked_for(THE_THIRD),
            cannot_be_played(4),
            the_window_closes(),
        ]);

        assert_eq!(outcome.finished.ended, Ok(()));
        assert_eq!(
            outcome.seen_of_what_is_open(),
            [
                Seen::Opens(THE_FIRST),
                Seen::Opens(THE_SECOND),
                Seen::CouldNotBeOpened(THE_SECOND),
                Seen::GoesBackTo(THE_FIRST),
                Seen::NothingIsOpen,
                Seen::Opens(THE_THIRD),
                Seen::CouldNotBeOpened(THE_THIRD),
                Seen::NothingIsOpen,
            ]
        );
        assert_eq!(
            outcome.libmpv.loads_and_seeks(),
            [
                load(THE_FIRST),
                load(THE_SECOND),
                load(THE_FIRST),
                load(THE_THIRD),
            ]
        );
    }

    #[test]
    fn no_return_is_tried_after_libmpv_shut_down() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            its_first_frame_lands(1),
            asked_for(THE_SECOND),
            arrives(Arrived::Troubled(Trouble::ShutDown)),
            the_window_closes(),
        ]);

        assert_eq!(outcome.finished.ended, Ok(()));
        assert_eq!(
            outcome.seen_of_what_is_open(),
            [
                Seen::Opens(THE_FIRST),
                Seen::Opens(THE_SECOND),
                Seen::CouldNotBeOpened(THE_SECOND),
                Seen::NothingIsOpen,
            ]
        );
        assert_eq!(
            outcome.libmpv.loads_and_seeks(),
            [load(THE_FIRST), load(THE_SECOND)]
        );
    }

    #[test]
    fn a_recording_left_before_its_first_frame_does_not_take_the_place_of_the_one_before_it() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            its_first_frame_lands(1),
            asked_for(THE_SECOND),
            asked_for(THE_THIRD),
            cannot_be_played(3),
            its_first_frame_lands(4),
            the_window_closes(),
        ]);

        assert_eq!(
            outcome.seen_of_what_is_open(),
            [
                Seen::Opens(THE_FIRST),
                Seen::Opens(THE_SECOND),
                Seen::Opens(THE_THIRD),
                Seen::CouldNotBeOpened(THE_THIRD),
                Seen::GoesBackTo(THE_FIRST),
            ]
        );
    }

    #[test]
    fn a_recording_left_before_its_first_frame_with_none_before_it_is_not_gone_back_to() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            asked_for(THE_SECOND),
            cannot_be_played(2),
            the_window_closes(),
        ]);

        assert_eq!(outcome.finished.ended, Ok(()));
        assert_eq!(
            outcome.seen_of_what_is_open(),
            [
                Seen::Opens(THE_FIRST),
                Seen::Opens(THE_SECOND),
                Seen::CouldNotBeOpened(THE_SECOND),
                Seen::NothingIsOpen,
            ]
        );
        assert_eq!(
            outcome.libmpv.loads_and_seeks(),
            [load(THE_FIRST), load(THE_SECOND)]
        );
    }

    #[test]
    fn a_return_left_before_its_frame_landed_still_knows_where_the_recording_stood() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            its_first_frame_lands(1),
            is_sought_to_50_seconds_and_its_clip_dragged_to_30(),
            asked_for(THE_SECOND),
            cannot_be_played(2),
            its_first_frame_lands(3),
            asked_for(THE_THIRD),
            cannot_be_played(4),
            its_first_frame_lands(5),
            the_window_closes(),
        ]);

        assert_eq!(
            outcome.seen_of_what_is_open().last(),
            Some(&Seen::GoesBackTo(THE_FIRST))
        );
        assert_eq!(
            outcome.libmpv.loads_and_seeks().last(),
            Some(&seek(HALF_A_FRAME_BEFORE_50_SECONDS))
        );
    }

    #[test]
    fn a_recording_gone_back_to_that_was_shown_and_fails_later_is_named() {
        let outcome = what_happens([
            asked_for(THE_FIRST),
            its_first_frame_lands(1),
            asked_for(THE_SECOND),
            cannot_be_played(2),
            its_first_frame_lands(3),
            the_seek_lands(1),
            cannot_be_played(3),
            the_window_closes(),
        ]);

        assert!(
            outcome.seen_of_what_is_open().ends_with(&[
                Seen::GoesBackTo(THE_FIRST),
                Seen::CouldNotBeOpened(THE_FIRST),
                Seen::NothingIsOpen,
            ]),
            "{:?}",
            outcome.seen_of_what_is_open()
        );
    }

    #[test]
    fn a_window_that_cannot_be_reached_ends_the_loop_with_what_the_window_said() {
        for unreachable_at in [
            Seen::Opens(THE_FIRST),
            Seen::Shown(ViewUpdate::Transport { playing: false }),
        ] {
            let outcome = what_happens_to_a_window_that(
                [asked_for(THE_FIRST), the_window_closes()],
                |seen| {
                    if *seen == unreachable_at {
                        Err("the window is gone")
                    } else {
                        Ok(())
                    }
                },
            );

            assert_eq!(outcome.finished.ended, Err("the window is gone"));
            assert_eq!(outcome.seen.last(), Some(&unreachable_at));
        }
    }
}
