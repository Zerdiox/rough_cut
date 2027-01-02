use super::ending::tell_and_end_roughcut_at_once;
use super::watchdog::{
    end_when_still_running_after_the_close, tells_the_watchdog_and_the_coordinator,
};
use super::{
    CloseTimings, Error, ForTheWindow, LengthAndFrames, every_failure, first_failure,
    milliseconds_of, put_in, send_what_the_window_asks, show_until_closed, told_as_a_later_failure,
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
use rc_player::arrivals::{self, Arrivals};
use rc_player::coordinator::{Arrived, FramesDropped};
use rc_player::counted::Counted;
use rc_player::ended::Closing;
use rc_player::listener::Listening;
use rc_player::outbox::Outbox;
use rc_player::picture::{self, Drawn};
use rc_player::player::{Controls, Player, Renders};
use rc_player::recordings::{self, Playable, Told};
use rc_tools::bundle::Tool;
use rc_tools::ffmpeg::Tools;
use slint::{BackendSelector, ComponentHandle, ModelRc, SharedString, VecModel};
use std::convert::Infallible;
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const LONGEST_WAIT_FOR_THE_PLAYER: Duration = Duration::from_secs(4);
const LONGEST_RUN_AFTER_THE_CLOSE: Duration = Duration::from_millis(4500);
const SHARES_OF_GETTING_READY_TOLD: f32 = 100.0;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct ToldAtTheEnd {
    frames_dropped: FramesDropped,
    counted: Counted,
}

impl fmt::Display for ToldAtTheEnd {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(line, "{} {}", self.frames_dropped, self.counted)
    }
}

fn summary_line(drawn: &Drawn, told_at_the_end: ToldAtTheEnd) -> String {
    format!("{drawn} {told_at_the_end}")
}

pub fn run(arguments: Arguments) -> Result<(), Error> {
    let (_watched_until_run_returns, tells_the_watchdog) =
        end_when_still_running_after_the_close(LONGEST_RUN_AFTER_THE_CLOSE, end_what_still_runs)
            .map_err(Error::WatchdogNotStarted)?;
    BackendSelector::new()
        .require_opengl()
        .select()
        .map_err(Error::NoOpenGl)?;
    let window = MainWindow::new()?;
    window.set_rests_exactly_where_the_strip_is_let_go(true);
    window.set_version(env!("CARGO_PKG_VERSION").into());
    window.set_about_lines(about_lines());
    let drawn = Rc::new(Drawn::default());
    let (queue, close, arrivals) = arrivals::queue();
    let player_once_started = Arc::new(OnceLock::new());
    let tell_that_the_window_closes =
        tells_the_watchdog_and_the_coordinator(tells_the_watchdog, close);
    let (picture, picture_can_be_drawn) = Picture::in_the_viewer_of(
        &window,
        Arc::clone(&player_once_started),
        Rc::clone(&drawn),
        tell_that_the_window_closes.clone(),
    );
    opengl::draw_with_the_window(window.window(), picture)?;
    send_what_the_window_asks(&window, queue.clone(), tell_that_the_window_closes);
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
    let (window_is_open, until_the_window_is_gone) = mpsc::channel::<Infallible>();
    let (hand_over, handed_over) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("coordinator".into())
        .spawn(move || {
            let mut worked = work(&Work {
                arguments,
                arrivals,
                queue,
                sources,
                opener,
                presenter,
                player_once_started,
                picture_can_be_drawn,
            });
            let finished_at = Instant::now();
            let Err(_the_window_is_gone) = until_the_window_is_gone.recv();
            drop(worked.let_go_once_the_window_is_gone.take());
            if hand_over.send((worked, finished_at)).is_err() {
                eprintln!("nobody waited any longer for how the coordinator ended");
            }
        })?;
    let shown = show_until_closed(window);
    drop(window_is_open);
    let tell_of_a_later_failure = |later: Error| eprintln!("{}", told_as_a_later_failure(&later));
    let waited_until = shown.run_returned_at + LONGEST_WAIT_FOR_THE_PLAYER;
    let (worked, work_finished_at) = match handed_over_before(waited_until, &handed_over) {
        Ok(handed_over) => handed_over,
        Err(unended @ Error::PlayerDidNotEnd) => {
            tell_and_end_roughcut_at_once(every_failure(shown.ran, Err(unended), shown.hidden))
        }
        Err(unended) => {
            return first_failure(
                shown.ran,
                Err(unended),
                shown.hidden,
                tell_of_a_later_failure,
            );
        }
    };
    let close_timings = CloseTimings {
        run_returned_at: shown.run_returned_at,
        window_hidden_and_dropped_at: shown.hidden_and_dropped_at,
        coordinator_closing: worked.closing,
        coordinator_finished_at: work_finished_at,
        join_returned_at: Instant::now(),
    };
    eprintln!("{close_timings}");
    eprintln!("{}", summary_line(&drawn, worked.told_at_the_end));
    for trouble in drawn.troubles() {
        eprintln!("{trouble}");
    }
    eprintln!("{}", drawn.renders_without_a_pending_frame());
    first_failure(
        shown.ran,
        worked.ended,
        shown.hidden,
        tell_of_a_later_failure,
    )
}

fn end_what_still_runs() {
    tell_and_end_roughcut_at_once(
        "RoughCut did not end in time after the window closed, so it is ended now".to_owned(),
    )
}

fn handed_over_before<T>(waited_until: Instant, handed_over: &Receiver<T>) -> Result<T, Error> {
    let left = waited_until.saturating_duration_since(Instant::now());
    handed_over.recv_timeout(left).map_err(|none| match none {
        RecvTimeoutError::Timeout => Error::PlayerDidNotEnd,
        RecvTimeoutError::Disconnected => Error::CoordinatorPanicked,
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
            .spawn(move || opener.probe_and_ask_for(&recording));
        if let Err(unstarted) = started {
            eprintln!("the thread that opens a recording could not be started: {unstarted}");
        }
    }

    fn probe_and_ask_for(&self, recording: &Path) {
        let Some(tools) = self.tools_once_ready.get() else {
            eprintln!("a recording was asked for before the tools were ready");
            return;
        };
        match Source::open(&Tools::in_folder(tools), recording.to_path_buf()) {
            Ok(source) => {
                let asked =
                    self.probed.send(source).is_ok() && self.queue.send(Arrived::Open).is_ok();
                if !asked {
                    eprintln!("a recording was opened after RoughCut stopped playing");
                }
            }
            Err(unopened) => {
                eprintln!("{} could not be opened: {unopened}", recording.display());
                tell_that_it_could_not_be_opened(&self.window, recording);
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
    arrivals: Arrivals,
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

fn wait_until_the_window_closes(arrivals: &Arrivals) {
    while arrivals.wait_for_the_next() != Arrived::TheWindowCloses {}
}

fn serve_one_recording_after_another(work: &Work, controls: &Controls) -> Worked {
    let waiting_for_the_window = Arc::new(Outbox::default());
    let finished = recordings::serve_one_after_another(
        controls,
        &work.picture_can_be_drawn,
        &work.arrivals,
        || work.sources.try_iter().last(),
        |told| {
            if let Told::Opens(source) = told
                && !source.frame_rate_is_constant()
            {
                eprintln!("the recording's frame rate is not constant, so frame times will be off");
            }
            show(
                &work.presenter,
                &waiting_for_the_window,
                for_the_window(told),
            )
        },
    );
    Worked {
        ended: finished.ended.map_err(Error::from),
        closing: finished.last_served.map(|last| last.closing),
        told_at_the_end: finished
            .last_served
            .map_or_else(ToldAtTheEnd::default, |last| ToldAtTheEnd {
                frames_dropped: last.frames_dropped,
                counted: last.counted,
            }),
        let_go_once_the_window_is_gone: None,
    }
}

fn for_the_window(told: Told<'_, Source>) -> ForTheWindow {
    match told {
        Told::Opens(source) => ForTheWindow::Opens(length_and_frames_of(source)),
        Told::GoesBackTo(source) => ForTheWindow::GoesBackTo(length_and_frames_of(source)),
        Told::CouldNotBeOpened(source) => {
            ForTheWindow::CouldNotBeOpened(messages::could_not_be_opened(source.file()))
        }
        Told::NothingIsOpen => ForTheWindow::NothingIsOpen,
        Told::Shown(update) => ForTheWindow::Shown(update),
    }
}

fn length_and_frames_of(source: &Source) -> LengthAndFrames {
    LengthAndFrames {
        length: milliseconds_of(source.length()),
        seconds_between_frames: source.time_between_frames().as_secs_f32(),
    }
}

fn show(
    window: &slint::Weak<MainWindow>,
    waiting_for_the_window: &Arc<Outbox<ForTheWindow>>,
    update: ForTheWindow,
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

#[cfg(test)]
mod tests {
    use super::{Error, ToldAtTheEnd, handed_over_before, summary_line};
    use rc_player::asked::Command;
    use rc_player::commands::transport::Transport;
    use rc_player::coordinator::FramesDropped;
    use rc_player::counted::Counted;
    use rc_player::picture::Drawn;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    const A_SHORT_WAIT: Duration = Duration::from_millis(20);
    const LONGER_THAN_ANY_TEST_WAITS: Duration = Duration::from_secs(5);

    #[test]
    fn what_is_handed_over_in_time_is_returned() {
        let (hand_over, handed_over) = mpsc::sync_channel(1);
        let working = thread::spawn(move || hand_over.send("how it ended"));

        let returned =
            handed_over_before(Instant::now() + LONGER_THAN_ANY_TEST_WAITS, &handed_over);

        assert!(matches!(returned, Ok("how it ended")), "{returned:?}");
        working.join().unwrap().unwrap();
    }

    #[test]
    fn what_was_handed_over_already_is_returned_though_no_time_is_left() {
        let (hand_over, handed_over) = mpsc::sync_channel(1);
        hand_over.send("how it ended").unwrap();

        let returned = handed_over_before(Instant::now(), &handed_over);

        assert!(matches!(returned, Ok("how it ended")), "{returned:?}");
    }

    #[test]
    fn a_player_that_hands_nothing_over_in_time_did_not_end_and_is_not_waited_for_any_longer() {
        let (never_handed_over, handed_over) = mpsc::sync_channel::<()>(1);
        let (tell, told) = mpsc::sync_channel(1);
        let waited_until = Instant::now() + A_SHORT_WAIT;

        thread::spawn(move || {
            tell.send(handed_over_before(waited_until, &handed_over))
                .unwrap();
        });

        let returned = told.recv_timeout(LONGER_THAN_ANY_TEST_WAITS);
        assert!(
            matches!(returned, Ok(Err(Error::PlayerDidNotEnd))),
            "{returned:?}"
        );
        assert!(Instant::now() >= waited_until);
        drop(never_handed_over);
    }

    #[test]
    fn a_coordinator_that_is_gone_without_handing_anything_over_panicked() {
        let (hand_over, handed_over) = mpsc::sync_channel::<()>(1);
        drop(hand_over);

        let returned =
            handed_over_before(Instant::now() + LONGER_THAN_ANY_TEST_WAITS, &handed_over);

        assert!(
            matches!(returned, Err(Error::CoordinatorPanicked)),
            "{returned:?}"
        );
    }

    #[test]
    fn the_summary_line_keeps_its_fields_and_ends_with_what_was_received_and_what_was_sent() {
        let mut counted = Counted::default();
        counted.the_window_asked(Command::StepBack);
        counted.libmpv_took(Transport::Pause);
        counted.libmpv_took(Transport::StepBack);
        let told_at_the_end = ToldAtTheEnd {
            frames_dropped: FramesDropped(Some(1)),
            counted,
        };

        assert_eq!(
            summary_line(&Drawn::default(), told_at_the_end),
            "mpv summary: frames_rendered=0 opengl_errors=0 mpv_dropped=1 received: \
             play=0 pause=0 seek_resting=0 seek_dragging=0 step_forward=0 step_back=1 \
             drag_clip_end=0 sent: pause_yes=1 pause_no=0 seek_exact=0 seek_keyframes=0 \
             frame_step_forward=0 frame_step_back=1"
        );
    }

    #[test]
    fn a_run_that_never_played_tells_the_same_fields_with_nothing_known_and_nothing_counted() {
        assert_eq!(
            summary_line(&Drawn::default(), ToldAtTheEnd::default()),
            "mpv summary: frames_rendered=0 opengl_errors=0 mpv_dropped=unknown \
             received: play=0 pause=0 seek_resting=0 seek_dragging=0 step_forward=0 step_back=0 \
             drag_clip_end=0 sent: pause_yes=0 pause_no=0 seek_exact=0 seek_keyframes=0 \
             frame_step_forward=0 frame_step_back=0"
        );
    }
}
