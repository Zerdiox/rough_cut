use super::{
    COMMANDS_WAITING_AT_MOST, CloseTimings, Coordinated, Error, close_the_window, first_failure,
    put_the_dragged_clip_in, put_the_marks_in, put_the_position_in, send_what_the_window_asks,
    show_the_timeline, show_until_closed,
};
use crate::arguments::Arguments;
use crate::picture::Picture;
use crate::source::Source;
use crate::ui::MainWindow;
use rc_platform::opengl;
use rc_player::clips::Marks;
use rc_player::coordinator::{self, Arrived, ReadBack, ViewUpdate};
use rc_player::counted::Counted;
use rc_player::ended::Stopped;
use rc_player::outbox::Outbox;
use rc_player::picture::{self, Drawn};
use rc_player::player::{Controls, Player};
use rc_player::{self as mpv, Library};
use rc_tools::ffmpeg::Tools;
use rc_tools::folder;
use slint::{BackendSelector, ComponentHandle};
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Instant;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct ToldAtTheEnd {
    read_back: ReadBack,
    counted: Counted,
}

impl fmt::Display for ToldAtTheEnd {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(line, "{} {}", self.read_back, self.counted)
    }
}

fn summary_line(drawn: &Drawn, told_at_the_end: ToldAtTheEnd) -> String {
    format!("{drawn} {told_at_the_end}")
}

pub fn run(arguments: Arguments) -> Result<(), Error> {
    let tools = folder::in_development();
    let (player_told_to_quit_after_the_window_is_gone, controls, unheard) =
        Player::start(&Library::in_folder(&tools), arguments.volume)?;
    let player = &player_told_to_quit_after_the_window_is_gone;
    BackendSelector::new()
        .require_opengl()
        .select()
        .map_err(Error::NoOpenGl)?;
    let window = MainWindow::new()?;
    window.set_rests_exactly_where_the_strip_is_let_go(true);
    let drawn = Rc::new(Drawn::default());
    let (queue, arrivals) = mpsc::sync_channel(COMMANDS_WAITING_AT_MOST);
    let told_before_the_picture_is_torn_down = queue.clone();
    let (picture, picture_can_be_drawn) = Picture::in_the_viewer_of(
        &window,
        player.renders_for_the_window(),
        Rc::clone(&drawn),
        move || drop(told_before_the_picture_is_torn_down.send(Arrived::TheWindowCloses)),
    );
    opengl::draw_with_the_window(window.window(), picture)?;
    send_what_the_window_asks(&window, queue.clone());
    let listening_until_the_coordinator_has_ended =
        unheard.tell(queue).map_err(Error::ListenerNotStarted)?;
    let presenter = window.as_weak();
    let coordinator = thread::Builder::new()
        .name("coordinator".into())
        .spawn(move || {
            let coordinated = coordinate(
                arguments,
                &controls,
                &picture_can_be_drawn,
                &arrivals,
                &presenter,
            );
            (coordinated, Instant::now())
        })?;
    let shown = show_until_closed(window);
    let ((coordinated, told_at_the_end), coordinator_finished_at) =
        coordinator.join().map_err(|_| Error::CoordinatorPanicked)?;
    let close_timings = CloseTimings {
        run_returned_at: shown.run_returned_at,
        window_hidden_and_dropped_at: shown.hidden_and_dropped_at,
        coordinator_closing: coordinated.closing,
        coordinator_finished_at,
        join_returned_at: Instant::now(),
    };
    drop(listening_until_the_coordinator_has_ended);
    drop(player_told_to_quit_after_the_window_is_gone);
    eprintln!("{close_timings}");
    eprintln!("{}", summary_line(&drawn, told_at_the_end));
    for trouble in drawn.troubles() {
        eprintln!("{trouble}");
    }
    eprintln!("{}", drawn.renders_without_a_pending_frame());
    first_failure(shown.ran, coordinated.played, shown.hidden, |later| {
        eprintln!("also failed: {later}");
    })
}

fn coordinate(
    arguments: Arguments,
    controls: &Controls,
    picture_can_be_drawn: &Receiver<Result<(), picture::Error>>,
    arrivals: &Receiver<Arrived>,
    presenter: &slint::Weak<MainWindow>,
) -> (Coordinated, ToldAtTheEnd) {
    let (coordinated, told_at_the_end) = play(
        arguments,
        controls,
        picture_can_be_drawn,
        arrivals,
        presenter,
    );
    if coordinated.played.is_err()
        && let Err(unreachable) = slint::invoke_from_event_loop(close_the_window)
    {
        eprintln!(
            "the recording could not be shown and the window could not be told to close: \
             {unreachable}"
        );
    }
    (coordinated, told_at_the_end)
}

fn play(
    arguments: Arguments,
    controls: &Controls,
    picture_can_be_drawn: &Receiver<Result<(), picture::Error>>,
    arrivals: &Receiver<Arrived>,
    presenter: &slint::Weak<MainWindow>,
) -> (Coordinated, ToldAtTheEnd) {
    let source = match Source::open(
        &Tools::in_folder(&folder::in_development()),
        arguments.recording,
    ) {
        Ok(source) => source,
        Err(unopened) => {
            return (
                Coordinated::without_playing(unopened.into()),
                ToldAtTheEnd::default(),
            );
        }
    };
    if !source.frame_rate_is_constant() {
        eprintln!("the recording's frame rate is not constant, so frame times will be off");
    }
    if let Err(unreachable) = show_the_timeline(presenter, &source) {
        return (
            Coordinated::without_playing(unreachable.into()),
            ToldAtTheEnd::default(),
        );
    }
    let waiting_for_the_window = Arc::new(Outbox::default());
    let ran = coordinator::run(
        controls,
        source.recording(),
        source.timeline(),
        Marks::default(),
        picture_can_be_drawn,
        arrivals,
        |update| show(presenter, &waiting_for_the_window, update),
    );
    let coordinated = Coordinated {
        played: ran.ended.map_err(Error::from),
        closing: Some(ran.closing),
    };
    let told_at_the_end = ToldAtTheEnd {
        read_back: ran.read_back,
        counted: ran.counted,
    };
    (coordinated, told_at_the_end)
}

impl From<Stopped<mpv::Error, slint::EventLoopError>> for Error {
    fn from(stopped: Stopped<mpv::Error, slint::EventLoopError>) -> Self {
        match stopped {
            Stopped::Playback(failure) => Self::Mpv(failure),
            Stopped::Window(failure) => Self::WindowUnreachable(failure),
        }
    }
}

fn show(
    window: &slint::Weak<MainWindow>,
    waiting_for_the_window: &Arc<Outbox>,
    update: ViewUpdate,
) -> Result<(), slint::EventLoopError> {
    waiting_for_the_window.put(update, || {
        let waiting_for_the_window = Arc::clone(waiting_for_the_window);
        window.upgrade_in_event_loop(move |window| {
            for update in waiting_for_the_window.take_all() {
                put_in(&window, update);
            }
        })
    })
}

fn put_in(window: &MainWindow, update: ViewUpdate) {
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

#[cfg(test)]
mod tests {
    use super::{ToldAtTheEnd, summary_line};
    use rc_player::asked::Command;
    use rc_player::commands::transport::Transport;
    use rc_player::coordinator::ReadBack;
    use rc_player::counted::Counted;
    use rc_player::picture::Drawn;

    #[test]
    fn the_summary_line_keeps_its_fields_and_ends_with_what_was_received_and_what_was_sent() {
        let mut counted = Counted::default();
        counted.the_window_asked(Command::StepBack { viewer_width: 936 });
        counted.libmpv_took(Transport::Pause);
        counted.libmpv_took(Transport::StepBack);
        let told_at_the_end = ToldAtTheEnd {
            read_back: ReadBack {
                volume: Some(0.0),
                frames_dropped: Some(1),
            },
            counted,
        };

        assert_eq!(
            summary_line(&Drawn::default(), told_at_the_end),
            "mpv summary: frames_rendered=0 opengl_errors=0 volume=0 mpv_dropped=1 received: \
             play=0 pause=0 seek_resting=0 seek_dragging=0 step_forward=0 step_back=1 \
             drag_clip_end=0 sent: pause_yes=1 pause_no=0 seek_exact=0 seek_keyframes=0 \
             frame_step_forward=0 frame_step_back=1"
        );
    }

    #[test]
    fn a_run_that_never_played_tells_the_same_fields_with_nothing_known_and_nothing_counted() {
        assert_eq!(
            summary_line(&Drawn::default(), ToldAtTheEnd::default()),
            "mpv summary: frames_rendered=0 opengl_errors=0 volume=unknown mpv_dropped=unknown \
             received: play=0 pause=0 seek_resting=0 seek_dragging=0 step_forward=0 step_back=0 \
             drag_clip_end=0 sent: pause_yes=0 pause_no=0 seek_exact=0 seek_keyframes=0 \
             frame_step_forward=0 frame_step_back=0"
        );
    }
}
