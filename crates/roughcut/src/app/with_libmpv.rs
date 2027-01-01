use super::{
    COMMANDS_WAITING_AT_MOST, CloseTimings, Error, first_failure, milliseconds_of,
    put_the_dragged_clip_in, put_the_marks_in, put_the_position_in, send_what_the_window_asks,
    show_until_closed,
};
use crate::about;
use crate::arguments::Arguments;
use crate::embedded;
use crate::messages;
use crate::picture::Picture;
use crate::ready::{self, Unready};
use crate::source::Source;
use crate::ui::{MainWindow, Stage};
use rc_platform::opengl;
use rc_player::Library;
use rc_player::clips::Marks;
use rc_player::coordinator::{self, Arrived, Carried, ReadBack, Recording, Served, ViewUpdate};
use rc_player::counted::Counted;
use rc_player::ended::{Closing, Stopped};
use rc_player::listener::Listening;
use rc_player::outbox::Outbox;
use rc_player::picture::{self, Drawn};
use rc_player::player::{Controls, Player, Renders};
use rc_tools::bundle::Tool;
use rc_tools::ffmpeg::Tools;
use slint::{BackendSelector, ComponentHandle, ModelRc, SharedString, VecModel};
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Instant;

const SHARES_OF_GETTING_READY_TOLD: f32 = 100.0;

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
    BackendSelector::new()
        .require_opengl()
        .select()
        .map_err(Error::NoOpenGl)?;
    let window = MainWindow::new()?;
    window.set_rests_exactly_where_the_strip_is_let_go(true);
    window.set_version(env!("CARGO_PKG_VERSION").into());
    window.set_about_lines(about_lines());
    let drawn = Rc::new(Drawn::default());
    let (queue, arrivals) = mpsc::sync_channel(COMMANDS_WAITING_AT_MOST);
    let player_once_started = Arc::new(OnceLock::new());
    let told_before_the_picture_is_torn_down = queue.clone();
    let (picture, picture_can_be_drawn) = Picture::in_the_viewer_of(
        &window,
        Arc::clone(&player_once_started),
        Rc::clone(&drawn),
        move || drop(told_before_the_picture_is_torn_down.send(Arrived::TheWindowCloses)),
    );
    opengl::draw_with_the_window(window.window(), picture)?;
    send_what_the_window_asks(&window, queue.clone());
    let (probed, sources) = mpsc::channel();
    let opener = Opener {
        tools_once_ready: Arc::new(OnceLock::new()),
        probed,
        queue: queue.clone(),
        window: window.as_weak(),
    };
    let opens_what_was_chosen = opener.clone();
    window.on_open(move || {
        let chosen = rfd::FileDialog::new()
            .set_title("Open a recording")
            .pick_file();
        if let Some(chosen) = chosen {
            opens_what_was_chosen.open(chosen);
        }
    });
    let presenter = window.as_weak();
    let working = thread::Builder::new()
        .name("coordinator".into())
        .spawn(move || {
            let worked = work(&Work {
                arguments,
                arrivals,
                queue,
                sources,
                opener,
                presenter,
                player_once_started,
                picture_can_be_drawn,
            });
            (worked, Instant::now())
        })?;
    let shown = show_until_closed(window);
    let (worked, work_finished_at) = working.join().map_err(|_| Error::CoordinatorPanicked)?;
    let close_timings = CloseTimings {
        run_returned_at: shown.run_returned_at,
        window_hidden_and_dropped_at: shown.hidden_and_dropped_at,
        coordinator_closing: worked.closing,
        coordinator_finished_at: work_finished_at,
        join_returned_at: Instant::now(),
    };
    drop(worked.let_go_once_the_window_is_gone);
    eprintln!("{close_timings}");
    eprintln!("{}", summary_line(&drawn, worked.told_at_the_end));
    for trouble in drawn.troubles() {
        eprintln!("{trouble}");
    }
    eprintln!("{}", drawn.renders_without_a_pending_frame());
    first_failure(shown.ran, worked.ended, shown.hidden, |later| {
        eprintln!("also failed: {later}");
    })
}

fn about_lines() -> ModelRc<SharedString> {
    let tools: Vec<Tool> = serde_json::from_str(embedded::TOOLS).unwrap_or_else(|unreadable| {
        eprintln!("the list of built-in tools could not be read: {unreadable}");
        Vec::new()
    });
    let lines: VecModel<SharedString> = about::lines(&tools, embedded::NOTICES)
        .into_iter()
        .map(SharedString::from)
        .collect();
    ModelRc::new(lines)
}

#[derive(Clone)]
struct Opener {
    tools_once_ready: Arc<OnceLock<PathBuf>>,
    probed: Sender<Source>,
    queue: SyncSender<Arrived>,
    window: slint::Weak<MainWindow>,
}

impl Opener {
    fn open(&self, recording: PathBuf) {
        let opener = self.clone();
        let started = thread::Builder::new()
            .name("opener".into())
            .spawn(move || opener.probe_and_ask_for(recording));
        if let Err(unstarted) = started {
            eprintln!("the thread that opens a recording could not be started: {unstarted}");
        }
    }

    fn probe_and_ask_for(&self, recording: PathBuf) {
        let Some(tools) = self.tools_once_ready.get() else {
            eprintln!("a recording was asked for before the tools were ready");
            return;
        };
        match Source::open(&Tools::in_folder(tools), recording.clone()) {
            Ok(source) => {
                let asked = self.probed.send(source).is_ok()
                    && self.queue.send(Arrived::Open(recording)).is_ok();
                if !asked {
                    eprintln!("a recording was opened after RoughCut stopped playing");
                }
            }
            Err(unopened) => {
                eprintln!("{} could not be opened: {unopened}", recording.display());
                tell_that_it_could_not_be_opened(&self.window, &recording);
            }
        }
    }
}

fn tell_that_it_could_not_be_opened(window: &slint::Weak<MainWindow>, recording: &Path) {
    let said = messages::could_not_be_opened(recording);
    let told = window.upgrade_in_event_loop(move |window| {
        window.set_what_could_not_be_opened(said.into());
    });
    if let Err(unreachable) = told {
        eprintln!("the window could not be told that a file could not be opened: {unreachable}");
    }
}

struct Work {
    arguments: Arguments,
    arrivals: Receiver<Arrived>,
    queue: SyncSender<Arrived>,
    sources: Receiver<Source>,
    opener: Opener,
    presenter: slint::Weak<MainWindow>,
    player_once_started: Arc<OnceLock<Renders>>,
    picture_can_be_drawn: Receiver<Result<(), picture::Error>>,
}

struct Worked {
    ended: Result<(), Error>,
    closing: Option<Closing>,
    told_at_the_end: ToldAtTheEnd,
    let_go_once_the_window_is_gone: Option<PlayerAndItsListener>,
}

struct PlayerAndItsListener {
    _stopped_first: Listening,
    _told_to_quit_then: Player,
}

impl Worked {
    fn without_playing(ended: Result<(), Error>) -> Self {
        Self {
            ended,
            closing: None,
            told_at_the_end: ToldAtTheEnd::default(),
            let_go_once_the_window_is_gone: None,
        }
    }
}

fn work(work: &Work) -> Worked {
    let mut share_told = None;
    let got_ready = ready::tools(&mut |share| {
        let hundredths = (share * SHARES_OF_GETTING_READY_TOLD).floor();
        if share_told.replace(hundredths.to_bits()) != Some(hundredths.to_bits()) {
            tell_the_share_that_is_ready(
                &work.presenter,
                hundredths / SHARES_OF_GETTING_READY_TOLD,
            );
        }
    });
    let tools = match got_ready {
        Ok(tools) => tools,
        Err(unready) => return could_not_get_ready(work, &unready),
    };
    let started = Player::start(&Library::in_folder(&tools), work.arguments.volume);
    let (player_told_to_quit_when_the_work_is_done, controls, unheard) = match started {
        Ok(started) => started,
        Err(unstarted) => {
            return could_not_get_ready(work, &Unready::Other(unstarted.to_string()));
        }
    };
    let listening_until_the_work_is_done = match unheard.tell(work.queue.clone()) {
        Ok(listening) => listening,
        Err(unstarted) => {
            return could_not_get_ready(
                work,
                &Unready::Other(Error::ListenerNotStarted(unstarted).to_string()),
            );
        }
    };
    let renders = player_told_to_quit_when_the_work_is_done.renders_for_the_window();
    if work.player_once_started.set(renders).is_err()
        || work.opener.tools_once_ready.set(tools).is_err()
    {
        eprintln!("the player or the tools were made ready twice");
    }
    let ready = work.presenter.upgrade_in_event_loop(|window| {
        window.set_stage(Stage::Ready);
        window.window().request_redraw();
    });
    if let Err(unreachable) = ready {
        return Worked::without_playing(Err(unreachable.into()));
    }
    if let Some(recording) = work.arguments.recording.clone() {
        work.opener.open(recording);
    }
    let served = serve_one_recording_after_another(work, &controls);
    Worked {
        let_go_once_the_window_is_gone: Some(PlayerAndItsListener {
            _stopped_first: listening_until_the_work_is_done,
            _told_to_quit_then: player_told_to_quit_when_the_work_is_done,
        }),
        ..served
    }
}

fn tell_the_share_that_is_ready(window: &slint::Weak<MainWindow>, share: f32) {
    let told = window.upgrade_in_event_loop(move |window| window.set_share_that_is_ready(share));
    if let Err(unreachable) = told {
        eprintln!("the window could not be told how far RoughCut is: {unreachable}");
    }
}

fn could_not_get_ready(work: &Work, unready: &Unready) -> Worked {
    let said = messages::could_not_get_ready(unready);
    let shown = said.clone();
    let told = work.presenter.upgrade_in_event_loop(move |window| {
        window.set_why_it_could_not_get_ready(shown.into());
        window.set_stage(Stage::CouldNotGetReady);
    });
    if let Err(unreachable) = told {
        eprintln!("the window could not be told why RoughCut is not ready: {unreachable}");
    }
    wait_until_the_window_closes(&work.arrivals);
    Worked::without_playing(Err(Error::CouldNotGetReady(said)))
}

fn wait_until_the_window_closes(arrivals: &Receiver<Arrived>) {
    while let Ok(arrived) = arrivals.recv() {
        if arrived == Arrived::TheWindowCloses {
            return;
        }
    }
}

fn wait_for_a_recording(
    arrivals: &Receiver<Arrived>,
    sources: &Receiver<Source>,
) -> Option<Source> {
    loop {
        match arrivals.recv() {
            Ok(Arrived::Open(_probed_already)) => {
                if let Some(newest) = sources.try_iter().last() {
                    return Some(newest);
                }
            }
            Ok(Arrived::Asked(_) | Arrived::Heard(_) | Arrived::Troubled(_)) => {}
            Ok(Arrived::TheWindowCloses) | Err(_) => return None,
        }
    }
}

fn serve_one_recording_after_another(work: &Work, controls: &Controls) -> Worked {
    let waiting_for_the_window = Arc::new(Outbox::default());
    let mut the_first_waits_for_the_picture = Some(&work.picture_can_be_drawn);
    let drawn_since_the_first = a_picture_that_can_be_drawn();
    let mut next = None;
    let mut carried_from_one_recording_to_the_next = Carried::default();
    let mut closing = None;
    let mut told_at_the_end = ToldAtTheEnd::default();
    loop {
        let Some(source) = next
            .take()
            .or_else(|| wait_for_a_recording(&work.arrivals, &work.sources))
        else {
            return Worked {
                ended: Ok(()),
                closing,
                told_at_the_end,
                let_go_once_the_window_is_gone: None,
            };
        };
        if !source.frame_rate_is_constant() {
            eprintln!("the recording's frame rate is not constant, so frame times will be off");
        }
        if let Err(unreachable) = show_that_it_is_open(&work.presenter, &source) {
            return Worked {
                ended: Err(unreachable.into()),
                closing,
                told_at_the_end,
                let_go_once_the_window_is_gone: None,
            };
        }
        let ran = coordinator::run(
            controls,
            Recording {
                file: source.recording(),
                timeline: source.timeline(),
                marks: Marks::default(),
            },
            the_first_waits_for_the_picture
                .take()
                .unwrap_or(&drawn_since_the_first),
            &work.arrivals,
            &mut carried_from_one_recording_to_the_next,
            |update| show(&work.presenter, &waiting_for_the_window, update),
        );
        closing = Some(ran.closing);
        told_at_the_end = ToldAtTheEnd {
            read_back: ran.read_back,
            counted: ran.counted,
        };
        match ran.ended {
            Ok(Served::UntilTheWindowClosed) => {
                return Worked {
                    ended: Ok(()),
                    closing,
                    told_at_the_end,
                    let_go_once_the_window_is_gone: None,
                };
            }
            Ok(Served::UntilAnotherWasAskedFor(_probed_already)) => {
                next = work.sources.try_iter().last();
            }
            Err(Stopped::Window(unreachable)) => {
                return Worked {
                    ended: Err(unreachable.into()),
                    closing,
                    told_at_the_end,
                    let_go_once_the_window_is_gone: None,
                };
            }
            Err(Stopped::Playback(unplayed)) => {
                eprintln!("{unplayed}");
                show_that_nothing_is_open(&work.presenter, source.recording());
            }
        }
    }
}

fn a_picture_that_can_be_drawn() -> Receiver<Result<(), picture::Error>> {
    let (tell, told) = mpsc::sync_channel(1);
    if tell.send(Ok(())).is_err() {
        eprintln!("nobody waits to hear that the picture can be drawn");
    }
    told
}

fn show_that_it_is_open(
    window: &slint::Weak<MainWindow>,
    source: &Source,
) -> Result<(), slint::EventLoopError> {
    let length = milliseconds_of(source.length());
    let seconds_between_frames = source.time_between_frames().as_secs_f32();
    window.upgrade_in_event_loop(move |window| {
        window.set_length(length);
        window.set_seconds_between_frames(seconds_between_frames);
        window.set_what_could_not_be_opened(SharedString::default());
        window.set_the_first_frame_is_shown(false);
        window.set_a_recording_is_open(true);
    })
}

fn show_that_nothing_is_open(window: &slint::Weak<MainWindow>, unplayed: &Path) {
    let said = messages::could_not_be_opened(unplayed);
    let told = window.upgrade_in_event_loop(move |window| {
        window.set_a_recording_is_open(false);
        window.set_what_could_not_be_opened(said.into());
    });
    if let Err(unreachable) = told {
        eprintln!("the window could not be told that nothing is open: {unreachable}");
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
