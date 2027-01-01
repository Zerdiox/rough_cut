use super::{
    CloseTimings, Coordinated, Error, Painting, Unshown, close_the_window, command_stream,
    first_failure, put_the_dragged_clip_in, put_the_marks_in, put_the_position_in,
    show_the_timeline, show_until_closed,
};
use crate::arguments::Arguments;
use crate::coordinator::{Command, Stopped};
use crate::picture::Picture;
use crate::playback::Source;
use crate::schedule::Summary;
use crate::ui::MainWindow;
use rc_player::clips::Marks;
use rc_player::coordinator::{self, ReadBack, ViewUpdate};
use rc_player::counted::Counted;
use rc_player::picture::{self, Drawn};
use rc_player::player::{Controls, Player};
use rc_player::{self as mpv, Library};
use slint::{BackendSelector, ComponentHandle, RenderingState, SetRenderingNotifierError};
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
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
    let player_told_to_quit_after_the_window_is_gone =
        Player::start(&Library::from_environment(), arguments.volume)?;
    let player = &player_told_to_quit_after_the_window_is_gone;
    BackendSelector::new()
        .require_opengl()
        .select()
        .map_err(Error::NoOpenGl)?;
    let window = MainWindow::new()?;
    window.set_rests_exactly_where_the_strip_is_let_go(true);
    let drawn = Rc::new(Drawn::default());
    let (picture, picture_can_be_drawn) =
        Picture::in_the_viewer_of(&window, player.renders_for_the_window(), Rc::clone(&drawn));
    watch_the_painting_and_draw_the_picture(&window, Arc::default(), picture)?;
    let commands = command_stream(&window);
    let presenter = window.as_weak();
    let controls = player.controls_for_the_coordinator();
    let coordinator = thread::Builder::new()
        .name("coordinator".into())
        .spawn(move || {
            let coordinated = coordinate(
                arguments,
                controls,
                &picture_can_be_drawn,
                &commands,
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
    drop(player_told_to_quit_after_the_window_is_gone);
    eprintln!("{}", coordinated.summary);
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

fn watch_the_painting_and_draw_the_picture(
    window: &MainWindow,
    painting: Arc<Painting>,
    mut picture: Picture,
) -> Result<(), SetRenderingNotifierError> {
    window
        .window()
        .set_rendering_notifier(move |state, graphics| {
            picture.rendering_reached(&state, graphics);
            if matches!(state, RenderingState::AfterRendering) {
                painting.the_window_was_painted();
            }
        })
}

fn coordinate(
    arguments: Arguments,
    controls: Controls,
    picture_can_be_drawn: &Receiver<Result<(), picture::Error>>,
    commands: &Receiver<Command>,
    presenter: &slint::Weak<MainWindow>,
) -> (Coordinated, ToldAtTheEnd) {
    let (coordinated, told_at_the_end) = play(
        arguments,
        controls,
        picture_can_be_drawn,
        commands,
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
    controls: Controls,
    picture_can_be_drawn: &Receiver<Result<(), picture::Error>>,
    commands: &Receiver<Command>,
    presenter: &slint::Weak<MainWindow>,
) -> (Coordinated, ToldAtTheEnd) {
    let source = match Source::open(arguments) {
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
    let ran = coordinator::run(
        &controls,
        source.recording(),
        source.timeline(),
        Marks::made_up_for(source.length()),
        picture_can_be_drawn,
        commands,
        |update| show(presenter, update),
    );
    let coordinated = Coordinated {
        summary: Summary::default(),
        played: ran.ended.map_err(Error::from),
        closing: Some(ran.closing),
        report: None,
    };
    let told_at_the_end = ToldAtTheEnd {
        read_back: ran.read_back,
        counted: ran.counted,
    };
    (coordinated, told_at_the_end)
}

impl From<Stopped<mpv::Error, Unshown>> for Error {
    fn from(stopped: Stopped<mpv::Error, Unshown>) -> Self {
        match stopped {
            Stopped::Playback(failure) => Self::Mpv(failure),
            Stopped::Window(Unshown::Window(failure)) => Self::WindowUnreachable(failure),
            Stopped::Window(Unshown::MeasurerBehind) => Self::MeasurerBehind,
        }
    }
}

fn show(window: &slint::Weak<MainWindow>, update: ViewUpdate) -> Result<(), Unshown> {
    let shown =
        match update {
            ViewUpdate::Transport { playing } => {
                window.upgrade_in_event_loop(move |window| window.set_playing(playing))
            }
            ViewUpdate::Position {
                time,
                a_newer_one_is_wanted,
            } => window.upgrade_in_event_loop(move |window| {
                put_the_position_in(&window, time, a_newer_one_is_wanted);
            }),
            ViewUpdate::SeekTaken => {
                window.upgrade_in_event_loop(|window| window.invoke_the_seek_was_answered())
            }
            ViewUpdate::Marks { markers, clips } => window
                .upgrade_in_event_loop(move |window| put_the_marks_in(&window, &markers, &clips)),
            ViewUpdate::ClipDragged { clip, now } => window
                .upgrade_in_event_loop(move |window| put_the_dragged_clip_in(&window, clip, now)),
        };
    shown.map_err(Unshown::Window)
}

#[cfg(test)]
mod tests {
    use super::{ToldAtTheEnd, summary_line};
    use crate::coordinator::Command;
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
