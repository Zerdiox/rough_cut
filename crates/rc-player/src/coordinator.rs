use super::Error;
use super::arrivals::Arrivals;
use super::commands::transport::{Transport, for_transport};
use super::commands::{self, ToLibmpv};
use super::counted::Counted;
use super::news::{News, Trouble, Unread};
use super::picture;
use crate::asked::{Command, Sought};
use crate::clips::{Clip, Marker, Marks};
use crate::ended::{Closing, Stopped};
use crate::timing::Timeline;
use rc_platform::mpv::{self, PlaylistEntry};
use std::fmt;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const FIRST_FRAME: u64 = 0;
const NOT_KNOWN: &str = "unknown";

pub trait Libmpv {
    fn send(&self, instruction: &ToLibmpv) -> Result<(), mpv::Error>;
    fn is_seeking(&self) -> Result<bool, Unread>;
    fn position(&self) -> Result<Duration, Unread>;
    fn entry_it_was_told_to_load(&self) -> Result<PlaylistEntry, Unread>;
    fn has_a_picture(&self) -> Result<bool, Unread>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Arrived {
    Open,
    Asked(Command),
    Heard(News),
    Troubled(Trouble),
    TheWindowCloses,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Served<R> {
    UntilTheWindowClosed,
    UntilAnotherWasAskedFor(R),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ShownFirst {
    #[default]
    ItsFirstFrame,
    TheFrameAt(Duration),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewUpdate {
    Transport {
        playing: bool,
    },
    Position {
        time: Duration,
        a_newer_one_is_wanted: bool,
    },
    SeekTaken,
    Marks {
        markers: Vec<Marker>,
        clips: Vec<Clip>,
    },
    ClipDragged {
        clip: usize,
        now: Option<Clip>,
    },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FramesDropped(pub Option<u64>);

impl fmt::Display for FramesDropped {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        line.write_str("mpv_dropped=")?;
        match self.0 {
            Some(dropped) => write!(line, "{dropped}"),
            None => line.write_str(NOT_KNOWN),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Carried {
    seeks_numbered: i64,
    libmpv_tells_of_changes: bool,
}

#[derive(Debug)]
pub struct Ran<R, W> {
    pub ended: Result<Served<R>, Stopped<Error, W>>,
    pub stood_at: Option<Duration>,
    pub marks: Marks,
    pub frames_dropped: FramesDropped,
    pub counted: Counted,
    pub closing: Closing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnItsWay {
    TheRecording,
    TheFrameToShowFirst { to: Duration },
    AFastSeek { to: Duration },
    AnExactSeek { to: Duration },
    AStep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loading {
    Asked,
    NotAskedBecauseTheWindowClosedUnpainted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItsStart {
    Awaited(PlaylistEntry),
    Heard(PlaylistEntry),
    AwaitedWithoutKnowingItsEntry,
    TakenWithoutKnowingItsEntry,
}

impl ItsStart {
    fn was_heard(self) -> bool {
        match self {
            Self::Heard(_) | Self::TakenWithoutKnowingItsEntry => true,
            Self::Awaited(_) | Self::AwaitedWithoutKnowingItsEntry => false,
        }
    }

    fn once_started(self, entry: PlaylistEntry) -> Self {
        match self {
            Self::Awaited(its_own) if its_own == entry => Self::Heard(its_own),
            Self::AwaitedWithoutKnowingItsEntry => Self::TakenWithoutKnowingItsEntry,
            Self::Awaited(_) | Self::Heard(_) | Self::TakenWithoutKnowingItsEntry => self,
        }
    }

    fn may_be_of(self, entry: PlaylistEntry) -> bool {
        match self {
            Self::Awaited(its_own) | Self::Heard(its_own) => its_own == entry,
            Self::AwaitedWithoutKnowingItsEntry | Self::TakenWithoutKnowingItsEntry => true,
        }
    }
}

struct Coordinator<'a, P, Show> {
    libmpv: &'a P,
    recording: &'a Path,
    timeline: Timeline,
    marks: Marks,
    shown_first: ShownFirst,
    show: Show,
    its_start: ItsStart,
    on_its_way: Option<OnItsWay>,
    steps_waiting: i32,
    position: Option<Duration>,
    paused: Option<bool>,
    end_reached: bool,
    time_sought_that_libmpv_may_still_tell: Option<Duration>,
    frames_dropped: Option<u64>,
    counted: Counted,
    seeks_numbered: i64,
    libmpv_tells_of_changes: bool,
    newest_seek_libmpv_has_not_begun: Option<i64>,
}

impl<'a, P, W, Show> Coordinator<'a, P, Show>
where
    P: Libmpv,
    Show: FnMut(ViewUpdate) -> Result<(), W>,
{
    fn new(
        libmpv: &'a P,
        recording: &'a Path,
        timeline: Timeline,
        marks: Marks,
        show: Show,
    ) -> Self {
        Self {
            libmpv,
            recording,
            timeline,
            marks,
            shown_first: ShownFirst::default(),
            show,
            its_start: ItsStart::AwaitedWithoutKnowingItsEntry,
            on_its_way: None,
            steps_waiting: 0,
            position: None,
            paused: None,
            end_reached: false,
            time_sought_that_libmpv_may_still_tell: None,
            frames_dropped: None,
            counted: Counted::default(),
            seeks_numbered: 0,
            libmpv_tells_of_changes: false,
            newest_seek_libmpv_has_not_begun: None,
        }
    }

    fn carrying_on(mut self, carried: &Carried) -> Self {
        self.seeks_numbered = carried.seeks_numbered;
        self.libmpv_tells_of_changes = carried.libmpv_tells_of_changes;
        self
    }

    fn showing_first(mut self, shown_first: ShownFirst) -> Self {
        self.shown_first = shown_first;
        self
    }

    fn show_the_marks(&mut self) -> Result<(), Stopped<Error, W>> {
        (self.show)(ViewUpdate::Marks {
            markers: self.marks.markers().to_vec(),
            clips: self.marks.clips().to_vec(),
        })
        .map_err(Stopped::Window)
    }

    fn load_once_the_picture_can_be_drawn(
        &mut self,
        picture_can_be_drawn: &Receiver<Result<(), picture::Error>>,
    ) -> Result<Loading, Stopped<Error, W>> {
        match picture_can_be_drawn.recv() {
            Ok(Ok(())) => {}
            Ok(Err(undrawable)) => return Err(Stopped::Playback(undrawable.into())),
            Err(_window_closed_before_it_was_painted) => {
                return Ok(Loading::NotAskedBecauseTheWindowClosedUnpainted);
            }
        }
        self.ask_to_be_told_of_changes()
            .map_err(Stopped::Playback)?;
        let load = commands::to_load(self.recording)
            .map_err(|unnameable| Stopped::Playback(unnameable.into()))?;
        self.pause_whatever_plays()?;
        self.libmpv.send(&load).map_err(|why| {
            Stopped::Playback(Error::LoadNotAsked {
                recording: self.recording.to_path_buf(),
                why,
            })
        })?;
        self.its_start = self.start_to_wait_for();
        self.on_its_way = Some(OnItsWay::TheRecording);
        Ok(Loading::Asked)
    }

    fn start_to_wait_for(&self) -> ItsStart {
        match self.libmpv.entry_it_was_told_to_load() {
            Ok(entry) => ItsStart::Awaited(entry),
            Err(unread) => {
                eprintln!(
                    "libmpv did not tell which entry of its playlist the recording is, so the \
                     first one it starts is taken for it: {unread}"
                );
                ItsStart::AwaitedWithoutKnowingItsEntry
            }
        }
    }

    fn ask_to_be_told_of_changes(&mut self) -> Result<(), Error> {
        if self.libmpv_tells_of_changes {
            return Ok(());
        }
        for observation in commands::observations_the_window_needs() {
            self.libmpv
                .send(&ToLibmpv::Observe(observation))
                .map_err(|why| Error::NotObserved {
                    property: observation.property,
                    why,
                })?;
        }
        self.libmpv_tells_of_changes = true;
        Ok(())
    }

    fn pause_whatever_plays(&mut self) -> Result<(), Stopped<Error, W>> {
        self.libmpv
            .send(&for_transport(Transport::Pause))
            .map_err(|why| {
                Stopped::Playback(Error::NotPaused {
                    recording: self.recording.to_path_buf(),
                    why,
                })
            })?;
        self.paused = Some(true);
        (self.show)(ViewUpdate::Transport { playing: false }).map_err(Stopped::Window)
    }

    fn serve<R>(
        &mut self,
        arrivals: &Arrivals,
        mut newest_recording: impl FnMut() -> Option<R>,
    ) -> Result<Served<R>, Stopped<Error, W>> {
        loop {
            match arrivals.wait_for_the_next() {
                Arrived::Asked(command) => self.handle(command)?,
                Arrived::Heard(news) => self.hear(news)?,
                Arrived::Troubled(trouble) => {
                    if let Some(failure) = self.failure_told_by(trouble) {
                        return Err(Stopped::Playback(failure));
                    }
                }
                Arrived::Open => {
                    if let Some(another) = newest_recording() {
                        return Ok(Served::UntilAnotherWasAskedFor(another));
                    }
                }
                Arrived::TheWindowCloses => {
                    return Ok(Served::UntilTheWindowClosed);
                }
            }
        }
    }

    fn failure_told_by(&self, trouble: Trouble) -> Option<Error> {
        match trouble {
            Trouble::ShutDown => Some(Error::ShutDown),
            Trouble::TheFileFailed(entry, why) if self.its_start.may_be_of(entry) => {
                Some(Error::RecordingRefused {
                    recording: self.recording.to_path_buf(),
                    why,
                })
            }
            Trouble::TheFileFailed(_an_earlier_entry, why) => {
                eprintln!(
                    "libmpv could not show the file of an earlier recording, which does not stop \
                     this one: {}",
                    super::meaning(&why)
                );
                None
            }
            Trouble::Reported(why) => Some(Error::Reported(why)),
        }
    }

    fn is_about_an_earlier_recording(&self, news: News) -> bool {
        match news {
            News::Position(_)
            | News::EndReached(_)
            | News::PlaybackRestarted
            | News::BeganTheSeeksUpTo(_)
            | News::Seeking(_) => !self.its_start.was_heard(),
            News::Started(_)
            | News::Paused(_)
            | News::FramesDropped(_)
            | News::EventsLost
            | News::Other => false,
        }
    }

    fn hear(&mut self, news: News) -> Result<(), Stopped<Error, W>> {
        if self.is_about_an_earlier_recording(news) {
            return Ok(());
        }
        match news {
            News::Started(entry) => {
                self.its_start = self.its_start.once_started(entry);
                Ok(())
            }
            News::Paused(paused) => {
                self.paused = Some(paused);
                (self.show)(ViewUpdate::Transport { playing: !paused }).map_err(Stopped::Window)
            }
            News::EndReached(reached) => {
                self.end_reached = reached;
                Ok(())
            }
            News::FramesDropped(so_far) => {
                self.frames_dropped = Some(so_far);
                Ok(())
            }
            News::Position(time) => self.hear_of_a_position(time),
            News::PlaybackRestarted => self.hear_of_a_restart(),
            News::BeganTheSeeksUpTo(newest) => self.hear_that_libmpv_began_the_seeks_up_to(newest),
            News::Seeking(false) => self.hear_that_libmpv_seeks_no_more(),
            News::EventsLost => self.hear_that_libmpv_lost_events(),
            News::Seeking(true) | News::Other => Ok(()),
        }
    }

    fn hear_of_a_position(&mut self, time: Duration) -> Result<(), Stopped<Error, W>> {
        match self.on_its_way {
            None => {
                if self.time_sought_that_libmpv_may_still_tell.take() == Some(time) {
                    return Ok(());
                }
                let now = self.where_libmpv_stands_now_if_it_rests().unwrap_or(time);
                self.position = Some(now);
                self.show_the_position(now, false)
            }
            Some(OnItsWay::AFastSeek { .. }) => self.show_the_position(time, true),
            Some(
                OnItsWay::TheRecording
                | OnItsWay::TheFrameToShowFirst { .. }
                | OnItsWay::AnExactSeek { .. }
                | OnItsWay::AStep,
            ) => Ok(()),
        }
    }

    fn where_libmpv_stands_now_if_it_rests(&self) -> Option<Duration> {
        if self.paused != Some(true) {
            return None;
        }
        self.libmpv.position().ok()
    }

    fn a_seek_or_a_step_is_on_its_way(&self) -> bool {
        matches!(
            self.on_its_way,
            Some(
                OnItsWay::TheFrameToShowFirst { .. }
                    | OnItsWay::AFastSeek { .. }
                    | OnItsWay::AnExactSeek { .. }
                    | OnItsWay::AStep
            )
        )
    }

    fn no_frame_of_the_recording_was_shown_yet(&self) -> bool {
        matches!(
            self.on_its_way,
            Some(OnItsWay::TheRecording | OnItsWay::TheFrameToShowFirst { .. })
        )
    }

    fn hear_that_libmpv_seeks_no_more(&mut self) -> Result<(), Stopped<Error, W>> {
        if !self.a_seek_or_a_step_is_on_its_way() || self.newest_seek_libmpv_has_not_begun.is_some()
        {
            return Ok(());
        }
        self.see_whether_what_was_on_its_way_has_landed()
    }

    fn hear_that_libmpv_lost_events(&mut self) -> Result<(), Stopped<Error, W>> {
        eprintln!(
            "libmpv lost events because they were not read fast enough, so what is on its way \
             is looked at again"
        );
        if !self.a_seek_or_a_step_is_on_its_way() {
            return Ok(());
        }
        self.newest_seek_libmpv_has_not_begun = None;
        self.see_whether_what_was_on_its_way_has_landed()
    }

    fn hear_of_a_restart(&mut self) -> Result<(), Stopped<Error, W>> {
        if self.newest_seek_libmpv_has_not_begun.is_some() {
            return Ok(());
        }
        self.see_whether_what_was_on_its_way_has_landed()
    }

    fn hear_that_libmpv_began_the_seeks_up_to(
        &mut self,
        newest: i64,
    ) -> Result<(), Stopped<Error, W>> {
        if self.newest_seek_libmpv_has_not_begun != Some(newest) {
            return Ok(());
        }
        self.newest_seek_libmpv_has_not_begun = None;
        if self.on_its_way.is_none() {
            return Ok(());
        }
        self.see_whether_what_was_on_its_way_has_landed()
    }

    fn see_whether_what_was_on_its_way_has_landed(&mut self) -> Result<(), Stopped<Error, W>> {
        match self.libmpv.is_seeking() {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(unread) => eprintln!("libmpv did not tell whether it is still seeking: {unread}"),
        }
        let landed = self.on_its_way.take();
        if landed == Some(OnItsWay::TheRecording) {
            self.stop_if_libmpv_has_no_picture()?;
            if self.goes_on_to_the_frame_to_show_first() {
                return Ok(());
            }
        }
        self.time_sought_that_libmpv_may_still_tell = match landed {
            Some(
                OnItsWay::TheFrameToShowFirst { to }
                | OnItsWay::AFastSeek { to }
                | OnItsWay::AnExactSeek { to },
            ) => Some(to),
            Some(OnItsWay::TheRecording | OnItsWay::AStep) | None => None,
        };
        match self.libmpv.position() {
            Ok(position) => {
                self.position = Some(position);
                self.show_the_position(position, false)?;
            }
            Err(unread) => eprintln!("libmpv did not tell where the picture stands: {unread}"),
        }
        self.take_a_step_that_waits();
        Ok(())
    }

    fn stop_if_libmpv_has_no_picture(&self) -> Result<(), Stopped<Error, W>> {
        match self.libmpv.has_a_picture() {
            Ok(true) => Ok(()),
            Ok(false) => {
                self.unload_the_recording();
                Err(Stopped::Playback(Error::NoPicture {
                    recording: self.recording.to_path_buf(),
                }))
            }
            Err(unread) => {
                eprintln!(
                    "libmpv did not tell whether it has a picture for {}, so it is taken to have \
                     one: {unread}",
                    self.recording.display()
                );
                Ok(())
            }
        }
    }

    fn unload_the_recording(&self) {
        if let Err(refused) = self.libmpv.send(&commands::to_unload()) {
            eprintln!(
                "libmpv did not take the request to unload {}: {}",
                self.recording.display(),
                super::meaning(&refused)
            );
        }
    }

    fn goes_on_to_the_frame_to_show_first(&mut self) -> bool {
        let ShownFirst::TheFrameAt(time) = self.shown_first else {
            return false;
        };
        let to = self.time_to_seek_to_for_the_frame_at(time);
        self.send_on_its_way(
            Transport::SeekExactly(to),
            OnItsWay::TheFrameToShowFirst { to },
        )
    }

    fn time_to_seek_to_for_the_frame_at(&self, time: Duration) -> Duration {
        let frame = self.timeline.frame_at(time);
        self.timeline.frame_rate.seek_time_for_frame(frame)
    }

    fn show_the_position(
        &mut self,
        time: Duration,
        a_newer_one_is_wanted: bool,
    ) -> Result<(), Stopped<Error, W>> {
        let of_the_last_frame = self
            .timeline
            .frame_rate
            .time_of_frame(self.timeline.last_frame);
        (self.show)(ViewUpdate::Position {
            time: time.min(of_the_last_frame),
            a_newer_one_is_wanted,
        })
        .map_err(Stopped::Window)
    }

    fn handle(&mut self, command: Command) -> Result<(), Stopped<Error, W>> {
        self.counted.the_window_asked(command);
        if self.no_frame_of_the_recording_was_shown_yet() {
            return self.answer_what_was_asked_before_the_first_frame(command);
        }
        match command {
            Command::Play => {
                self.play();
                Ok(())
            }
            Command::Pause => {
                self.tell(Transport::Pause);
                Ok(())
            }
            Command::StepForward => {
                self.step(1);
                Ok(())
            }
            Command::StepBack => {
                self.step(-1);
                Ok(())
            }
            Command::Seek { to, sought } => self.seek(to, sought),
            Command::DragClipEnd { clip, to } => self.drag_clip_end(clip, to),
        }
    }

    fn answer_what_was_asked_before_the_first_frame(
        &mut self,
        command: Command,
    ) -> Result<(), Stopped<Error, W>> {
        match command {
            Command::DragClipEnd { clip, to } => self.drag_clip_end(clip, to),
            Command::Seek { .. } => (self.show)(ViewUpdate::SeekTaken).map_err(Stopped::Window),
            Command::Play | Command::Pause | Command::StepForward | Command::StepBack => Ok(()),
        }
    }

    fn tell(&mut self, asked: Transport) -> bool {
        match self.libmpv.send(&for_transport(asked)) {
            Ok(()) => {
                self.counted.libmpv_took(asked);
                true
            }
            Err(refused) => {
                eprintln!(
                    "libmpv did not take {asked:?}: {}",
                    super::meaning(&refused)
                );
                false
            }
        }
    }

    fn send_on_its_way(&mut self, asked: Transport, on_its_way: OnItsWay) -> bool {
        let taken = self.tell(asked);
        if taken {
            self.on_its_way = Some(on_its_way);
            self.end_reached = false;
            self.time_sought_that_libmpv_may_still_tell = None;
            self.number_the_seek_libmpv_just_took();
        }
        taken
    }

    fn number_the_seek_libmpv_just_took(&mut self) {
        self.seeks_numbered = self.seeks_numbered.saturating_add(1);
        let number = self.seeks_numbered;
        self.newest_seek_libmpv_has_not_begun =
            match self.libmpv.send(&ToLibmpv::NumberTheNewestSeek(number)) {
                Ok(()) => Some(number),
                Err(refused) => {
                    eprintln!(
                        "libmpv did not take the number of a seek, so it cannot tell when that \
                         seek began: {}",
                        super::meaning(&refused)
                    );
                    None
                }
            };
    }

    fn frame_libmpv_stands_at(&self) -> Option<u64> {
        self.position
            .map(|position| self.timeline.frame_rate.frame_nearest(position))
    }

    fn stands_at_the_end(&self) -> bool {
        self.end_reached
            || self
                .frame_libmpv_stands_at()
                .is_some_and(|frame| frame >= self.timeline.last_frame)
    }

    fn play(&mut self) {
        self.steps_waiting = 0;
        if self.on_its_way.is_none() && self.stands_at_the_end() {
            let to = self.timeline.frame_rate.seek_time_for_frame(FIRST_FRAME);
            self.send_on_its_way(Transport::SeekExactly(to), OnItsWay::AnExactSeek { to });
        }
        self.tell(Transport::Play);
    }

    fn step(&mut self, frames: i32) {
        self.tell(Transport::Pause);
        self.steps_waiting = self.steps_waiting.saturating_add(frames);
        self.take_a_step_that_waits();
    }

    fn take_a_step_that_waits(&mut self) {
        if self.on_its_way.is_some() {
            return;
        }
        let last_frame = self.timeline.last_frame;
        let frames = self.steps_waiting.signum();
        let at_the_end = self.stands_at_the_end();
        let next = match (frames, self.frame_libmpv_stands_at()) {
            (1, _) if at_the_end => None,
            (1, _) => Some((Transport::StepForward, OnItsWay::AStep)),
            (-1, Some(FIRST_FRAME)) => None,
            (-1, Some(frame)) if at_the_end => {
                let before_the_one_it_stands_at = frame.min(last_frame).saturating_sub(1);
                let to = self
                    .timeline
                    .frame_rate
                    .seek_time_for_frame(before_the_one_it_stands_at);
                Some((Transport::SeekExactly(to), OnItsWay::AnExactSeek { to }))
            }
            (-1, _) => Some((Transport::StepBack, OnItsWay::AStep)),
            _ => return,
        };
        match next {
            Some((asked, on_its_way)) if self.send_on_its_way(asked, on_its_way) => {
                self.steps_waiting -= frames;
            }
            _ => self.steps_waiting = 0,
        }
    }

    fn seek(&mut self, to: Duration, sought: Sought) -> Result<(), Stopped<Error, W>> {
        self.steps_waiting = 0;
        let taken = match sought {
            Sought::WhileDragging => {
                self.send_on_its_way(Transport::SeekFast(to), OnItsWay::AFastSeek { to })
            }
            Sought::ToRestThere => {
                let to = self.time_to_seek_to_for_the_frame_at(to);
                self.send_on_its_way(Transport::SeekExactly(to), OnItsWay::AnExactSeek { to })
            }
        };
        (self.show)(ViewUpdate::SeekTaken).map_err(Stopped::Window)?;
        match (taken, self.on_its_way, self.position) {
            (false, None, Some(position)) => self.show_the_position(position, false),
            _ => Ok(()),
        }
    }

    fn drag_clip_end(&mut self, clip: usize, to: Duration) -> Result<(), Stopped<Error, W>> {
        let now = self.marks.drag_clip_end(clip, to);
        if now.is_none() {
            eprintln!("there is no clip {clip} whose end could be dragged");
        }
        (self.show)(ViewUpdate::ClipDragged { clip, now }).map_err(Stopped::Window)
    }
}

pub struct Recording<'a> {
    pub file: &'a Path,
    pub timeline: Timeline,
    pub marks: Marks,
    pub shown_first: ShownFirst,
}

pub fn run<R, W>(
    libmpv: &impl Libmpv,
    recording: Recording<'_>,
    picture_can_be_drawn: &Receiver<Result<(), picture::Error>>,
    arrivals: &Arrivals,
    carried: &mut Carried,
    newest_recording: impl FnMut() -> Option<R>,
    show: impl FnMut(ViewUpdate) -> Result<(), W>,
) -> Ran<R, W> {
    let mut coordinator = Coordinator::new(
        libmpv,
        recording.file,
        recording.timeline,
        recording.marks,
        show,
    )
    .carrying_on(carried)
    .showing_first(recording.shown_first);
    let ended = coordinator
        .show_the_marks()
        .and_then(|()| coordinator.load_once_the_picture_can_be_drawn(picture_can_be_drawn))
        .and_then(|loading| match loading {
            Loading::Asked => coordinator.serve(arrivals, newest_recording),
            Loading::NotAskedBecauseTheWindowClosedUnpainted => Ok(Served::UntilTheWindowClosed),
        });
    let served_until = Instant::now();
    *carried = Carried {
        seeks_numbered: coordinator.seeks_numbered,
        libmpv_tells_of_changes: coordinator.libmpv_tells_of_changes,
    };
    Ran {
        ended,
        stood_at: coordinator.position,
        marks: coordinator.marks,
        frames_dropped: FramesDropped(coordinator.frames_dropped),
        counted: coordinator.counted,
        closing: Closing { served_until },
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Arrived, Carried, Coordinator, FramesDropped, Libmpv, Loading, Recording, Served,
        ShownFirst, ViewUpdate, run,
    };
    use crate::Error;
    use crate::arrivals::{self, Arrivals};
    use crate::asked::{Command, Sought};
    use crate::clips::{Clip, Colour, Marker, Marks};
    use crate::commands::{NameNotUtf8, Observation, ToLibmpv};
    use crate::counted::Counted;
    use crate::ended::Stopped;
    use crate::news::{News, Trouble, Unread};
    use crate::picture;
    use crate::timing::FrameRate;
    use crate::timing::Timeline;
    use rc_platform::mpv::{self, Format, PlaylistEntry, code};
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::mpsc::{self, Receiver};
    use std::thread;
    use std::time::Duration;

    const RECORDING: &str = r"D:\clips\recording.mp4";
    const HALF_OF_A_SURROGATE_PAIR: u16 = 0xD800;
    const LAST_FRAME: u64 = 205_163;
    const FRAME_102_582: Duration = Duration::new(3422, 819_400_000);
    const THE_LAST_FRAME: Duration = Duration::new(6845, 605_433_333);
    const THE_END_OF_THE_SOUND: Duration = Duration::new(6845, 653_333_333);
    const ONE_FRAME_BEFORE_THE_LAST: Duration = Duration::new(6845, 572_066_666);
    const HALF_A_FRAME_BEFORE_THE_ONE_BEFORE_THE_LAST: &str = "6845.555383333";
    const AN_EARLIER_ENTRY: PlaylistEntry = PlaylistEntry(2);
    const ITS_ENTRY: PlaylistEntry = PlaylistEntry(3);
    const NOTHING_SENT: [ToLibmpv; 0] = [];
    const NOTHING_SEEN: [ViewUpdate; 0] = [];
    const LONGEST_WAIT_FOR_THE_COORDINATOR: Duration = Duration::from_secs(5);
    const COMMANDS_WAITING_AT_MOST: usize = 64;
    const WHAT_THE_WINDOW_IS_SHOWN_BEFORE_THE_LOAD: usize = 2;

    struct ScriptedLibmpv {
        sent: RefCell<Vec<ToLibmpv>>,
        refuses_commands_named: Cell<Option<&'static str>>,
        refuses_to_observe: Cell<bool>,
        refuses_to_pause: Cell<bool>,
        refuses_to_number_seeks: Cell<bool>,
        seeks_numbered: RefCell<Vec<i64>>,
        seeks_told_to_have_begun: Cell<usize>,
        news: RefCell<VecDeque<Result<News, Trouble>>>,
        times_asked_whether_it_seeks_or_where_it_stands: Cell<u32>,
        seeking: RefCell<Result<bool, Unread>>,
        position: RefCell<Result<Duration, Unread>>,
        was_told_to_load: Cell<bool>,
        entry_of_what_it_loads: RefCell<Result<PlaylistEntry, Unread>>,
        has_a_picture: RefCell<Result<bool, Unread>>,
    }

    impl ScriptedLibmpv {
        fn standing_at(position: Duration) -> Self {
            Self {
                sent: RefCell::default(),
                refuses_commands_named: Cell::new(None),
                refuses_to_observe: Cell::new(false),
                refuses_to_pause: Cell::new(false),
                refuses_to_number_seeks: Cell::new(false),
                seeks_numbered: RefCell::default(),
                seeks_told_to_have_begun: Cell::new(0),
                news: RefCell::default(),
                times_asked_whether_it_seeks_or_where_it_stands: Cell::new(0),
                seeking: RefCell::new(Ok(false)),
                position: RefCell::new(Ok(position)),
                was_told_to_load: Cell::new(false),
                entry_of_what_it_loads: RefCell::new(Ok(ITS_ENTRY)),
                has_a_picture: RefCell::new(Ok(true)),
            }
        }

        fn at_the_beginning() -> Self {
            Self::standing_at(Duration::ZERO)
        }

        fn with_news(news: impl IntoIterator<Item = Result<News, Trouble>>) -> Self {
            let libmpv = Self::at_the_beginning();
            libmpv.news.borrow_mut().extend(news);
            libmpv
        }

        fn sent_since_last_asked(&self) -> Vec<ToLibmpv> {
            self.sent.take()
        }

        fn newest_seek_not_yet_told_to_have_begun(&self) -> Option<i64> {
            let numbered = self.seeks_numbered.borrow();
            let newest = numbered
                .get(self.seeks_told_to_have_begun.get()..)
                .and_then(<[i64]>::last)
                .copied();
            self.seeks_told_to_have_begun.set(numbered.len());
            newest
        }

        fn lands_at(&self, position: Duration) {
            *self.seeking.borrow_mut() = Ok(false);
            *self.position.borrow_mut() = Ok(position);
        }
    }

    impl Libmpv for ScriptedLibmpv {
        fn send(&self, instruction: &ToLibmpv) -> Result<(), mpv::Error> {
            if let ToLibmpv::NumberTheNewestSeek(number) = instruction {
                if self.refuses_to_number_seeks.get() {
                    return Err(mpv::Error::Code(code::PROPERTY_ERROR));
                }
                self.seeks_numbered.borrow_mut().push(*number);
                return Ok(());
            }
            self.sent.borrow_mut().push(instruction.clone());
            if *instruction == command("loadfile", &[RECORDING]) {
                self.was_told_to_load.set(true);
            }
            let refused = match instruction {
                ToLibmpv::Command { name, .. } => self.refuses_commands_named.get() == Some(*name),
                ToLibmpv::Observe(_) => self.refuses_to_observe.get(),
                ToLibmpv::Pause(_) => self.refuses_to_pause.get(),
                ToLibmpv::NumberTheNewestSeek(_) => false,
            };
            if refused {
                Err(mpv::Error::Code(code::COMMAND))
            } else {
                Ok(())
            }
        }

        fn is_seeking(&self) -> Result<bool, Unread> {
            self.times_asked_whether_it_seeks_or_where_it_stands
                .set(self.times_asked_whether_it_seeks_or_where_it_stands.get() + 1);
            self.seeking.borrow().clone()
        }

        fn position(&self) -> Result<Duration, Unread> {
            self.times_asked_whether_it_seeks_or_where_it_stands
                .set(self.times_asked_whether_it_seeks_or_where_it_stands.get() + 1);
            self.position.borrow().clone()
        }

        fn entry_it_was_told_to_load(&self) -> Result<PlaylistEntry, Unread> {
            if self.was_told_to_load.get() {
                self.entry_of_what_it_loads.borrow().clone()
            } else {
                Ok(AN_EARLIER_ENTRY)
            }
        }

        fn has_a_picture(&self) -> Result<bool, Unread> {
            self.has_a_picture.borrow().clone()
        }
    }

    fn the_recordings_timeline() -> Timeline {
        Timeline {
            frame_rate: FrameRate::new(30_000, 1001).unwrap(),
            last_frame: LAST_FRAME,
        }
    }

    const THE_MARKER_AT_15_SECONDS: Marker = Marker {
        time: Duration::from_secs(15),
        colour: Colour::Green,
    };

    const fn the_clip_from_10_seconds_ending_at(end: u64) -> Clip {
        Clip {
            marker: Duration::from_secs(15),
            start: Duration::from_secs(10),
            end: Duration::from_secs(end),
        }
    }

    fn a_minute_with_one_clip_from_10_to_20_seconds() -> Marks {
        Marks::new(
            Duration::from_secs(60),
            vec![THE_MARKER_AT_15_SECONDS],
            vec![the_clip_from_10_seconds_ending_at(20)],
        )
    }

    type Seen = Rc<RefCell<Vec<ViewUpdate>>>;
    type Staged<'a> =
        Coordinator<'a, ScriptedLibmpv, Box<dyn FnMut(ViewUpdate) -> Result<(), &'static str>>>;

    fn coordinator_on<'a>(libmpv: &'a ScriptedLibmpv, seen: &Seen) -> Staged<'a> {
        let seen = Rc::clone(seen);
        Coordinator::new(
            libmpv,
            Path::new(RECORDING),
            the_recordings_timeline(),
            a_minute_with_one_clip_from_10_to_20_seconds(),
            Box::new(move |update| {
                seen.borrow_mut().push(update);
                Ok(())
            }),
        )
    }

    fn seen_since_last_asked(seen: &Seen) -> Vec<ViewUpdate> {
        seen.take()
    }

    fn command(name: &'static str, arguments: &[&str]) -> ToLibmpv {
        ToLibmpv::Command {
            name,
            arguments: arguments
                .iter()
                .map(|argument| (*argument).to_owned())
                .collect(),
        }
    }

    fn exact_seek_to(seconds: &str) -> ToLibmpv {
        command("seek", &[seconds, "absolute+exact"])
    }

    fn fast_seek_to(seconds: &str) -> ToLibmpv {
        command("seek", &[seconds, "absolute+keyframes"])
    }

    fn step_forward() -> ToLibmpv {
        command("frame-step", &["1", "seek"])
    }

    fn step_back() -> ToLibmpv {
        command("frame-step", &["-1", "seek"])
    }

    fn seek_to_rest_at(time: Duration) -> Command {
        Command::Seek {
            to: time,
            sought: Sought::ToRestThere,
        }
    }

    fn seek_while_dragging_to(time: Duration) -> Command {
        Command::Seek {
            to: time,
            sought: Sought::WhileDragging,
        }
    }

    fn the_picture_at(time: Duration) -> ViewUpdate {
        ViewUpdate::Position {
            time,
            a_newer_one_is_wanted: false,
        }
    }

    fn a_place_whose_picture_is_still_wanted(time: Duration) -> ViewUpdate {
        ViewUpdate::Position {
            time,
            a_newer_one_is_wanted: true,
        }
    }

    fn libmpv_begins_the_newest_seek<Show>(
        coordinator: &mut Coordinator<'_, ScriptedLibmpv, Show>,
        libmpv: &ScriptedLibmpv,
    ) where
        Show: FnMut(ViewUpdate) -> Result<(), &'static str>,
    {
        if let Some(newest) = libmpv.newest_seek_not_yet_told_to_have_begun() {
            *libmpv.seeking.borrow_mut() = Ok(true);
            coordinator.hear(News::BeganTheSeeksUpTo(newest)).unwrap();
        }
    }

    fn playback_restarts_at(coordinator: &mut Staged<'_>, libmpv: &ScriptedLibmpv, at: Duration) {
        libmpv_begins_the_newest_seek(coordinator, libmpv);
        libmpv.lands_at(at);
        coordinator.hear(News::PlaybackRestarted).unwrap();
    }

    fn load_until_its_first_frame_has_landed<Show>(
        coordinator: &mut Coordinator<'_, ScriptedLibmpv, Show>,
    ) where
        Show: FnMut(ViewUpdate) -> Result<(), &'static str>,
    {
        coordinator
            .load_once_the_picture_can_be_drawn(&a_picture_that(Ok(())))
            .unwrap();
        coordinator.hear(News::Started(ITS_ENTRY)).unwrap();
        coordinator.hear(News::PlaybackRestarted).unwrap();
    }

    fn loading<'a>(libmpv: &'a ScriptedLibmpv, seen: &Seen) -> Staged<'a> {
        let mut coordinator = coordinator_on(libmpv, seen);
        let loading = coordinator.load_once_the_picture_can_be_drawn(&a_picture_that(Ok(())));
        assert!(matches!(loading, Ok(Loading::Asked)), "{loading:?}");
        libmpv.sent_since_last_asked();
        seen_since_last_asked(seen);
        coordinator
    }

    fn libmpv_comes_to_stand_at_and_tells_so(
        coordinator: &mut Staged<'_>,
        libmpv: &ScriptedLibmpv,
        at: Duration,
    ) {
        *libmpv.position.borrow_mut() = Ok(at);
        coordinator.hear(News::Position(at)).unwrap();
    }

    fn resting_at<'a>(libmpv: &'a ScriptedLibmpv, seen: &Seen, position: Duration) -> Staged<'a> {
        let mut coordinator = loading(libmpv, seen);
        coordinator.hear(News::Started(ITS_ENTRY)).unwrap();
        coordinator.hear(News::Paused(true)).unwrap();
        playback_restarts_at(&mut coordinator, libmpv, position);
        libmpv.sent_since_last_asked();
        seen_since_last_asked(seen);
        coordinator
    }

    fn a_picture_that(
        can_be_drawn: Result<(), picture::Error>,
    ) -> Receiver<Result<(), picture::Error>> {
        let (tell, told) = mpsc::sync_channel(1);
        tell.send(can_be_drawn).unwrap();
        told
    }

    fn a_window_that_closed_after_asking(
        asked: impl IntoIterator<Item = Command>,
    ) -> Receiver<Command> {
        let (ask, commands) = mpsc::sync_channel(COMMANDS_WAITING_AT_MOST);
        for command in asked {
            ask.try_send(command).unwrap();
        }
        commands
    }

    type Ended = Result<Served<()>, Stopped<Error, &'static str>>;

    struct Outcome {
        ended: Ended,
        frames_dropped: FramesDropped,
        counted: Counted,
        sent: Vec<ToLibmpv>,
        seen: Vec<ViewUpdate>,
    }

    struct Staging {
        libmpv: ScriptedLibmpv,
        recording: PathBuf,
        picture: Receiver<Result<(), picture::Error>>,
        commands: Receiver<Command>,
        the_window_fails_with: Option<&'static str>,
    }

    impl Staging {
        fn with(libmpv: ScriptedLibmpv, commands: Receiver<Command>) -> Self {
            Self {
                libmpv,
                recording: PathBuf::from(RECORDING),
                picture: a_picture_that(Ok(())),
                commands,
                the_window_fails_with: None,
            }
        }

        fn of_a_window_that_closed_at_once(libmpv: ScriptedLibmpv) -> Self {
            Self::with(libmpv, a_window_that_closed_after_asking([]))
        }
    }

    fn what_libmpv_said_first_and_then_what_the_window_asks(
        said: VecDeque<Result<News, Trouble>>,
        asked: Receiver<Command>,
    ) -> Arrivals {
        let (put, _close, arrivals) = arrivals::queue();
        for said in said {
            let arrived = match said {
                Ok(news) => Arrived::Heard(news),
                Err(trouble) => Arrived::Troubled(trouble),
            };
            put.try_send(arrived).unwrap();
        }
        thread::spawn(move || {
            let the_coordinator_listens = asked
                .iter()
                .all(|command| put.send(Arrived::Asked(command)).is_ok());
            if the_coordinator_listens && put.send(Arrived::TheWindowCloses).is_err() {
                eprintln!("the coordinator ended before it was told that the window closes");
            }
        });
        arrivals
    }

    fn run_until_it_ends(staging: Staging) -> Outcome {
        let (tell, told) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut seen = Vec::new();
            let the_window_fails_with = staging.the_window_fails_with;
            let arrivals = what_libmpv_said_first_and_then_what_the_window_asks(
                staging.libmpv.news.take(),
                staging.commands,
            );
            let ran = run(
                &staging.libmpv,
                Recording {
                    file: &staging.recording,
                    timeline: the_recordings_timeline(),
                    marks: a_minute_with_one_clip_from_10_to_20_seconds(),
                    shown_first: ShownFirst::ItsFirstFrame,
                },
                &staging.picture,
                &arrivals,
                &mut Carried::default(),
                || None,
                |update| {
                    seen.push(update);
                    the_window_fails_with.map_or(Ok(()), Err)
                },
            );
            let outcome = Outcome {
                ended: ran.ended,
                frames_dropped: ran.frames_dropped,
                counted: ran.counted,
                sent: staging.libmpv.sent.take(),
                seen,
            };
            if tell.send(outcome).is_err() {
                eprintln!("nobody waited any longer for how the coordinator ended");
            }
        });
        told.recv_timeout(LONGEST_WAIT_FOR_THE_COORDINATOR)
            .expect("the coordinator did not end though its window was closed")
    }

    fn observing(property: &'static str, told_as: Format) -> ToLibmpv {
        ToLibmpv::Observe(Observation { property, told_as })
    }

    fn what_is_asked_to_show_the_recording() -> Vec<ToLibmpv> {
        vec![
            observing("time-pos", Format::Double),
            observing("pause", Format::String),
            observing("eof-reached", Format::String),
            observing("frame-drop-count", Format::Int64),
            observing("user-data/roughcut-newest-seek", Format::Int64),
            observing("seeking", Format::String),
            ToLibmpv::Pause(true),
            command("loadfile", &[RECORDING]),
        ]
    }

    #[test]
    fn play_tells_libmpv_to_play_and_the_button_waits_until_libmpv_says_it_does() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);

        coordinator.handle(Command::Play).unwrap();
        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(false)]);
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        coordinator.hear(News::Paused(false)).unwrap();
        assert_eq!(
            seen_since_last_asked(&seen),
            [ViewUpdate::Transport { playing: true }]
        );
    }

    #[test]
    fn pause_tells_libmpv_to_pause_and_the_button_waits_until_libmpv_says_it_did() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);

        coordinator.handle(Command::Pause).unwrap();
        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(true)]);
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        coordinator.hear(News::Paused(true)).unwrap();
        assert_eq!(
            seen_since_last_asked(&seen),
            [ViewUpdate::Transport { playing: false }]
        );
    }

    #[test]
    fn reaching_the_end_where_libmpv_pauses_by_itself_makes_the_button_show_play() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        coordinator.hear(News::Paused(false)).unwrap();
        seen_since_last_asked(&seen);

        coordinator.hear(News::EndReached(true)).unwrap();
        coordinator.hear(News::Paused(true)).unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [ViewUpdate::Transport { playing: false }]
        );
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn a_seek_to_rest_there_goes_exactly_half_a_frame_before_the_frame_nearest_the_time_asked() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        coordinator
            .handle(seek_to_rest_at(Duration::from_micros(3_422_826_500)))
            .unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [exact_seek_to("3422.802716666")]
        );
    }

    #[test]
    fn a_seek_nearer_the_next_frame_goes_half_a_frame_before_that_one() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        coordinator
            .handle(seek_to_rest_at(Duration::from_millis(3_422_840)))
            .unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [exact_seek_to("3422.836083333")]
        );
    }

    #[test]
    fn a_seek_to_rest_at_the_first_frame_goes_to_the_beginning() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);

        coordinator
            .handle(seek_to_rest_at(Duration::from_millis(5)))
            .unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [exact_seek_to("0.000000000")]
        );
    }

    #[test]
    fn a_seek_to_rest_past_the_last_frame_goes_half_a_frame_before_the_last_frame() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        coordinator
            .handle(seek_to_rest_at(Duration::from_millis(6_845_653)))
            .unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [exact_seek_to("6845.588750000")]
        );
    }

    #[test]
    fn a_seek_while_the_strip_is_dragged_goes_fast_to_the_time_itself() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        coordinator
            .handle(seek_while_dragging_to(Duration::from_millis(1_000_250)))
            .unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [fast_seek_to("1000.250000000")]
        );
    }

    #[test]
    fn the_fast_seeks_of_a_drag_are_followed_by_one_exact_seek_where_the_strip_was_let_go() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        coordinator
            .handle(seek_while_dragging_to(Duration::from_millis(1_000_250)))
            .unwrap();
        coordinator
            .handle(seek_while_dragging_to(Duration::from_millis(1_007_250)))
            .unwrap();
        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(1250)))
            .unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [
                fast_seek_to("1000.250000000"),
                fast_seek_to("1007.250000000"),
                exact_seek_to("1249.998750000"),
            ]
        );
    }

    #[test]
    fn every_seek_is_answered_at_once_whichever_way_it_was_sought() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        coordinator
            .handle(seek_while_dragging_to(Duration::from_secs(1000)))
            .unwrap();
        assert_eq!(seen_since_last_asked(&seen), [ViewUpdate::SeekTaken]);

        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(1250)))
            .unwrap();
        assert_eq!(seen_since_last_asked(&seen), [ViewUpdate::SeekTaken]);
    }

    #[test]
    fn a_seek_libmpv_refuses_is_still_answered_and_the_window_is_told_where_the_picture_stands() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        libmpv.refuses_commands_named.set(Some("seek"));

        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(1250)))
            .unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [ViewUpdate::SeekTaken, the_picture_at(FRAME_102_582)]
        );
        libmpv_comes_to_stand_at_and_tells_so(&mut coordinator, &libmpv, Duration::from_secs(3423));
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::from_secs(3423))]
        );
    }

    #[test]
    fn a_step_forward_pauses_and_then_steps_one_frame_by_seeking() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);

        coordinator.handle(Command::StepForward).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [ToLibmpv::Pause(true), step_forward()]
        );
    }

    #[test]
    fn a_step_back_pauses_and_then_steps_one_frame_back_by_seeking() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);

        coordinator.handle(Command::StepBack).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [ToLibmpv::Pause(true), step_back()]
        );
    }

    #[test]
    fn at_the_first_frame_a_step_back_only_pauses_and_a_step_forward_still_steps() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        coordinator.handle(Command::StepBack).unwrap();
        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(true)]);

        coordinator.handle(Command::StepForward).unwrap();
        assert_eq!(
            libmpv.sent_since_last_asked(),
            [ToLibmpv::Pause(true), step_forward()]
        );
    }

    #[test]
    fn at_the_last_frame_a_step_forward_only_pauses() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, THE_LAST_FRAME);

        coordinator.handle(Command::StepForward).unwrap();

        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(true)]);
    }

    #[test]
    fn at_the_last_frame_a_step_back_seeks_exactly_to_the_frame_before_it() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, THE_LAST_FRAME);

        coordinator.handle(Command::StepBack).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [
                ToLibmpv::Pause(true),
                exact_seek_to(HALF_A_FRAME_BEFORE_THE_ONE_BEFORE_THE_LAST)
            ]
        );
    }

    #[test]
    fn where_libmpv_stands_past_the_last_frame_a_step_back_seeks_to_the_frame_before_the_last() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, THE_END_OF_THE_SOUND);

        coordinator.handle(Command::StepBack).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [
                ToLibmpv::Pause(true),
                exact_seek_to(HALF_A_FRAME_BEFORE_THE_ONE_BEFORE_THE_LAST)
            ]
        );
    }

    #[test]
    fn a_step_back_from_the_last_frame_is_one_of_the_steps_that_wait_and_the_next_steps_as_usual() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, THE_LAST_FRAME);
        coordinator.handle(Command::StepBack).unwrap();
        coordinator.handle(Command::StepBack).unwrap();
        libmpv.sent_since_last_asked();

        coordinator
            .hear(News::Position(Duration::new(6845, 555_383_333)))
            .unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        playback_restarts_at(&mut coordinator, &libmpv, ONE_FRAME_BEFORE_THE_LAST);
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(ONE_FRAME_BEFORE_THE_LAST)]
        );
        assert_eq!(libmpv.sent_since_last_asked(), [step_back()]);
    }

    const ONE_FRAME_AFTER_FRAME_102_582: Duration = Duration::new(3422, 852_766_666);
    const HALF_A_FRAME_BEFORE_THE_SECOND_BEFORE_THE_LAST: &str = "6845.522016666";

    #[test]
    fn a_step_forward_where_libmpv_says_the_recording_ended_is_not_sent_though_a_frame_is_counted_after_it()
     {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, ONE_FRAME_BEFORE_THE_LAST);
        coordinator.hear(News::EndReached(true)).unwrap();

        coordinator.handle(Command::StepForward).unwrap();

        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(true)]);
    }

    #[test]
    fn a_step_back_where_libmpv_says_the_recording_ended_seeks_to_the_frame_before_the_one_it_stands_at()
     {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, ONE_FRAME_BEFORE_THE_LAST);
        coordinator.hear(News::EndReached(true)).unwrap();

        coordinator.handle(Command::StepBack).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [
                ToLibmpv::Pause(true),
                exact_seek_to(HALF_A_FRAME_BEFORE_THE_SECOND_BEFORE_THE_LAST)
            ]
        );
    }

    #[test]
    fn where_libmpv_stands_past_the_last_frame_the_time_shown_is_that_of_the_last_frame() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, ONE_FRAME_BEFORE_THE_LAST);

        libmpv_comes_to_stand_at_and_tells_so(&mut coordinator, &libmpv, THE_END_OF_THE_SOUND);

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(THE_LAST_FRAME)]
        );
    }

    #[test]
    fn a_landing_past_the_last_frame_is_shown_as_the_last_frame_too() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, ONE_FRAME_BEFORE_THE_LAST);
        coordinator.handle(Command::StepForward).unwrap();
        seen_since_last_asked(&seen);

        playback_restarts_at(&mut coordinator, &libmpv, THE_END_OF_THE_SOUND);

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(THE_LAST_FRAME)]
        );
    }

    #[test]
    fn a_position_from_before_a_landing_that_is_told_after_it_is_not_shown() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        coordinator.handle(Command::StepForward).unwrap();
        playback_restarts_at(&mut coordinator, &libmpv, ONE_FRAME_AFTER_FRAME_102_582);
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(ONE_FRAME_AFTER_FRAME_102_582)]
        );

        coordinator.hear(News::Position(FRAME_102_582)).unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(ONE_FRAME_AFTER_FRAME_102_582)]
        );
    }

    #[test]
    fn a_position_told_while_paused_is_shown_as_libmpv_has_it_now() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        libmpv.lands_at(ONE_FRAME_AFTER_FRAME_102_582);

        coordinator.hear(News::Position(FRAME_102_582)).unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(ONE_FRAME_AFTER_FRAME_102_582)]
        );
    }

    #[test]
    fn when_libmpv_lost_events_a_step_on_its_way_is_looked_at_again_and_the_one_that_waits_goes_on()
    {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        coordinator.handle(Command::StepForward).unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        libmpv.sent_since_last_asked();
        libmpv.lands_at(ONE_FRAME_AFTER_FRAME_102_582);

        coordinator.hear(News::EventsLost).unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(ONE_FRAME_AFTER_FRAME_102_582)]
        );
        assert_eq!(libmpv.sent_since_last_asked(), [step_forward()]);
    }

    #[test]
    fn when_libmpv_lost_events_while_it_still_seeks_what_is_on_its_way_stays_on_its_way() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        coordinator.handle(Command::StepForward).unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        libmpv.sent_since_last_asked();
        *libmpv.seeking.borrow_mut() = Ok(true);

        coordinator.hear(News::EventsLost).unwrap();

        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn a_seek_libmpv_ends_without_restarting_playback_has_landed_once_libmpv_says_it_seeks_no_more()
    {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        seen_since_last_asked(&seen);
        libmpv_begins_the_newest_seek(&mut coordinator, &libmpv);
        libmpv.lands_at(FRAME_102_582);

        coordinator.hear(News::Seeking(false)).unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
    }

    #[test]
    fn libmpv_seeking_no_more_before_it_began_the_newest_seek_is_not_that_seeks_landing() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        seen_since_last_asked(&seen);

        coordinator.hear(News::Seeking(false)).unwrap();

        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);
    }

    #[test]
    fn libmpv_seeking_no_more_while_the_recording_loads_shows_nothing() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = loading(&libmpv, &seen);
        coordinator.hear(News::Started(ITS_ENTRY)).unwrap();

        coordinator.hear(News::Seeking(false)).unwrap();

        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);
    }

    #[test]
    fn a_recording_of_one_frame_has_nowhere_to_step_to() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let mut coordinator = Coordinator::new(
            &libmpv,
            Path::new(RECORDING),
            Timeline {
                last_frame: 0,
                ..the_recordings_timeline()
            },
            a_minute_with_one_clip_from_10_to_20_seconds(),
            |_update: ViewUpdate| Ok::<(), &'static str>(()),
        );
        load_until_its_first_frame_has_landed(&mut coordinator);
        libmpv.sent_since_last_asked();

        coordinator.handle(Command::StepBack).unwrap();
        coordinator.handle(Command::StepForward).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [ToLibmpv::Pause(true), ToLibmpv::Pause(true)]
        );
    }

    #[test]
    fn where_libmpv_stands_past_the_last_frame_a_step_forward_only_pauses() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, THE_END_OF_THE_SOUND);

        coordinator.handle(Command::StepForward).unwrap();

        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(true)]);
    }

    #[test]
    fn one_frame_before_the_last_a_step_forward_still_steps() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, ONE_FRAME_BEFORE_THE_LAST);

        coordinator.handle(Command::StepForward).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [ToLibmpv::Pause(true), step_forward()]
        );
    }

    #[test]
    fn a_step_asked_while_a_seek_is_on_its_way_pauses_at_once_and_steps_once_the_seek_landed() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        libmpv.sent_since_last_asked();

        coordinator.handle(Command::StepForward).unwrap();
        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(true)]);

        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582);
        assert_eq!(libmpv.sent_since_last_asked(), [step_forward()]);
    }

    #[test]
    fn steps_asked_faster_than_libmpv_takes_them_are_taken_one_by_one_as_each_lands() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        let one_frame = Duration::from_nanos(33_366_666);

        coordinator.handle(Command::StepForward).unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        assert_eq!(
            libmpv.sent_since_last_asked(),
            [
                ToLibmpv::Pause(true),
                step_forward(),
                ToLibmpv::Pause(true),
                ToLibmpv::Pause(true),
            ]
        );

        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582 + one_frame);
        assert_eq!(libmpv.sent_since_last_asked(), [step_forward()]);

        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582 + one_frame * 2);
        assert_eq!(libmpv.sent_since_last_asked(), [step_forward()]);

        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582 + one_frame * 3);
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn a_step_forward_and_a_step_back_that_both_wait_cancel_each_other() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        coordinator.handle(Command::StepBack).unwrap();
        libmpv.sent_since_last_asked();

        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582);

        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn a_seek_asked_after_steps_that_still_wait_takes_their_place() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        coordinator.handle(Command::StepForward).unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(1250)))
            .unwrap();
        libmpv.sent_since_last_asked();

        playback_restarts_at(&mut coordinator, &libmpv, Duration::from_secs(1250));

        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn play_asked_after_steps_that_still_wait_takes_their_place() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        coordinator.handle(Command::StepForward).unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        libmpv.sent_since_last_asked();

        coordinator.handle(Command::Play).unwrap();
        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582);

        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(false)]);
    }

    #[test]
    fn steps_that_wait_stop_at_the_last_frame_and_do_not_undo_a_later_step_back() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, ONE_FRAME_BEFORE_THE_LAST);
        coordinator.handle(Command::StepForward).unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        libmpv.sent_since_last_asked();

        playback_restarts_at(&mut coordinator, &libmpv, THE_LAST_FRAME);
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);

        coordinator.handle(Command::StepBack).unwrap();
        assert_eq!(
            libmpv.sent_since_last_asked(),
            [
                ToLibmpv::Pause(true),
                exact_seek_to(HALF_A_FRAME_BEFORE_THE_ONE_BEFORE_THE_LAST)
            ]
        );
    }

    #[test]
    fn a_step_libmpv_refuses_leaves_nothing_on_its_way_and_no_step_waiting() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        libmpv.refuses_commands_named.set(Some("frame-step"));

        coordinator.handle(Command::StepForward).unwrap();
        assert_eq!(
            libmpv.sent_since_last_asked(),
            [ToLibmpv::Pause(true), step_forward()]
        );

        libmpv_comes_to_stand_at_and_tells_so(&mut coordinator, &libmpv, Duration::from_secs(3423));
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::from_secs(3423))]
        );
        libmpv.refuses_commands_named.set(None);
        playback_restarts_at(&mut coordinator, &libmpv, Duration::from_secs(3423));
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn a_restart_heard_before_libmpv_began_the_newest_seek_is_not_that_seeks_landing() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(1000)))
            .unwrap();
        libmpv.sent_since_last_asked();
        seen_since_last_asked(&seen);
        assert_eq!(*libmpv.seeking.borrow(), Ok(false));

        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        coordinator.handle(Command::StepBack).unwrap();
        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(true)]);

        playback_restarts_at(&mut coordinator, &libmpv, Duration::from_secs(1000));
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::from_secs(1000))]
        );
        assert_eq!(libmpv.sent_since_last_asked(), [step_back()]);
    }

    #[test]
    fn a_step_asked_after_a_restart_from_before_the_newest_seek_is_held_until_that_seek_landed() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        let one_frame_before_1000_seconds = Duration::new(999, 966_633_334);
        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(1000)))
            .unwrap();
        libmpv.sent_since_last_asked();
        assert_eq!(*libmpv.seeking.borrow(), Ok(false));
        coordinator.hear(News::PlaybackRestarted).unwrap();

        coordinator.handle(Command::StepBack).unwrap();
        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(true)]);

        playback_restarts_at(&mut coordinator, &libmpv, Duration::from_secs(1000));
        assert_eq!(libmpv.sent_since_last_asked(), [step_back()]);

        playback_restarts_at(&mut coordinator, &libmpv, one_frame_before_1000_seconds);
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn a_step_held_for_the_newest_seek_is_not_sent_at_a_restart_from_before_that_seek() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        let one_frame = Duration::from_nanos(33_366_666);
        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(1000)))
            .unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        libmpv.sent_since_last_asked();
        assert_eq!(*libmpv.seeking.borrow(), Ok(false));

        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);

        playback_restarts_at(&mut coordinator, &libmpv, Duration::from_secs(1000));
        assert_eq!(libmpv.sent_since_last_asked(), [step_forward()]);

        playback_restarts_at(
            &mut coordinator,
            &libmpv,
            Duration::from_secs(1000) + one_frame,
        );
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn a_seek_that_had_landed_by_the_time_libmpv_tells_it_began_is_landed_then() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        coordinator.handle(Command::StepForward).unwrap();
        libmpv.sent_since_last_asked();
        seen_since_last_asked(&seen);
        libmpv.lands_at(FRAME_102_582);

        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);

        coordinator.hear(News::BeganTheSeeksUpTo(1)).unwrap();
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
        assert_eq!(libmpv.sent_since_last_asked(), [step_forward()]);
    }

    #[test]
    fn a_seek_libmpv_began_and_still_makes_lands_at_the_restart_that_follows() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        seen_since_last_asked(&seen);
        *libmpv.seeking.borrow_mut() = Ok(true);

        coordinator.hear(News::BeganTheSeeksUpTo(1)).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        libmpv.lands_at(FRAME_102_582);
        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
    }

    #[test]
    fn only_the_newest_seek_having_begun_lets_a_restart_be_a_landing() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(500)))
            .unwrap();
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        seen_since_last_asked(&seen);
        *libmpv.position.borrow_mut() = Ok(Duration::from_secs(500));

        coordinator.hear(News::BeganTheSeeksUpTo(1)).unwrap();
        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        libmpv.lands_at(FRAME_102_582);
        coordinator.hear(News::BeganTheSeeksUpTo(2)).unwrap();
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
    }

    #[test]
    fn every_seek_and_every_step_libmpv_took_is_numbered_counting_up() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        assert_eq!(*libmpv.seeks_numbered.borrow(), [0_i64; 0]);

        coordinator
            .handle(seek_while_dragging_to(Duration::from_secs(7)))
            .unwrap();
        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(8)))
            .unwrap();
        playback_restarts_at(&mut coordinator, &libmpv, Duration::from_secs(8));
        coordinator.handle(Command::StepForward).unwrap();
        playback_restarts_at(&mut coordinator, &libmpv, Duration::from_secs(9));
        coordinator.handle(Command::StepBack).unwrap();

        assert_eq!(*libmpv.seeks_numbered.borrow(), [1, 2, 3, 4]);
    }

    #[test]
    fn what_libmpv_refuses_or_what_moves_no_picture_is_not_numbered() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        libmpv.refuses_commands_named.set(Some("seek"));

        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(8)))
            .unwrap();
        coordinator.handle(Command::Play).unwrap();
        coordinator.handle(Command::Pause).unwrap();

        assert_eq!(*libmpv.seeks_numbered.borrow(), [0_i64; 0]);
    }

    #[test]
    fn when_libmpv_takes_no_number_for_a_seek_a_restart_while_it_seeks_no_more_is_the_landing() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        libmpv.refuses_to_number_seeks.set(true);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        seen_since_last_asked(&seen);
        libmpv.lands_at(FRAME_102_582);

        coordinator.hear(News::PlaybackRestarted).unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
    }

    #[test]
    fn the_seeks_libmpv_began_told_while_nothing_is_on_its_way_change_nothing() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);

        coordinator.hear(News::BeganTheSeeksUpTo(7)).unwrap();

        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn a_position_libmpv_tells_while_nothing_is_on_its_way_is_shown_as_where_the_picture_stands() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        libmpv_comes_to_stand_at_and_tells_so(&mut coordinator, &libmpv, FRAME_102_582);

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
    }

    #[test]
    fn while_an_exact_seek_is_on_its_way_the_places_libmpv_tells_are_not_shown() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        seen_since_last_asked(&seen);

        coordinator
            .hear(News::Position(Duration::new(3422, 802_716_666)))
            .unwrap();
        coordinator.hear(News::Position(FRAME_102_582)).unwrap();

        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);
    }

    #[test]
    fn once_playback_restarted_and_libmpv_seeks_no_more_the_position_is_read_and_shown() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        seen_since_last_asked(&seen);

        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582);

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
        libmpv_comes_to_stand_at_and_tells_so(&mut coordinator, &libmpv, Duration::from_secs(3423));
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::from_secs(3423))]
        );
    }

    #[test]
    fn a_restart_of_playback_while_libmpv_seeks_again_is_not_taken_for_the_newest_seek_landing() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(500)))
            .unwrap();
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        seen_since_last_asked(&seen);
        *libmpv.seeking.borrow_mut() = Ok(true);
        *libmpv.position.borrow_mut() = Ok(Duration::from_secs(500));

        coordinator.hear(News::PlaybackRestarted).unwrap();
        coordinator
            .hear(News::Position(Duration::from_secs(500)))
            .unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582);
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
    }

    #[test]
    fn while_a_fast_seek_is_on_its_way_the_place_libmpv_tells_is_one_whose_picture_is_wanted() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        let sought = Duration::from_millis(1_000_250);
        coordinator.handle(seek_while_dragging_to(sought)).unwrap();
        seen_since_last_asked(&seen);

        coordinator.hear(News::Position(sought)).unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [a_place_whose_picture_is_still_wanted(sought)]
        );
    }

    #[test]
    fn a_fast_seek_that_landed_shows_the_position_read_from_libmpv_as_the_pictures() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator
            .handle(seek_while_dragging_to(Duration::from_millis(1_000_250)))
            .unwrap();
        seen_since_last_asked(&seen);

        playback_restarts_at(&mut coordinator, &libmpv, Duration::from_secs(1000));

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::from_secs(1000))]
        );
    }

    #[test]
    fn the_time_sought_that_libmpv_tells_only_after_the_seek_landed_is_not_shown() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        let half_a_frame_before = Duration::new(3422, 802_716_666);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582);
        seen_since_last_asked(&seen);

        coordinator
            .hear(News::Position(half_a_frame_before))
            .unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        coordinator.hear(News::Position(FRAME_102_582)).unwrap();
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
    }

    #[test]
    fn once_libmpv_told_another_position_after_a_landing_the_time_sought_is_a_position_again() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        let sought = Duration::from_secs(1000);
        coordinator.handle(seek_while_dragging_to(sought)).unwrap();
        playback_restarts_at(&mut coordinator, &libmpv, Duration::from_secs(999));
        coordinator
            .hear(News::Position(Duration::from_secs(999)))
            .unwrap();
        seen_since_last_asked(&seen);

        libmpv_comes_to_stand_at_and_tells_so(&mut coordinator, &libmpv, sought);

        assert_eq!(seen_since_last_asked(&seen), [the_picture_at(sought)]);
    }

    #[test]
    fn while_a_step_is_on_its_way_the_places_libmpv_tells_are_not_shown_until_it_landed() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        let next_frame = Duration::new(3422, 852_766_666);
        coordinator.handle(Command::StepForward).unwrap();

        coordinator.hear(News::Position(next_frame)).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        playback_restarts_at(&mut coordinator, &libmpv, next_frame);
        assert_eq!(seen_since_last_asked(&seen), [the_picture_at(next_frame)]);
    }

    #[test]
    fn while_the_recording_loads_nothing_is_shown_until_playback_first_restarts() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = loading(&libmpv, &seen);
        coordinator.hear(News::Started(ITS_ENTRY)).unwrap();

        coordinator.hear(News::Position(Duration::ZERO)).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        playback_restarts_at(&mut coordinator, &libmpv, Duration::ZERO);
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::ZERO)]
        );
    }

    #[test]
    fn a_restart_or_a_position_heard_before_the_recording_started_is_an_earlier_recordings() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = loading(&libmpv, &seen);

        coordinator.hear(News::PlaybackRestarted).unwrap();
        coordinator.hear(News::Position(FRAME_102_582)).unwrap();
        coordinator.hear(News::Started(AN_EARLIER_ENTRY)).unwrap();
        coordinator.hear(News::PlaybackRestarted).unwrap();
        coordinator.hear(News::Position(FRAME_102_582)).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        coordinator.hear(News::Started(ITS_ENTRY)).unwrap();
        coordinator.hear(News::Position(FRAME_102_582)).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::ZERO)]
        );
    }

    #[test]
    fn an_end_reached_heard_before_the_recording_started_is_an_earlier_recordings() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = loading(&libmpv, &seen);

        coordinator.hear(News::EndReached(true)).unwrap();
        coordinator.hear(News::Started(ITS_ENTRY)).unwrap();
        coordinator.hear(News::PlaybackRestarted).unwrap();
        coordinator.handle(Command::Play).unwrap();

        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(false)]);
    }

    #[test]
    fn when_the_entry_of_the_recording_cannot_be_read_the_first_start_heard_is_taken_for_its_own() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        *libmpv.entry_of_what_it_loads.borrow_mut() = Err(Unread::Refused(mpv::Error::Code(
            code::PROPERTY_UNAVAILABLE,
        )));
        let seen = Seen::default();
        let mut coordinator = loading(&libmpv, &seen);

        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        coordinator.hear(News::Started(ITS_ENTRY)).unwrap();
        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::ZERO)]
        );
    }

    fn asked_before_the_first_frame_landed(
        command: Command,
        received: &str,
    ) -> (ScriptedLibmpv, Vec<ViewUpdate>) {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = loading(&libmpv, &seen);

        coordinator.handle(command).unwrap();
        coordinator.hear(News::Started(ITS_ENTRY)).unwrap();
        coordinator.handle(command).unwrap();
        let answered = seen_since_last_asked(&seen);
        coordinator.hear(News::PlaybackRestarted).unwrap();

        assert!(
            coordinator.counted.to_string().contains(received),
            "{}",
            coordinator.counted
        );
        drop(coordinator);
        (libmpv, answered)
    }

    #[test]
    fn play_pause_and_steps_asked_before_the_first_frame_landed_are_counted_and_not_done() {
        for (command, received) in [
            (Command::Play, " play=2 "),
            (Command::Pause, " pause=2 "),
            (Command::StepForward, " step_forward=2 "),
            (Command::StepBack, " step_back=2 "),
        ] {
            let (libmpv, answered) = asked_before_the_first_frame_landed(command, received);

            assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT, "{command:?}");
            assert_eq!(answered, NOTHING_SEEN, "{command:?}");
        }
    }

    #[test]
    fn a_seek_asked_before_the_first_frame_landed_is_counted_and_answered_and_not_done() {
        for (command, received) in [
            (seek_to_rest_at(FRAME_102_582), " seek_resting=2 "),
            (seek_while_dragging_to(FRAME_102_582), " seek_dragging=2 "),
        ] {
            let (libmpv, answered) = asked_before_the_first_frame_landed(command, received);

            assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT, "{command:?}");
            assert_eq!(*libmpv.seeks_numbered.borrow(), [0_i64; 0], "{command:?}");
            assert_eq!(
                answered,
                [ViewUpdate::SeekTaken, ViewUpdate::SeekTaken],
                "{command:?}"
            );
        }
    }

    #[test]
    fn the_end_of_a_clip_dragged_before_the_first_frame_landed_is_moved_and_answered() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = loading(&libmpv, &seen);

        coordinator
            .handle(Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(30),
            })
            .unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [ViewUpdate::ClipDragged {
                clip: 0,
                now: Some(the_clip_from_10_seconds_ending_at(30)),
            }]
        );
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn a_position_told_once_loaded_is_shown_as_libmpv_has_it_now_though_it_told_of_no_pause() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = loading(&libmpv, &seen);
        coordinator.hear(News::Started(ITS_ENTRY)).unwrap();
        coordinator.hear(News::PlaybackRestarted).unwrap();
        seen_since_last_asked(&seen);

        coordinator.hear(News::Position(FRAME_102_582)).unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::ZERO)]
        );
    }

    #[test]
    fn a_position_that_cannot_be_read_at_a_landing_shows_nothing_and_lets_later_ones_through() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        libmpv_begins_the_newest_seek(&mut coordinator, &libmpv);
        seen_since_last_asked(&seen);
        *libmpv.seeking.borrow_mut() = Ok(false);
        *libmpv.position.borrow_mut() = Err(Unread::Refused(mpv::Error::Code(
            code::PROPERTY_UNAVAILABLE,
        )));

        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        coordinator.hear(News::Position(FRAME_102_582)).unwrap();
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
    }

    #[test]
    fn when_libmpv_cannot_tell_whether_it_still_seeks_a_restart_is_taken_for_the_landing() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        libmpv_begins_the_newest_seek(&mut coordinator, &libmpv);
        seen_since_last_asked(&seen);
        *libmpv.seeking.borrow_mut() = Err(Unread::NeitherYesNorNo("maybe".to_owned()));
        *libmpv.position.borrow_mut() = Ok(FRAME_102_582);

        coordinator.hear(News::PlaybackRestarted).unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
    }

    #[test]
    fn play_at_the_last_frame_seeks_to_the_beginning_first_and_then_plays() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, THE_LAST_FRAME);

        coordinator.handle(Command::Play).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [exact_seek_to("0.000000000"), ToLibmpv::Pause(false)]
        );
    }

    #[test]
    fn play_where_libmpv_stands_past_the_last_frame_starts_again_from_the_beginning() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, THE_END_OF_THE_SOUND);

        coordinator.handle(Command::Play).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [exact_seek_to("0.000000000"), ToLibmpv::Pause(false)]
        );
    }

    #[test]
    fn play_where_libmpv_said_the_end_was_reached_starts_again_from_the_beginning() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, FRAME_102_582);
        coordinator.hear(News::EndReached(true)).unwrap();

        coordinator.handle(Command::Play).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [exact_seek_to("0.000000000"), ToLibmpv::Pause(false)]
        );
    }

    #[test]
    fn play_anywhere_before_the_last_frame_only_plays() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, ONE_FRAME_BEFORE_THE_LAST);
        coordinator.hear(News::EndReached(false)).unwrap();

        coordinator.handle(Command::Play).unwrap();

        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(false)]);
    }

    #[test]
    fn the_position_told_while_playing_from_the_beginning_again_is_shown_once_that_seek_landed() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, THE_LAST_FRAME);
        coordinator.handle(Command::Play).unwrap();

        coordinator.hear(News::Position(Duration::ZERO)).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);

        playback_restarts_at(&mut coordinator, &libmpv, Duration::ZERO);
        libmpv_comes_to_stand_at_and_tells_so(&mut coordinator, &libmpv, Duration::from_millis(33));
        assert_eq!(
            seen_since_last_asked(&seen),
            [
                the_picture_at(Duration::ZERO),
                the_picture_at(Duration::from_millis(33)),
            ]
        );
    }

    #[test]
    fn after_a_seek_away_from_the_end_play_only_plays() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, THE_LAST_FRAME);
        coordinator.hear(News::EndReached(true)).unwrap();
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582);
        libmpv.sent_since_last_asked();

        coordinator.handle(Command::Play).unwrap();

        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(false)]);
    }

    #[test]
    fn play_while_a_seek_away_from_the_end_is_still_on_its_way_only_plays() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, THE_LAST_FRAME);
        coordinator.handle(seek_to_rest_at(FRAME_102_582)).unwrap();
        libmpv.sent_since_last_asked();

        coordinator.handle(Command::Play).unwrap();

        assert_eq!(libmpv.sent_since_last_asked(), [ToLibmpv::Pause(false)]);
    }

    #[test]
    fn dragging_the_end_of_a_clip_moves_it_and_answers_with_the_clip_as_it_is_now() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        coordinator
            .handle(Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(30),
            })
            .unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [ViewUpdate::ClipDragged {
                clip: 0,
                now: Some(the_clip_from_10_seconds_ending_at(30)),
            }]
        );
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn the_end_of_a_clip_dragged_before_its_marker_stops_at_the_marker() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        coordinator
            .handle(Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(12),
            })
            .unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [ViewUpdate::ClipDragged {
                clip: 0,
                now: Some(the_clip_from_10_seconds_ending_at(15)),
            }]
        );
    }

    #[test]
    fn dragging_the_end_of_a_clip_that_is_not_there_is_answered_without_a_clip() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);

        coordinator
            .handle(Command::DragClipEnd {
                clip: 7,
                to: Duration::from_secs(30),
            })
            .unwrap();

        assert_eq!(
            seen_since_last_asked(&seen),
            [ViewUpdate::ClipDragged { clip: 7, now: None }]
        );
    }

    #[test]
    fn the_marks_are_shown_and_then_the_recording_is_loaded_once_the_picture_can_be_drawn() {
        let outcome = run_until_it_ends(Staging::of_a_window_that_closed_at_once(
            ScriptedLibmpv::at_the_beginning(),
        ));

        assert!(outcome.ended.is_ok(), "{:?}", outcome.ended);
        assert_eq!(outcome.sent, what_is_asked_to_show_the_recording());
        assert_eq!(
            outcome.seen,
            [
                ViewUpdate::Marks {
                    markers: vec![THE_MARKER_AT_15_SECONDS],
                    clips: vec![the_clip_from_10_seconds_ending_at(20)],
                },
                ViewUpdate::Transport { playing: false },
            ]
        );
    }

    #[test]
    fn libmpv_is_paused_and_the_window_shown_that_nothing_plays_before_the_recording_is_loaded() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let sent_when_shown_that_nothing_plays = RefCell::new(None);
        let mut coordinator = Coordinator::new(
            &libmpv,
            Path::new(RECORDING),
            the_recordings_timeline(),
            a_minute_with_one_clip_from_10_to_20_seconds(),
            |update| {
                if update == (ViewUpdate::Transport { playing: false }) {
                    *sent_when_shown_that_nothing_plays.borrow_mut() =
                        Some(libmpv.sent.borrow().clone());
                }
                Ok::<(), &'static str>(())
            },
        );

        coordinator
            .load_once_the_picture_can_be_drawn(&a_picture_that(Ok(())))
            .unwrap();

        let load = command("loadfile", &[RECORDING]);
        assert!(
            libmpv
                .sent
                .borrow()
                .ends_with(&[ToLibmpv::Pause(true), load.clone()]),
            "{:?}",
            libmpv.sent.borrow()
        );
        assert!(
            sent_when_shown_that_nothing_plays
                .borrow()
                .as_ref()
                .is_some_and(|sent| !sent.contains(&load)),
            "{sent_when_shown_that_nothing_plays:?}"
        );
    }

    #[test]
    fn a_picture_that_cannot_be_drawn_stops_before_anything_is_asked_of_libmpv() {
        let outcome = run_until_it_ends(Staging {
            picture: a_picture_that(Err(picture::Error::NotOpenGl)),
            ..Staging::of_a_window_that_closed_at_once(ScriptedLibmpv::at_the_beginning())
        });

        assert!(
            matches!(
                outcome.ended,
                Err(Stopped::Playback(Error::Picture(picture::Error::NotOpenGl)))
            ),
            "{:?}",
            outcome.ended
        );
        assert_eq!(outcome.sent, NOTHING_SENT);
    }

    #[test]
    fn a_window_closed_before_it_was_painted_asks_nothing_of_libmpv() {
        let (never_told, told) = mpsc::sync_channel(1);
        drop(never_told);

        let outcome = run_until_it_ends(Staging {
            picture: told,
            ..Staging::of_a_window_that_closed_at_once(ScriptedLibmpv::at_the_beginning())
        });

        assert!(outcome.ended.is_ok(), "{:?}", outcome.ended);
        assert_eq!(outcome.sent, NOTHING_SENT);
    }

    #[test]
    fn what_the_window_asks_is_passed_on_to_libmpv_in_the_order_asked() {
        let asked = [
            Command::Play,
            Command::Pause,
            seek_to_rest_at(Duration::from_micros(3_422_826_500)),
        ];

        let outcome = run_until_it_ends(Staging::with(
            ScriptedLibmpv::with_news([Ok(News::Started(ITS_ENTRY)), Ok(News::PlaybackRestarted)]),
            a_window_that_closed_after_asking(asked),
        ));

        assert!(outcome.ended.is_ok(), "{:?}", outcome.ended);
        let mut expected = what_is_asked_to_show_the_recording();
        expected.extend([
            ToLibmpv::Pause(false),
            ToLibmpv::Pause(true),
            exact_seek_to("3422.802716666"),
        ]);
        assert_eq!(outcome.sent, expected);
        assert_eq!(outcome.seen.last(), Some(&ViewUpdate::SeekTaken));
    }

    #[test]
    fn what_libmpv_tells_before_the_window_asks_anything_is_shown() {
        let libmpv = ScriptedLibmpv::standing_at(Duration::from_millis(33));
        libmpv.news.borrow_mut().extend([
            Ok(News::Started(ITS_ENTRY)),
            Ok(News::Paused(true)),
            Ok(News::Other),
            Ok(News::PlaybackRestarted),
            Ok(News::Position(Duration::from_millis(33))),
        ]);

        let outcome = run_until_it_ends(Staging::of_a_window_that_closed_at_once(libmpv));

        assert!(outcome.ended.is_ok(), "{:?}", outcome.ended);
        assert_eq!(
            outcome.seen.get(WHAT_THE_WINDOW_IS_SHOWN_BEFORE_THE_LOAD..),
            Some(
                [
                    ViewUpdate::Transport { playing: false },
                    the_picture_at(Duration::from_millis(33)),
                    the_picture_at(Duration::from_millis(33)),
                ]
                .as_slice()
            )
        );
    }

    #[test]
    fn a_request_to_be_told_of_changes_that_libmpv_does_not_take_stops_before_the_loading() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        libmpv.refuses_to_observe.set(true);

        let outcome = run_until_it_ends(Staging::of_a_window_that_closed_at_once(libmpv));

        assert!(
            matches!(
                &outcome.ended,
                Err(Stopped::Playback(Error::NotObserved {
                    property: "time-pos",
                    why: mpv::Error::Code(code::COMMAND)
                }))
            ),
            "{:?}",
            outcome.ended
        );
        assert_eq!(outcome.sent, [observing("time-pos", Format::Double)]);
    }

    #[test]
    fn a_recording_is_not_loaded_when_libmpv_does_not_pause_first() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        libmpv.refuses_to_pause.set(true);

        let outcome = run_until_it_ends(Staging::of_a_window_that_closed_at_once(libmpv));

        assert!(
            matches!(
                &outcome.ended,
                Err(Stopped::Playback(Error::NotPaused { recording, why: mpv::Error::Code(code::COMMAND) }))
                    if recording == Path::new(RECORDING)
            ),
            "{:?}",
            outcome.ended
        );
        assert_eq!(outcome.sent.last(), Some(&ToLibmpv::Pause(true)));
    }

    #[test]
    fn a_request_to_load_that_libmpv_does_not_take_names_the_recording() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        libmpv.refuses_commands_named.set(Some("loadfile"));

        let outcome = run_until_it_ends(Staging::of_a_window_that_closed_at_once(libmpv));

        assert!(
            matches!(
                &outcome.ended,
                Err(Stopped::Playback(Error::LoadNotAsked { recording, why: mpv::Error::Code(code::COMMAND) }))
                    if recording == Path::new(RECORDING)
            ),
            "{:?}",
            outcome.ended
        );
    }

    #[test]
    fn a_recording_libmpv_cannot_show_is_reported_with_its_name_and_the_reason() {
        let libmpv = ScriptedLibmpv::with_news([
            Ok(News::Started(ITS_ENTRY)),
            Err(Trouble::TheFileFailed(
                ITS_ENTRY,
                mpv::Error::Code(code::LOADING_FAILED),
            )),
        ]);
        let (_window, commands) = mpsc::sync_channel(1);

        let outcome = run_until_it_ends(Staging::with(libmpv, commands));

        assert!(
            matches!(
                &outcome.ended,
                Err(Stopped::Playback(Error::RecordingRefused { recording, why: mpv::Error::Code(code::LOADING_FAILED) }))
                    if recording == Path::new(RECORDING)
            ),
            "{:?}",
            outcome.ended
        );
    }

    fn once_a_recording_has_started_on_a_libmpv_that_tells_of_a_picture(
        has_a_picture: Result<bool, Unread>,
        refuses_commands_named: Option<&'static str>,
    ) -> Outcome {
        let libmpv =
            ScriptedLibmpv::with_news([Ok(News::Started(ITS_ENTRY)), Ok(News::PlaybackRestarted)]);
        *libmpv.has_a_picture.borrow_mut() = has_a_picture;
        libmpv.refuses_commands_named.set(refuses_commands_named);
        run_until_it_ends(Staging::of_a_window_that_closed_at_once(libmpv))
    }

    fn is_stopped_for_want_of_a_picture<T>(
        ended: &Result<T, Stopped<Error, &'static str>>,
    ) -> bool {
        matches!(
            ended,
            Err(Stopped::Playback(Error::NoPicture { recording }))
                if recording == Path::new(RECORDING)
        )
    }

    #[test]
    fn a_recording_libmpv_has_no_picture_for_is_unloaded_and_reported_with_its_name() {
        let outcome =
            once_a_recording_has_started_on_a_libmpv_that_tells_of_a_picture(Ok(false), None);

        assert!(
            is_stopped_for_want_of_a_picture(&outcome.ended),
            "{:?}",
            outcome.ended
        );
        assert_eq!(outcome.sent.last(), Some(&command("stop", &[])));
        assert!(
            !outcome.seen.contains(&the_picture_at(Duration::ZERO)),
            "{:?}",
            outcome.seen
        );
    }

    #[test]
    fn a_recording_without_a_picture_is_reported_also_when_libmpv_does_not_unload_it() {
        let outcome = once_a_recording_has_started_on_a_libmpv_that_tells_of_a_picture(
            Ok(false),
            Some("stop"),
        );

        assert!(
            is_stopped_for_want_of_a_picture(&outcome.ended),
            "{:?}",
            outcome.ended
        );
    }

    #[test]
    fn a_recording_is_served_when_libmpv_has_a_picture_for_it_or_cannot_say_whether_it_has() {
        let cannot_say = Err(Unread::Refused(mpv::Error::Code(code::PROPERTY_ERROR)));
        for has_a_picture in [Ok(true), cannot_say] {
            let outcome = once_a_recording_has_started_on_a_libmpv_that_tells_of_a_picture(
                has_a_picture.clone(),
                None,
            );

            assert!(
                matches!(outcome.ended, Ok(Served::UntilTheWindowClosed)),
                "{has_a_picture:?}: {:?}",
                outcome.ended
            );
            assert_eq!(outcome.sent, what_is_asked_to_show_the_recording());
            assert_eq!(outcome.seen.last(), Some(&the_picture_at(Duration::ZERO)));
        }
    }

    #[test]
    fn a_recording_already_shown_is_not_asked_again_whether_libmpv_has_a_picture_for_it() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = resting_at(&libmpv, &seen, Duration::ZERO);
        *libmpv.has_a_picture.borrow_mut() = Ok(false);
        coordinator
            .handle(seek_to_rest_at(Duration::from_secs(8)))
            .unwrap();
        libmpv.sent_since_last_asked();
        seen_since_last_asked(&seen);

        playback_restarts_at(&mut coordinator, &libmpv, Duration::from_secs(8));

        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::from_secs(8))]
        );
    }

    #[test]
    fn a_failure_of_an_earlier_recording_does_not_stop_the_serving_of_this_one() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let arrivals = arrivals_of([
            Arrived::Troubled(Trouble::TheFileFailed(
                AN_EARLIER_ENTRY,
                mpv::Error::Code(code::LOADING_FAILED),
            )),
            Arrived::Heard(News::Started(ITS_ENTRY)),
            Arrived::Heard(News::PlaybackRestarted),
            Arrived::TheWindowCloses,
        ]);

        let (ended, seen) = served(&libmpv, &arrivals);

        assert!(
            matches!(ended, Ok(Served::UntilTheWindowClosed)),
            "{ended:?}"
        );
        assert_eq!(seen.last(), Some(&the_picture_at(Duration::ZERO)));
    }

    fn served_without_its_entry_read(arrived: impl IntoIterator<Item = Arrived>) -> Ended {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        *libmpv.entry_of_what_it_loads.borrow_mut() = Err(Unread::Refused(mpv::Error::Code(
            code::PROPERTY_UNAVAILABLE,
        )));
        let (ended, _seen) = served(&libmpv, &arrivals_of(arrived));
        ended
    }

    #[test]
    fn when_the_entry_of_the_recording_cannot_be_read_any_failed_file_heard_before_a_start_is_its_own()
     {
        let ended = served_without_its_entry_read([
            Arrived::Troubled(Trouble::TheFileFailed(
                ITS_ENTRY,
                mpv::Error::Code(code::LOADING_FAILED),
            )),
            Arrived::TheWindowCloses,
        ]);

        assert!(
            matches!(
                ended,
                Err(Stopped::Playback(Error::RecordingRefused { .. }))
            ),
            "{ended:?}"
        );
    }

    #[test]
    fn when_the_entry_of_the_recording_cannot_be_read_any_failed_file_heard_after_a_start_is_its_own()
     {
        let ended = served_without_its_entry_read([
            Arrived::Heard(News::Started(AN_EARLIER_ENTRY)),
            Arrived::Troubled(Trouble::TheFileFailed(
                ITS_ENTRY,
                mpv::Error::Code(code::LOADING_FAILED),
            )),
            Arrived::TheWindowCloses,
        ]);

        assert!(
            matches!(
                ended,
                Err(Stopped::Playback(Error::RecordingRefused { .. }))
            ),
            "{ended:?}"
        );
    }

    #[test]
    fn libmpv_shutting_down_while_the_window_is_open_is_reported() {
        let libmpv = ScriptedLibmpv::with_news([Ok(News::Other), Err(Trouble::ShutDown)]);
        let (_window, commands) = mpsc::sync_channel(1);

        let outcome = run_until_it_ends(Staging::with(libmpv, commands));

        assert!(
            matches!(outcome.ended, Err(Stopped::Playback(Error::ShutDown))),
            "{:?}",
            outcome.ended
        );
    }

    #[test]
    fn a_recording_whose_name_is_not_utf_8_is_refused_before_libmpv_is_told_to_load_anything() {
        let name = PathBuf::from(OsString::from_wide(&[HALF_OF_A_SURROGATE_PAIR]));

        let outcome = run_until_it_ends(Staging {
            recording: name.clone(),
            ..Staging::of_a_window_that_closed_at_once(ScriptedLibmpv::at_the_beginning())
        });

        assert!(
            matches!(
                &outcome.ended,
                Err(Stopped::Playback(Error::NameNotUtf8(NameNotUtf8(refused)))) if *refused == name
            ),
            "{:?}",
            outcome.ended
        );
        assert!(
            outcome
                .sent
                .iter()
                .all(|sent| matches!(sent, ToLibmpv::Observe(_))),
            "{:?}",
            outcome.sent
        );
    }

    #[test]
    fn a_window_that_cannot_be_reached_stops_the_coordinator_with_what_the_window_said() {
        let outcome = run_until_it_ends(Staging {
            the_window_fails_with: Some("the window is gone"),
            ..Staging::of_a_window_that_closed_at_once(ScriptedLibmpv::at_the_beginning())
        });

        assert!(
            matches!(outcome.ended, Err(Stopped::Window("the window is gone"))),
            "{:?}",
            outcome.ended
        );
        assert_eq!(outcome.sent, NOTHING_SENT);
    }

    #[test]
    fn at_the_end_the_frames_libmpv_last_said_it_dropped_are_told() {
        let libmpv =
            ScriptedLibmpv::with_news([Ok(News::FramesDropped(2)), Ok(News::FramesDropped(3))]);

        let outcome = run_until_it_ends(Staging::of_a_window_that_closed_at_once(libmpv));

        assert_eq!(outcome.frames_dropped, FramesDropped(Some(3)));
        assert_eq!(outcome.frames_dropped.to_string(), "mpv_dropped=3");
    }

    #[test]
    fn frames_dropped_that_libmpv_never_told_are_not_known() {
        let libmpv = ScriptedLibmpv::at_the_beginning();

        let outcome = run_until_it_ends(Staging::of_a_window_that_closed_at_once(libmpv));

        assert_eq!(outcome.frames_dropped, FramesDropped(None));
        assert_eq!(outcome.frames_dropped.to_string(), "mpv_dropped=unknown");
    }

    #[test]
    fn what_the_window_asked_and_what_libmpv_took_are_counted_and_told_at_the_end() {
        let libmpv = ScriptedLibmpv::with_news([
            Ok(News::Started(ITS_ENTRY)),
            Ok(News::Paused(true)),
            Ok(News::PlaybackRestarted),
        ]);
        let asked = [
            Command::StepForward,
            Command::StepBack,
            Command::StepBack,
            Command::Play,
            Command::Pause,
            seek_while_dragging_to(Duration::from_secs(7)),
            seek_while_dragging_to(Duration::from_secs(8)),
            seek_to_rest_at(Duration::from_secs(8)),
            Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(19),
            },
        ];

        let outcome = run_until_it_ends(Staging::with(
            libmpv,
            a_window_that_closed_after_asking(asked),
        ));

        assert!(outcome.ended.is_ok(), "{:?}", outcome.ended);
        assert_eq!(
            outcome.counted.to_string(),
            "received: play=1 pause=1 seek_resting=1 seek_dragging=2 step_forward=1 step_back=2 \
             drag_clip_end=1 sent: pause_yes=4 pause_no=1 seek_exact=1 seek_keyframes=2 \
             frame_step_forward=1 frame_step_back=0"
        );
    }

    #[test]
    fn a_command_libmpv_refuses_is_counted_as_received_and_not_as_sent() {
        let libmpv = ScriptedLibmpv::with_news([
            Ok(News::Started(ITS_ENTRY)),
            Ok(News::Paused(true)),
            Ok(News::PlaybackRestarted),
        ]);
        libmpv.refuses_commands_named.set(Some("frame-step"));

        let outcome = run_until_it_ends(Staging::with(
            libmpv,
            a_window_that_closed_after_asking([Command::StepForward]),
        ));

        assert!(outcome.ended.is_ok(), "{:?}", outcome.ended);
        assert_eq!(
            outcome.counted.to_string(),
            "received: play=0 pause=0 seek_resting=0 seek_dragging=0 step_forward=1 step_back=0 \
             drag_clip_end=0 sent: pause_yes=1 pause_no=0 seek_exact=0 seek_keyframes=0 \
             frame_step_forward=0 frame_step_back=0"
        );
    }

    #[test]
    fn a_recording_that_was_never_loaded_ends_with_nothing_counted() {
        let outcome = run_until_it_ends(Staging {
            picture: a_picture_that(Err(picture::Error::NotOpenGl)),
            ..Staging::with(
                ScriptedLibmpv::at_the_beginning(),
                a_window_that_closed_after_asking([Command::Play]),
            )
        });

        assert!(outcome.ended.is_err(), "{:?}", outcome.ended);
        assert_eq!(outcome.counted, Counted::default());
    }

    fn arrivals_of(arrived: impl IntoIterator<Item = Arrived>) -> Arrivals {
        let (put, _close, arrivals) = arrivals::queue();
        for arrived in arrived {
            put.try_send(arrived).unwrap();
        }
        arrivals
    }

    fn served(libmpv: &ScriptedLibmpv, arrivals: &Arrivals) -> (Ended, Vec<ViewUpdate>) {
        served_carrying(libmpv, arrivals, &mut Carried::default())
    }

    fn served_carrying(
        libmpv: &ScriptedLibmpv,
        arrivals: &Arrivals,
        carried: &mut Carried,
    ) -> (Ended, Vec<ViewUpdate>) {
        let mut seen = Vec::new();
        let ran = run(
            libmpv,
            Recording {
                file: Path::new(RECORDING),
                timeline: the_recordings_timeline(),
                marks: a_minute_with_one_clip_from_10_to_20_seconds(),
                shown_first: ShownFirst::ItsFirstFrame,
            },
            &a_picture_that(Ok(())),
            arrivals,
            carried,
            || Some(()),
            |update| {
                seen.push(update);
                Ok(())
            },
        );
        (ran.ended, seen)
    }

    #[test]
    fn a_second_recording_on_the_same_player_is_not_observed_again_and_its_seeks_are_numbered_on() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let mut carried = Carried::default();
        let first = arrivals_of([
            Arrived::Heard(News::Started(ITS_ENTRY)),
            Arrived::Heard(News::PlaybackRestarted),
            Arrived::Asked(seek_to_rest_at(FRAME_102_582)),
            Arrived::Open,
        ]);
        let second = arrivals_of([
            Arrived::Heard(News::Started(ITS_ENTRY)),
            Arrived::Heard(News::PlaybackRestarted),
            Arrived::Asked(seek_to_rest_at(FRAME_102_582)),
            Arrived::TheWindowCloses,
        ]);
        let observations = |sent: &[ToLibmpv]| {
            sent.iter()
                .filter(|sent| matches!(sent, ToLibmpv::Observe(_)))
                .count()
        };

        let (first_ended, _seen) = served_carrying(&libmpv, &first, &mut carried);
        let sent_for_the_first = libmpv.sent.take();
        let (second_ended, _seen) = served_carrying(&libmpv, &second, &mut carried);
        let sent_for_the_second = libmpv.sent.take();

        assert!(first_ended.is_ok(), "{first_ended:?}");
        assert!(second_ended.is_ok(), "{second_ended:?}");

        assert_eq!(observations(&sent_for_the_first), 6);
        assert_eq!(observations(&sent_for_the_second), 0);
        assert!(
            sent_for_the_second.iter().any(|sent| matches!(
                sent,
                ToLibmpv::Command {
                    name: "loadfile",
                    ..
                }
            )),
            "{sent_for_the_second:?}"
        );
        assert_eq!(*libmpv.seeks_numbered.borrow(), [1, 2]);
    }

    #[test]
    fn what_the_window_asks_and_what_libmpv_says_are_served_in_the_order_they_arrive() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let arrivals = arrivals_of([
            Arrived::Heard(News::Started(ITS_ENTRY)),
            Arrived::Heard(News::PlaybackRestarted),
            Arrived::Heard(News::Paused(true)),
            Arrived::Asked(Command::Play),
            Arrived::Heard(News::Paused(false)),
            Arrived::Asked(Command::Pause),
            Arrived::Heard(News::Paused(true)),
            Arrived::TheWindowCloses,
        ]);

        let (ended, seen) = served(&libmpv, &arrivals);

        assert!(ended.is_ok(), "{ended:?}");
        assert_eq!(
            seen.get(WHAT_THE_WINDOW_IS_SHOWN_BEFORE_THE_LOAD..),
            Some(
                [
                    the_picture_at(Duration::ZERO),
                    ViewUpdate::Transport { playing: false },
                    ViewUpdate::Transport { playing: true },
                    ViewUpdate::Transport { playing: false },
                ]
                .as_slice()
            )
        );
        assert_eq!(
            libmpv
                .sent
                .take()
                .get(what_is_asked_to_show_the_recording().len()..),
            Some([ToLibmpv::Pause(false), ToLibmpv::Pause(true)].as_slice())
        );
    }

    #[test]
    fn asking_to_open_another_recording_ends_the_serving_of_this_one_and_leaves_what_follows() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let arrivals = arrivals_of([
            Arrived::Heard(News::Paused(true)),
            Arrived::Open,
            Arrived::Asked(Command::Play),
        ]);

        let (ended, _seen) = served(&libmpv, &arrivals);

        assert!(
            matches!(ended, Ok(Served::UntilAnotherWasAskedFor(()))),
            "{ended:?}"
        );
        assert_eq!(
            arrivals.queue_for_tests().try_iter().collect::<Vec<_>>(),
            [Arrived::Asked(Command::Play)]
        );
    }

    #[test]
    fn a_request_to_open_a_recording_that_was_handed_over_already_does_not_end_the_serving() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let arrivals = arrivals_of([Arrived::Open, Arrived::TheWindowCloses]);

        let ran = run(
            &libmpv,
            the_recording_showing_first(ShownFirst::ItsFirstFrame),
            &a_picture_that(Ok(())),
            &arrivals,
            &mut Carried::default(),
            || None::<()>,
            |_update| Ok::<(), &'static str>(()),
        );

        assert!(
            matches!(ran.ended, Ok(Served::UntilTheWindowClosed)),
            "{:?}",
            ran.ended
        );
    }

    fn the_recording_showing_first(shown_first: ShownFirst) -> Recording<'static> {
        Recording {
            file: Path::new(RECORDING),
            timeline: the_recordings_timeline(),
            marks: a_minute_with_one_clip_from_10_to_20_seconds(),
            shown_first,
        }
    }

    const HALF_A_FRAME_BEFORE_FRAME_102_582: &str = "3422.802716666";

    fn loaded_to_show_first_the_frame_at<'a>(
        libmpv: &'a ScriptedLibmpv,
        seen: &Seen,
        time: Duration,
    ) -> Staged<'a> {
        let mut coordinator = loading(libmpv, seen).showing_first(ShownFirst::TheFrameAt(time));
        coordinator.hear(News::Started(ITS_ENTRY)).unwrap();
        coordinator
    }

    #[test]
    fn a_frame_to_show_first_is_sought_exactly_once_the_first_has_landed_and_only_it_is_shown() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = loaded_to_show_first_the_frame_at(&libmpv, &seen, FRAME_102_582);
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);

        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(
            libmpv.sent_since_last_asked(),
            [exact_seek_to(HALF_A_FRAME_BEFORE_FRAME_102_582)]
        );
        coordinator.hear(News::Position(Duration::ZERO)).unwrap();
        coordinator.hear(News::PlaybackRestarted).unwrap();
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);
        assert_eq!(coordinator.position, None);

        playback_restarts_at(&mut coordinator, &libmpv, FRAME_102_582);
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(FRAME_102_582)]
        );
        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
    }

    #[test]
    fn a_recording_gone_back_to_that_libmpv_has_no_picture_for_is_unloaded_and_sought_nowhere() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        *libmpv.has_a_picture.borrow_mut() = Ok(false);
        let seen = Seen::default();
        let mut coordinator = loaded_to_show_first_the_frame_at(&libmpv, &seen, FRAME_102_582);

        let heard = coordinator.hear(News::PlaybackRestarted);

        assert!(is_stopped_for_want_of_a_picture(&heard), "{heard:?}");
        assert_eq!(libmpv.sent_since_last_asked(), [command("stop", &[])]);
        assert_eq!(seen_since_last_asked(&seen), NOTHING_SEEN);
    }

    #[test]
    fn what_is_asked_before_the_frame_to_show_first_has_landed_is_not_done() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let seen = Seen::default();
        let mut coordinator = loaded_to_show_first_the_frame_at(&libmpv, &seen, FRAME_102_582);
        coordinator.hear(News::PlaybackRestarted).unwrap();
        libmpv.sent_since_last_asked();

        for command in [
            Command::Play,
            Command::StepForward,
            seek_to_rest_at(Duration::from_secs(8)),
        ] {
            coordinator.handle(command).unwrap();
        }

        assert_eq!(libmpv.sent_since_last_asked(), NOTHING_SENT);
        assert_eq!(seen_since_last_asked(&seen), [ViewUpdate::SeekTaken]);
    }

    #[test]
    fn a_frame_to_show_first_that_libmpv_refuses_to_seek_to_leaves_the_first_frame_shown() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        libmpv.refuses_commands_named.set(Some("seek"));
        let seen = Seen::default();
        let mut coordinator = loaded_to_show_first_the_frame_at(&libmpv, &seen, FRAME_102_582);

        coordinator.hear(News::PlaybackRestarted).unwrap();

        assert_eq!(
            libmpv.sent_since_last_asked(),
            [exact_seek_to(HALF_A_FRAME_BEFORE_FRAME_102_582)]
        );
        assert_eq!(
            seen_since_last_asked(&seen),
            [the_picture_at(Duration::ZERO)]
        );
    }

    #[test]
    fn where_the_recording_stood_and_its_marks_are_handed_back_when_the_serving_ends() {
        let libmpv = ScriptedLibmpv::standing_at(FRAME_102_582);
        let arrivals = arrivals_of([
            Arrived::Heard(News::Started(ITS_ENTRY)),
            Arrived::Heard(News::PlaybackRestarted),
            Arrived::Asked(Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(30),
            }),
            Arrived::TheWindowCloses,
        ]);

        let ran = run(
            &libmpv,
            the_recording_showing_first(ShownFirst::ItsFirstFrame),
            &a_picture_that(Ok(())),
            &arrivals,
            &mut Carried::default(),
            || None::<()>,
            |_update| Ok::<(), &'static str>(()),
        );

        assert_eq!(ran.stood_at, Some(FRAME_102_582));
        assert_eq!(ran.marks.clips(), [the_clip_from_10_seconds_ending_at(30)]);
    }

    #[test]
    fn a_window_that_closes_ends_the_serving_and_says_so() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let arrivals = arrivals_of([Arrived::TheWindowCloses]);

        let (ended, _seen) = served(&libmpv, &arrivals);

        assert!(
            matches!(ended, Ok(Served::UntilTheWindowClosed)),
            "{ended:?}"
        );
    }

    #[test]
    fn a_close_told_while_the_queue_is_full_ends_the_serving_before_what_waits_is_served() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let (queue, close, arrivals) = arrivals::queue();
        while queue.try_send(Arrived::Heard(News::Paused(false))).is_ok() {}

        close.tell();
        drop((queue, close));
        let (ended, seen) = served(&libmpv, &arrivals);

        assert!(
            matches!(ended, Ok(Served::UntilTheWindowClosed)),
            "{ended:?}"
        );
        assert_eq!(
            seen.len(),
            WHAT_THE_WINDOW_IS_SHOWN_BEFORE_THE_LOAD,
            "{seen:?}"
        );
    }

    #[test]
    fn a_failure_libmpv_tells_after_the_window_said_it_closes_is_no_failure() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let arrivals = arrivals_of([
            Arrived::TheWindowCloses,
            Arrived::Troubled(Trouble::TheFileFailed(
                ITS_ENTRY,
                mpv::Error::Code(code::VO_INIT_FAILED),
            )),
        ]);

        let (ended, _seen) = served(&libmpv, &arrivals);

        assert!(ended.is_ok(), "{ended:?}");
    }

    #[test]
    fn nothing_that_arrives_after_the_window_said_it_closes_is_served() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let arrivals = arrivals_of([
            Arrived::TheWindowCloses,
            Arrived::Asked(Command::Play),
            Arrived::Heard(News::Paused(false)),
        ]);

        let (ended, seen) = served(&libmpv, &arrivals);

        assert!(ended.is_ok(), "{ended:?}");
        assert_eq!(
            seen.len(),
            WHAT_THE_WINDOW_IS_SHOWN_BEFORE_THE_LOAD,
            "{seen:?}"
        );
        assert_eq!(libmpv.sent.take(), what_is_asked_to_show_the_recording());
    }

    #[test]
    fn a_failure_libmpv_reports_that_is_not_the_files_is_told_as_what_it_is() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let (_the_window_stays_open, arrivals) = {
            let (put, _close, arrivals) = arrivals::queue();
            put.send(Arrived::Troubled(Trouble::Reported(mpv::Error::Code(
                code::PROPERTY_ERROR,
            ))))
            .unwrap();
            (put, arrivals)
        };

        let (ended, _seen) = served(&libmpv, &arrivals);

        assert!(
            matches!(
                ended,
                Err(Stopped::Playback(Error::Reported(mpv::Error::Code(
                    code::PROPERTY_ERROR
                ))))
            ),
            "{ended:?}"
        );
        assert_eq!(
            ended.unwrap_err().to_string(),
            "libmpv reported a failure: libmpv error -11"
        );
    }

    #[test]
    fn when_nobody_is_left_who_could_ask_or_tell_the_coordinator_ends_without_failure() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let arrivals = arrivals_of([Arrived::Heard(News::Paused(true))]);

        let (ended, _seen) = served(&libmpv, &arrivals);

        assert!(ended.is_ok(), "{ended:?}");
    }

    #[test]
    fn while_nothing_arrives_the_coordinator_waits_and_asks_libmpv_nothing() {
        let libmpv = ScriptedLibmpv::at_the_beginning();
        let (put, _close, arrivals) = arrivals::queue();
        let closing_later = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            put.send(Arrived::TheWindowCloses).unwrap();
        });

        let (ended, _seen) = served(&libmpv, &arrivals);

        closing_later.join().unwrap();
        assert!(ended.is_ok(), "{ended:?}");
        assert_eq!(libmpv.sent.take(), what_is_asked_to_show_the_recording());
        assert_eq!(
            libmpv.times_asked_whether_it_seeks_or_where_it_stands.get(),
            0
        );
    }
}
