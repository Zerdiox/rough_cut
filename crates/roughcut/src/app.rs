mod ending;
mod watchdog;
mod with_libmpv;

use crate::arguments::Arguments;
use crate::ui::{MainWindow, TimelineClip, TimelineMarker};
use rc_player as mpv;
use rc_player::asked::{Command, Sought};
use rc_player::clips::{CLIP_WITH_THE_DRAGGABLE_END, Clip, Colour, Marker};
use rc_player::coordinator::{Arrived, ViewUpdate};
use rc_player::ended::Closing;
use rc_player::outbox::Update;
use rc_player::timing::timecode;
use rc_tools::probe;
use slint::{
    Color, ComponentHandle, Model, ModelRc, SetRenderingNotifierError, SharedString, VecModel,
};
use std::fmt;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{SyncSender, TrySendError};
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the window could not be shown: {0}")]
    Window(#[from] slint::PlatformError),
    #[error("the window cannot tell when it is drawn, which the picture needs: {0}")]
    PaintingUnseen(#[from] SetRenderingNotifierError),
    #[error("the coordinator thread could not be started: {0}")]
    CoordinatorNotStarted(#[from] io::Error),
    #[error(transparent)]
    Probe(#[from] probe::Error),
    #[error("the coordinator could not reach the window: {0}")]
    WindowUnreachable(#[from] slint::EventLoopError),
    #[error("the thread that listens to libmpv could not be started: {0}")]
    ListenerNotStarted(io::Error),
    #[error("the thread that ends RoughCut when it does not end in time could not be started: {0}")]
    WatchdogNotStarted(io::Error),
    #[error("{0}")]
    CouldNotGetReady(String),
    #[error("the coordinator thread panicked")]
    CoordinatorPanicked,
    #[error(
        "the player, or making its tools ready, did not end in time after the window closed, so \
         RoughCut ends without waiting any longer"
    )]
    PlayerDidNotEnd,
    #[error("the window could not be hidden: {0}")]
    WindowNotHidden(slint::PlatformError),
    #[error("the window cannot be made to draw with OpenGL, which libmpv needs: {0}")]
    NoOpenGl(slint::PlatformError),
    #[error(transparent)]
    Mpv(#[from] mpv::Error),
}

pub fn run(arguments: Arguments) -> Result<(), Error> {
    with_libmpv::run(arguments)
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

fn told_as_a_later_failure(later: &Error) -> String {
    format!("also failed: {later}")
}

fn every_failure(
    ran: Result<(), slint::PlatformError>,
    played: Result<(), Error>,
    hidden: Result<(), slint::PlatformError>,
) -> String {
    let mut told = Vec::new();
    let first = first_failure(ran, played, hidden, |later| {
        told.push(told_as_a_later_failure(&later));
    });
    told.extend(first.err().map(|first| first.to_string()));
    told.join("\n")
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
             coordinator_thread_finished_ms={} join_returned_ms={}",
            self.milliseconds_until(Some(self.window_hidden_and_dropped_at)),
            self.milliseconds_until(closing.map(|closing| closing.served_until)),
            self.milliseconds_until(Some(self.coordinator_finished_at)),
            self.milliseconds_until(Some(self.join_returned_at))
        )
    }
}

fn close_the_window() {
    if let Err(unclosed) = slint::quit_event_loop() {
        eprintln!("the window could not be closed: {unclosed}");
    }
}

fn milliseconds_of(time: Duration) -> i64 {
    i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
}

fn time_of(milliseconds: i64) -> Duration {
    Duration::from_millis(milliseconds.max(0).unsigned_abs())
}

struct AskedByTheWindow {
    queue: SyncSender<Arrived>,
    tell_that_the_window_closes: Box<dyn Fn()>,
}

impl Drop for AskedByTheWindow {
    fn drop(&mut self) {
        (self.tell_that_the_window_closes)();
    }
}

fn send_what_the_window_asks(
    window: &MainWindow,
    queue: SyncSender<Arrived>,
    tell_that_the_window_closes: impl Fn() + 'static,
) {
    let commands = Rc::new(AskedByTheWindow {
        queue,
        tell_that_the_window_closes: Box::new(tell_that_the_window_closes),
    });
    let sending = |command: Command| {
        let commands = Rc::clone(&commands);
        move || send_or_quit(&commands.queue, command)
    };
    window.on_play(sending(Command::Play));
    window.on_step_back(sending(Command::StepBack));
    window.on_step_forward(sending(Command::StepForward));
    window.on_pause(sending(Command::Pause));
    let drags = Rc::clone(&commands);
    window.on_drag_clip_end(move |clip, to| {
        let drag = Command::DragClipEnd {
            clip: usize::try_from(clip).unwrap_or(usize::MAX),
            to: time_of(to),
        };
        queued_or_quit(&drags.queue, drag).is_ok()
    });
    window.on_seek(move |to, while_dragging| {
        let seek = Command::Seek {
            to: time_of(to),
            sought: sought(while_dragging),
        };
        queued_or_quit(&commands.queue, seek).is_ok()
    });
}

fn sought(while_dragging: bool) -> Sought {
    if while_dragging {
        Sought::WhileDragging
    } else {
        Sought::ToRestThere
    }
}

fn send_or_quit(commands: &SyncSender<Arrived>, command: Command) {
    if let Err(NoRoom(unsent)) = queued_or_quit(commands, command) {
        eprintln!("the coordinator is too busy to take {unsent:?}");
    }
}

struct NoRoom(Command);

fn queued_or_quit(commands: &SyncSender<Arrived>, command: Command) -> Result<(), NoRoom> {
    match commands.try_send(Arrived::Asked(command)) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(_unsent)) => Err(NoRoom(command)),
        Err(TrySendError::Disconnected(_)) => {
            close_the_window();
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct LengthAndFrames {
    length: i64,
    seconds_between_frames: f32,
}

#[derive(Debug, Clone, PartialEq)]
enum ForTheWindow {
    Opens(LengthAndFrames),
    GoesBackTo(LengthAndFrames),
    CouldNotBeOpened(String),
    NothingIsOpen,
    Shown(ViewUpdate),
}

impl Update for ForTheWindow {
    fn takes_the_place_of(&self, waiting: &Self) -> bool {
        match (self, waiting) {
            (Self::Shown(update), Self::Shown(waiting)) => update.takes_the_place_of(waiting),
            _ => false,
        }
    }
}

fn put_in(window: &MainWindow, told: ForTheWindow) {
    match told {
        ForTheWindow::Opens(recording) => {
            window.set_what_could_not_be_opened(SharedString::default());
            put_the_recording_in(window, recording);
        }
        ForTheWindow::GoesBackTo(recording) => put_the_recording_in(window, recording),
        ForTheWindow::CouldNotBeOpened(said) => window.set_what_could_not_be_opened(said.into()),
        ForTheWindow::NothingIsOpen => window.set_a_recording_is_open(false),
        ForTheWindow::Shown(update) => put_the_update_in(window, update),
    }
}

fn put_the_recording_in(window: &MainWindow, recording: LengthAndFrames) {
    window.set_length(recording.length);
    window.set_seconds_between_frames(recording.seconds_between_frames);
    window.invoke_forget_what_was_sought();
    put_the_time_in(window, Duration::ZERO);
    window.set_the_first_frame_is_shown(false);
    window.set_a_recording_is_open(true);
}

fn put_the_update_in(window: &MainWindow, update: ViewUpdate) {
    match update {
        ViewUpdate::Transport { playing } => window.set_playing(playing),
        ViewUpdate::Position {
            time,
            a_newer_one_is_wanted,
        } => put_the_position_in(window, time, a_newer_one_is_wanted),
        ViewUpdate::SeekTaken => window.invoke_the_seek_was_answered(),
        ViewUpdate::Marks { markers, clips } => put_the_marks_in(window, &markers, &clips),
        ViewUpdate::ClipDragged { clip, now } => put_the_dragged_clip_in(window, clip, now),
    }
}

fn put_the_position_in(window: &MainWindow, time: Duration, a_newer_one_is_wanted: bool) {
    window.set_the_first_frame_is_shown(true);
    put_the_time_in(window, time);
    window.invoke_a_picture_arrived(a_newer_one_is_wanted);
}

fn put_the_time_in(window: &MainWindow, time: Duration) {
    window.set_time(timecode(time).into());
    window.set_position(milliseconds_of(time));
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
        CloseTimings, Error, ForTheWindow, LengthAndFrames, colour_of, every_failure,
        first_failure, put_in, put_the_dragged_clip_in, put_the_marks_in, put_the_position_in,
        send_what_the_window_asks, show_until_closed,
    };
    use crate::ui::{MainWindow, Palette, Stage, TimelineClip};
    use i_slint_backend_testing::{AccessibleRole, ElementHandle, mock_elapsed_time};
    use rc_player::arrivals::{self, Arrivals, WAITING_AT_MOST};
    use rc_player::asked::{Command, Sought};
    use rc_player::clips::{Clip, Colour, Marker};
    use rc_player::coordinator::{Arrived, ViewUpdate};
    use rc_player::ended::Closing;
    use rc_player::outbox::Outbox;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{ComponentHandle, Image, LogicalPosition, Model, PlatformError, SharedPixelBuffer};
    use std::cell::Cell;
    use std::collections::HashSet;
    use std::rc::Rc;
    use std::sync::mpsc::{self, TryRecvError};
    use std::thread;
    use std::time::{Duration, Instant};

    const LONGEST_WAIT_FOR_WHAT_SHOULD_NOT_WAIT: Duration = Duration::from_secs(5);
    const ZOOMED_IN: f32 = 20.0;
    const A_PIXEL_AND_A_HALF: f32 = 1.5;
    const SECONDS_IN_THE_WINDOW: f32 = 60.0;
    const NO_SEEKS: [Duration; 0] = [];
    const NO_FAILURES: [&str; 0] = [];

    thread_local! {
        static WINDOWS_WITHOUT_A_SCREEN: () = i_slint_backend_testing::init_no_event_loop();
    }

    struct Asked(Arrivals);

    impl Asked {
        fn try_iter(&self) -> impl Iterator<Item = Command> + '_ {
            self.0
                .queue_for_tests()
                .try_iter()
                .filter_map(|arrived| match arrived {
                    Arrived::Asked(command) => Some(command),
                    _ => None,
                })
        }

        fn try_recv(&self) -> Result<Command, TryRecvError> {
            loop {
                if let Arrived::Asked(command) = self.0.queue_for_tests().try_recv()? {
                    return Ok(command);
                }
            }
        }
    }

    fn command_stream(window: &MainWindow) -> Asked {
        let (queue, close, arrivals) = arrivals::queue();
        send_what_the_window_asks(window, queue, move || close.tell());
        Asked(arrivals)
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

    fn a_minute_long_window_and_its_commands() -> (MainWindow, Asked) {
        let window = window_without_a_screen();
        let commands = command_stream(&window);
        window.set_stage(Stage::Ready);
        window.set_a_recording_is_open(true);
        window.set_length(60_000);
        (window, commands)
    }

    fn a_minute_long_window_that_rests_exactly_and_its_commands() -> (MainWindow, Asked) {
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

    fn a_minute_long_window_with_two_clips_and_its_commands() -> (MainWindow, Asked) {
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

    fn clip_ends_asked_for(commands: &Asked) -> Vec<(usize, Duration)> {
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

    fn times_sought(commands: &Asked) -> Vec<Duration> {
        commands
            .try_iter()
            .map(|command| match command {
                Command::Seek { to, .. } => to,
                other => panic!("{other:?} is no seek"),
            })
            .collect()
    }

    fn seeks_sent(commands: &Asked) -> Vec<(Duration, Sought)> {
        commands
            .try_iter()
            .map(|command| match command {
                Command::Seek { to, sought } => (to, sought),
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
        libmpv_tells_its_position(&window, 15_000, false);
        press_the_strip_at_second(&window, 40.0);
        move_the_pointer_to_second(&window, 22.0);
        release_the_pointer_at_second(&window, 22.0);
        window
    }

    fn fill_the_command_queue_with_pauses(window: &MainWindow) {
        for _ in 0..WAITING_AT_MOST {
            window.invoke_pause();
        }
    }

    fn seeks_sent_within_200_milliseconds(commands: &Asked) -> Vec<Duration> {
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
    fn every_failure_is_told_on_a_line_of_its_own_and_the_first_one_last() {
        assert_eq!(
            every_failure(
                Err(could_not("run")),
                Err(Error::CoordinatorPanicked),
                Err(could_not("hide")),
            ),
            "also failed: the coordinator thread panicked\n\
             also failed: the window could not be hidden: hide\n\
             the window could not be shown: run"
        );
    }

    #[test]
    fn a_failure_that_stands_alone_is_told_as_the_only_line() {
        assert_eq!(
            every_failure(Ok(()), Err(Error::CoordinatorPanicked), Ok(())),
            "the coordinator thread panicked"
        );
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
            }),
            coordinator_finished_at: after(40_300),
            join_returned_at: after(4_041_000),
        };

        assert_eq!(
            timings.to_string(),
            "close timings: window_hidden_and_dropped_ms=1.500 coordinator_saw_the_close_ms=2.000 \
             coordinator_thread_finished_ms=40.300 \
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
            }),
            coordinator_finished_at: after(30_000),
            join_returned_at: after(31_250),
        };

        assert_eq!(
            timings.to_string(),
            "close timings: window_hidden_and_dropped_ms=1.000 coordinator_saw_the_close_ms=-30.000 \
             coordinator_thread_finished_ms=0.000 \
             join_returned_ms=1.250"
        );
    }

    #[test]
    fn a_coordinator_that_never_played_has_no_time_for_the_close() {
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
             coordinator_thread_finished_ms=0.000 join_returned_ms=0.000"
        );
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
        assert!(matches!(sent.as_slice(), [Command::Play]), "{sent:?}");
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
                [Command::StepForward, Command::StepBack]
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
                [Command::StepBack, Command::StepForward]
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
    fn a_seek_through_the_sliders_value_is_one_to_rest_there() {
        let (window, commands) = a_minute_long_window_and_its_commands();

        the_one_labelled(&window, "Timeline").set_accessible_value("12.5");

        assert_eq!(
            seeks_sent(&commands),
            [(Duration::from_millis(12_500), Sought::ToRestThere)]
        );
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

    const CONTROLS_OF_A_RECORDING: [&str; 3] = ["Play", "Step back", "Step forward"];

    fn a_window_at(stage: Stage) -> (MainWindow, Asked, Rc<Cell<u32>>) {
        let window = window_without_a_screen();
        let commands = command_stream(&window);
        let times_open_was_asked = Rc::new(Cell::new(0));
        let counted = Rc::clone(&times_open_was_asked);
        window.on_open(move || counted.set(counted.get() + 1));
        window.set_stage(stage);
        window.set_length(60_000);
        (window, commands, times_open_was_asked)
    }

    fn everything_of_a_recording_is_tried(window: &MainWindow) {
        for label in CONTROLS_OF_A_RECORDING {
            the_one_labelled(window, label).mock_single_click(PointerEventButton::Left);
        }
        the_one_labelled(window, "Timeline").set_accessible_value("12.5");
        the_one_labelled(window, "Timeline").mock_single_click(PointerEventButton::Left);
    }

    fn can_be_used(window: &MainWindow, label: &str) -> Option<bool> {
        the_one_labelled(window, label).accessible_enabled()
    }

    #[test]
    fn while_roughcut_gets_ready_the_window_says_so_and_no_control_can_be_used() {
        let (window, commands, times_open_was_asked) = a_window_at(Stage::GettingReady);
        window.set_share_that_is_ready(0.4);

        the_one_labelled(&window, "Getting ready");
        the_one_labelled(&window, "Progress of getting ready");
        the_one_labelled(&window, "Open").mock_single_click(PointerEventButton::Left);
        everything_of_a_recording_is_tried(&window);

        assert_eq!(can_be_used(&window, "Open"), Some(false));
        for label in CONTROLS_OF_A_RECORDING {
            assert_eq!(can_be_used(&window, label), Some(false), "{label}");
        }
        assert_eq!(times_open_was_asked.get(), 0);
        assert_eq!(commands.try_iter().collect::<Vec<_>>(), []);
    }

    #[test]
    fn a_window_that_could_not_get_ready_says_why_and_no_control_can_be_used() {
        let (window, commands, times_open_was_asked) = a_window_at(Stage::CouldNotGetReady);
        window.set_why_it_could_not_get_ready("RoughCut needs 399 MB of free disk space".into());

        the_one_labelled(&window, "RoughCut needs 399 MB of free disk space");
        the_one_labelled(&window, "Open").mock_single_click(PointerEventButton::Left);
        everything_of_a_recording_is_tried(&window);

        assert_eq!(
            ElementHandle::find_by_accessible_label(&window, "Getting ready").count(),
            0
        );
        assert_eq!(times_open_was_asked.get(), 0);
        assert_eq!(commands.try_iter().collect::<Vec<_>>(), []);
    }

    #[test]
    fn with_nothing_open_the_window_says_how_to_open_a_recording_and_only_open_can_be_used() {
        let (window, commands, times_open_was_asked) = a_window_at(Stage::Ready);

        the_one_labelled(&window, "How to open a recording");
        everything_of_a_recording_is_tried(&window);
        the_one_labelled(&window, "Open").mock_single_click(PointerEventButton::Left);

        assert_eq!(can_be_used(&window, "Open"), Some(true));
        for label in CONTROLS_OF_A_RECORDING {
            assert_eq!(can_be_used(&window, label), Some(false), "{label}");
        }
        assert_eq!(times_open_was_asked.get(), 1);
        assert_eq!(commands.try_iter().collect::<Vec<_>>(), []);
    }

    #[test]
    fn once_a_recording_is_open_its_controls_can_be_used_and_the_hint_is_gone() {
        let (window, commands, _times_open_was_asked) = a_window_at(Stage::Ready);
        window.set_a_recording_is_open(true);

        the_one_labelled(&window, "Play").mock_single_click(PointerEventButton::Left);

        for label in CONTROLS_OF_A_RECORDING {
            assert_eq!(can_be_used(&window, label), Some(true), "{label}");
        }
        assert_eq!(
            ElementHandle::find_by_accessible_label(&window, "How to open a recording").count(),
            0
        );
        assert!(matches!(
            commands.try_iter().collect::<Vec<_>>().as_slice(),
            [Command::Play]
        ));
    }

    #[test]
    fn a_recording_that_is_still_loading_cannot_be_used_until_its_first_frame_is_shown() {
        let (window, commands, _times_open_was_asked) = a_window_at(Stage::Ready);
        window.set_a_recording_is_open(true);
        window.set_the_first_frame_is_shown(false);

        everything_of_a_recording_is_tried(&window);

        for label in CONTROLS_OF_A_RECORDING {
            assert_eq!(can_be_used(&window, label), Some(false), "{label}");
        }
        assert_eq!(commands.try_iter().collect::<Vec<_>>(), []);
        assert_eq!(
            ElementHandle::find_by_accessible_label(&window, "How to open a recording").count(),
            0
        );

        put_the_position_in(&window, Duration::ZERO, false);

        for label in CONTROLS_OF_A_RECORDING {
            assert_eq!(can_be_used(&window, label), Some(true), "{label}");
        }
    }

    #[test]
    fn a_file_that_could_not_be_opened_is_told_in_the_window_and_what_was_open_stays_usable() {
        let (window, _commands, _times_open_was_asked) = a_window_at(Stage::Ready);
        window.set_a_recording_is_open(true);

        window.set_what_could_not_be_opened("notes.txt could not be opened.".into());

        the_one_labelled(&window, "notes.txt could not be opened.");
        assert_eq!(can_be_used(&window, "Play"), Some(true));
        assert_eq!(can_be_used(&window, "Open"), Some(true));
    }

    const TWO_MINUTES_AT_25_FRAMES: LengthAndFrames = LengthAndFrames {
        length: 120_000,
        seconds_between_frames: 0.04,
    };
    const A_FILE_COULD_NOT_BE_OPENED: &str = "notes.mp4 could not be opened.";

    fn hints_how_to_open_a_recording(window: &MainWindow) -> usize {
        ElementHandle::find_by_accessible_label(window, "How to open a recording").count()
    }

    #[test]
    fn going_back_to_a_recording_keeps_the_message_and_keeps_a_recording_open() {
        let (window, _commands, _times_open_was_asked) = a_window_at(Stage::Ready);

        put_in(
            &window,
            ForTheWindow::CouldNotBeOpened(A_FILE_COULD_NOT_BE_OPENED.to_owned()),
        );
        put_in(&window, ForTheWindow::GoesBackTo(TWO_MINUTES_AT_25_FRAMES));

        the_one_labelled(&window, A_FILE_COULD_NOT_BE_OPENED);
        assert_eq!(hints_how_to_open_a_recording(&window), 0);
        assert_eq!(window.get_length(), 120_000);
        assert_eq!(can_be_used(&window, "Play"), Some(false));
        libmpv_tells_its_position(&window, 48_000, false);
        assert_eq!(can_be_used(&window, "Play"), Some(true));
        assert_eq!(window.get_time(), "00:00:48.000");
        the_one_labelled(&window, A_FILE_COULD_NOT_BE_OPENED);
    }

    #[test]
    fn opening_a_recording_clears_the_message_that_another_could_not_be_opened() {
        let (window, _commands, _times_open_was_asked) = a_window_at(Stage::Ready);
        put_in(
            &window,
            ForTheWindow::CouldNotBeOpened(A_FILE_COULD_NOT_BE_OPENED.to_owned()),
        );

        put_in(&window, ForTheWindow::Opens(TWO_MINUTES_AT_25_FRAMES));

        assert_eq!(window.get_what_could_not_be_opened(), "");
        assert_eq!(hints_how_to_open_a_recording(&window), 0);
        assert_eq!(window.get_length(), 120_000);
    }

    #[test]
    fn with_nothing_left_open_the_message_stays_and_the_window_says_how_to_open_a_recording() {
        let (window, _commands, _times_open_was_asked) = a_window_at(Stage::Ready);
        put_in(&window, ForTheWindow::Opens(TWO_MINUTES_AT_25_FRAMES));

        put_in(
            &window,
            ForTheWindow::CouldNotBeOpened(A_FILE_COULD_NOT_BE_OPENED.to_owned()),
        );
        put_in(&window, ForTheWindow::NothingIsOpen);

        the_one_labelled(&window, A_FILE_COULD_NOT_BE_OPENED);
        assert_eq!(hints_how_to_open_a_recording(&window), 1);
    }

    #[test]
    fn what_waits_for_the_window_about_one_recording_stays_before_the_opening_of_the_next() {
        let waiting = Outbox::default();
        let position = |seconds| {
            ForTheWindow::Shown(ViewUpdate::Position {
                time: Duration::from_secs(seconds),
                a_newer_one_is_wanted: false,
            })
        };
        let opens = ForTheWindow::Opens(TWO_MINUTES_AT_25_FRAMES);

        for update in [position(47), position(48), opens.clone(), position(0)] {
            waiting.put(update, || Ok::<(), PlatformError>(())).unwrap();
        }

        assert_eq!(waiting.take_all(), [position(48), opens, position(0)]);
    }

    fn another_recording_is_opened_and_shows_its_first_frame(window: &MainWindow) {
        put_in(window, ForTheWindow::Opens(TWO_MINUTES_AT_25_FRAMES));
        libmpv_tells_its_position(window, 0, false);
    }

    fn the_first_position_arrives(window: &MainWindow) {
        put_in(
            window,
            ForTheWindow::Shown(ViewUpdate::Position {
                time: Duration::ZERO,
                a_newer_one_is_wanted: false,
            }),
        );
    }

    fn a_window_showing_the_picture_of_a_recording() -> MainWindow {
        let (window, _commands, _times_open_was_asked) = a_window_at(Stage::Ready);
        put_in(&window, ForTheWindow::Opens(TWO_MINUTES_AT_25_FRAMES));
        the_first_position_arrives(&window);
        assert_the_picture_is_shown(&window);
        window
    }

    #[track_caller]
    fn assert_the_picture_is_shown(window: &MainWindow) {
        assert!(window.get_the_picture_is_shown());
        assert_eq!(all_called(window, "picture").len(), 1, "pictures shown");
    }

    #[track_caller]
    fn assert_no_picture_is_shown(window: &MainWindow) {
        assert!(!window.get_the_picture_is_shown());
        assert_eq!(all_called(window, "picture").len(), 0, "pictures shown");
    }

    fn assert_no_picture_is_shown_until_the_first_position_arrives(told: ForTheWindow) {
        let window = a_window_showing_the_picture_of_a_recording();

        put_in(&window, told);
        put_in(
            &window,
            ForTheWindow::Shown(ViewUpdate::Transport { playing: false }),
        );

        assert_no_picture_is_shown(&window);
        the_first_position_arrives(&window);
        assert_the_picture_is_shown(&window);
    }

    #[test]
    fn when_another_recording_is_opened_no_picture_is_shown_until_its_first_position_arrives() {
        assert_no_picture_is_shown_until_the_first_position_arrives(ForTheWindow::Opens(
            TWO_MINUTES_AT_25_FRAMES,
        ));
    }

    #[test]
    fn when_a_recording_is_gone_back_to_no_picture_is_shown_until_its_first_position_arrives() {
        assert_no_picture_is_shown_until_the_first_position_arrives(ForTheWindow::GoesBackTo(
            TWO_MINUTES_AT_25_FRAMES,
        ));
    }

    #[test]
    fn with_no_recording_open_no_picture_is_shown() {
        let (never_opened, _commands, _times_open_was_asked) = a_window_at(Stage::Ready);
        assert_no_picture_is_shown(&never_opened);

        let window = a_window_showing_the_picture_of_a_recording();
        put_in(&window, ForTheWindow::NothingIsOpen);

        assert_no_picture_is_shown(&window);
    }

    #[test]
    fn while_about_is_shown_no_picture_is_shown() {
        let window = a_window_showing_the_picture_of_a_recording();

        the_one_labelled(&window, "About").mock_single_click(PointerEventButton::Left);
        assert_no_picture_is_shown(&window);

        the_one_labelled(&window, "Back").mock_single_click(PointerEventButton::Left);
        assert_the_picture_is_shown(&window);
    }

    #[test]
    fn a_seek_that_waits_when_another_recording_is_opened_never_reaches_that_one() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        let timeline = the_one_labelled(&window, "Timeline");
        timeline.set_accessible_value("10");
        timeline.set_accessible_value("20");
        assert_eq!(times_sought(&commands), [seconds(10)]);

        another_recording_is_opened_and_shows_its_first_frame(&window);
        the_coordinator_takes_the_seek(&window);

        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn a_seek_in_another_recording_does_not_wait_for_the_answer_to_one_in_the_recording_before() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        let timeline = the_one_labelled(&window, "Timeline");
        timeline.set_accessible_value("10");
        assert_eq!(times_sought(&commands), [seconds(10)]);

        another_recording_is_opened_and_shows_its_first_frame(&window);
        timeline.set_accessible_value("30");

        assert_eq!(times_sought(&commands), [seconds(30)]);
    }

    #[test]
    fn when_another_recording_is_opened_the_time_and_the_playhead_leave_the_recording_before() {
        let (window, _commands) = a_minute_long_window_and_its_commands();
        libmpv_tells_its_position(&window, 15_000, false);
        the_one_labelled(&window, "Timeline").set_accessible_value("48");
        assert_the_playhead_stands_at_second(&window, 48.0);

        put_in(&window, ForTheWindow::Opens(TWO_MINUTES_AT_25_FRAMES));

        assert_the_playhead_stands_at_second(&window, 0.0);
        assert_eq!(window.get_time(), "00:00:00.000");
        libmpv_tells_its_position(&window, 0, false);
        assert_the_playhead_stands_at_second(&window, 0.0);
    }

    #[test]
    fn a_drag_held_while_another_recording_is_opened_moves_nothing_in_that_one() {
        let (window, commands) = a_minute_long_window_that_rests_exactly_and_its_commands();
        press_the_strip_at_second(&window, 10.0);
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent(&commands).len(), 1);

        another_recording_is_opened_and_shows_its_first_frame(&window);
        assert_the_playhead_stands_at_second(&window, 0.0);
        move_the_pointer_to_second(&window, 30.0);
        release_the_pointer_at_second(&window, 30.0);

        assert_the_playhead_stands_at_second(&window, 0.0);
        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn a_drag_still_held_while_another_recording_loads_moves_nothing_in_that_one() {
        let (window, commands) = a_minute_long_window_that_rests_exactly_and_its_commands();
        press_the_strip_at_second(&window, 10.0);
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent(&commands).len(), 1);

        put_in(&window, ForTheWindow::Opens(TWO_MINUTES_AT_25_FRAMES));
        move_the_pointer_to_second(&window, 20.0);
        libmpv_tells_its_position(&window, 0, false);
        move_the_pointer_to_second(&window, 30.0);
        release_the_pointer_at_second(&window, 30.0);

        assert_the_playhead_stands_at_second(&window, 0.0);
        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);
    }

    #[test]
    fn an_answer_to_a_seek_sends_no_waiting_seek_until_the_recording_can_be_used_again() {
        let (window, commands) = a_minute_long_window_and_its_commands();
        let timeline = the_one_labelled(&window, "Timeline");
        timeline.set_accessible_value("10");
        timeline.set_accessible_value("20");
        assert_eq!(times_sought(&commands), [seconds(10)]);

        window.set_the_first_frame_is_shown(false);
        the_coordinator_takes_the_seek(&window);
        assert_eq!(seeks_sent_within_200_milliseconds(&commands), NO_SEEKS);

        window.set_the_first_frame_is_shown(true);
        assert_eq!(seeks_sent_within_200_milliseconds(&commands), [seconds(20)]);
    }

    #[test]
    fn about_shows_the_version_and_what_is_built_in_and_back_returns_to_the_recording() {
        let (window, commands, _times_open_was_asked) = a_window_at(Stage::Ready);
        window.set_a_recording_is_open(true);
        window.set_version("0.1.0".into());
        let lines: slint::VecModel<slint::SharedString> =
            ["FFmpeg 9.0.2", "  Licence: GPL-3.0-or-later"]
                .into_iter()
                .map(slint::SharedString::from)
                .collect();
        window.set_about_lines(slint::ModelRc::new(lines));

        the_one_labelled(&window, "About").mock_single_click(PointerEventButton::Left);

        the_one_labelled(&window, "RoughCut 0.1.0");
        the_one_labelled(&window, "Versions, licences and sources");
        assert_eq!(can_be_used(&window, "Play"), Some(false));
        everything_of_a_recording_is_tried(&window);
        assert_eq!(commands.try_iter().collect::<Vec<_>>(), []);

        the_one_labelled(&window, "Back").mock_single_click(PointerEventButton::Left);

        assert_eq!(can_be_used(&window, "Play"), Some(true));
        assert_eq!(
            ElementHandle::find_by_accessible_label(&window, "RoughCut 0.1.0").count(),
            0
        );
    }

    #[test]
    fn a_window_that_is_gone_tells_that_it_closes() {
        let window = window_without_a_screen();
        let (queue, close, arrivals) = arrivals::queue();
        let the_listener_still_has_the_queue = queue.clone();
        send_what_the_window_asks(&window, queue, move || close.tell());

        drop(window);

        let (tell, told) = mpsc::sync_channel(1);
        thread::spawn(move || tell.send(arrivals.wait_for_the_next()));
        assert_eq!(
            told.recv_timeout(LONGEST_WAIT_FOR_WHAT_SHOULD_NOT_WAIT),
            Ok(Arrived::TheWindowCloses)
        );
        drop(the_listener_still_has_the_queue);
    }

    #[test]
    fn a_window_that_goes_while_its_queue_is_full_waits_for_no_room_to_tell_that_it_closes() {
        let (tell, told) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let (window, Asked(arrivals)) = a_minute_long_window_and_its_commands();
            fill_the_command_queue_with_pauses(&window);

            drop(window);

            tell.send(arrivals.wait_for_the_next())
        });

        assert_eq!(
            told.recv_timeout(LONGEST_WAIT_FOR_WHAT_SHOULD_NOT_WAIT),
            Ok(Arrived::TheWindowCloses)
        );
    }

    #[test]
    fn a_press_elsewhere_in_the_window_let_go_over_the_strip_seeks_nowhere() {
        let (window, commands) = a_minute_long_window_that_rests_exactly_and_its_commands();
        let viewer = the_one_called(&window, "viewer");
        let on_the_viewer = LogicalPosition::new(
            viewer.absolute_position().x + viewer.size().width / 2.0,
            viewer.absolute_position().y + viewer.size().height / 2.0,
        );
        window.window().dispatch_event(WindowEvent::PointerMoved {
            position: on_the_viewer,
        });
        window.window().dispatch_event(WindowEvent::PointerPressed {
            position: on_the_viewer,
            button: PointerEventButton::Left,
        });

        move_the_pointer_to_second(&window, 30.0);
        release_the_pointer_at_second(&window, 30.0);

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
        assert_eq!(waiting, [Command::Pause; WAITING_AT_MOST]);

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
        assert_eq!(waiting, [Command::Pause; WAITING_AT_MOST]);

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
        libmpv_tells_its_position(&window, 15_000, false);

        press_the_strip_at_second(&window, 40.0);
        assert_the_playhead_stands_at_second(&window, 40.0);

        libmpv_tells_its_position(&window, 15_033, false);
        assert_the_playhead_stands_at_second(&window, 40.0);

        move_the_pointer_to_second(&window, 22.0);
        assert_the_playhead_stands_at_second(&window, 22.0);

        the_coordinator_takes_the_seek(&window);
        the_coordinator_takes_the_seek(&window);
        libmpv_tells_its_position(&window, 50_000, false);
        assert_the_playhead_stands_at_second(&window, 22.0);
    }

    #[test]
    fn after_the_release_the_playhead_stays_at_the_place_sought_while_a_seek_is_on_its_way() {
        let window = showing_second_15_then_dragged_from_second_40_to_22_and_released();
        assert_the_playhead_stands_at_second(&window, 22.0);

        libmpv_tells_its_position(&window, 15_033, false);
        assert_the_playhead_stands_at_second(&window, 22.0);

        the_coordinator_takes_the_seek(&window);
        libmpv_tells_its_position(&window, 15_066, false);
        assert_the_playhead_stands_at_second(&window, 22.0);
    }

    #[test]
    fn a_picture_fetched_for_an_older_place_does_not_take_the_playhead_back_there() {
        let window = showing_second_15_then_dragged_from_second_40_to_22_and_released();
        the_coordinator_takes_the_seek(&window);
        the_coordinator_takes_the_seek(&window);

        libmpv_tells_its_position(&window, 40_000, true);

        assert_the_playhead_stands_at_second(&window, 22.0);
    }

    #[test]
    fn once_the_picture_sought_arrives_the_playhead_follows_the_pictures_again() {
        let window = showing_second_15_then_dragged_from_second_40_to_22_and_released();
        the_coordinator_takes_the_seek(&window);
        the_coordinator_takes_the_seek(&window);

        libmpv_tells_its_position(&window, 22_500, false);
        assert_the_playhead_stands_at_second(&window, 22.5);

        libmpv_tells_its_position(&window, 31_000, false);
        assert_the_playhead_stands_at_second(&window, 31.0);
    }

    #[test]
    fn released_after_its_picture_arrived_the_playhead_stands_at_that_picture() {
        let (window, _commands) = a_minute_long_window_and_its_commands();
        libmpv_tells_its_position(&window, 15_000, false);
        press_the_strip_at_second(&window, 40.0);
        the_coordinator_takes_the_seek(&window);
        libmpv_tells_its_position(&window, 40_500, false);
        assert_the_playhead_stands_at_second(&window, 40.0);

        release_the_pointer_at_second(&window, 40.0);

        assert_the_playhead_stands_at_second(&window, 40.5);
    }

    #[test]
    fn a_seek_through_the_sliders_value_holds_the_playhead_there_until_its_picture_arrives() {
        let (window, _commands) = a_minute_long_window_and_its_commands();
        libmpv_tells_its_position(&window, 15_000, false);

        the_one_labelled(&window, "Timeline").set_accessible_value("48");
        libmpv_tells_its_position(&window, 15_033, false);
        assert_the_playhead_stands_at_second(&window, 48.0);

        the_coordinator_takes_the_seek(&window);
        libmpv_tells_its_position(&window, 48_500, false);
        assert_the_playhead_stands_at_second(&window, 48.5);
    }

    #[test]
    fn a_picture_that_arrives_while_a_seek_waits_for_room_does_not_move_the_playhead() {
        let (window, _commands) = a_minute_long_window_and_its_commands();
        libmpv_tells_its_position(&window, 15_000, false);
        fill_the_command_queue_with_pauses(&window);

        the_one_labelled(&window, "Timeline").set_accessible_value("48");
        libmpv_tells_its_position(&window, 15_033, false);

        assert_the_playhead_stands_at_second(&window, 48.0);
    }

    #[test]
    fn dragging_the_handle_leaves_the_playhead_at_the_picture() {
        let (window, _commands) = a_minute_long_window_with_two_clips_and_its_commands();
        libmpv_tells_its_position(&window, 5_000, false);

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
        assert_eq!(waiting, [Command::Pause; WAITING_AT_MOST]);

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
