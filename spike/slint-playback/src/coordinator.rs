use crate::clips::{Clip, Marker, Marks};
use crate::schedule::{Statistics, Summary, take_due};
use crate::timing::FrameRate;
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::iter;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const TIME_BETWEEN_TURNS_OF_WORK: Duration = Duration::from_millis(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Play {
        viewer_width: u32,
    },
    Pause,
    StepBack {
        viewer_width: u32,
    },
    StepForward {
        viewer_width: u32,
    },
    Seek {
        to: Duration,
        viewer_width: u32,
        sought: Sought,
    },
    DragClipEnd {
        clip: usize,
        to: Duration,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sought {
    WhileDragging,
    ToRestThere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
    pub frame_rate: FrameRate,
    pub last_frame: u64,
}

impl Timeline {
    pub fn frame_at(self, time: Duration) -> u64 {
        self.frame_rate.frame_nearest(time).min(self.last_frame)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
    Paused,
    Playing,
}

#[derive(Debug)]
pub struct Frame {
    pub pixels: SharedPixelBuffer<Rgba8Pixel>,
    pub number: u64,
    pub time: Duration,
}

#[derive(Debug)]
pub enum ViewUpdate {
    Transport {
        playing: bool,
    },
    Picture {
        frame: Frame,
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
    Rendered(Rendered),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Played { offset_from_sound: Option<Duration> },
    Fetched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rendered {
    pub frame: u64,
    pub shown: Shown,
    pub seen_at: Instant,
    pub frames_dropped_so_far: u64,
}

#[derive(Debug)]
pub enum Arrival {
    Frame(Frame),
    NothingYet,
    Ended,
}

pub trait Session: Sized {
    type Failure;

    fn release_sound(&mut self) -> Result<(), Self::Failure>;
    fn hold_sound(&mut self) -> Result<(), Self::Failure>;
    fn clock(&mut self) -> Duration;
    fn sound_is_over(&self) -> bool;
    fn next_frame(&mut self) -> Result<Arrival, Self::Failure>;
    fn finish(self) -> Result<(), Self::Failure>;
}

pub trait Still {
    type Failure;

    fn frame(&mut self) -> Result<Arrival, Self::Failure>;
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Stopped<P, W> {
    #[error("{0}")]
    Playback(P),
    #[error("the window could not be reached: {0}")]
    Window(W),
}

impl Playback {
    pub fn after(command: Command) -> Option<Self> {
        match command {
            Command::Play { .. } => Some(Self::Playing),
            Command::Pause | Command::StepBack { .. } | Command::StepForward { .. } => {
                Some(Self::Paused)
            }
            Command::Seek { .. } | Command::DragClipEnd { .. } => None,
        }
    }
}

struct Running<S> {
    session: S,
    waiting: Option<Frame>,
    first_frame_is_presented: bool,
    sound_is_released: bool,
}

struct Looked {
    due: Option<Frame>,
    skipped: u64,
    recording_ended: bool,
}

impl<S: Session> Running<S> {
    fn starting(session: S) -> Self {
        Self {
            session,
            waiting: None,
            first_frame_is_presented: false,
            sound_is_released: false,
        }
    }

    fn hold_the_sound(&mut self) -> Result<(), S::Failure> {
        if self.sound_is_released {
            self.session.hold_sound()?;
            self.sound_is_released = false;
        }
        Ok(())
    }

    fn release_the_sound_once_the_picture_shows(&mut self) -> Result<(), S::Failure> {
        if self.first_frame_is_presented && !self.sound_is_released {
            self.session.release_sound()?;
            self.sound_is_released = true;
        }
        Ok(())
    }

    fn look_at_the_clock(&mut self) -> Result<Looked, S::Failure> {
        let clock = self.session.clock();
        let mut recording_ended = false;
        let mut failure = None;
        let arriving = iter::from_fn(|| match self.session.next_frame() {
            Ok(Arrival::Frame(frame)) => Some(frame),
            Ok(Arrival::NothingYet) => None,
            Ok(Arrival::Ended) => {
                recording_ended = true;
                None
            }
            Err(unread) => {
                failure = Some(unread);
                None
            }
        });
        let due = take_due(
            self.waiting.take().into_iter().chain(arriving),
            |frame| frame.time,
            clock,
        );
        if let Some(unread) = failure {
            return Err(unread);
        }
        self.waiting = due.waiting;
        Ok(Looked {
            due: due.newest,
            skipped: due.skipped,
            recording_ended: recording_ended && self.waiting.is_none(),
        })
    }
}

enum Next {
    Command(Command),
    Work,
    WindowClosed,
}

struct Wanted {
    frame: u64,
    viewer_width: u32,
    asked_at: Instant,
}

struct Fetching<T> {
    still: T,
    asked_at: Instant,
}

enum Presenting {
    Played { frame: u64, time: Duration },
    PlayedByASessionThatEnded { frame: u64 },
    Fetched { frame: u64, asked_at: Instant },
}

struct Coordinator<S, T, Start, Fetch, Show, Painted> {
    timeline: Timeline,
    marks: Marks,
    start: Start,
    fetch: Fetch,
    show: Show,
    frames_painted: Painted,
    playback: Playback,
    running: Option<Running<S>>,
    position: u64,
    recording_ended: bool,
    wanted: Option<Wanted>,
    fetching: Option<Fetching<T>>,
    frames_handed_over: u64,
    presenting: Option<Presenting>,
    statistics: Statistics,
}

impl<S, T, W, Start, Fetch, Show, Painted> Coordinator<S, T, Start, Fetch, Show, Painted>
where
    S: Session,
    T: Still<Failure = S::Failure>,
    Start: FnMut(u64, u32) -> Result<S, S::Failure>,
    Fetch: FnMut(u64, u32) -> Result<T, S::Failure>,
    Show: FnMut(ViewUpdate) -> Result<(), W>,
    Painted: Fn() -> u64,
{
    fn new(
        timeline: Timeline,
        marks: Marks,
        start: Start,
        fetch: Fetch,
        show: Show,
        frames_painted: Painted,
    ) -> Self {
        Self {
            timeline,
            marks,
            start,
            fetch,
            show,
            frames_painted,
            playback: Playback::Paused,
            running: None,
            position: 0,
            recording_ended: false,
            wanted: None,
            fetching: None,
            frames_handed_over: 0,
            presenting: None,
            statistics: Statistics::default(),
        }
    }

    fn serve(&mut self, commands: &Receiver<Command>) -> Result<(), Stopped<S::Failure, W>> {
        loop {
            match self.next(commands) {
                Next::Command(command) => self.handle(command)?,
                Next::Work => {
                    self.advance()?;
                    thread::sleep(TIME_BETWEEN_TURNS_OF_WORK);
                }
                Next::WindowClosed => return Ok(()),
            }
        }
    }

    fn next(&self, commands: &Receiver<Command>) -> Next {
        if self.has_work_between_commands() {
            match commands.try_recv() {
                Ok(command) => Next::Command(command),
                Err(TryRecvError::Empty) => Next::Work,
                Err(TryRecvError::Disconnected) => Next::WindowClosed,
            }
        } else {
            commands.recv().map_or(Next::WindowClosed, Next::Command)
        }
    }

    fn has_work_between_commands(&self) -> bool {
        self.playback == Playback::Playing
            || self.wanted.is_some()
            || self.fetching.is_some()
            || matches!(self.presenting, Some(Presenting::Fetched { .. }))
    }

    fn handle(&mut self, command: Command) -> Result<(), Stopped<S::Failure, W>> {
        match command {
            Command::Play { viewer_width } => self.play(viewer_width)?,
            Command::Pause => self.hold_the_sound()?,
            Command::StepBack { viewer_width } => {
                self.hold_the_sound()?;
                self.go_to(self.position.saturating_sub(1), viewer_width);
            }
            Command::StepForward { viewer_width } => {
                self.hold_the_sound()?;
                self.go_to(self.position.saturating_add(1), viewer_width);
            }
            Command::Seek {
                to, viewer_width, ..
            } => {
                self.go_to(self.timeline.frame_at(to), viewer_width);
                (self.show)(ViewUpdate::SeekTaken).map_err(Stopped::Window)?;
            }
            Command::DragClipEnd { clip, to } => self.drag_clip_end(clip, to)?,
        }
        match Playback::after(command) {
            Some(playback) => self.show_transport(playback),
            None => Ok(()),
        }
    }

    fn show_the_marks(&mut self) -> Result<(), Stopped<S::Failure, W>> {
        (self.show)(ViewUpdate::Marks {
            markers: self.marks.markers().to_vec(),
            clips: self.marks.clips().to_vec(),
        })
        .map_err(Stopped::Window)
    }

    fn drag_clip_end(&mut self, clip: usize, to: Duration) -> Result<(), Stopped<S::Failure, W>> {
        let now = self.marks.drag_clip_end(clip, to);
        if now.is_none() {
            eprintln!("there is no clip {clip} whose end could be dragged");
        }
        (self.show)(ViewUpdate::ClipDragged { clip, now }).map_err(Stopped::Window)
    }

    fn go_to(&mut self, frame: u64, viewer_width: u32) {
        let frame = frame.min(self.timeline.last_frame);
        self.position = frame;
        self.recording_ended = false;
        self.wanted = Some(Wanted {
            frame,
            viewer_width,
            asked_at: Instant::now(),
        });
    }

    fn play(&mut self, viewer_width: u32) -> Result<(), Stopped<S::Failure, W>> {
        self.fetching = None;
        if self.wanted.take().is_some() {
            self.end_the_session()?;
        }
        if self.running.is_some() {
            return Ok(());
        }
        let from = if self.recording_ended {
            0
        } else {
            self.position
        };
        self.start_at(from, viewer_width)
    }

    fn start_at(&mut self, frame: u64, viewer_width: u32) -> Result<(), Stopped<S::Failure, W>> {
        let session = (self.start)(frame, viewer_width).map_err(Stopped::Playback)?;
        self.running = Some(Running::starting(session));
        self.position = frame;
        self.recording_ended = false;
        Ok(())
    }

    fn end_the_session(&mut self) -> Result<(), Stopped<S::Failure, W>> {
        if let Some(Presenting::Played { frame, .. }) = self.presenting {
            self.presenting = Some(Presenting::PlayedByASessionThatEnded { frame });
        }
        match self.running.take() {
            Some(running) => running.session.finish().map_err(Stopped::Playback),
            None => Ok(()),
        }
    }

    fn hold_the_sound(&mut self) -> Result<(), Stopped<S::Failure, W>> {
        match &mut self.running {
            Some(running) => running.hold_the_sound().map_err(Stopped::Playback),
            None => Ok(()),
        }
    }

    fn show_transport(&mut self, playback: Playback) -> Result<(), Stopped<S::Failure, W>> {
        self.playback = playback;
        (self.show)(ViewUpdate::Transport {
            playing: playback == Playback::Playing,
        })
        .map_err(Stopped::Window)
    }

    fn hand_over(
        &mut self,
        frame: Frame,
        presenting: Presenting,
    ) -> Result<(), Stopped<S::Failure, W>> {
        self.presenting = Some(presenting);
        self.frames_handed_over += 1;
        (self.show)(ViewUpdate::Picture {
            frame,
            a_newer_one_is_wanted: self.wanted.is_some(),
        })
        .map_err(Stopped::Window)
    }

    fn count_the_frame_once_painted(&mut self) -> Option<Rendered> {
        if (self.frames_painted)() < self.frames_handed_over {
            return None;
        }
        let seen_at = Instant::now();
        let (frame, shown) = match self.presenting.take()? {
            Presenting::Played { frame, time } => {
                let offset_from_sound = self.running.as_mut().map(|running| {
                    running.first_frame_is_presented = true;
                    running.session.clock().abs_diff(time)
                });
                self.statistics.frame_shown(offset_from_sound);
                (frame, Shown::Played { offset_from_sound })
            }
            Presenting::PlayedByASessionThatEnded { frame } => {
                self.statistics.frame_shown(None);
                let offset_from_sound = None;
                (frame, Shown::Played { offset_from_sound })
            }
            Presenting::Fetched { frame, asked_at } => {
                self.statistics
                    .paused_seek_shown(seen_at.saturating_duration_since(asked_at));
                (frame, Shown::Fetched)
            }
        };
        Some(Rendered {
            frame,
            shown,
            seen_at,
            frames_dropped_so_far: self.statistics.dropped_so_far(),
        })
    }

    fn tell_of_the_frame_once_painted(&mut self) -> Result<(), Stopped<S::Failure, W>> {
        match self.count_the_frame_once_painted() {
            Some(rendered) => (self.show)(ViewUpdate::Rendered(rendered)).map_err(Stopped::Window),
            None => Ok(()),
        }
    }

    fn advance(&mut self) -> Result<(), Stopped<S::Failure, W>> {
        self.tell_of_the_frame_once_painted()?;
        match self.playback {
            Playback::Playing => {
                self.restart_where_wanted()?;
                self.play_on()
            }
            Playback::Paused => self.fetch_what_is_wanted(),
        }
    }

    fn restart_where_wanted(&mut self) -> Result<(), Stopped<S::Failure, W>> {
        let Some(wanted) = self.wanted.take() else {
            return Ok(());
        };
        self.end_the_session()?;
        self.start_at(wanted.frame, wanted.viewer_width)
    }

    fn play_on(&mut self) -> Result<(), Stopped<S::Failure, W>> {
        let Some(running) = &mut self.running else {
            return Ok(());
        };
        if running.session.sound_is_over() {
            self.statistics
                .frames_dropped(u64::from(running.waiting.is_some()));
            return self.end_of_the_recording();
        }
        running
            .release_the_sound_once_the_picture_shows()
            .map_err(Stopped::Playback)?;
        if self.presenting.is_some() {
            return Ok(());
        }
        let looked = running.look_at_the_clock().map_err(Stopped::Playback)?;
        self.statistics.frames_dropped(looked.skipped);
        if let Some(frame) = looked.due {
            self.position = frame.number;
            let played = Presenting::Played {
                frame: frame.number,
                time: frame.time,
            };
            self.hand_over(frame, played)?;
        }
        if looked.recording_ended {
            self.end_of_the_recording()?;
        }
        Ok(())
    }

    fn fetch_what_is_wanted(&mut self) -> Result<(), Stopped<S::Failure, W>> {
        if self.presenting.is_none()
            && let Some(fetching) = &mut self.fetching
        {
            let asked_at = fetching.asked_at;
            match fetching.still.frame().map_err(Stopped::Playback)? {
                Arrival::Frame(frame) => {
                    let fetched = Presenting::Fetched {
                        frame: frame.number,
                        asked_at,
                    };
                    self.hand_over(frame, fetched)?;
                    self.fetching = None;
                }
                Arrival::NothingYet => {}
                Arrival::Ended => self.fetching = None,
            }
        }
        if self.fetching.is_none()
            && let Some(wanted) = self.wanted.take()
        {
            self.end_the_session()?;
            let still =
                (self.fetch)(wanted.frame, wanted.viewer_width).map_err(Stopped::Playback)?;
            self.fetching = Some(Fetching {
                still,
                asked_at: wanted.asked_at,
            });
        }
        Ok(())
    }

    fn end_of_the_recording(&mut self) -> Result<(), Stopped<S::Failure, W>> {
        self.end_the_session()?;
        self.recording_ended = true;
        self.show_transport(Playback::Paused)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Closing {
    pub served_until: Instant,
    pub all_let_go_at: Instant,
}

#[derive(Debug)]
pub struct Ran<P, W> {
    pub summary: Summary,
    pub ended: Result<(), Stopped<P, W>>,
    pub closing: Closing,
}

pub fn run<S, T, W>(
    commands: &Receiver<Command>,
    timeline: Timeline,
    marks: Marks,
    start: impl FnMut(u64, u32) -> Result<S, S::Failure>,
    fetch: impl FnMut(u64, u32) -> Result<T, S::Failure>,
    show: impl FnMut(ViewUpdate) -> Result<(), W>,
    frames_painted: impl Fn() -> u64,
) -> Ran<S::Failure, W>
where
    S: Session,
    T: Still<Failure = S::Failure>,
{
    let mut coordinator = Coordinator::new(timeline, marks, start, fetch, show, frames_painted);
    let ended = coordinator
        .show_the_marks()
        .and_then(|()| coordinator.serve(commands));
    let served_until = Instant::now();
    coordinator.count_the_frame_once_painted();
    let summary = coordinator.statistics.summary();
    drop(coordinator);
    Ran {
        summary,
        ended,
        closing: Closing {
            served_until,
            all_let_go_at: Instant::now(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Arrival, Command, Coordinator, Frame, Playback, Ran, Rendered, Session, Shown, Sought,
        Still, Stopped, Timeline, ViewUpdate, run,
    };
    use crate::clips::{Clip, Colour, Marker, Marks};
    use crate::timing::FrameRate;
    use slint::SharedPixelBuffer;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    const PLAY: Command = Command::Play { viewer_width: 936 };
    const STEP_BACK: Command = Command::StepBack { viewer_width: 936 };
    const STEP_FORWARD: Command = Command::StepForward { viewer_width: 936 };
    const LAST_FRAME: u64 = 9999;
    const NO_FRAMES: [u64; 0] = [];
    const NOTHING_FETCHED: [(u64, u32); 0] = [];

    fn a_frame_every_millisecond() -> Timeline {
        Timeline {
            frame_rate: FrameRate::new(1000, 1).unwrap(),
            last_frame: LAST_FRAME,
        }
    }

    #[derive(Default)]
    struct Stage {
        started_at_widths: Vec<u32>,
        started_at_frames: Vec<u64>,
        start_failure: Option<&'static str>,
        fetched: Vec<(u64, u32)>,
        fetch_failure: Option<&'static str>,
        stills: VecDeque<Result<Arrival, &'static str>>,
        stills_let_go: u32,
        letting_a_still_go_takes: Duration,
        stills_let_go_when_a_picture_was_seen: Vec<u32>,
        newer_ones_wanted_when_pictures_were_seen: Vec<bool>,
        arrivals: VecDeque<Result<Arrival, &'static str>>,
        clock: Duration,
        sound_is_over: bool,
        releases: u32,
        holds: u32,
        finishes: u32,
        finish_failure: Option<&'static str>,
        seen: Vec<Seen>,
        rendered: Vec<Rendered>,
        frames_painted: u64,
        window_failure: Option<&'static str>,
    }

    #[derive(Debug, PartialEq, Eq)]
    enum Seen {
        Playing(bool),
        Picture(Duration),
        SeekTaken,
        Marks(Vec<Marker>, Vec<Clip>),
        ClipDragged(usize, Option<Clip>),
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

    fn drag_the_end_of_clip(clip: usize, to: u64) -> Command {
        Command::DragClipEnd {
            clip,
            to: Duration::from_secs(to),
        }
    }

    fn no_marks_shown() -> Seen {
        Seen::Marks(Vec::new(), Vec::new())
    }

    struct Scripted(Rc<RefCell<Stage>>);

    impl Session for Scripted {
        type Failure = &'static str;

        fn release_sound(&mut self) -> Result<(), Self::Failure> {
            self.0.borrow_mut().releases += 1;
            Ok(())
        }

        fn hold_sound(&mut self) -> Result<(), Self::Failure> {
            self.0.borrow_mut().holds += 1;
            Ok(())
        }

        fn clock(&mut self) -> Duration {
            self.0.borrow().clock
        }

        fn sound_is_over(&self) -> bool {
            self.0.borrow().sound_is_over
        }

        fn next_frame(&mut self) -> Result<Arrival, Self::Failure> {
            self.0
                .borrow_mut()
                .arrivals
                .pop_front()
                .unwrap_or(Ok(Arrival::NothingYet))
        }

        fn finish(self) -> Result<(), Self::Failure> {
            let mut stage = self.0.borrow_mut();
            stage.finishes += 1;
            stage.finish_failure.map_or(Ok(()), Err)
        }
    }

    struct ScriptedStill(Rc<RefCell<Stage>>);

    impl Still for ScriptedStill {
        type Failure = &'static str;

        fn frame(&mut self) -> Result<Arrival, Self::Failure> {
            self.0
                .borrow_mut()
                .stills
                .pop_front()
                .unwrap_or(Ok(Arrival::NothingYet))
        }
    }

    impl Drop for ScriptedStill {
        fn drop(&mut self) {
            thread::sleep(self.0.borrow().letting_a_still_go_takes);
            self.0.borrow_mut().stills_let_go += 1;
        }
    }

    fn milliseconds(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    fn frame_at(time: u64) -> Arrival {
        Arrival::Frame(Frame {
            pixels: SharedPixelBuffer::new(1, 1),
            number: time,
            time: milliseconds(time),
        })
    }

    fn stage_with(arrivals: impl IntoIterator<Item = Arrival>) -> Rc<RefCell<Stage>> {
        let stage = Rc::new(RefCell::new(Stage::default()));
        stage
            .borrow_mut()
            .arrivals
            .extend(arrivals.into_iter().map(Ok));
        stage
    }

    fn start_on(
        stage: &Rc<RefCell<Stage>>,
    ) -> impl FnMut(u64, u32) -> Result<Scripted, &'static str> + use<> {
        let stage = Rc::clone(stage);
        move |frame, viewer_width| {
            stage.borrow_mut().started_at_widths.push(viewer_width);
            stage.borrow_mut().started_at_frames.push(frame);
            match stage.borrow().start_failure {
                Some(failure) => Err(failure),
                None => Ok(Scripted(Rc::clone(&stage))),
            }
        }
    }

    fn fetch_on(
        stage: &Rc<RefCell<Stage>>,
    ) -> impl FnMut(u64, u32) -> Result<ScriptedStill, &'static str> + use<> {
        let stage = Rc::clone(stage);
        move |frame, viewer_width| {
            stage.borrow_mut().fetched.push((frame, viewer_width));
            match stage.borrow().fetch_failure {
                Some(failure) => Err(failure),
                None => Ok(ScriptedStill(Rc::clone(&stage))),
            }
        }
    }

    type Staged = Coordinator<
        Scripted,
        ScriptedStill,
        Box<dyn FnMut(u64, u32) -> Result<Scripted, &'static str>>,
        Box<dyn FnMut(u64, u32) -> Result<ScriptedStill, &'static str>>,
        Box<dyn FnMut(ViewUpdate) -> Result<(), &'static str>>,
        Box<dyn Fn() -> u64>,
    >;

    fn coordinator_on(stage: &Rc<RefCell<Stage>>) -> Staged {
        Coordinator::new(
            a_frame_every_millisecond(),
            a_minute_with_one_clip_from_10_to_20_seconds(),
            Box::new(start_on(stage)),
            Box::new(fetch_on(stage)),
            Box::new(show_on(stage)),
            Box::new(painted_on(stage)),
        )
    }

    fn seek_to(time: u64) -> Command {
        Command::Seek {
            to: milliseconds(time),
            viewer_width: 936,
            sought: Sought::ToRestThere,
        }
    }

    fn the_fetched_frame_arrives(stage: &Rc<RefCell<Stage>>, time: u64) {
        stage.borrow_mut().stills.push_back(Ok(frame_at(time)));
    }

    fn sought_shown_and_painted(coordinator: &mut Staged, stage: &Rc<RefCell<Stage>>, time: u64) {
        coordinator.handle(seek_to(time)).unwrap();
        coordinator.advance().unwrap();
        the_fetched_frame_arrives(stage, time);
        coordinator.advance().unwrap();
        the_window_paints(stage);
        coordinator.advance().unwrap();
    }

    fn played_until_frame_33_is_painted(coordinator: &mut Staged, stage: &Rc<RefCell<Stage>>) {
        stage
            .borrow_mut()
            .arrivals
            .extend([frame_at(0), frame_at(33), frame_at(67)].map(Ok));
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        the_window_paints(stage);
        stage.borrow_mut().clock = milliseconds(40);
        coordinator.advance().unwrap();
        the_window_paints(stage);
        coordinator.advance().unwrap();
    }

    const LONGEST_WAIT_FOR_THE_COORDINATOR: Duration = Duration::from_secs(5);

    fn window_sending_what_it_is_told_and_closing_on_none_or_after_a_long_wait(
        commands: mpsc::SyncSender<Command>,
    ) -> mpsc::Sender<Option<Command>> {
        let (tell, told) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(Some(command)) = told.recv_timeout(LONGEST_WAIT_FOR_THE_COORDINATOR) {
                if commands.send(command).is_err() {
                    break;
                }
            }
        });
        tell
    }

    fn show_on(
        stage: &Rc<RefCell<Stage>>,
    ) -> impl FnMut(ViewUpdate) -> Result<(), &'static str> + use<> {
        let stage = Rc::clone(stage);
        move |update| {
            let mut stage = stage.borrow_mut();
            if let ViewUpdate::Picture {
                a_newer_one_is_wanted,
                ..
            } = update
            {
                let let_go = stage.stills_let_go;
                stage.stills_let_go_when_a_picture_was_seen.push(let_go);
                stage
                    .newer_ones_wanted_when_pictures_were_seen
                    .push(a_newer_one_is_wanted);
            }
            match update {
                ViewUpdate::Transport { playing } => stage.seen.push(Seen::Playing(playing)),
                ViewUpdate::Picture { frame, .. } => stage.seen.push(Seen::Picture(frame.time)),
                ViewUpdate::SeekTaken => stage.seen.push(Seen::SeekTaken),
                ViewUpdate::Marks { markers, clips } => {
                    stage.seen.push(Seen::Marks(markers, clips));
                }
                ViewUpdate::ClipDragged { clip, now } => {
                    stage.seen.push(Seen::ClipDragged(clip, now));
                }
                ViewUpdate::Rendered(rendered) => stage.rendered.push(rendered),
            }
            stage.window_failure.map_or(Ok(()), Err)
        }
    }

    fn painted_on(stage: &Rc<RefCell<Stage>>) -> impl Fn() -> u64 + use<> {
        let stage = Rc::clone(stage);
        move || stage.borrow().frames_painted
    }

    fn the_window_paints(stage: &Rc<RefCell<Stage>>) {
        let mut stage = stage.borrow_mut();
        let pictures = stage
            .seen
            .iter()
            .filter(|seen| matches!(seen, Seen::Picture(_)))
            .count();
        stage.frames_painted = u64::try_from(pictures).unwrap();
    }

    #[test]
    fn play_starts_playback() {
        assert_eq!(Playback::after(PLAY), Some(Playback::Playing));
    }

    #[test]
    fn pause_stops_playback() {
        assert_eq!(Playback::after(Command::Pause), Some(Playback::Paused));
    }

    #[test]
    fn stepping_stops_playback() {
        assert_eq!(Playback::after(STEP_BACK), Some(Playback::Paused));
        assert_eq!(Playback::after(STEP_FORWARD), Some(Playback::Paused));
    }

    #[test]
    fn play_starts_a_session_at_the_viewers_width_and_shows_playing() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        coordinator.handle(PLAY).unwrap();

        assert_eq!(stage.borrow().started_at_widths, [936]);
        assert_eq!(stage.borrow().seen, [Seen::Playing(true)]);
    }

    #[test]
    fn the_sound_waits_until_the_window_has_painted_the_first_frame() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        assert_eq!(stage.borrow().seen, [Seen::Playing(true)]);

        stage.borrow_mut().arrivals.push_back(Ok(frame_at(0)));
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();
        assert_eq!(
            stage.borrow().seen,
            [Seen::Playing(true), Seen::Picture(milliseconds(0))]
        );
        assert_eq!(stage.borrow().releases, 0);

        the_window_paints(&stage);
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().releases, 1);
    }

    #[test]
    fn the_newest_due_frame_is_shown_and_the_ones_before_it_are_dropped() {
        let stage = stage_with([frame_at(0), frame_at(33), frame_at(67), frame_at(100)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        the_window_paints(&stage);

        stage.borrow_mut().clock = milliseconds(70);
        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().seen,
            [
                Seen::Playing(true),
                Seen::Picture(milliseconds(0)),
                Seen::Picture(milliseconds(67)),
            ]
        );
        assert_eq!(coordinator.statistics.summary().dropped, 1);
    }

    #[test]
    fn no_frame_is_handed_over_while_the_window_still_has_one() {
        let stage = stage_with([frame_at(0), frame_at(33)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();

        stage.borrow_mut().clock = milliseconds(40);
        coordinator.advance().unwrap();
        assert_eq!(stage.borrow().seen.len(), 2);

        the_window_paints(&stage);
        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().seen.last(),
            Some(&Seen::Picture(milliseconds(33)))
        );
    }

    #[test]
    fn a_painted_frame_is_counted_with_its_distance_from_the_sound() {
        let stage = stage_with([frame_at(100)]);
        stage.borrow_mut().clock = milliseconds(100);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        assert_eq!(coordinator.statistics.summary().shown, 0);

        stage.borrow_mut().clock = milliseconds(112);
        coordinator.advance().unwrap();
        assert_eq!(coordinator.statistics.summary().shown, 0);

        the_window_paints(&stage);
        coordinator.advance().unwrap();

        let summary = coordinator.statistics.summary();
        assert_eq!(summary.shown, 1);
        assert_eq!(summary.largest_offset, Some(milliseconds(12)));
    }

    #[test]
    fn a_frame_is_counted_once_however_often_the_window_is_painted() {
        let stage = stage_with([frame_at(0)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();

        the_window_paints(&stage);
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        coordinator.advance().unwrap();

        assert_eq!(coordinator.statistics.summary().shown, 1);
    }

    #[test]
    fn a_window_painted_without_a_frame_counts_nothing() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();

        the_window_paints(&stage);
        coordinator.advance().unwrap();

        assert_eq!(coordinator.statistics.summary().shown, 0);
        assert_eq!(stage.borrow().seen, [Seen::Playing(true)]);
        assert_eq!(stage.borrow().releases, 0);
    }

    #[test]
    fn while_the_window_paints_nothing_the_sound_goes_on_and_late_frames_are_dropped_afterwards() {
        let stage = stage_with([frame_at(0), frame_at(33)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        stage.borrow_mut().clock = milliseconds(40);
        coordinator.advance().unwrap();

        stage
            .borrow_mut()
            .arrivals
            .extend([frame_at(67), frame_at(100), frame_at(133)].map(Ok));
        stage.borrow_mut().clock = milliseconds(110);
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();
        assert_eq!(
            stage.borrow().seen.last(),
            Some(&Seen::Picture(milliseconds(33)))
        );
        assert_eq!(stage.borrow().holds, 0);
        assert_eq!(stage.borrow().finishes, 0);

        the_window_paints(&stage);
        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().seen.last(),
            Some(&Seen::Picture(milliseconds(100)))
        );
        let summary = coordinator.statistics.summary();
        assert_eq!(summary.shown, 2);
        assert_eq!(summary.dropped, 1);
        assert_eq!(summary.largest_offset, Some(milliseconds(77)));
    }

    #[test]
    fn pause_holds_the_sound_and_play_carries_on_with_the_same_session() {
        let stage = stage_with([frame_at(0)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        coordinator.advance().unwrap();

        coordinator.handle(Command::Pause).unwrap();
        assert_eq!(stage.borrow().holds, 1);
        assert_eq!(stage.borrow().seen.last(), Some(&Seen::Playing(false)));

        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().started_at_widths.len(), 1);
        assert_eq!(stage.borrow().releases, 2);
        assert_eq!(stage.borrow().seen.last(), Some(&Seen::Playing(true)));
    }

    #[test]
    fn a_sound_that_is_not_running_is_not_held() {
        let stage = stage_with([frame_at(0)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();

        coordinator.handle(Command::Pause).unwrap();

        assert_eq!(stage.borrow().holds, 0);
        assert_eq!(stage.borrow().seen.last(), Some(&Seen::Playing(false)));
    }

    #[test]
    fn stepping_pauses_a_playing_session() {
        let stage = stage_with([frame_at(0)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        coordinator.advance().unwrap();

        coordinator.handle(STEP_FORWARD).unwrap();

        assert_eq!(stage.borrow().holds, 1);
        assert_eq!(stage.borrow().seen.last(), Some(&Seen::Playing(false)));
    }

    #[test]
    fn playing_twice_starts_one_session() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        coordinator.handle(PLAY).unwrap();
        coordinator.handle(PLAY).unwrap();

        assert_eq!(stage.borrow().started_at_widths.len(), 1);
    }

    #[test]
    fn a_frame_that_still_waits_keeps_the_session_until_it_is_shown() {
        let stage = stage_with([frame_at(0), frame_at(100), Arrival::Ended]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        coordinator.advance().unwrap();
        assert_eq!(stage.borrow().finishes, 0);

        stage.borrow_mut().clock = milliseconds(100);
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().finishes, 1);
        assert_eq!(
            stage.borrow().seen,
            [
                Seen::Playing(true),
                Seen::Picture(milliseconds(0)),
                Seen::Picture(milliseconds(100)),
                Seen::Playing(false),
            ]
        );
    }

    fn played_to_the_end_at_frame_100(coordinator: &mut Staged, stage: &Rc<RefCell<Stage>>) {
        stage
            .borrow_mut()
            .arrivals
            .extend([frame_at(0), frame_at(100), Arrival::Ended].map(Ok));
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        the_window_paints(stage);
        stage.borrow_mut().clock = milliseconds(100);
        coordinator.advance().unwrap();
        the_window_paints(stage);
        assert_eq!(stage.borrow().finishes, 1);
    }

    #[test]
    fn after_the_end_play_starts_a_new_session_at_the_beginning() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        played_to_the_end_at_frame_100(&mut coordinator, &stage);

        coordinator.handle(PLAY).unwrap();

        assert_eq!(stage.borrow().started_at_frames, [0, 0]);
    }

    #[test]
    fn after_the_end_a_step_back_goes_from_the_last_frame_shown_and_play_from_there() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        played_to_the_end_at_frame_100(&mut coordinator, &stage);

        coordinator.handle(STEP_BACK).unwrap();
        coordinator.advance().unwrap();
        coordinator.handle(PLAY).unwrap();

        assert_eq!(stage.borrow().fetched, [(99, 936)]);
        assert_eq!(stage.borrow().started_at_frames, [0, 99]);
    }

    #[test]
    fn seeking_does_not_change_whether_it_plays() {
        assert_eq!(Playback::after(seek_to(5)), None);
    }

    #[test]
    fn a_seek_while_paused_fetches_the_frame_nearest_that_time_and_shows_it() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        let between_frames_2500_and_2501_nearer_the_second = Command::Seek {
            to: Duration::from_micros(2_500_600),
            viewer_width: 800,
            sought: Sought::ToRestThere,
        };

        coordinator
            .handle(between_frames_2500_and_2501_nearer_the_second)
            .unwrap();
        coordinator.advance().unwrap();
        assert_eq!(stage.borrow().fetched, [(2501, 800)]);
        assert_eq!(stage.borrow().seen, [Seen::SeekTaken]);

        the_fetched_frame_arrives(&stage, 2501);
        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().seen,
            [Seen::SeekTaken, Seen::Picture(milliseconds(2501))]
        );
        assert_eq!(stage.borrow().started_at_frames, NO_FRAMES);
        assert_eq!(stage.borrow().stills_let_go, 1);
    }

    #[test]
    fn a_seek_is_answered_as_soon_as_it_is_taken_and_before_any_frame_is_fetched() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        coordinator.handle(seek_to(2500)).unwrap();

        assert_eq!(stage.borrow().seen, [Seen::SeekTaken]);
        assert_eq!(stage.borrow().fetched, NOTHING_FETCHED);
    }

    #[test]
    fn every_seek_is_answered_while_a_frame_is_fetched_though_only_the_newest_is_fetched_next() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(1000)).unwrap();
        coordinator.advance().unwrap();

        coordinator.handle(seek_to(2000)).unwrap();
        coordinator.handle(seek_to(3000)).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().seen,
            [Seen::SeekTaken, Seen::SeekTaken, Seen::SeekTaken]
        );
        assert_eq!(stage.borrow().fetched, [(1000, 936)]);
    }

    #[test]
    fn a_seek_while_playing_is_answered_before_playback_restarts() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();

        coordinator.handle(seek_to(5000)).unwrap();

        assert_eq!(stage.borrow().seen, [Seen::Playing(true), Seen::SeekTaken]);
        assert_eq!(stage.borrow().started_at_frames, [0]);
    }

    #[test]
    fn a_window_that_cannot_be_told_a_seek_was_taken_stops_the_coordinator() {
        let stage = stage_with([]);
        stage.borrow_mut().window_failure = Some("the window is gone");
        let mut coordinator = coordinator_on(&stage);

        let sought = coordinator.handle(seek_to(2500));

        assert_eq!(sought, Err(Stopped::Window("the window is gone")));
    }

    #[test]
    fn a_fetched_picture_says_whether_a_newer_frame_is_already_wanted() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(1000)).unwrap();
        coordinator.advance().unwrap();
        coordinator.handle(seek_to(2000)).unwrap();

        the_fetched_frame_arrives(&stage, 1000);
        coordinator.advance().unwrap();
        assert_eq!(
            stage.borrow().newer_ones_wanted_when_pictures_were_seen,
            [true]
        );

        the_window_paints(&stage);
        the_fetched_frame_arrives(&stage, 2000);
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().newer_ones_wanted_when_pictures_were_seen,
            [true, false]
        );
    }

    #[test]
    fn a_picture_played_after_a_seek_says_no_newer_frame_is_wanted() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.handle(seek_to(5000)).unwrap();
        stage.borrow_mut().arrivals.push_back(Ok(frame_at(5000)));
        stage.borrow_mut().clock = milliseconds(5000);

        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().seen.last(),
            Some(&Seen::Picture(milliseconds(5000)))
        );
        assert_eq!(
            stage.borrow().newer_ones_wanted_when_pictures_were_seen,
            [false]
        );
    }

    #[test]
    fn a_fetched_frame_is_shown_before_its_run_is_let_go() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.advance().unwrap();

        the_fetched_frame_arrives(&stage, 2500);
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().stills_let_go_when_a_picture_was_seen, [0]);
        assert_eq!(stage.borrow().stills_let_go, 1);
    }

    #[test]
    fn while_a_frame_is_fetched_only_the_newest_request_waits_and_it_runs_next() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(1000)).unwrap();
        coordinator.advance().unwrap();

        coordinator.handle(seek_to(2000)).unwrap();
        coordinator.advance().unwrap();
        coordinator.handle(seek_to(3000)).unwrap();
        coordinator.handle(seek_to(4000)).unwrap();
        coordinator.advance().unwrap();
        assert_eq!(stage.borrow().fetched, [(1000, 936)]);
        assert_eq!(stage.borrow().stills_let_go, 0);

        the_fetched_frame_arrives(&stage, 1000);
        coordinator.advance().unwrap();
        assert_eq!(
            stage.borrow().seen.last(),
            Some(&Seen::Picture(milliseconds(1000)))
        );
        assert_eq!(stage.borrow().fetched, [(1000, 936), (4000, 936)]);

        the_window_paints(&stage);
        the_fetched_frame_arrives(&stage, 4000);
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().seen,
            [
                Seen::SeekTaken,
                Seen::SeekTaken,
                Seen::SeekTaken,
                Seen::SeekTaken,
                Seen::Picture(milliseconds(1000)),
                Seen::Picture(milliseconds(4000)),
            ]
        );
        assert_eq!(stage.borrow().fetched.len(), 2);
    }

    #[test]
    fn a_fetched_frame_waits_until_the_window_has_painted_the_one_before() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(1000)).unwrap();
        coordinator.advance().unwrap();
        the_fetched_frame_arrives(&stage, 1000);
        coordinator.advance().unwrap();

        coordinator.handle(seek_to(2000)).unwrap();
        coordinator.advance().unwrap();
        the_fetched_frame_arrives(&stage, 2000);
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();
        assert_eq!(stage.borrow().fetched.len(), 2);
        assert_eq!(
            stage.borrow().seen,
            [
                Seen::SeekTaken,
                Seen::Picture(milliseconds(1000)),
                Seen::SeekTaken,
            ]
        );

        the_window_paints(&stage);
        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().seen.last(),
            Some(&Seen::Picture(milliseconds(2000)))
        );
    }

    #[test]
    fn stepping_goes_exactly_one_frame_forward_or_back() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        sought_shown_and_painted(&mut coordinator, &stage, 2500);

        coordinator.handle(STEP_FORWARD).unwrap();
        coordinator.advance().unwrap();
        the_fetched_frame_arrives(&stage, 2501);
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        coordinator.handle(STEP_BACK).unwrap();
        coordinator.advance().unwrap();
        the_fetched_frame_arrives(&stage, 2500);
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        coordinator.handle(STEP_BACK).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().fetched,
            [(2500, 936), (2501, 936), (2500, 936), (2499, 936)]
        );
        assert_eq!(
            stage.borrow().seen,
            [
                Seen::SeekTaken,
                Seen::Picture(milliseconds(2500)),
                Seen::Playing(false),
                Seen::Picture(milliseconds(2501)),
                Seen::Playing(false),
                Seen::Picture(milliseconds(2500)),
                Seen::Playing(false),
            ]
        );
    }

    #[test]
    fn two_steps_before_the_first_is_fetched_go_two_frames() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        sought_shown_and_painted(&mut coordinator, &stage, 2500);

        coordinator.handle(STEP_FORWARD).unwrap();
        coordinator.handle(STEP_FORWARD).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().fetched, [(2500, 936), (2502, 936)]);
    }

    #[test]
    fn stepping_back_at_the_first_frame_stays_on_it() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        coordinator.handle(STEP_BACK).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().fetched, [(0, 936)]);
    }

    #[test]
    fn a_seek_past_the_end_goes_to_the_last_frame_and_a_step_forward_stays_on_it() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        sought_shown_and_painted(&mut coordinator, &stage, 60_000);
        coordinator.handle(STEP_FORWARD).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(
            stage.borrow().fetched,
            [(LAST_FRAME, 936), (LAST_FRAME, 936)]
        );
    }

    #[test]
    fn stepping_while_playing_ends_the_session_and_fetches_the_frame_after_the_one_shown() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        played_until_frame_33_is_painted(&mut coordinator, &stage);

        coordinator.handle(STEP_FORWARD).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().holds, 1);
        assert_eq!(stage.borrow().finishes, 1);
        assert_eq!(stage.borrow().fetched, [(34, 936)]);
        assert_eq!(stage.borrow().seen.last(), Some(&Seen::Playing(false)));
    }

    #[test]
    fn stepping_after_a_pause_goes_from_the_last_frame_shown() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        played_until_frame_33_is_painted(&mut coordinator, &stage);

        coordinator.handle(Command::Pause).unwrap();
        coordinator.handle(STEP_BACK).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().fetched, [(32, 936)]);
    }

    #[test]
    fn play_while_a_frame_is_fetched_starts_at_the_frame_sought_and_lets_the_fetch_go() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.advance().unwrap();
        assert_eq!(stage.borrow().stills_let_go, 0);

        coordinator.handle(PLAY).unwrap();
        the_fetched_frame_arrives(&stage, 2500);
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().started_at_frames, [2500]);
        assert_eq!(stage.borrow().stills_let_go, 1);
        assert_eq!(stage.borrow().seen, [Seen::SeekTaken, Seen::Playing(true)]);
    }

    #[test]
    fn play_right_after_a_seek_starts_once_at_the_frame_sought_and_fetches_nothing() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().started_at_frames, [2500]);
        assert_eq!(stage.borrow().fetched, NOTHING_FETCHED);
    }

    #[test]
    fn a_seek_while_paused_ends_the_session_that_was_held_and_play_starts_a_new_one() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        played_until_frame_33_is_painted(&mut coordinator, &stage);
        coordinator.handle(Command::Pause).unwrap();

        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.advance().unwrap();
        assert_eq!(stage.borrow().finishes, 1);
        assert_eq!(stage.borrow().fetched, [(2500, 936)]);

        coordinator.handle(PLAY).unwrap();

        assert_eq!(stage.borrow().started_at_frames, [0, 2500]);
    }

    #[test]
    fn play_right_after_a_seek_while_paused_does_not_carry_on_with_the_session_that_was_held() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        played_until_frame_33_is_painted(&mut coordinator, &stage);
        coordinator.handle(Command::Pause).unwrap();

        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().finishes, 1);
        assert_eq!(stage.borrow().started_at_frames, [0, 2500]);
    }

    #[test]
    fn a_seek_while_playing_restarts_playback_at_the_frame_sought() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        played_until_frame_33_is_painted(&mut coordinator, &stage);
        let seen_before = stage.borrow().seen.len();

        coordinator.handle(seek_to(5000)).unwrap();
        stage.borrow_mut().arrivals.clear();
        stage.borrow_mut().arrivals.push_back(Ok(frame_at(5000)));
        stage.borrow_mut().clock = milliseconds(5000);
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().finishes, 1);
        assert_eq!(stage.borrow().started_at_frames, [0, 5000]);
        assert_eq!(stage.borrow().started_at_widths, [936, 936]);
        assert_eq!(stage.borrow().fetched, NOTHING_FETCHED);
        assert_eq!(
            stage.borrow().seen.get(seen_before..),
            Some([Seen::SeekTaken, Seen::Picture(milliseconds(5000))].as_slice())
        );
    }

    #[test]
    fn of_several_seeks_while_playing_only_the_newest_restarts_playback() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();

        coordinator.handle(seek_to(1000)).unwrap();
        coordinator.handle(seek_to(2000)).unwrap();
        coordinator.handle(seek_to(3000)).unwrap();
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().started_at_frames, [0, 3000]);
    }

    #[test]
    fn a_frame_in_the_window_before_a_seek_is_not_measured_against_the_new_sound() {
        let stage = stage_with([frame_at(0)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();

        coordinator.handle(seek_to(5000)).unwrap();
        stage.borrow_mut().clock = milliseconds(5000);
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        coordinator.advance().unwrap();

        let summary = coordinator.statistics.summary();
        assert_eq!(summary.shown, 1);
        assert_eq!(summary.largest_offset, None);
        assert_eq!(stage.borrow().releases, 0);
    }

    #[test]
    fn pausing_right_after_a_seek_while_playing_fetches_the_frame_sought() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        played_until_frame_33_is_painted(&mut coordinator, &stage);

        coordinator.handle(seek_to(5000)).unwrap();
        coordinator.handle(Command::Pause).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().finishes, 1);
        assert_eq!(stage.borrow().started_at_frames, [0]);
        assert_eq!(stage.borrow().fetched, [(5000, 936)]);
    }

    #[test]
    fn a_fetch_that_cannot_start_stops_the_coordinator() {
        let stage = stage_with([]);
        stage.borrow_mut().fetch_failure = Some("no ffmpeg");
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(2500)).unwrap();

        assert_eq!(coordinator.advance(), Err(Stopped::Playback("no ffmpeg")));
    }

    #[test]
    fn a_fetched_frame_that_cannot_be_read_stops_the_coordinator() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.advance().unwrap();
        stage.borrow_mut().stills.push_back(Err("pipe broke"));

        assert_eq!(coordinator.advance(), Err(Stopped::Playback("pipe broke")));
    }

    #[test]
    fn a_recording_without_the_frame_asked_for_shows_nothing_new_and_takes_the_next_request() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.advance().unwrap();

        stage.borrow_mut().stills.push_back(Ok(Arrival::Ended));
        coordinator.advance().unwrap();
        assert_eq!(stage.borrow().seen, [Seen::SeekTaken]);
        assert_eq!(stage.borrow().stills_let_go, 1);

        coordinator.handle(seek_to(100)).unwrap();
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().fetched, [(2500, 936), (100, 936)]);
    }

    #[test]
    fn a_fetched_frame_counts_as_a_seek_shown_once_painted_and_not_as_a_frame_played() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.advance().unwrap();
        the_fetched_frame_arrives(&stage, 2500);
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();
        assert_eq!(coordinator.statistics.summary().paused_seeks_shown, 0);

        the_window_paints(&stage);
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();

        let summary = coordinator.statistics.summary();
        assert_eq!(summary.paused_seeks_shown, 1);
        assert_eq!(summary.shown, 0);
    }

    fn rendered_without_times(stage: &Rc<RefCell<Stage>>) -> Vec<(u64, Shown, u64)> {
        stage
            .borrow()
            .rendered
            .iter()
            .map(|rendered| {
                (
                    rendered.frame,
                    rendered.shown,
                    rendered.frames_dropped_so_far,
                )
            })
            .collect()
    }

    #[test]
    fn a_played_frame_is_reported_once_it_is_painted_with_its_distance_from_the_sound() {
        let stage = stage_with([frame_at(100)]);
        stage.borrow_mut().clock = milliseconds(100);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        stage.borrow_mut().clock = milliseconds(112);
        coordinator.advance().unwrap();
        assert_eq!(rendered_without_times(&stage), []);

        the_window_paints(&stage);
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();

        assert_eq!(
            rendered_without_times(&stage),
            [(
                100,
                Shown::Played {
                    offset_from_sound: Some(milliseconds(12))
                },
                0
            )]
        );
    }

    #[test]
    fn a_fetched_frame_is_reported_once_it_is_painted_as_fetched() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.advance().unwrap();
        the_fetched_frame_arrives(&stage, 2500);
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();
        assert_eq!(rendered_without_times(&stage), []);

        the_window_paints(&stage);
        coordinator.advance().unwrap();
        coordinator.advance().unwrap();

        assert_eq!(rendered_without_times(&stage), [(2500, Shown::Fetched, 0)]);
    }

    #[test]
    fn every_painted_frame_is_reported_with_the_frames_dropped_until_then() {
        let stage = stage_with([frame_at(0), frame_at(33), frame_at(67), frame_at(100)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        coordinator.advance().unwrap();
        stage.borrow_mut().clock = milliseconds(70);
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        coordinator.advance().unwrap();

        assert_eq!(
            rendered_without_times(&stage),
            [
                (
                    0,
                    Shown::Played {
                        offset_from_sound: Some(milliseconds(0))
                    },
                    0
                ),
                (
                    67,
                    Shown::Played {
                        offset_from_sound: Some(milliseconds(3))
                    },
                    1
                ),
            ]
        );
    }

    #[test]
    fn a_frame_painted_after_its_session_ended_is_reported_without_a_distance_from_the_sound() {
        let stage = stage_with([frame_at(0)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        coordinator.handle(seek_to(5000)).unwrap();
        stage.borrow_mut().clock = milliseconds(5000);
        coordinator.advance().unwrap();

        the_window_paints(&stage);
        coordinator.advance().unwrap();

        assert_eq!(
            rendered_without_times(&stage),
            [(
                0,
                Shown::Played {
                    offset_from_sound: None
                },
                0
            )]
        );
    }

    #[test]
    fn a_report_carries_the_moment_the_coordinator_saw_the_frame_painted() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.advance().unwrap();
        the_fetched_frame_arrives(&stage, 2500);
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        thread::sleep(milliseconds(20));

        let before = Instant::now();
        coordinator.advance().unwrap();
        let after = Instant::now();

        let seen_at: Vec<Instant> = stage
            .borrow()
            .rendered
            .iter()
            .map(|rendered| rendered.seen_at)
            .collect();
        assert!(
            matches!(seen_at.as_slice(), [seen_at] if (before..=after).contains(seen_at)),
            "{seen_at:?} is not between {before:?} and {after:?}"
        );
    }

    #[test]
    fn a_window_that_cannot_be_told_a_frame_was_rendered_stops_the_coordinator() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(seek_to(2500)).unwrap();
        coordinator.advance().unwrap();
        the_fetched_frame_arrives(&stage, 2500);
        coordinator.advance().unwrap();
        the_window_paints(&stage);
        stage.borrow_mut().window_failure = Some("the window is gone");

        assert_eq!(
            coordinator.advance(),
            Err(Stopped::Window("the window is gone"))
        );
        assert_eq!(coordinator.statistics.summary().paused_seeks_shown, 1);
    }

    #[test]
    fn playback_ends_with_the_sound_and_drops_the_frame_that_waited() {
        let stage = stage_with([frame_at(0), frame_at(100)]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();
        coordinator.advance().unwrap();
        the_window_paints(&stage);

        stage.borrow_mut().sound_is_over = true;
        coordinator.advance().unwrap();

        assert_eq!(stage.borrow().finishes, 1);
        assert_eq!(stage.borrow().seen.last(), Some(&Seen::Playing(false)));
        assert_eq!(coordinator.statistics.summary().dropped, 1);
    }

    #[test]
    fn a_session_that_cannot_start_stops_the_coordinator() {
        let stage = stage_with([]);
        stage.borrow_mut().start_failure = Some("no ffmpeg");
        let mut coordinator = coordinator_on(&stage);

        assert_eq!(
            coordinator.handle(PLAY),
            Err(Stopped::Playback("no ffmpeg"))
        );
    }

    #[test]
    fn a_frame_that_cannot_be_read_stops_the_coordinator() {
        let stage = stage_with([]);
        stage.borrow_mut().arrivals.push_back(Err("pipe broke"));
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();

        assert_eq!(coordinator.advance(), Err(Stopped::Playback("pipe broke")));
    }

    #[test]
    fn a_recording_that_ended_badly_stops_the_coordinator() {
        let stage = stage_with([Arrival::Ended]);
        stage.borrow_mut().finish_failure = Some("ffmpeg failed");
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();

        assert_eq!(
            coordinator.advance(),
            Err(Stopped::Playback("ffmpeg failed"))
        );
    }

    #[test]
    fn a_window_that_cannot_be_reached_stops_the_coordinator() {
        let stage = stage_with([]);
        stage.borrow_mut().window_failure = Some("window gone");
        let mut coordinator = coordinator_on(&stage);

        assert_eq!(
            coordinator.handle(PLAY),
            Err(Stopped::Window("window gone"))
        );
    }

    #[test]
    fn dragging_a_clips_end_moves_it_and_shows_the_clip_as_it_is_now() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        coordinator.handle(drag_the_end_of_clip(0, 42)).unwrap();

        let dragged = the_clip_from_10_seconds_ending_at(42);
        assert_eq!(stage.borrow().seen, [Seen::ClipDragged(0, Some(dragged))]);
        assert_eq!(coordinator.marks.clips(), [dragged]);
    }

    #[test]
    fn a_clips_end_dragged_before_its_marker_or_past_the_recording_is_shown_where_it_stopped() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        coordinator.handle(drag_the_end_of_clip(0, 12)).unwrap();
        coordinator.handle(drag_the_end_of_clip(0, 75)).unwrap();

        assert_eq!(
            stage.borrow().seen,
            [
                Seen::ClipDragged(0, Some(the_clip_from_10_seconds_ending_at(15))),
                Seen::ClipDragged(0, Some(the_clip_from_10_seconds_ending_at(60))),
            ]
        );
    }

    #[test]
    fn a_drag_that_leaves_the_clip_where_it_is_is_answered_all_the_same() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        coordinator.handle(drag_the_end_of_clip(0, 20)).unwrap();

        assert_eq!(
            stage.borrow().seen,
            [Seen::ClipDragged(
                0,
                Some(the_clip_from_10_seconds_ending_at(20))
            )]
        );
    }

    #[test]
    fn a_drag_on_a_clip_that_is_not_there_is_answered_with_no_clip() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        coordinator.handle(drag_the_end_of_clip(7, 42)).unwrap();

        assert_eq!(stage.borrow().seen, [Seen::ClipDragged(7, None)]);
        assert_eq!(
            coordinator.marks,
            a_minute_with_one_clip_from_10_to_20_seconds()
        );
    }

    #[test]
    fn dragging_a_clips_end_does_not_change_whether_it_plays() {
        assert_eq!(Playback::after(drag_the_end_of_clip(0, 42)), None);
    }

    #[test]
    fn dragging_a_clips_end_while_playing_leaves_the_session_alone() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);
        coordinator.handle(PLAY).unwrap();

        coordinator.handle(drag_the_end_of_clip(0, 42)).unwrap();

        assert_eq!(
            stage.borrow().seen,
            [
                Seen::Playing(true),
                Seen::ClipDragged(0, Some(the_clip_from_10_seconds_ending_at(42))),
            ]
        );
        assert_eq!(stage.borrow().holds, 0);
        assert_eq!(stage.borrow().finishes, 0);
        assert_eq!(stage.borrow().started_at_frames, [0]);
        assert_eq!(coordinator.playback, Playback::Playing);
    }

    #[test]
    fn dragging_a_clips_end_while_paused_fetches_no_frame() {
        let stage = stage_with([]);
        let mut coordinator = coordinator_on(&stage);

        coordinator.handle(drag_the_end_of_clip(0, 42)).unwrap();

        assert!(!coordinator.has_work_between_commands());
        assert_eq!(stage.borrow().fetched, NOTHING_FETCHED);
    }

    #[test]
    fn a_window_that_cannot_be_shown_a_dragged_clip_stops_the_coordinator() {
        let stage = stage_with([]);
        stage.borrow_mut().window_failure = Some("the window is gone");
        let mut coordinator = coordinator_on(&stage);

        let dragged = coordinator.handle(drag_the_end_of_clip(0, 42));

        assert_eq!(dragged, Err(Stopped::Window("the window is gone")));
    }

    #[test]
    fn run_shows_the_marks_before_it_takes_a_command() {
        let stage = stage_with([]);
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(drag_the_end_of_clip(0, 42)).unwrap();
        drop(commands);

        let Ran { ended, .. } = run(
            &received,
            a_frame_every_millisecond(),
            a_minute_with_one_clip_from_10_to_20_seconds(),
            start_on(&stage),
            fetch_on(&stage),
            show_on(&stage),
            painted_on(&stage),
        );

        assert_eq!(ended, Ok(()));
        assert_eq!(
            stage.borrow().seen,
            [
                Seen::Marks(
                    vec![THE_MARKER_AT_15_SECONDS],
                    vec![the_clip_from_10_seconds_ending_at(20)]
                ),
                Seen::ClipDragged(0, Some(the_clip_from_10_seconds_ending_at(42))),
            ]
        );
    }

    #[test]
    fn run_stops_when_the_window_cannot_be_shown_the_marks() {
        let stage = stage_with([]);
        stage.borrow_mut().window_failure = Some("the window is gone");
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(PLAY).unwrap();
        drop(commands);

        let Ran { ended, .. } = run(
            &received,
            a_frame_every_millisecond(),
            Marks::default(),
            start_on(&stage),
            fetch_on(&stage),
            show_on(&stage),
            painted_on(&stage),
        );

        assert_eq!(ended, Err(Stopped::Window("the window is gone")));
        assert_eq!(stage.borrow().started_at_frames, NO_FRAMES);
    }

    #[test]
    fn run_handles_each_command_until_every_sender_is_gone() {
        let stage = stage_with([]);
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(PLAY).unwrap();
        commands.send(Command::Pause).unwrap();
        drop(commands);

        let Ran { summary, ended, .. } = run(
            &received,
            a_frame_every_millisecond(),
            Marks::default(),
            start_on(&stage),
            fetch_on(&stage),
            show_on(&stage),
            painted_on(&stage),
        );

        assert_eq!(ended, Ok(()));
        assert_eq!(summary.shown, 0);
        assert_eq!(
            stage.borrow().seen,
            [no_marks_shown(), Seen::Playing(true), Seen::Playing(false)]
        );
    }

    #[test]
    fn run_keeps_looking_at_the_clock_while_playing() {
        let stage = stage_with([frame_at(0)]);
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(PLAY).unwrap();
        let window =
            window_sending_what_it_is_told_and_closing_on_none_or_after_a_long_wait(commands);
        let mut show = show_on(&stage);
        let show_and_close_at_the_first_picture = |update: ViewUpdate| {
            if matches!(update, ViewUpdate::Picture { .. }) {
                window.send(None).unwrap();
            }
            show(update)
        };

        let Ran { ended, .. } = run(
            &received,
            a_frame_every_millisecond(),
            Marks::default(),
            start_on(&stage),
            fetch_on(&stage),
            show_and_close_at_the_first_picture,
            painted_on(&stage),
        );

        assert_eq!(ended, Ok(()));
        assert_eq!(
            stage.borrow().seen,
            [
                no_marks_shown(),
                Seen::Playing(true),
                Seen::Picture(milliseconds(0))
            ]
        );
    }

    #[test]
    fn run_shows_the_next_frame_once_the_window_has_painted_with_no_command_sent() {
        let stage = stage_with([frame_at(0), frame_at(33)]);
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(PLAY).unwrap();
        let window =
            window_sending_what_it_is_told_and_closing_on_none_or_after_a_long_wait(commands);
        let window_is_told_to_close = Cell::new(false);
        let close_once = || {
            if !window_is_told_to_close.replace(true) {
                window.send(None).unwrap();
            }
        };
        let painted = Cell::new(0);
        let asked_whether_painted = Cell::new(0);
        let mut show = show_on(&stage);
        let show_paint_the_first_picture_and_close_at_the_second = |update: ViewUpdate| {
            let is_a_picture = matches!(update, ViewUpdate::Picture { .. });
            let shown = show(update);
            if is_a_picture && painted.get() == 0 {
                painted.set(1);
                stage.borrow_mut().clock = milliseconds(40);
            } else if is_a_picture {
                close_once();
            }
            shown
        };
        let painted_and_close_when_asked_too_often = || {
            asked_whether_painted.set(asked_whether_painted.get() + 1);
            if asked_whether_painted.get() > 200 {
                close_once();
            }
            painted.get()
        };

        let Ran { summary, ended, .. } = run(
            &received,
            a_frame_every_millisecond(),
            Marks::default(),
            start_on(&stage),
            fetch_on(&stage),
            show_paint_the_first_picture_and_close_at_the_second,
            painted_and_close_when_asked_too_often,
        );

        assert_eq!(ended, Ok(()));
        assert_eq!(summary.shown, 1);
        assert_eq!(
            stage.borrow().seen,
            [
                no_marks_shown(),
                Seen::Playing(true),
                Seen::Picture(milliseconds(0)),
                Seen::Picture(milliseconds(33)),
            ]
        );
    }

    #[test]
    fn run_counts_a_frame_painted_after_the_last_look_at_the_clock() {
        let stage = stage_with([frame_at(0)]);
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(PLAY).unwrap();
        let window =
            window_sending_what_it_is_told_and_closing_on_none_or_after_a_long_wait(commands);
        let painted = Cell::new(0);
        let mut show = show_on(&stage);
        let show_pause_at_the_picture_then_paint_and_close_once_paused = |update: ViewUpdate| {
            if matches!(update, ViewUpdate::Picture { .. }) {
                window.send(Some(Command::Pause)).unwrap();
            } else if matches!(update, ViewUpdate::Transport { playing: false }) {
                painted.set(1);
                window.send(None).unwrap();
            }
            show(update)
        };

        let Ran { summary, ended, .. } = run(
            &received,
            a_frame_every_millisecond(),
            Marks::default(),
            start_on(&stage),
            fetch_on(&stage),
            show_pause_at_the_picture_then_paint_and_close_once_paused,
            || painted.get(),
        );

        assert_eq!(ended, Ok(()));
        assert_eq!(summary.shown, 1);
        assert_eq!(stage.borrow().seen.last(), Some(&Seen::Playing(false)));
    }

    #[test]
    fn run_stops_with_the_failure_and_still_gives_the_summary() {
        let stage = stage_with([]);
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(PLAY).unwrap();
        commands.send(Command::Pause).unwrap();
        let mut show = show_on(&stage);
        let show_and_lose_the_window_once_it_plays = |update: ViewUpdate| {
            if matches!(update, ViewUpdate::Transport { .. }) {
                stage.borrow_mut().window_failure = Some("window gone");
            }
            show(update)
        };

        let Ran { summary, ended, .. } = run(
            &received,
            a_frame_every_millisecond(),
            Marks::default(),
            start_on(&stage),
            fetch_on(&stage),
            show_and_lose_the_window_once_it_plays,
            painted_on(&stage),
        );

        assert_eq!(ended, Err(Stopped::Window("window gone")));
        assert_eq!(summary.dropped, 0);
        assert_eq!(stage.borrow().seen, [no_marks_shown(), Seen::Playing(true)]);
    }

    #[test]
    fn run_shows_a_fetched_frame_with_no_further_command() {
        let stage = stage_with([]);
        stage
            .borrow_mut()
            .stills
            .extend([Arrival::NothingYet, Arrival::NothingYet, frame_at(2500)].map(Ok));
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(seek_to(2500)).unwrap();
        let window =
            window_sending_what_it_is_told_and_closing_on_none_or_after_a_long_wait(commands);
        let mut show = show_on(&stage);
        let show_and_close_at_the_picture = |update: ViewUpdate| {
            if matches!(update, ViewUpdate::Picture { .. }) {
                window.send(None).unwrap();
            }
            show(update)
        };

        let Ran { summary, ended, .. } = run(
            &received,
            a_frame_every_millisecond(),
            Marks::default(),
            start_on(&stage),
            fetch_on(&stage),
            show_and_close_at_the_picture,
            || 1,
        );

        assert_eq!(ended, Ok(()));
        assert_eq!(
            stage.borrow().seen,
            [
                no_marks_shown(),
                Seen::SeekTaken,
                Seen::Picture(milliseconds(2500))
            ]
        );
        assert_eq!(summary.paused_seeks_shown, 1);
        assert_eq!(summary.shown, 0);
    }

    #[test]
    fn run_takes_a_pause_while_a_frame_is_fetched() {
        let stage = stage_with([]);
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(seek_to(2500)).unwrap();
        let window =
            window_sending_what_it_is_told_and_closing_on_none_or_after_a_long_wait(commands);
        let mut fetch = fetch_on(&stage);
        let fetch_and_pause = |frame, viewer_width| {
            window.send(Some(Command::Pause)).unwrap();
            fetch(frame, viewer_width)
        };
        let mut show = show_on(&stage);
        let show_and_close_when_paused = |update: ViewUpdate| {
            if matches!(update, ViewUpdate::Transport { playing: false }) {
                window.send(None).unwrap();
            }
            show(update)
        };

        let Ran { ended, .. } = run(
            &received,
            a_frame_every_millisecond(),
            Marks::default(),
            start_on(&stage),
            fetch_and_pause,
            show_and_close_when_paused,
            painted_on(&stage),
        );

        assert_eq!(ended, Ok(()));
        assert_eq!(
            stage.borrow().seen,
            [no_marks_shown(), Seen::SeekTaken, Seen::Playing(false)]
        );
        assert_eq!(stage.borrow().fetched, [(2500, 936)]);
    }

    #[test]
    fn run_lets_a_fetch_under_way_go_when_the_window_closes() {
        let stage = stage_with([]);
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(seek_to(2500)).unwrap();
        let window =
            window_sending_what_it_is_told_and_closing_on_none_or_after_a_long_wait(commands);
        let mut fetch = fetch_on(&stage);
        let fetch_and_close = |frame, viewer_width| {
            window.send(None).unwrap();
            fetch(frame, viewer_width)
        };

        let Ran { ended, .. } = run(
            &received,
            a_frame_every_millisecond(),
            Marks::default(),
            start_on(&stage),
            fetch_and_close,
            show_on(&stage),
            painted_on(&stage),
        );

        assert_eq!(ended, Ok(()));
        assert_eq!(stage.borrow().fetched, [(2500, 936)]);
        assert_eq!(stage.borrow().stills_let_go, 1);
        assert_eq!(stage.borrow().seen, [no_marks_shown(), Seen::SeekTaken]);
    }

    #[test]
    fn run_notes_the_time_before_and_after_letting_go_of_what_was_under_way() {
        let stage = stage_with([]);
        stage.borrow_mut().letting_a_still_go_takes = milliseconds(20);
        let (commands, received) = mpsc::sync_channel(4);
        commands.send(seek_to(2500)).unwrap();
        let window =
            window_sending_what_it_is_told_and_closing_on_none_or_after_a_long_wait(commands);
        let mut fetch = fetch_on(&stage);
        let fetch_and_close = |frame, viewer_width| {
            window.send(None).unwrap();
            fetch(frame, viewer_width)
        };

        let Ran { ended, closing, .. } = run(
            &received,
            a_frame_every_millisecond(),
            Marks::default(),
            start_on(&stage),
            fetch_and_close,
            show_on(&stage),
            painted_on(&stage),
        );

        assert_eq!(ended, Ok(()));
        assert_eq!(stage.borrow().stills_let_go, 1);
        let letting_go_took = closing.all_let_go_at.duration_since(closing.served_until);
        assert!(letting_go_took >= milliseconds(20), "{letting_go_took:?}");
    }
}
