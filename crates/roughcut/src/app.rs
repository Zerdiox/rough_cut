mod with_libmpv;

use crate::arguments::{Arguments, Player};
use crate::coordinator::{Closing, Command, Frame, Rendered, Sought, Stopped, ViewUpdate};
use crate::measure::{self, Controls, Measured, Options, Patience, Plan, Report};
use crate::playback::{self, Source};
use crate::schedule::Summary;
use crate::ui::{MainWindow, TimelineClip, TimelineMarker};
use rc_player as mpv;
use rc_player::clips::{CLIP_WITH_THE_DRAGGABLE_END, Clip, Colour, Marker};
use rc_player::timing::timecode;
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, RenderingState, SetRenderingNotifierError,
    VecModel,
};
use std::fmt;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread;
use std::time::{Duration, Instant};

const COMMANDS_WAITING_AT_MOST: usize = 64;
const RENDERED_FRAMES_WAITING_AT_MOST: usize = 256;
const PATIENCE_OF_THE_MEASURER: Patience = Patience {
    for_the_window_to_settle: Duration::from_secs(1),
    for_a_frame: Duration::from_secs(30),
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the window could not be shown: {0}")]
    Window(#[from] slint::PlatformError),
    #[error("the window cannot tell when it has painted a frame: {0}")]
    PaintingUnseen(#[from] SetRenderingNotifierError),
    #[error("the coordinator thread could not be started: {0}")]
    CoordinatorNotStarted(#[from] io::Error),
    #[error(transparent)]
    Playback(#[from] playback::Error),
    #[error("the coordinator could not reach the window: {0}")]
    WindowUnreachable(#[from] slint::EventLoopError),
    #[error("the coordinator thread panicked")]
    CoordinatorPanicked,
    #[error("the window could not be hidden: {0}")]
    WindowNotHidden(slint::PlatformError),
    #[error("the measurer is too far behind the frames rendered to go on")]
    MeasurerBehind,
    #[error("the measurer thread could not be started: {0}")]
    MeasurerNotStarted(io::Error),
    #[error("the measurer thread panicked")]
    MeasurerPanicked,
    #[error("the measuring failed: {0}")]
    Measuring(#[from] measure::Error<slint::EventLoopError>),
    #[error("the window cannot be made to draw with OpenGL, which libmpv needs: {0}")]
    NoOpenGl(slint::PlatformError),
    #[error(transparent)]
    Mpv(#[from] mpv::Error),
}

impl From<Stopped<playback::Error, Unshown>> for Error {
    fn from(stopped: Stopped<playback::Error, Unshown>) -> Self {
        match stopped {
            Stopped::Playback(failure) => Self::Playback(failure),
            Stopped::Window(Unshown::Window(failure)) => Self::WindowUnreachable(failure),
            Stopped::Window(Unshown::MeasurerBehind) => Self::MeasurerBehind,
        }
    }
}

#[derive(Debug, Default)]
struct Painting {
    frames_in_the_window: AtomicU64,
    frames_painted: AtomicU64,
}

impl Painting {
    fn a_frame_was_put_in_the_window(&self) {
        self.frames_in_the_window.fetch_add(1, Ordering::SeqCst);
    }

    fn the_window_was_painted(&self) {
        let in_the_window = self.frames_in_the_window.load(Ordering::SeqCst);
        self.frames_painted.store(in_the_window, Ordering::SeqCst);
    }

    fn frames_painted(&self) -> u64 {
        self.frames_painted.load(Ordering::SeqCst)
    }
}

fn watch_the_painting(
    window: &MainWindow,
    painting: Arc<Painting>,
) -> Result<(), SetRenderingNotifierError> {
    window
        .window()
        .set_rendering_notifier(move |state, _graphics| {
            if matches!(state, RenderingState::AfterRendering) {
                painting.the_window_was_painted();
            }
        })
}

pub fn run(arguments: Arguments) -> Result<(), Error> {
    match arguments.player {
        Player::Pipes => run_with_pipes(arguments),
        Player::Mpv => with_libmpv::run(arguments),
    }
}

fn run_with_pipes(arguments: Arguments) -> Result<(), Error> {
    let window = MainWindow::new()?;
    let painting = Arc::new(Painting::default());
    watch_the_painting(&window, Arc::clone(&painting))?;
    let commands = command_stream(&window);
    let presenter = window.as_weak();
    let coordinator = thread::Builder::new()
        .name("coordinator".into())
        .spawn(move || {
            let coordinated = coordinate(arguments, &commands, &presenter, &painting);
            (coordinated, Instant::now())
        })?;
    let shown = show_until_closed(window);
    let (coordinated, coordinator_finished_at) =
        coordinator.join().map_err(|_| Error::CoordinatorPanicked)?;
    let close_timings = CloseTimings {
        run_returned_at: shown.run_returned_at,
        window_hidden_and_dropped_at: shown.hidden_and_dropped_at,
        coordinator_closing: coordinated.closing,
        coordinator_finished_at,
        join_returned_at: Instant::now(),
    };
    eprintln!("{}", coordinated.summary);
    eprintln!("{close_timings}");
    if let Some(report) = &coordinated.report {
        println!("{report}");
    }
    first_failure(shown.ran, coordinated.played, shown.hidden, |later| {
        eprintln!("also failed: {later}");
    })
}

struct Shown {
    ran: Result<(), slint::PlatformError>,
    hidden: Result<(), slint::PlatformError>,
    run_returned_at: Instant,
    hidden_and_dropped_at: Instant,
}

fn show_until_closed(window: MainWindow) -> Shown {
    let ran = window.run();
    let run_returned_at = Instant::now();
    let hidden = window.hide();
    drop(window);
    Shown {
        ran,
        hidden,
        run_returned_at,
        hidden_and_dropped_at: Instant::now(),
    }
}

fn first_failure(
    ran: Result<(), slint::PlatformError>,
    played: Result<(), Error>,
    hidden: Result<(), slint::PlatformError>,
    tell_of_a_later_one: impl FnMut(Error),
) -> Result<(), Error> {
    let mut failures = [
        ran.map_err(Error::Window),
        played,
        hidden.map_err(Error::WindowNotHidden),
    ]
    .into_iter()
    .filter_map(Result::err);
    let first = failures.next();
    failures.for_each(tell_of_a_later_one);
    first.map_or(Ok(()), Err)
}

#[derive(Debug, Clone, Copy)]
struct CloseTimings {
    run_returned_at: Instant,
    window_hidden_and_dropped_at: Instant,
    coordinator_closing: Option<Closing>,
    coordinator_finished_at: Instant,
    join_returned_at: Instant,
}

impl CloseTimings {
    fn milliseconds_until(&self, moment: Option<Instant>) -> String {
        let Some(moment) = moment else {
            return "none".to_owned();
        };
        let after = moment.saturating_duration_since(self.run_returned_at);
        let before = self.run_returned_at.saturating_duration_since(moment);
        format!(
            "{:.3}",
            (after.as_secs_f64() - before.as_secs_f64()) * 1000.0
        )
    }
}

impl fmt::Display for CloseTimings {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        let closing = self.coordinator_closing;
        write!(
            line,
            "close timings: window_hidden_and_dropped_ms={} coordinator_saw_the_close_ms={} \
             session_dropped_ms={} coordinator_thread_finished_ms={} join_returned_ms={}",
            self.milliseconds_until(Some(self.window_hidden_and_dropped_at)),
            self.milliseconds_until(closing.map(|closing| closing.served_until)),
            self.milliseconds_until(closing.map(|closing| closing.all_let_go_at)),
            self.milliseconds_until(Some(self.coordinator_finished_at)),
            self.milliseconds_until(Some(self.join_returned_at))
        )
    }
}

struct Coordinated {
    summary: Summary,
    played: Result<(), Error>,
    closing: Option<Closing>,
    report: Option<Report>,
}

impl Coordinated {
    fn without_playing(failure: Error) -> Self {
        Self {
            summary: Summary::default(),
            played: Err(failure),
            closing: None,
            report: None,
        }
    }
}

fn coordinate(
    arguments: Arguments,
    commands: &Receiver<Command>,
    presenter: &slint::Weak<MainWindow>,
    painting: &Arc<Painting>,
) -> Coordinated {
    let coordinated = play(arguments, commands, presenter, painting);
    if coordinated.played.is_err()
        && let Err(unreachable) = slint::invoke_from_event_loop(close_the_window)
    {
        eprintln!("playback failed and the window could not be told to close: {unreachable}");
    }
    coordinated
}

fn close_the_window() {
    if let Err(unclosed) = slint::quit_event_loop() {
        eprintln!("the window could not be closed: {unclosed}");
    }
}

fn play(
    arguments: Arguments,
    commands: &Receiver<Command>,
    presenter: &slint::Weak<MainWindow>,
    painting: &Arc<Painting>,
) -> Coordinated {
    let measuring = arguments.measuring;
    let source = match Source::open(arguments) {
        Ok(source) => source,
        Err(unopened) => return Coordinated::without_playing(unopened.into()),
    };
    if !source.frame_rate_is_constant() {
        eprintln!("the recording's frame rate is not constant, so frame times will be off");
    }
    if let Err(unreachable) = show_the_timeline(presenter, &source) {
        return Coordinated::without_playing(unreachable.into());
    }
    let Some(options) = measuring else {
        let ran = playback::run(
            &source,
            commands,
            |update| show(presenter, painting, None, update),
            || painting.frames_painted(),
        );
        return Coordinated {
            summary: ran.summary,
            played: ran.ended.map_err(Error::from),
            closing: Some(ran.closing),
            report: None,
        };
    };
    play_measured(&source, options, commands, presenter, painting)
}

fn play_measured(
    source: &Source,
    options: Options,
    commands: &Receiver<Command>,
    presenter: &slint::Weak<MainWindow>,
    painting: &Arc<Painting>,
) -> Coordinated {
    let plan = Plan::for_recording(source.length(), options);
    let (reports, reported) = mpsc::sync_channel(RENDERED_FRAMES_WAITING_AT_MOST);
    thread::scope(|scope| {
        let plan = &plan;
        let driving =
            thread::Builder::new()
                .name("measurer".into())
                .spawn_scoped(scope, move || {
                    let controls = WindowControls(presenter);
                    measure::drive(plan, &controls, &reported, PATIENCE_OF_THE_MEASURER)
                });
        let driving = match driving {
            Ok(driving) => driving,
            Err(unstarted) => {
                return Coordinated::without_playing(Error::MeasurerNotStarted(unstarted));
            }
        };
        let ran = playback::run(
            source,
            commands,
            |update| show(presenter, painting, Some(&reports), update),
            || painting.frames_painted(),
        );
        drop(reports);
        let measured = match driving.join() {
            Ok(measured) => measured.map_err(Error::from),
            Err(_panic) => Err(Error::MeasurerPanicked),
        };
        let (played, measured) =
            with_the_measuring(ran.ended.map_err(Error::from), measured, |later| {
                eprintln!("also failed: {later}");
            });
        Coordinated {
            summary: ran.summary,
            played,
            closing: Some(ran.closing),
            report: measured.map(|measured| Report {
                recording: source.recording().to_path_buf(),
                decoding: source.decoding(),
                options,
                measured,
            }),
        }
    })
}

struct WindowControls<'a>(&'a slint::Weak<MainWindow>);

impl Controls for WindowControls<'_> {
    type Failure = slint::EventLoopError;

    fn seek(&self, to: Duration) -> Result<(), Self::Failure> {
        let to = milliseconds_of(to);
        self.0
            .upgrade_in_event_loop(move |window| window.invoke_want_seek(to))
    }

    fn play(&self) -> Result<(), Self::Failure> {
        self.0
            .upgrade_in_event_loop(|window| window.invoke_play_at_the_viewers_width())
    }

    fn pause(&self) -> Result<(), Self::Failure> {
        self.0.upgrade_in_event_loop(|window| window.invoke_pause())
    }

    fn close(&self) -> Result<(), Self::Failure> {
        slint::invoke_from_event_loop(close_the_window)
    }
}

fn show_the_timeline(
    window: &slint::Weak<MainWindow>,
    source: &Source,
) -> Result<(), slint::EventLoopError> {
    let length = milliseconds_of(source.length());
    let seconds_between_frames = source.time_between_frames().as_secs_f32();
    window.upgrade_in_event_loop(move |window| {
        window.set_length(length);
        window.set_seconds_between_frames(seconds_between_frames);
    })
}

fn milliseconds_of(time: Duration) -> i64 {
    i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
}

fn time_of(milliseconds: i64) -> Duration {
    Duration::from_millis(milliseconds.max(0).unsigned_abs())
}

fn pixels_of(viewer_width: i32) -> u32 {
    viewer_width.max(0).unsigned_abs()
}

fn command_stream(window: &MainWindow) -> Receiver<Command> {
    let (commands, received) = mpsc::sync_channel(COMMANDS_WAITING_AT_MOST);
    let sending = |command_at: fn(u32) -> Command| {
        let commands = commands.clone();
        move |viewer_width| send_or_quit(&commands, command_at(pixels_of(viewer_width)))
    };
    window.on_play(sending(|viewer_width| Command::Play { viewer_width }));
    window.on_step_back(sending(|viewer_width| Command::StepBack { viewer_width }));
    window.on_step_forward(sending(|viewer_width| Command::StepForward {
        viewer_width,
    }));
    let pause = commands.clone();
    window.on_pause(move || send_or_quit(&pause, Command::Pause));
    let drags = commands.clone();
    window.on_drag_clip_end(move |clip, to| {
        let drag = Command::DragClipEnd {
            clip: usize::try_from(clip).unwrap_or(usize::MAX),
            to: time_of(to),
        };
        queued_or_quit(&drags, drag).is_ok()
    });
    window.on_seek(move |to, viewer_width, while_dragging| {
        let seek = Command::Seek {
            to: time_of(to),
            viewer_width: pixels_of(viewer_width),
            sought: sought(while_dragging),
        };
        queued_or_quit(&commands, seek).is_ok()
    });
    received
}

fn sought(while_dragging: bool) -> Sought {
    if while_dragging {
        Sought::WhileDragging
    } else {
        Sought::ToRestThere
    }
}

fn send_or_quit(commands: &SyncSender<Command>, command: Command) {
    if let Err(NoRoom(unsent)) = queued_or_quit(commands, command) {
        eprintln!("the coordinator is too busy to take {unsent:?}");
    }
}

struct NoRoom(Command);

fn queued_or_quit(commands: &SyncSender<Command>, command: Command) -> Result<(), NoRoom> {
    match commands.try_send(command) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(unsent)) => Err(NoRoom(unsent)),
        Err(TrySendError::Disconnected(_)) => {
            close_the_window();
            Ok(())
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum Unshown {
    #[error(transparent)]
    Window(#[from] slint::EventLoopError),
    #[error(
        "the measurer is {RENDERED_FRAMES_WAITING_AT_MOST} rendered frames behind and takes no more"
    )]
    MeasurerBehind,
}

fn tell_the_measurer(
    measurer: Option<&SyncSender<Rendered>>,
    rendered: Rendered,
) -> Result<(), Unshown> {
    match measurer.map(|measurer| measurer.try_send(rendered)) {
        None | Some(Ok(()) | Err(TrySendError::Disconnected(_))) => Ok(()),
        Some(Err(TrySendError::Full(_))) => Err(Unshown::MeasurerBehind),
    }
}

fn with_the_measuring(
    played: Result<(), Error>,
    measured: Result<Measured, Error>,
    tell_of_a_later_one: impl FnOnce(Error),
) -> (Result<(), Error>, Option<Measured>) {
    match (played, measured) {
        (played, Ok(measured)) => (played, Some(measured)),
        (Ok(()), Err(unmeasured)) => (Err(unmeasured), None),
        (Err(unplayed), Err(unmeasured)) => {
            tell_of_a_later_one(unmeasured);
            (Err(unplayed), None)
        }
    }
}

fn show(
    window: &slint::Weak<MainWindow>,
    painting: &Arc<Painting>,
    measurer: Option<&SyncSender<Rendered>>,
    update: ViewUpdate,
) -> Result<(), Unshown> {
    let shown =
        match update {
            ViewUpdate::Rendered(rendered) => return tell_the_measurer(measurer, rendered),
            ViewUpdate::Transport { playing } => {
                window.upgrade_in_event_loop(move |window| window.set_playing(playing))
            }
            ViewUpdate::Marks { markers, clips } => window
                .upgrade_in_event_loop(move |window| put_the_marks_in(&window, &markers, &clips)),
            ViewUpdate::ClipDragged { clip, now } => window
                .upgrade_in_event_loop(move |window| put_the_dragged_clip_in(&window, clip, now)),
            ViewUpdate::SeekTaken => {
                window.upgrade_in_event_loop(|window| window.invoke_the_seek_was_answered())
            }
            ViewUpdate::Picture {
                frame,
                a_newer_one_is_wanted,
            } => {
                let painting = Arc::clone(painting);
                window.upgrade_in_event_loop(move |window| {
                    put_the_picture_in(&window, frame, a_newer_one_is_wanted);
                    painting.a_frame_was_put_in_the_window();
                })
            }
        };
    shown.map_err(Unshown::Window)
}

fn put_the_picture_in(window: &MainWindow, frame: Frame, a_newer_one_is_wanted: bool) {
    window.set_frame(Image::from_rgba8(frame.pixels));
    put_the_position_in(window, frame.time, a_newer_one_is_wanted);
}

fn put_the_position_in(window: &MainWindow, time: Duration, a_newer_one_is_wanted: bool) {
    window.set_time(timecode(time).into());
    window.set_position(milliseconds_of(time));
    window.invoke_a_picture_arrived(a_newer_one_is_wanted);
}

fn put_the_marks_in(window: &MainWindow, markers: &[Marker], clips: &[Clip]) {
    let markers: VecModel<TimelineMarker> = markers.iter().map(marker_row).collect();
    let clips: VecModel<TimelineClip> = clips
        .iter()
        .enumerate()
        .map(|(index, clip)| clip_row(index, *clip))
        .collect();
    window.set_markers(ModelRc::new(markers));
    window.set_clips(ModelRc::new(clips));
}

fn put_the_dragged_clip_in(window: &MainWindow, index: usize, now: Option<Clip>) {
    if let Some(clip) = now {
        window
            .get_clips()
            .set_row_data(index, clip_row(index, clip));
    }
    window.invoke_the_drag_was_answered();
}

fn marker_row(marker: &Marker) -> TimelineMarker {
    TimelineMarker {
        time: milliseconds_of(marker.time),
        colour: colour_of(marker.colour),
    }
}

fn clip_row(index: usize, clip: Clip) -> TimelineClip {
    TimelineClip {
        start: milliseconds_of(clip.start),
        end: milliseconds_of(clip.end),
        end_can_be_dragged: index == CLIP_WITH_THE_DRAGGABLE_END,
    }
}

fn colour_of(colour: Colour) -> Color {
    match colour {
        Colour::Red => Color::from_rgb_u8(0xe5, 0x48, 0x4d),
        Colour::Orange => Color::from_rgb_u8(0xf7, 0x6b, 0x15),
        Colour::Green => Color::from_rgb_u8(0x30, 0xa4, 0x6c),
        Colour::Blue => Color::from_rgb_u8(0x00, 0x90, 0xff),
        Colour::Purple => Color::from_rgb_u8(0x8e, 0x4e, 0xc6),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        COMMANDS_WAITING_AT_MOST, CloseTimings, Error, Painting, Unshown, colour_of,
        command_stream, first_failure, put_the_dragged_clip_in, put_the_marks_in,
        put_the_picture_in, put_the_position_in, show_until_closed, tell_the_measurer,
        watch_the_painting, with_the_measuring,
    };
    use crate::coordinator::{Closing, Command, Frame, Rendered, Shown, Sought};
    use crate::measure::{self, Measured};
    use crate::ui::{MainWindow, Palette, TimelineClip};
    use i_slint_backend_testing::{AccessibleRole, ElementHandle, mock_elapsed_time};
    use rc_player::clips::{Clip, Colour, Marker};
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{
        ComponentHandle, Image, LogicalPosition, Model, PlatformError, SetRenderingNotifierError,
        SharedPixelBuffer,
    };
    use std::collections::HashSet;
    use std::sync::Arc;
    use std::sync::mpsc::{self, Receiver, TryRecvError};
    use std::time::{Duration, Instant};

    const ZOOMED_IN: f32 = 20.0;
    const A_PIXEL_AND_A_HALF: f32 = 1.5;
    const SECONDS_IN_THE_WINDOW: f32 = 60.0;
    const NO_SEEKS: [Duration; 0] = [];
    const NO_FAILURES: [&str; 0] = [];

    thread_local! {
        static WINDOWS_WITHOUT_A_SCREEN: () = i_slint_backend_testing::init_no_event_loop();
    }

    fn window_without_a_screen() -> MainWindow {
        WINDOWS_WITHOUT_A_SCREEN.with(|()| MainWindow::new().unwrap())
    }

    fn the_one_labelled(window: &MainWindow, label: &str) -> ElementHandle {
        let mut labelled = ElementHandle::find_by_accessible_label(window, label);
        let found = labelled.next().unwrap();
        assert!(labelled.next().is_none(), "more than one {label}");
        found
    }

    fn a_minute_long_window_and_its_commands() -> (MainWindow, Receiver<Command>) {
        let window = window_without_a_screen();
        let commands = command_stream(&window);
        window.set_length(60_000);
        (window, commands)
    }

    fn a_minute_long_window_that_rests_exactly_and_its_commands() -> (MainWindow, Receiver<Command>)
    {
        let (window, commands) = a_minute_long_window_and_its_commands();
        window.set_rests_exactly_where_the_strip_is_let_go(true);
        (window, commands)
    }

    fn seconds(time: u64) -> Duration {
        Duration::from_secs(time)
    }

    fn clip_around(marker: u64, start: u64, end: u64) -> Clip {
        Clip {
            marker: seconds(marker),
            start: seconds(start),
            end: seconds(end),
        }
    }

    fn a_minute_long_window_with_two_clips_and_its_commands() -> (MainWindow, Receiver<Command>) {
        let (window, commands) = a_minute_long_window_and_its_commands();
        let markers = [
            Marker {
                time: seconds(15),
                colour: Colour::Red,
            },
            Marker {
                time: seconds(45),
                colour: Colour::Blue,
            },
        ];
        let clips = [clip_around(15, 10, 20), clip_around(45, 40, 50)];
        put_the_marks_in(&window, &markers, &clips);
        (window, commands)
    }

    fn all_called(window: &MainWindow, id: &str) -> Vec<ElementHandle> {
        ElementHandle::find_by_element_id(window, &format!("MainWindow::{id}")).collect()
    }

    fn the_one_called(window: &MainWindow, id: &str) -> ElementHandle {
        let mut called = all_called(window, id);
        assert_eq!(called.len(), 1, "elements called {id}");
        called.remove(0)
    }

    fn left_edge(element: &ElementHandle) -> f32 {
        element.absolute_position().x
    }

    fn middle(element: &ElementHandle) -> f32 {
        left_edge(element) + element.size().width / 2.0
    }

    fn place_of(window: &MainWindow, second: f32, zoom: f32) -> f32 {
        let timeline = the_one_labelled(window, "Timeline");
        left_edge(&timeline) + timeline.size().width * zoom * second / SECONDS_IN_THE_WINDOW
    }

    fn point_on_the_timeline(window: &MainWindow, pixels_from_its_left: f32) -> LogicalPosition {
        let timeline = the_one_labelled(window, "Timeline");
        let top_left = timeline.absolute_position();
        LogicalPosition::new(
            top_left.x + pixels_from_its_left,
            top_left.y + timeline.size().height / 2.0,
        )
    }

    fn time_of_a_pixel_and_a_half(window: &MainWindow, zoom: f32) -> Duration {
        let width = the_one_labelled(window, "Timeline").size().width * zoom;
        Duration::from_secs_f32(SECONDS_IN_THE_WINDOW * A_PIXEL_AND_A_HALF / width)
    }

    fn assert_stands_at(place: f32, expected: f32, what: &str) {
        assert!(
            (place - expected).abs() < A_PIXEL_AND_A_HALF,
            "{what} stands at {place}, not at {expected}"
        );
    }

    fn clip_ends_asked_for(commands: &Receiver<Command>) -> Vec<(usize, Duration)> {
        commands
            .try_iter()
            .map(|command| match command {
                Command::DragClipEnd { clip, to } => (clip, to),
                other => panic!("{other:?} drags no clip end"),
            })
            .collect()
    }

    fn the_coordinator_answers_with_the_first_clip_ending_at(window: &MainWindow, end: u64) {
        put_the_dragged_clip_in(window, 0, Some(clip_around(15, 10, end)));
    }

    fn zoom_in(window: &MainWindow) {
        the_one_labelled(window, "Zoom").invoke_accessible_default_action();
    }

    fn zoom_in_and_scroll(window: &MainWindow, pixels: f32) -> f32 {
        zoom_in(window);
        let playhead = the_one_called(window, "playhead");
        let playhead_before = left_edge(&playhead);
        the_one_labelled(window, "Timeline").scroll(-pixels, 0.0);
        let scrolled = playhead_before - left_edge(&playhead);
        assert!(
            (scrolled - pixels).abs() < A_PIXEL_AND_A_HALF,
            "scrolled {scrolled} pixels, not {pixels}"
        );
        scrolled
    }

    fn time_at(window: &MainWindow, pixels_from_the_start: f32, zoom: f32) -> Duration {
        let width = the_one_labelled(window, "Timeline").size().width * zoom;
        Duration::from_secs_f32(SECONDS_IN_THE_WINDOW * pixels_from_the_start / width)
    }

    fn times_sought(commands: &Receiver<Command>) -> Vec<Duration> {
        commands
            .try_iter()
            .map(|command| match command {
                Command::Seek { to, .. } => to,
                other => panic!("{other:?} is no seek"),
            })
            .collect()
    }

    fn seeks_sent(commands: &Receiver<Command>) -> Vec<(Duration, Sought)> {
        commands
            .try_iter()
            .map(|command| match command {
                Command::Seek { to, sought, .. } => (to, sought),
                other => panic!("{other:?} is no seek"),
            })
            .collect()
    }

    fn the_only_seek_is(
        window: &MainWindow,
        sent: &[(Duration, Sought)],
        second: u64,
        how: Sought,
    ) -> bool {
        let a_pixel_and_a_half = time_of_a_pixel_and_a_half(window, 1.0);
        matches!(
            sent,
            [(to, sought)] if *sought == how && to.abs_diff(seconds(second)) < a_pixel_and_a_half
        )
    }

    fn the_coordinator_takes_the_seek(window: &MainWindow) {
        window.invoke_the_seek_was_answered();
    }

    fn libmpv_tells_its_position(
        window: &MainWindow,
        milliseconds: u64,
        a_newer_one_is_wanted: bool,
    ) {
        put_the_position_in(
            window,
            Duration::from_millis(milliseconds),
            a_newer_one_is_wanted,
        );
    }

    fn the_pointer_leaves_the_window(window: &MainWindow) {
        window.window().dispatch_event(WindowEvent::PointerExited);
    }

    fn a_picture_arrives(window: &MainWindow, milliseconds: u64, a_newer_one_is_wanted: bool) {
        let frame = Frame {
            pixels: SharedPixelBuffer::new(1, 1),
            number: 0,
            time: Duration::from_millis(milliseconds),
        };
        put_the_picture_in(window, frame, a_newer_one_is_wanted);
    }

    fn point_at_second(window: &MainWindow, second: f32) -> LogicalPosition {
        let from_the_left = place_of(window, second, 1.0) - place_of(window, 0.0, 1.0);
        point_on_the_timeline(window, from_the_left)
    }

    fn press_the_strip_at_second(window: &MainWindow, second: f32) {
        let position = point_at_second(window, second);
        window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        window.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
    }

    fn move_the_pointer_to_second(window: &MainWindow, second: f32) {
        let position = point_at_second(window, second);
        window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
    }

    fn release_the_pointer_at_second(window: &MainWindow, second: f32) {
        let position = point_at_second(window, second);
        window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
    }

    fn assert_the_playhead_stands_at_second(window: &MainWindow, second: f32) {
        assert_stands_at(
            middle(&the_one_called(window, "playhead")),
            place_of(window, second, 1.0),
            "playhead",
        );
    }

    fn showing_second_15_then_dragged_from_second_40_to_22_and_released() -> MainWindow {
        let (window, _commands) = a_minute_long_window_and_its_commands();
        a_picture_arrives(&window, 15_000, false);
        press_the_strip_at_second(&window, 40.0);
        move_the_pointer_to_second(&window, 22.0);
        release_the_pointer_at_second(&window, 22.0);
        window
    }

    fn fill_the_command_queue_with_pauses(window: &MainWindow) {
        for _ in 0..COMMANDS_WAITING_AT_MOST {
            window.invoke_pause();
        }
    }

    fn seeks_sent_within_200_milliseconds(commands: &Receiver<Command>) -> Vec<Duration> {
        (0..10)
            .flat_map(|_| {
                mock_elapsed_time(Duration::from_millis(20));
                times_sought(commands)
            })
            .collect()
    }

    fn could_not(what: &str) -> PlatformError {
        PlatformError::Other(what.into())
    }

    #[test]
    fn a_window_that_could_not_run_says_so_and_lets_go_of_its_commands() {
        let window = window_without_a_screen();
        let commands = command_stream(&window);

        let shown = show_until_closed(window);

        assert!(
            matches!(shown.ran, Err(PlatformError::NoEventLoopProvider)),
            "{:?}",
            shown.ran
        );
        assert!(shown.hidden.is_ok(), "{:?}", shown.hidden);
        assert_eq!(commands.try_recv(), Err(TryRecvError::Disconnected));
        assert!(shown.hidden_and_dropped_at >= shown.run_returned_at);
    }

    #[test]
    fn the_failure_reported_is_the_first_one_the_window_gave_and_the_later_ones_are_told_of() {
        let mut later = Vec::new();

        let reported = first_failure(
            Err(could_not("run")),
            Err(Error::CoordinatorPanicked),
            Err(could_not("hide")),
            |failure| later.push(failure.to_string()),
        );

        assert!(
            matches!(&reported, Err(Error::Window(failure)) if failure.to_string() == "run"),
            "{reported:?}"
        );
        assert_eq!(
            later,
            [
                "the coordinator thread panicked",
                "the window could not be hidden: hide"
            ]
        );
    }

    #[test]
    fn a_failure_of_playback_is_reported_before_one_from_hiding_the_window() {
        let mut later = Vec::new();

        let reported = first_failure(
            Ok(()),
            Err(Error::CoordinatorPanicked),
            Err(could_not("hide")),
            |failure| later.push(failure.to_string()),
        );

        assert!(
            matches!(reported, Err(Error::CoordinatorPanicked)),
            "{reported:?}"
        );
        assert_eq!(later, ["the window could not be hidden: hide"]);
    }

    #[test]
    fn a_window_that_only_could_not_be_hidden_is_still_a_failure() {
        let mut later = Vec::new();

        let reported = first_failure(Ok(()), Ok(()), Err(could_not("hide")), |failure| {
            later.push(failure.to_string());
        });

        assert!(
            matches!(&reported, Err(Error::WindowNotHidden(failure)) if failure.to_string() == "hide"),
            "{reported:?}"
        );
        assert_eq!(later, NO_FAILURES);
    }

    #[test]
    fn nothing_is_reported_when_nothing_failed() {
        let mut later = Vec::new();

        let reported = first_failure(Ok(()), Ok(()), Ok(()), |failure| {
            later.push(failure.to_string());
        });

        assert!(reported.is_ok(), "{reported:?}");
        assert_eq!(later, NO_FAILURES);
    }

    #[test]
    fn the_close_timings_are_one_line_of_milliseconds_since_the_window_stopped_running() {
        let run_returned_at = Instant::now();
        let after = |microseconds| run_returned_at + Duration::from_micros(microseconds);
        let timings = CloseTimings {
            run_returned_at,
            window_hidden_and_dropped_at: after(1_500),
            coordinator_closing: Some(Closing {
                served_until: after(2_000),
                all_let_go_at: after(40_250),
            }),
            coordinator_finished_at: after(40_300),
            join_returned_at: after(4_041_000),
        };

        assert_eq!(
            timings.to_string(),
            "close timings: window_hidden_and_dropped_ms=1.500 coordinator_saw_the_close_ms=2.000 \
             session_dropped_ms=40.250 coordinator_thread_finished_ms=40.300 \
             join_returned_ms=4041.000"
        );
    }

    #[test]
    fn a_coordinator_that_stopped_before_the_window_did_shows_as_time_before_it() {
        let coordinator_started_closing_at = Instant::now();
        let after =
            |microseconds| coordinator_started_closing_at + Duration::from_micros(microseconds);
        let timings = CloseTimings {
            run_returned_at: after(30_000),
            window_hidden_and_dropped_at: after(31_000),
            coordinator_closing: Some(Closing {
                served_until: coordinator_started_closing_at,
                all_let_go_at: after(20_500),
            }),
            coordinator_finished_at: after(30_000),
            join_returned_at: after(31_250),
        };

        assert_eq!(
            timings.to_string(),
            "close timings: window_hidden_and_dropped_ms=1.000 coordinator_saw_the_close_ms=-30.000 \
             session_dropped_ms=-9.500 coordinator_thread_finished_ms=0.000 \
             join_returned_ms=1.250"
        );
    }

    #[test]
    fn a_coordinator_that_never_played_has_no_times_for_the_close_and_the_session() {
        let run_returned_at = Instant::now();
        let timings = CloseTimings {
            run_returned_at,
            window_hidden_and_dropped_at: run_returned_at,
            coordinator_closing: None,
            coordinator_finished_at: run_returned_at,
            join_returned_at: run_returned_at,
        };

        assert_eq!(
            timings.to_string(),
            "close timings: window_hidden_and_dropped_ms=0.000 coordinator_saw_the_close_ms=none \
             session_dropped_ms=none coordinator_thread_finished_ms=0.000 join_returned_ms=0.000"
        );
    }

    #[test]
    fn a_frame_put_in_the_window_is_painted_only_once_the_window_is() {
        let painting = Painting::default();

        painting.a_frame_was_put_in_the_window();
        assert_eq!(painting.frames_painted(), 0);

        painting.the_window_was_painted();
        assert_eq!(painting.frames_painted(), 1);
    }

    #[test]
    fn painting_the_window_again_paints_no_new_frame() {
        let painting = Painting::default();
        painting.a_frame_was_put_in_the_window();

        painting.the_window_was_painted();
        painting.the_window_was_painted();

        assert_eq!(painting.frames_painted(), 1);
    }

    #[test]
    fn a_window_painted_before_its_first_frame_has_painted_none() {
        let painting = Painting::default();

        painting.the_window_was_painted();

        assert_eq!(painting.frames_painted(), 0);
    }

    #[test]
    fn a_window_that_cannot_tell_when_it_is_painted_says_so() {
        let window = window_without_a_screen();

        let watching = watch_the_painting(&window, Arc::default());

        assert!(matches!(
            watching,
            Err(SetRenderingNotifierError::Unsupported)
        ));
    }

    #[test]
    fn the_window_tells_how_many_pixels_wide_and_high_its_viewer_is() {
        let window = window_without_a_screen();
        let viewer = the_one_called(&window, "viewer").size();

        assert!(viewer.width > viewer.height, "{viewer:?}");
        assert!(viewer.height > 0.0, "{viewer:?}");
        assert_eq!(
            window.get_viewer_width_in_pixels().to_string(),
            viewer.width.round().to_string()
        );
        assert_eq!(
            window.get_viewer_height_in_pixels().to_string(),
            viewer.height.round().to_string()
        );
    }

    #[test]
    fn clicking_the_button_labelled_play_sends_play_to_the_coordinator() {
        let (window, commands) = a_minute_long_window_and_its_commands();

        the_one_labelled(&window, "Play").mock_single_click(PointerEventButton::Left);

        let sent: Vec<Command> = commands.try_iter().collect();
        assert!(
            matches!(sent.as_slice(), [Command::Play { .. }]),
            "{sent:?}"
        );
    }

    #[test]
    fn the_measurer_plays_with_the_very_command_a_click_on_play_sends() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        the_one_labelled(&window, "Play").mock_single_click(PointerEventButton::Left);
        let clicked: Vec<Command> = commands.try_iter().collect();

        window.invoke_play_at_the_viewers_width();

        let invoked: Vec<Command> = commands.try_iter().collect();
        assert!(
            matches!(clicked.as_slice(), [Command::Play { viewer_width }] if *viewer_width > 0),
            "{clicked:?}"
        );
        assert_eq!(invoked, clicked);
    }

    #[test]
    fn a_seek_wanted_by_the_measurer_goes_through_the_gate_the_pointers_seeks_go_through() {
        let (window, commands) = a_minute_long_window_and_its_commands();

        window.invoke_want_seek(10_000);
        window.invoke_want_seek(20_000);
        window.invoke_want_seek(30_000);
        assert_eq!(times_sought(&commands), [seconds(10)]);

        the_coordinator_takes_the_seek(&window);
        assert_eq!(times_sought(&commands), [seconds(30)]);

        the_coordinator_takes_the_seek(&window);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn a_seek_wanted_by_the_measurer_is_sent_at_the_width_a_press_on_the_timeline_sends() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        the_one_labelled(&window, "Timeline").mock_single_click(PointerEventButton::Left);
        let pressed: Vec<Command> = commands.try_iter().collect();
        the_coordinator_takes_the_seek(&window);

        window.invoke_want_seek(30_000);

        let wanted: Vec<Command> = commands.try_iter().collect();
        let width_of = |sent: &[Command]| match sent {
            [Command::Seek { viewer_width, .. }, ..] => Some(*viewer_width),
            _ => None,
        };
        assert!(
            width_of(&pressed).is_some_and(|width| width > 0),
            "{pressed:?}"
        );
        assert_eq!(width_of(&wanted), width_of(&pressed), "{wanted:?}");
    }

    fn a_frame_rendered(frame: u64) -> Rendered {
        Rendered {
            frame,
            shown: Shown::Fetched,
            seen_at: Instant::now(),
            frames_dropped_so_far: 0,
        }
    }

    #[test]
    fn a_rendered_frame_is_passed_on_to_the_measurer() {
        let (reports, reported) = mpsc::sync_channel(2);
        let rendered = a_frame_rendered(7);

        let told = tell_the_measurer(Some(&reports), rendered);

        assert!(told.is_ok(), "{told:?}");
        assert_eq!(reported.try_recv(), Ok(rendered));
    }

    #[test]
    fn without_a_measurer_a_rendered_frame_is_told_to_nobody() {
        let told = tell_the_measurer(None, a_frame_rendered(7));

        assert!(told.is_ok(), "{told:?}");
    }

    #[test]
    fn a_measurer_that_takes_no_more_rendered_frames_stops_the_playback() {
        let (reports, reported) = mpsc::sync_channel(1);
        tell_the_measurer(Some(&reports), a_frame_rendered(7)).unwrap();

        let told = tell_the_measurer(Some(&reports), a_frame_rendered(8));

        assert!(matches!(told, Err(Unshown::MeasurerBehind)), "{told:?}");
        assert_eq!(reported.try_iter().count(), 1);
    }

    #[test]
    fn a_measurer_that_is_done_is_told_of_no_more_rendered_frames() {
        let (reports, reported) = mpsc::sync_channel(1);
        drop(reported);

        let told = tell_the_measurer(Some(&reports), a_frame_rendered(7));

        assert!(told.is_ok(), "{told:?}");
    }

    fn measured_with_one_start() -> Measured {
        Measured {
            starts: vec![Duration::from_millis(280)],
            ..Measured::default()
        }
    }

    fn cut_short() -> Error {
        Error::Measuring(measure::Error::CutShort)
    }

    #[test]
    fn what_was_measured_is_reported_when_playback_and_measuring_went_well() {
        let mut later = Vec::new();

        let (played, measured) =
            with_the_measuring(Ok(()), Ok(measured_with_one_start()), |failure| {
                later.push(failure.to_string());
            });

        assert!(played.is_ok(), "{played:?}");
        assert_eq!(measured, Some(measured_with_one_start()));
        assert_eq!(later, NO_FAILURES);
    }

    #[test]
    fn a_measuring_that_failed_is_the_failure_of_a_playback_that_went_well() {
        let mut later = Vec::new();

        let (played, measured) = with_the_measuring(Ok(()), Err(cut_short()), |failure| {
            later.push(failure.to_string());
        });

        assert!(
            matches!(played, Err(Error::Measuring(measure::Error::CutShort))),
            "{played:?}"
        );
        assert_eq!(measured, None);
        assert_eq!(later, NO_FAILURES);
    }

    #[test]
    fn what_was_measured_is_still_reported_when_playback_failed_afterwards() {
        let mut later = Vec::new();

        let (played, measured) = with_the_measuring(
            Err(Error::CoordinatorPanicked),
            Ok(measured_with_one_start()),
            |failure| later.push(failure.to_string()),
        );

        assert!(
            matches!(played, Err(Error::CoordinatorPanicked)),
            "{played:?}"
        );
        assert_eq!(measured, Some(measured_with_one_start()));
        assert_eq!(later, NO_FAILURES);
    }

    #[test]
    fn of_a_playback_and_a_measuring_that_both_failed_the_playback_is_reported_and_the_measuring_told_of()
     {
        let mut later = Vec::new();

        let (played, measured) = with_the_measuring(
            Err(Error::CoordinatorPanicked),
            Err(cut_short()),
            |failure| {
                later.push(failure.to_string());
            },
        );

        assert!(
            matches!(played, Err(Error::CoordinatorPanicked)),
            "{played:?}"
        );
        assert_eq!(measured, None);
        assert_eq!(
            later,
            ["the measuring failed: the window was closed before the measuring was done"]
        );
    }

    #[test]
    fn the_dark_theme_switch_changes_the_colour_scheme() {
        let window = window_without_a_screen();
        let palette = window.global::<Palette>();
        let switches: Vec<_> =
            ElementHandle::find_by_accessible_label(&window, "Dark theme").collect();
        assert_eq!(switches.len(), 1);
        let scheme_before = palette.get_color_scheme();
        let background_before = palette.get_background();

        switches[0].invoke_accessible_default_action();

        assert_ne!(palette.get_color_scheme(), scheme_before);
        assert_ne!(palette.get_background(), background_before);
    }

    #[test]
    fn the_timeline_is_a_slider_from_zero_to_the_length_standing_at_the_position() {
        let window = window_without_a_screen();
        window.set_length(60_000);
        window.set_position(15_250);
        window.set_seconds_between_frames(0.25);

        let timeline = the_one_labelled(&window, "Timeline");

        assert_eq!(timeline.accessible_role(), Some(AccessibleRole::Slider));
        assert_eq!(timeline.accessible_value().as_deref(), Some("15.25"));
        assert_eq!(
            timeline.accessible_value_minimum().map(f32::to_bits),
            Some(0.0_f32.to_bits())
        );
        assert_eq!(
            timeline.accessible_value_maximum().map(f32::to_bits),
            Some(60.0_f32.to_bits())
        );
        assert_eq!(
            timeline.accessible_value_step().map(f32::to_bits),
            Some(0.25_f32.to_bits())
        );
    }

    #[test]
    fn setting_the_timelines_value_seeks_to_that_many_seconds() {
        let (window, commands) = a_minute_long_window_and_its_commands();

        the_one_labelled(&window, "Timeline").set_accessible_value("12.5");

        assert_eq!(times_sought(&commands), [Duration::from_millis(12_500)]);
    }

    #[test]
    fn a_timeline_value_that_is_no_number_seeks_nowhere() {
        let (window, commands) = a_minute_long_window_and_its_commands();

        the_one_labelled(&window, "Timeline").set_accessible_value("soon");

        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn raising_and_lowering_the_timeline_steps_a_frame_forward_and_back() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        let timeline = the_one_labelled(&window, "Timeline");

        timeline.invoke_accessible_increment_action();
        timeline.invoke_accessible_decrement_action();

        let stepped: Vec<Command> = commands.try_iter().collect();
        assert!(
            matches!(
                stepped.as_slice(),
                [Command::StepForward { .. }, Command::StepBack { .. }]
            ),
            "{stepped:?}"
        );
    }

    #[test]
    fn the_step_buttons_step_a_frame_back_and_forward() {
        let (window, commands) = a_minute_long_window_and_its_commands();

        the_one_labelled(&window, "Step back").invoke_accessible_default_action();
        the_one_labelled(&window, "Step forward").invoke_accessible_default_action();

        let stepped: Vec<Command> = commands.try_iter().collect();
        assert!(
            matches!(
                stepped.as_slice(),
                [Command::StepBack { .. }, Command::StepForward { .. }]
            ),
            "{stepped:?}"
        );
    }

    #[test]
    fn pressing_on_the_timeline_seeks_to_the_time_under_the_pointer() {
        let (window, commands) = a_minute_long_window_and_its_commands();

        the_one_labelled(&window, "Timeline").mock_single_click(PointerEventButton::Left);

        let sought = times_sought(&commands);
        let in_the_middle =
            |to: &Duration| to.abs_diff(Duration::from_secs(30)) < Duration::from_millis(100);
        assert!(sought.first().is_some_and(in_the_middle), "{sought:?}");
        assert!(sought.iter().all(in_the_middle), "{sought:?}");
    }

    #[test]
    fn dragging_along_the_timeline_seeks_where_it_was_pressed_and_then_where_it_was_released() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        let timeline = the_one_labelled(&window, "Timeline");
        let left_edge = timeline.absolute_position();
        let size = timeline.size();
        let three_quarters_along = LogicalPosition::new(
            left_edge.x + size.width * 0.75,
            left_edge.y + size.height / 2.0,
        );

        timeline.mock_drag(three_quarters_along, PointerEventButton::Left);

        let at_the_press = times_sought(&commands);
        assert!(
            matches!(at_the_press.as_slice(), [to] if to.abs_diff(seconds(30)) < Duration::from_millis(100)),
            "{at_the_press:?}"
        );
        the_coordinator_takes_the_seek(&window);
        let at_the_release = times_sought(&commands);
        assert!(
            matches!(at_the_release.as_slice(), [to] if to.abs_diff(seconds(45)) < Duration::from_millis(100)),
            "{at_the_release:?}"
        );
        the_coordinator_takes_the_seek(&window);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn a_press_and_the_moves_while_pressed_seek_as_a_drag_in_progress() {
        let (window, commands) = a_minute_long_window_and_its_commands();

        press_the_strip_at_second(&window, 10.0);
        let at_the_press = seeks_sent(&commands);
        the_coordinator_takes_the_seek(&window);
        move_the_pointer_to_second(&window, 30.0);
        let at_the_move = seeks_sent(&commands);

        assert!(
            the_only_seek_is(&window, &at_the_press, 10, Sought::WhileDragging),
            "{at_the_press:?}"
        );
        assert!(
            the_only_seek_is(&window, &at_the_move, 30, Sought::WhileDragging),
            "{at_the_move:?}"
        );
    }

    #[test]
    fn a_seek_through_the_sliders_value_and_one_the_measurer_wants_are_to_rest_there() {
        let (window, commands) = a_minute_long_window_and_its_commands();

        the_one_labelled(&window, "Timeline").set_accessible_value("12.5");
        let through_the_slider = seeks_sent(&commands);
        the_coordinator_takes_the_seek(&window);
        window.invoke_want_seek(30_000);
        let wanted_by_the_measurer = seeks_sent(&commands);

        assert_eq!(
            through_the_slider,
            [(Duration::from_millis(12_500), Sought::ToRestThere)]
        );
        assert_eq!(wanted_by_the_measurer, [(seconds(30), Sought::ToRestThere)]);
    }

    #[test]
    fn a_seek_through_the_sliders_value_during_a_drag_is_still_one_to_rest_there() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        press_the_strip_at_second(&window, 10.0);
        seeks_sent(&commands);
        the_coordinator_takes_the_seek(&window);

        the_one_labelled(&window, "Timeline").set_accessible_value("48");

        assert_eq!(seeks_sent(&commands), [(seconds(48), Sought::ToRestThere)]);
    }

    #[test]
    fn a_window_not_asked_to_rest_exactly_seeks_nowhere_when_the_strip_is_let_go() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        press_the_strip_at_second(&window, 10.0);
        the_coordinator_takes_the_seek(&window);
        move_the_pointer_to_second(&window, 30.0);
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent(&commands).len(), 2);

        release_the_pointer_at_second(&window, 30.0);
        the_pointer_leaves_the_window(&window);

        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn letting_the_strip_go_seeks_once_more_to_rest_exactly_where_it_was_let_go() {
        let (window, commands) = a_minute_long_window_that_rests_exactly_and_its_commands();
        press_the_strip_at_second(&window, 10.0);
        the_coordinator_takes_the_seek(&window);
        move_the_pointer_to_second(&window, 30.0);
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent(&commands).len(), 2);

        release_the_pointer_at_second(&window, 30.0);

        let at_the_release = seeks_sent(&commands);
        assert!(
            the_only_seek_is(&window, &at_the_release, 30, Sought::ToRestThere),
            "{at_the_release:?}"
        );
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn the_last_place_of_a_drag_still_waiting_at_the_release_is_sought_once_and_to_rest_there() {
        let (window, commands) = a_minute_long_window_that_rests_exactly_and_its_commands();
        press_the_strip_at_second(&window, 10.0);
        move_the_pointer_to_second(&window, 20.0);
        move_the_pointer_to_second(&window, 30.0);

        release_the_pointer_at_second(&window, 30.0);

        let before_the_answer = seeks_sent(&commands);
        assert!(
            the_only_seek_is(&window, &before_the_answer, 10, Sought::WhileDragging),
            "{before_the_answer:?}"
        );
        the_coordinator_takes_the_seek(&window);
        let after_the_answer = seeks_sent(&commands);
        assert!(
            the_only_seek_is(&window, &after_the_answer, 30, Sought::ToRestThere),
            "{after_the_answer:?}"
        );
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn a_press_let_go_without_moving_seeks_as_a_drag_and_then_to_rest_at_the_same_place() {
        let (window, commands) = a_minute_long_window_that_rests_exactly_and_its_commands();

        press_the_strip_at_second(&window, 20.0);
        release_the_pointer_at_second(&window, 20.0);

        let at_the_press = seeks_sent(&commands);
        assert!(
            the_only_seek_is(&window, &at_the_press, 20, Sought::WhileDragging),
            "{at_the_press:?}"
        );
        the_coordinator_takes_the_seek(&window);
        let at_the_release = seeks_sent(&commands);
        assert!(
            the_only_seek_is(&window, &at_the_release, 20, Sought::ToRestThere),
            "{at_the_release:?}"
        );
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn a_drag_that_loses_the_pointer_rests_exactly_where_it_last_sought() {
        let (window, commands) = a_minute_long_window_that_rests_exactly_and_its_commands();
        press_the_strip_at_second(&window, 10.0);
        the_coordinator_takes_the_seek(&window);
        move_the_pointer_to_second(&window, 30.0);
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent(&commands).len(), 2);

        the_pointer_leaves_the_window(&window);

        let once_lost = seeks_sent(&commands);
        assert!(
            the_only_seek_is(&window, &once_lost, 30, Sought::ToRestThere),
            "{once_lost:?}"
        );
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn a_pointer_that_leaves_while_the_right_button_is_held_seeks_nowhere() {
        let (window, commands) = a_minute_long_window_that_rests_exactly_and_its_commands();
        the_one_labelled(&window, "Timeline").set_accessible_value("48");
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent(&commands).len(), 1);
        let position = point_at_second(&window, 30.0);
        window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        window.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Right,
        });

        the_pointer_leaves_the_window(&window);

        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn a_right_button_let_go_on_the_strip_seeks_nowhere_though_the_window_rests_exactly() {
        let (window, commands) = a_minute_long_window_that_rests_exactly_and_its_commands();

        the_one_labelled(&window, "Timeline").mock_single_click(PointerEventButton::Right);

        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn a_position_libmpv_tells_moves_the_time_label_and_the_playhead_and_leaves_the_picture() {
        let (window, _commands) = a_minute_long_window_and_its_commands();
        window.set_frame(Image::from_rgba8(SharedPixelBuffer::new(2, 3)));

        libmpv_tells_its_position(&window, 12_345, false);

        assert_eq!(window.get_time(), "00:00:12.345");
        assert_eq!(window.get_position(), 12_345);
        assert_the_playhead_stands_at_second(&window, 12.345);
        let picture = window.get_frame().size();
        assert_eq!((picture.width, picture.height), (2, 3));
    }

    #[test]
    fn after_letting_go_the_playhead_stays_there_until_the_exact_seek_has_landed() {
        let (window, _commands) = a_minute_long_window_that_rests_exactly_and_its_commands();
        libmpv_tells_its_position(&window, 15_000, false);
        press_the_strip_at_second(&window, 40.0);
        the_coordinator_takes_the_seek(&window);
        libmpv_tells_its_position(&window, 39_000, true);
        assert_the_playhead_stands_at_second(&window, 40.0);

        release_the_pointer_at_second(&window, 40.0);
        libmpv_tells_its_position(&window, 39_000, false);
        assert_the_playhead_stands_at_second(&window, 40.0);

        the_coordinator_takes_the_seek(&window);
        assert_the_playhead_stands_at_second(&window, 40.0);

        libmpv_tells_its_position(&window, 40_016, false);
        assert_the_playhead_stands_at_second(&window, 40.016);
        assert_eq!(window.get_time(), "00:00:40.016");
    }

    #[test]
    fn while_a_seek_is_unanswered_later_ones_wait_and_only_the_newest_is_sent_on_the_answer() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        let timeline = the_one_labelled(&window, "Timeline");

        timeline.set_accessible_value("10");
        timeline.set_accessible_value("20");
        timeline.set_accessible_value("30");
        assert_eq!(times_sought(&commands), [seconds(10)]);

        the_coordinator_takes_the_seek(&window);
        assert_eq!(times_sought(&commands), [seconds(30)]);

        the_coordinator_takes_the_seek(&window);
        assert!(commands.try_recv().is_err());

        timeline.set_accessible_value("40");
        assert_eq!(times_sought(&commands), [seconds(40)]);
    }

    #[test]
    fn a_seek_the_coordinator_has_no_room_for_is_sent_once_there_is_room() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        fill_the_command_queue_with_pauses(&window);

        the_one_labelled(&window, "Timeline").set_accessible_value("25");
        mock_elapsed_time(Duration::from_millis(100));
        let waiting: Vec<Command> = commands.try_iter().collect();
        assert_eq!(waiting, [Command::Pause; COMMANDS_WAITING_AT_MOST]);

        assert_eq!(seeks_sent_within_200_milliseconds(&commands), [seconds(25)]);
    }

    #[test]
    fn the_last_place_of_a_drag_reaches_the_coordinator_though_it_had_no_room_during_the_drag() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        fill_the_command_queue_with_pauses(&window);

        press_the_strip_at_second(&window, 10.0);
        move_the_pointer_to_second(&window, 20.0);
        move_the_pointer_to_second(&window, 30.0);
        move_the_pointer_to_second(&window, 52.0);
        release_the_pointer_at_second(&window, 52.0);
        let waiting: Vec<Command> = commands.try_iter().collect();
        assert_eq!(waiting, [Command::Pause; COMMANDS_WAITING_AT_MOST]);

        let sent_later = seeks_sent_within_200_milliseconds(&commands);
        let a_pixel_and_a_half = time_of_a_pixel_and_a_half(&window, 1.0);
        assert!(
            matches!(sent_later.as_slice(), [to] if to.abs_diff(seconds(52)) < a_pixel_and_a_half),
            "{sent_later:?}"
        );
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn while_the_strip_is_pressed_the_playhead_is_under_the_pointer_whatever_pictures_arrive() {
        let (window, _commands) = a_minute_long_window_and_its_commands();
        a_picture_arrives(&window, 15_000, false);

        press_the_strip_at_second(&window, 40.0);
        assert_the_playhead_stands_at_second(&window, 40.0);

        a_picture_arrives(&window, 15_033, false);
        assert_the_playhead_stands_at_second(&window, 40.0);

        move_the_pointer_to_second(&window, 22.0);
        assert_the_playhead_stands_at_second(&window, 22.0);

        the_coordinator_takes_the_seek(&window);
        the_coordinator_takes_the_seek(&window);
        a_picture_arrives(&window, 50_000, false);
        assert_the_playhead_stands_at_second(&window, 22.0);
    }

    #[test]
    fn after_the_release_the_playhead_stays_at_the_place_sought_while_a_seek_is_on_its_way() {
        let window = showing_second_15_then_dragged_from_second_40_to_22_and_released();
        assert_the_playhead_stands_at_second(&window, 22.0);

        a_picture_arrives(&window, 15_033, false);
        assert_the_playhead_stands_at_second(&window, 22.0);

        the_coordinator_takes_the_seek(&window);
        a_picture_arrives(&window, 15_066, false);
        assert_the_playhead_stands_at_second(&window, 22.0);
    }

    #[test]
    fn a_picture_fetched_for_an_older_place_does_not_take_the_playhead_back_there() {
        let window = showing_second_15_then_dragged_from_second_40_to_22_and_released();
        the_coordinator_takes_the_seek(&window);
        the_coordinator_takes_the_seek(&window);

        a_picture_arrives(&window, 40_000, true);

        assert_the_playhead_stands_at_second(&window, 22.0);
    }

    #[test]
    fn once_the_picture_sought_arrives_the_playhead_follows_the_pictures_again() {
        let window = showing_second_15_then_dragged_from_second_40_to_22_and_released();
        the_coordinator_takes_the_seek(&window);
        the_coordinator_takes_the_seek(&window);

        a_picture_arrives(&window, 22_500, false);
        assert_the_playhead_stands_at_second(&window, 22.5);

        a_picture_arrives(&window, 31_000, false);
        assert_the_playhead_stands_at_second(&window, 31.0);
    }

    #[test]
    fn released_after_its_picture_arrived_the_playhead_stands_at_that_picture() {
        let (window, _commands) = a_minute_long_window_and_its_commands();
        a_picture_arrives(&window, 15_000, false);
        press_the_strip_at_second(&window, 40.0);
        the_coordinator_takes_the_seek(&window);
        a_picture_arrives(&window, 40_500, false);
        assert_the_playhead_stands_at_second(&window, 40.0);

        release_the_pointer_at_second(&window, 40.0);

        assert_the_playhead_stands_at_second(&window, 40.5);
    }

    #[test]
    fn a_seek_through_the_sliders_value_holds_the_playhead_there_until_its_picture_arrives() {
        let (window, _commands) = a_minute_long_window_and_its_commands();
        a_picture_arrives(&window, 15_000, false);

        the_one_labelled(&window, "Timeline").set_accessible_value("48");
        a_picture_arrives(&window, 15_033, false);
        assert_the_playhead_stands_at_second(&window, 48.0);

        the_coordinator_takes_the_seek(&window);
        a_picture_arrives(&window, 48_500, false);
        assert_the_playhead_stands_at_second(&window, 48.5);
    }

    #[test]
    fn a_picture_that_arrives_while_a_seek_waits_for_room_does_not_move_the_playhead() {
        let (window, _commands) = a_minute_long_window_and_its_commands();
        a_picture_arrives(&window, 15_000, false);
        fill_the_command_queue_with_pauses(&window);

        the_one_labelled(&window, "Timeline").set_accessible_value("48");
        a_picture_arrives(&window, 15_033, false);

        assert_the_playhead_stands_at_second(&window, 48.0);
    }

    #[test]
    fn dragging_the_handle_leaves_the_playhead_at_the_picture() {
        let (window, _commands) = a_minute_long_window_with_two_clips_and_its_commands();
        a_picture_arrives(&window, 5_000, false);

        the_one_labelled(&window, "Clip end")
            .mock_drag(point_at_second(&window, 35.0), PointerEventButton::Left);

        assert_the_playhead_stands_at_second(&window, 5.0);
    }

    #[test]
    fn a_right_button_press_on_the_timeline_seeks_nowhere() {
        let (window, commands) = a_minute_long_window_and_its_commands();

        the_one_labelled(&window, "Timeline").mock_single_click(PointerEventButton::Right);

        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn each_marker_colour_is_shown_as_a_colour_of_its_own() {
        let shown: HashSet<_> = [
            Colour::Red,
            Colour::Orange,
            Colour::Green,
            Colour::Blue,
            Colour::Purple,
        ]
        .map(|colour| colour_of(colour).to_argb_u8())
        .into_iter()
        .map(|shown| (shown.red, shown.green, shown.blue, shown.alpha))
        .collect();

        assert_eq!(shown.len(), 5);
    }

    #[test]
    fn markers_and_clips_stand_at_their_times_on_the_strip() {
        let (window, _commands) = a_minute_long_window_with_two_clips_and_its_commands();

        let markers = all_called(&window, "marker-line");
        let clips = all_called(&window, "clip-block");

        assert_eq!(markers.len(), 2);
        assert_eq!(clips.len(), 2);
        assert_stands_at(middle(&markers[0]), place_of(&window, 15.0, 1.0), "marker");
        assert_stands_at(middle(&markers[1]), place_of(&window, 45.0, 1.0), "marker");
        assert_stands_at(
            left_edge(&clips[0]),
            place_of(&window, 10.0, 1.0),
            "clip start",
        );
        assert_stands_at(
            left_edge(&clips[0]) + clips[0].size().width,
            place_of(&window, 20.0, 1.0),
            "clip end",
        );
        assert_stands_at(
            left_edge(&clips[1]),
            place_of(&window, 40.0, 1.0),
            "clip start",
        );
        assert_stands_at(
            left_edge(&clips[1]) + clips[1].size().width,
            place_of(&window, 50.0, 1.0),
            "clip end",
        );
    }

    #[test]
    fn the_playhead_stands_at_the_position_on_the_strip() {
        let (window, _commands) = a_minute_long_window_with_two_clips_and_its_commands();

        window.set_position(15_000);
        assert_stands_at(
            middle(&the_one_called(&window, "playhead")),
            place_of(&window, 15.0, 1.0),
            "playhead",
        );

        window.set_position(48_000);
        assert_stands_at(
            middle(&the_one_called(&window, "playhead")),
            place_of(&window, 48.0, 1.0),
            "playhead",
        );
    }

    #[test]
    fn the_one_draggable_clip_end_is_a_slider_in_seconds_standing_at_that_end() {
        let (window, _commands) = a_minute_long_window_with_two_clips_and_its_commands();

        let handle = the_one_labelled(&window, "Clip end");

        assert_eq!(handle.accessible_role(), Some(AccessibleRole::Slider));
        assert_eq!(handle.accessible_value().as_deref(), Some("20"));
        assert_eq!(
            handle.accessible_value_minimum().map(f32::to_bits),
            Some(0.0_f32.to_bits())
        );
        assert_eq!(
            handle.accessible_value_maximum().map(f32::to_bits),
            Some(60.0_f32.to_bits())
        );
        assert_stands_at(middle(&handle), place_of(&window, 20.0, 1.0), "handle");
    }

    #[test]
    fn setting_the_clip_ends_value_asks_for_that_clips_end_at_that_many_seconds() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();

        the_one_labelled(&window, "Clip end").set_accessible_value("25.5");

        assert_eq!(
            clip_ends_asked_for(&commands),
            [(0, Duration::from_millis(25_500))]
        );
    }

    #[test]
    fn a_clip_end_value_that_is_no_number_asks_for_nothing() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();

        the_one_labelled(&window, "Clip end").set_accessible_value("later");

        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn dragging_the_handle_asks_for_the_time_under_the_pointer_and_seeks_nowhere() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();
        let handle = the_one_labelled(&window, "Clip end");
        let at_35_seconds = point_on_the_timeline(
            &window,
            place_of(&window, 35.0, 1.0) - place_of(&window, 0.0, 1.0),
        );

        handle.mock_drag(at_35_seconds, PointerEventButton::Left);

        let first = clip_ends_asked_for(&commands);
        assert!(
            matches!(first.as_slice(), [(0, to)] if *to > seconds(20) && *to < seconds(22)),
            "{first:?}"
        );
        the_coordinator_answers_with_the_first_clip_ending_at(&window, 21);
        let newest = clip_ends_asked_for(&commands);
        let a_pixel_and_a_half = time_of_a_pixel_and_a_half(&window, 1.0);
        assert!(
            matches!(newest.as_slice(), [(0, to)] if to.abs_diff(seconds(35)) < a_pixel_and_a_half),
            "{newest:?}"
        );
    }

    #[test]
    fn pressing_the_handle_without_moving_seeks_nowhere_and_leaves_the_end_where_it_is() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();

        the_one_labelled(&window, "Clip end").mock_single_click(PointerEventButton::Left);

        let asked = clip_ends_asked_for(&commands);
        let a_pixel_and_a_half = time_of_a_pixel_and_a_half(&window, 1.0);
        assert!(
            asked
                .iter()
                .all(|(clip, to)| *clip == 0 && to.abs_diff(seconds(20)) < a_pixel_and_a_half),
            "{asked:?}"
        );
    }

    #[test]
    fn pressing_on_a_clip_and_its_marker_seeks_to_the_time_under_the_pointer() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();
        let second_clip = all_called(&window, "clip-block").remove(1);

        second_clip.mock_single_click(PointerEventButton::Left);

        let sought = times_sought(&commands);
        let a_pixel_and_a_half = time_of_a_pixel_and_a_half(&window, 1.0);
        assert!(
            sought
                .first()
                .is_some_and(|to| to.abs_diff(seconds(45)) < a_pixel_and_a_half),
            "{sought:?}"
        );
    }

    #[test]
    fn while_a_drag_is_unanswered_later_ones_wait_and_only_the_newest_is_sent_on_the_answer() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();
        let handle = the_one_labelled(&window, "Clip end");

        handle.set_accessible_value("25");
        handle.set_accessible_value("30");
        handle.set_accessible_value("35");
        assert_eq!(clip_ends_asked_for(&commands), [(0, seconds(25))]);

        the_coordinator_answers_with_the_first_clip_ending_at(&window, 25);
        assert_eq!(clip_ends_asked_for(&commands), [(0, seconds(35))]);

        the_coordinator_answers_with_the_first_clip_ending_at(&window, 35);
        assert!(commands.try_recv().is_err());

        handle.set_accessible_value("40");
        assert_eq!(clip_ends_asked_for(&commands), [(0, seconds(40))]);
    }

    #[test]
    fn an_answer_without_a_clip_lets_the_next_drag_through_all_the_same() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();
        let handle = the_one_labelled(&window, "Clip end");
        handle.set_accessible_value("25");
        handle.set_accessible_value("30");
        assert_eq!(clip_ends_asked_for(&commands), [(0, seconds(25))]);

        put_the_dragged_clip_in(&window, 7, None);

        assert_eq!(clip_ends_asked_for(&commands), [(0, seconds(30))]);
        assert_eq!(handle.accessible_value().as_deref(), Some("20"));
    }

    #[test]
    fn a_drag_the_coordinator_has_no_room_for_is_sent_once_there_is_room() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();
        fill_the_command_queue_with_pauses(&window);

        the_one_labelled(&window, "Clip end").set_accessible_value("25");
        mock_elapsed_time(Duration::from_millis(100));
        let waiting: Vec<Command> = commands.try_iter().collect();
        assert_eq!(waiting, [Command::Pause; COMMANDS_WAITING_AT_MOST]);

        let sent_later: Vec<(usize, Duration)> = (0..10)
            .flat_map(|_| {
                mock_elapsed_time(Duration::from_millis(20));
                clip_ends_asked_for(&commands)
            })
            .collect();
        assert_eq!(sent_later, [(0, seconds(25))]);
    }

    #[test]
    fn a_dragged_clip_changes_its_own_row_and_moves_the_handle() {
        let (window, _commands) = a_minute_long_window_with_two_clips_and_its_commands();
        let second_clip_before = all_called(&window, "clip-block")[1].absolute_position();

        the_coordinator_answers_with_the_first_clip_ending_at(&window, 30);

        let rows: Vec<TimelineClip> = window.get_clips().iter().collect();
        assert_eq!(
            rows,
            [
                TimelineClip {
                    start: 10_000,
                    end: 30_000,
                    end_can_be_dragged: true,
                },
                TimelineClip {
                    start: 40_000,
                    end: 50_000,
                    end_can_be_dragged: false,
                },
            ]
        );
        let handle = the_one_labelled(&window, "Clip end");
        assert_eq!(handle.accessible_value().as_deref(), Some("30"));
        assert_stands_at(middle(&handle), place_of(&window, 30.0, 1.0), "handle");
        let clips = all_called(&window, "clip-block");
        assert_stands_at(
            left_edge(&clips[0]) + clips[0].size().width,
            place_of(&window, 30.0, 1.0),
            "clip end",
        );
        assert_eq!(clips[1].absolute_position(), second_clip_before);
    }

    #[test]
    fn zoomed_in_the_strip_is_20_times_as_wide_and_everything_stands_at_its_time() {
        let (window, _commands) = a_minute_long_window_with_two_clips_and_its_commands();
        window.set_position(1_500);
        let playhead = the_one_called(&window, "playhead");
        let handle = the_one_labelled(&window, "Clip end");
        let markers = all_called(&window, "marker-line");
        let clips = all_called(&window, "clip-block");

        zoom_in(&window);

        assert_stands_at(
            middle(&playhead),
            place_of(&window, 1.5, ZOOMED_IN),
            "playhead",
        );
        assert_stands_at(
            middle(&playhead),
            middle(&the_one_labelled(&window, "Timeline")),
            "playhead",
        );
        assert_stands_at(
            middle(&handle),
            place_of(&window, 20.0, ZOOMED_IN),
            "handle",
        );
        assert_stands_at(
            middle(&markers[1]),
            place_of(&window, 45.0, ZOOMED_IN),
            "marker",
        );
        assert_stands_at(
            left_edge(&clips[1]),
            place_of(&window, 40.0, ZOOMED_IN),
            "clip start",
        );
        assert_stands_at(
            left_edge(&clips[1]) + clips[1].size().width,
            place_of(&window, 50.0, ZOOMED_IN),
            "clip end",
        );
    }

    #[test]
    fn zoomed_in_a_press_seeks_to_the_time_under_the_pointer() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();
        zoom_in(&window);

        the_one_labelled(&window, "Timeline").mock_single_click(PointerEventButton::Left);

        let sought = times_sought(&commands);
        let a_pixel_and_a_half = time_of_a_pixel_and_a_half(&window, ZOOMED_IN);
        assert!(
            sought
                .first()
                .is_some_and(|to| to.abs_diff(Duration::from_millis(1_500)) < a_pixel_and_a_half),
            "{sought:?}"
        );
    }

    #[test]
    fn zoomed_in_and_scrolled_everything_still_stands_at_its_time() {
        let (window, _commands) = a_minute_long_window_with_two_clips_and_its_commands();
        let width = the_one_labelled(&window, "Timeline").size().width;
        let handle = the_one_labelled(&window, "Clip end");
        let markers = all_called(&window, "marker-line");
        let clips = all_called(&window, "clip-block");

        let scrolled = zoom_in_and_scroll(&window, width * 6.0);

        assert_stands_at(
            middle(&handle),
            place_of(&window, 20.0, ZOOMED_IN) - scrolled,
            "handle",
        );
        assert_stands_at(
            middle(&markers[0]),
            place_of(&window, 15.0, ZOOMED_IN) - scrolled,
            "marker",
        );
        assert_stands_at(
            left_edge(&clips[0]),
            place_of(&window, 10.0, ZOOMED_IN) - scrolled,
            "clip start",
        );
    }

    #[test]
    fn zoomed_in_and_scrolled_a_press_and_a_drag_seek_to_the_times_under_the_pointer() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();
        let timeline = the_one_labelled(&window, "Timeline");
        let width = timeline.size().width;
        let scrolled = zoom_in_and_scroll(&window, width * 3.0);
        let three_quarters_along = point_on_the_timeline(&window, width * 0.75);

        timeline.mock_drag(three_quarters_along, PointerEventButton::Left);

        let at_the_press = times_sought(&commands);
        the_coordinator_takes_the_seek(&window);
        let at_the_release = times_sought(&commands);
        let a_pixel_and_a_half = time_of_a_pixel_and_a_half(&window, ZOOMED_IN);
        let under_the_press = time_at(&window, scrolled + width * 0.5, ZOOMED_IN);
        let under_the_release = time_at(&window, scrolled + width * 0.75, ZOOMED_IN);
        assert!(
            matches!(at_the_press.as_slice(), [to] if to.abs_diff(under_the_press) < a_pixel_and_a_half),
            "{at_the_press:?} is not at {under_the_press:?}"
        );
        assert!(
            matches!(at_the_release.as_slice(), [to] if to.abs_diff(under_the_release) < a_pixel_and_a_half),
            "{at_the_release:?} is not at {under_the_release:?}"
        );
    }

    #[test]
    fn zoomed_in_and_scrolled_dragging_the_handle_asks_for_the_time_under_the_pointer() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();
        let width = the_one_labelled(&window, "Timeline").size().width;
        let scrolled = zoom_in_and_scroll(&window, width * 6.25);
        let nine_tenths_along = point_on_the_timeline(&window, width * 0.9);

        the_one_labelled(&window, "Clip end")
            .mock_drag(nine_tenths_along, PointerEventButton::Left);
        clip_ends_asked_for(&commands);
        the_coordinator_answers_with_the_first_clip_ending_at(&window, 21);

        let newest = clip_ends_asked_for(&commands);
        let a_pixel_and_a_half = time_of_a_pixel_and_a_half(&window, ZOOMED_IN);
        let under_the_release = time_at(&window, scrolled + width * 0.9, ZOOMED_IN);
        assert!(
            matches!(newest.as_slice(), [(0, to)] if to.abs_diff(under_the_release) < a_pixel_and_a_half),
            "{newest:?} is not at {under_the_release:?}"
        );
    }

    #[test]
    fn zooming_out_again_shows_the_whole_recording_from_its_beginning() {
        let (window, commands) = a_minute_long_window_with_two_clips_and_its_commands();
        let timeline = the_one_labelled(&window, "Timeline");
        let handle = the_one_labelled(&window, "Clip end");
        zoom_in_and_scroll(&window, timeline.size().width * 3.0);

        the_one_labelled(&window, "Zoom").invoke_accessible_default_action();
        timeline.mock_single_click(PointerEventButton::Left);

        assert_stands_at(middle(&handle), place_of(&window, 20.0, 1.0), "handle");
        let sought = times_sought(&commands);
        let a_pixel_and_a_half = time_of_a_pixel_and_a_half(&window, 1.0);
        assert!(
            sought
                .first()
                .is_some_and(|to| to.abs_diff(seconds(30)) < a_pixel_and_a_half),
            "{sought:?}"
        );
    }
}
