use crate::source::Source;
use rc_platform::mpv::{self, Commands, Event, Events, Format, PropertyData};
use rc_player::Library;
use rc_player::arrivals::{self, Close};
use rc_player::asked::{Command, Sought};
use rc_player::clips::{CLIP_WITH_THE_DRAGGABLE_END, Marks};
use rc_player::coordinator::{Arrived, ViewUpdate};
use rc_player::counted::Counted;
use rc_player::listener::Listening;
use rc_player::player::{Looks, Player};
use rc_player::recordings::{self, Playable, Told};
use rc_player::timing::Timeline;
use rc_player::volume::Volume;
use rc_tools::ffmpeg::PictureSize;
use rc_tools::folder;
use rc_tools::sample::{self, Asked};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const LONGEST_WAIT_FOR_LIBMPV: Duration = Duration::from_secs(20);
const TIME_BETWEEN_LOOKS_AT_A_SEEK_ON_ITS_WAY: Duration = Duration::from_millis(1);
const NOTHING_IS_LOADED: &str = "idle-active";
const TURNS_ASKED_OF_THE_PLAYLOOP: &str = "user-data/roughcut-turns-asked-of-the-playloop";

#[derive(Debug, PartialEq, Eq)]
pub struct Shown {
    pub frame_of_the_label: Option<u64>,
    pub number_in_the_picture: Option<u64>,
}

impl Shown {
    pub fn is_frame(&self, expected: u64) -> bool {
        self.frame_of_the_label == Some(expected) && self.number_in_the_picture == Some(expected)
    }
}

struct PlayloopOfLibmpv {
    asked_through: Commands,
    told_through: Events,
    turns_asked: i64,
}

impl PlayloopOfLibmpv {
    fn of(looks: Looks) -> Self {
        let (asked_through, told_through) = within("giving another listener", move || {
            let (asked_through, told_through) = looks.another_listener()?;
            asked_through.set_whole_number(TURNS_ASKED_OF_THE_PLAYLOOP, 0)?;
            asked_through.observe(TURNS_ASKED_OF_THE_PLAYLOOP, Format::Int64)?;
            Ok::<_, mpv::Error>((asked_through, told_through))
        })
        .unwrap_or_else(|refused| panic!("libmpv gave no other listener: {refused}"));
        Self {
            asked_through,
            told_through,
            turns_asked: 0,
        }
    }

    fn wait_until_what_was_queued_before_now_has_begun(&mut self, waited_until: Instant) {
        self.turns_asked += 1;
        let asked = self.turns_asked;
        let asked_through = self.asked_through.clone();
        within("counting a turn of its playloop", move || {
            asked_through.set_whole_number(TURNS_ASKED_OF_THE_PLAYLOOP, asked)
        })
        .unwrap_or_else(|refused| panic!("libmpv did not count a turn: {refused}"));
        loop {
            let left = waited_until.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "libmpv did not tell within 20 s that its playloop took turn {asked}"
            );
            match self.told_through.wait(left) {
                Some(Ok(Event::PropertyChange {
                    name,
                    change: PropertyData::Int64(told),
                })) if name == TURNS_ASKED_OF_THE_PLAYLOOP && told == asked => return,
                Some(Err(reported)) => panic!("libmpv reported to the other listener: {reported}"),
                Some(Ok(_)) | None => {}
            }
        }
    }
}

struct Ended {
    well: Result<(), String>,
    counted: Counted,
}

#[derive(Debug, Clone)]
struct FileWithMarks {
    file: PathBuf,
    timeline: Timeline,
    marks: Marks,
}

impl Playable for FileWithMarks {
    fn file(&self) -> &Path {
        &self.file
    }

    fn timeline(&self) -> Timeline {
        self.timeline
    }

    fn marks_when_opened(&self) -> Marks {
        self.marks.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ToldToTheWindow {
    Opens(PathBuf),
    GoesBackTo(PathBuf),
    CouldNotBeOpened(PathBuf),
    NothingIsOpen,
    Shown(ViewUpdate),
}

impl From<Told<'_, FileWithMarks>> for ToldToTheWindow {
    fn from(told: Told<'_, FileWithMarks>) -> Self {
        match told {
            Told::Opens(recording) => Self::Opens(recording.file.clone()),
            Told::GoesBackTo(recording) => Self::GoesBackTo(recording.file.clone()),
            Told::CouldNotBeOpened(recording) => Self::CouldNotBeOpened(recording.file.clone()),
            Told::NothingIsOpen => Self::NothingIsOpen,
            Told::Shown(update) => Self::Shown(update),
        }
    }
}

pub struct Windowless {
    ask: Option<SyncSender<Arrived>>,
    close: Close,
    listening_until_the_coordinator_has_ended: Option<Listening>,
    asked_for: Sender<FileWithMarks>,
    shown: Receiver<ToldToTheWindow>,
    ended: Option<Receiver<Ended>>,
    playloop: Option<PlayloopOfLibmpv>,
    numbered_clip: FileWithMarks,
    end_of_the_draggable_clip: Duration,
    label: Option<Duration>,
    times_told_since_it_was_opened: Vec<Duration>,
    playing: Option<bool>,
    times_the_coordinator_was_asked_whether_it_keeps_up: u64,
    player_told_to_quit_once_its_coordinator_ended: Option<Player>,
}

fn within<T: Send + 'static>(what: &'static str, ask: impl FnOnce() -> T + Send + 'static) -> T {
    answered_within(LONGEST_WAIT_FOR_LIBMPV, what, ask)
        .unwrap_or_else(|unanswered| panic!("{unanswered}"))
}

fn answered_within<T: Send + 'static>(
    longest_wait: Duration,
    what: &'static str,
    ask: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (tell, told) = mpsc::sync_channel(1);
    thread::spawn(move || {
        if tell.send(ask()).is_err() {
            eprintln!("nobody waited any longer for {what}");
        }
    });
    told.recv_timeout(longest_wait).map_err(|none| match none {
        RecvTimeoutError::Timeout => {
            format!("libmpv took longer than {longest_wait:?} over {what}")
        }
        RecvTimeoutError::Disconnected => format!("asking libmpv panicked over {what}"),
    })
}

impl Windowless {
    pub fn on_the_numbered_clip() -> Self {
        let mut windowless = Self::with_nothing_open();
        windowless.open_the_numbered_clip();
        windowless
    }

    pub fn with_nothing_open() -> Self {
        let source = Source::open(&sample::tools(), sample::numbered_frames_clip())
            .expect("the numbered clip could not be probed, which needs FFmpeg");
        let (player, controls, unheard) = within("starting", || {
            Player::start_without_a_window(
                &Library::in_folder(&folder::in_development()),
                Volume::SILENT,
            )
        })
        .unwrap_or_else(|unstarted| panic!("this test needs libmpv: {unstarted}"));
        let looks = player.looks_for_tests();
        let numbered_clip = FileWithMarks {
            file: source.file().to_path_buf(),
            timeline: source.timeline(),
            marks: Marks::made_up_for(source.length()),
        };
        let end_of_the_draggable_clip =
            numbered_clip.marks.clips()[CLIP_WITH_THE_DRAGGABLE_END].end;
        let (ask, close, arrivals) = arrivals::queue();
        let listening = unheard
            .tell(ask.clone())
            .expect("the thread that listens to libmpv could not be started");
        let (show, shown) = mpsc::channel();
        let (tell_the_end, ended) = mpsc::sync_channel(1);
        let (tell_the_picture_can_be_drawn, picture_can_be_drawn) = mpsc::sync_channel(1);
        tell_the_picture_can_be_drawn.send(Ok(())).unwrap();
        let (asked_for, recordings_asked_for) = mpsc::channel();
        thread::spawn(move || {
            let finished = recordings::serve_one_after_another(
                &controls,
                &picture_can_be_drawn,
                &arrivals,
                || recordings_asked_for.try_iter().last(),
                |told| show.send(ToldToTheWindow::from(told)),
            );
            let ended = Ended {
                well: finished.ended.map_err(|untold| untold.to_string()),
                counted: finished
                    .last_served
                    .map(|last| last.counted)
                    .unwrap_or_default(),
            };
            if tell_the_end.send(ended).is_err() {
                eprintln!("nobody waited any longer for how the coordinator ended");
            }
        });
        Self {
            ask: Some(ask),
            close,
            listening_until_the_coordinator_has_ended: Some(listening),
            asked_for,
            shown,
            ended: Some(ended),
            playloop: Some(PlayloopOfLibmpv::of(looks)),
            numbered_clip,
            end_of_the_draggable_clip,
            label: None,
            times_told_since_it_was_opened: Vec::new(),
            playing: None,
            times_the_coordinator_was_asked_whether_it_keeps_up: 0,
            player_told_to_quit_once_its_coordinator_ended: Some(player),
        }
    }

    pub fn open_the_numbered_clip(&mut self) {
        let numbered_clip = self.numbered_clip.clone();
        let opens = ToldToTheWindow::Opens(numbered_clip.file.clone());
        self.ask_to_open(numbered_clip);
        self.wait_until_the_recording_is_shown_after(&[opens]);
    }

    pub fn open_what_will_not_play_and_go_back(&mut self, file: &Path) {
        let told = [
            ToldToTheWindow::CouldNotBeOpened(file.to_path_buf()),
            ToldToTheWindow::GoesBackTo(self.numbered_clip.file.clone()),
        ];
        self.ask_to_open(FileWithMarks {
            file: file.to_path_buf(),
            ..self.numbered_clip.clone()
        });
        self.wait_until_the_recording_is_shown_after(&told);
    }

    pub fn open_what_will_not_play_with_nothing_open_before(&mut self, file: &Path) {
        self.ask_to_open(FileWithMarks {
            file: file.to_path_buf(),
            ..self.numbered_clip.clone()
        });
        let waited_until = Instant::now() + LONGEST_WAIT_FOR_LIBMPV;
        let mut told = Vec::new();
        while told.last() != Some(&ToldToTheWindow::NothingIsOpen) {
            let next = self.next_told_before(waited_until, "telling that nothing is open");
            if !matches!(
                next,
                ToldToTheWindow::Shown(ViewUpdate::Marks { .. } | ViewUpdate::Transport { .. })
            ) {
                told.push(next);
            }
        }
        assert_eq!(
            told,
            [
                ToldToTheWindow::Opens(file.to_path_buf()),
                ToldToTheWindow::CouldNotBeOpened(file.to_path_buf()),
                ToldToTheWindow::NothingIsOpen,
            ]
        );
    }

    pub fn wait_until_libmpv_has_nothing_loaded(&mut self) {
        let waited_until = Instant::now() + LONGEST_WAIT_FOR_LIBMPV;
        while !self.libmpv_has_nothing_loaded() {
            assert!(
                Instant::now() < waited_until,
                "libmpv still had a file loaded after 20 s"
            );
            thread::sleep(TIME_BETWEEN_LOOKS_AT_A_SEEK_ON_ITS_WAY);
        }
    }

    fn libmpv_has_nothing_loaded(&mut self) -> bool {
        let asked_through = self.playloop().asked_through.clone();
        let said = within("telling whether anything is loaded", move || {
            asked_through.text_of(NOTHING_IS_LOADED)
        })
        .unwrap_or_else(|unread| panic!("libmpv did not tell whether it is idle: {unread}"));
        said == "yes"
    }

    fn ask_to_open(&self, recording: FileWithMarks) {
        self.asked_for
            .send(recording)
            .expect("the coordinator ended before it was asked to open a recording");
        self.put_in_the_queue(Arrived::Open);
    }

    pub fn ask(&self, command: Command) {
        self.put_in_the_queue(Arrived::Asked(command));
    }

    fn put_in_the_queue(&self, arrived: Arrived) {
        self.ask
            .as_ref()
            .expect("the coordinator is asked nothing after it was told to end")
            .try_send(arrived)
            .unwrap_or_else(|unsent| panic!("the coordinator had no room: {unsent}"));
    }

    pub fn ask_for(&self, asked: Asked, frame: u64) {
        self.ask(match asked {
            Asked::Seek => self.seek_to_rest_at_frame(frame),
            Asked::StepForward => Command::StepForward,
            Asked::StepBack => Command::StepBack,
        });
    }

    pub fn seek_to_rest_at_frame(&self, frame: u64) -> Command {
        Command::Seek {
            to: self.numbered_clip.timeline.frame_rate.time_of_frame(frame),
            sought: Sought::ToRestThere,
        }
    }

    pub fn seek_while_dragging_to(to: Duration) -> Command {
        Command::Seek {
            to,
            sought: Sought::WhileDragging,
        }
    }

    pub fn shown_at_rest(&mut self) -> Shown {
        self.wait_until_libmpv_and_its_coordinator_rest();
        self.shown_now()
    }

    pub fn shown_now(&mut self) -> Shown {
        self.see_what_the_window_was_shown_so_far();
        Shown {
            frame_of_the_label: self
                .label
                .map(|label| self.numbered_clip.timeline.frame_rate.frame_nearest(label)),
            number_in_the_picture: self.number_in_the_picture(),
        }
    }

    pub fn is_shown_as_playing(&mut self) -> Option<bool> {
        self.see_what_the_window_was_shown_so_far();
        self.playing
    }

    pub fn times_told_since_it_was_opened(&mut self) -> &[Duration] {
        self.see_what_the_window_was_shown_so_far();
        &self.times_told_since_it_was_opened
    }

    pub fn times_the_coordinator_was_asked_whether_it_keeps_up(&self) -> u64 {
        self.times_the_coordinator_was_asked_whether_it_keeps_up
    }

    pub fn end_and_tell_what_was_counted(mut self) -> Counted {
        self.tell_the_coordinator_that_nothing_more_is_asked();
        let ended = self
            .ended
            .take()
            .expect("the coordinator is told to end only once")
            .recv_timeout(LONGEST_WAIT_FOR_LIBMPV)
            .expect("the coordinator did not end though nothing can ask it anything any more");
        if let Err(stopped) = ended.well {
            panic!("the coordinator stopped by itself: {stopped}");
        }
        while let Ok(told) = self.shown.try_recv() {
            self.see(&told);
        }
        ended.counted
    }

    fn looks(&self) -> Looks {
        self.player_told_to_quit_once_its_coordinator_ended
            .as_ref()
            .expect("the player is let go of only when nobody looks at it any more")
            .looks_for_tests()
    }

    fn playloop(&mut self) -> &mut PlayloopOfLibmpv {
        self.playloop
            .as_mut()
            .expect("the playloop is let go of only when nobody waits for it any more")
    }

    fn number_in_the_picture(&self) -> Option<u64> {
        let looks = self.looks();
        let screenshot = within("giving its picture", move || looks.screenshot())
            .unwrap_or_else(|unread| panic!("{unread}"));
        let picture = PictureSize::new(screenshot.width, screenshot.height)
            .expect("libmpv gave a picture without pixels");
        assert_eq!(
            (picture.width(), picture.height()),
            (1920, 1080),
            "the picture is not the decoded frame at the clip's own size"
        );
        sample::frame_number_in(&screenshot.rgba, picture)
    }

    fn wait_until_the_recording_is_shown_after(&mut self, expected: &[ToldToTheWindow]) {
        let waited_until = Instant::now() + LONGEST_WAIT_FOR_LIBMPV;
        for expected in expected {
            while self.see_the_next_before(waited_until, "opening the recording") != *expected {}
        }
        while self.label.is_none() {
            self.see_the_next_before(waited_until, "showing the recording");
        }
        self.wait_until_libmpv_and_its_coordinator_rest();
    }

    fn wait_until_libmpv_and_its_coordinator_rest(&mut self) {
        let waited_until = Instant::now() + LONGEST_WAIT_FOR_LIBMPV;
        loop {
            self.wait_until_the_coordinator_took_all_it_was_asked(waited_until);
            self.playloop()
                .wait_until_what_was_queued_before_now_has_begun(waited_until);
            if self.libmpv_seeks() {
                assert!(
                    Instant::now() < waited_until,
                    "libmpv was still seeking after 20 s"
                );
                thread::sleep(TIME_BETWEEN_LOOKS_AT_A_SEEK_ON_ITS_WAY);
                continue;
            }
            self.wait_until_the_coordinator_took_all_it_was_asked(waited_until);
            self.wait_until_the_coordinator_took_all_it_was_asked(waited_until);
            self.playloop()
                .wait_until_what_was_queued_before_now_has_begun(waited_until);
            if !self.libmpv_seeks() {
                return;
            }
        }
    }

    pub fn wait_until_libmpv_itself_rests_whatever_its_coordinator_heard(&mut self) {
        let waited_until = Instant::now() + LONGEST_WAIT_FOR_LIBMPV;
        self.wait_until_the_coordinator_took_all_it_was_asked(waited_until);
        self.playloop()
            .wait_until_what_was_queued_before_now_has_begun(waited_until);
        while self.libmpv_seeks() {
            assert!(
                Instant::now() < waited_until,
                "libmpv was still seeking after 20 s"
            );
        }
    }

    pub fn length_of_the_clip(&self) -> Duration {
        self.numbered_clip
            .timeline
            .frame_rate
            .time_of_frame(self.numbered_clip.timeline.last_frame + 1)
    }

    pub fn time_of_frame(&self, frame: u64) -> Duration {
        self.numbered_clip.timeline.frame_rate.time_of_frame(frame)
    }

    fn libmpv_seeks(&self) -> bool {
        let looks = self.looks();
        within("telling whether it seeks", move || looks.is_seeking())
            .unwrap_or_else(|unread| panic!("libmpv did not tell whether it seeks: {unread}"))
    }

    fn wait_until_the_coordinator_took_all_it_was_asked(&mut self, waited_until: Instant) {
        self.times_the_coordinator_was_asked_whether_it_keeps_up += 1;
        self.ask(Command::DragClipEnd {
            clip: CLIP_WITH_THE_DRAGGABLE_END,
            to: self.end_of_the_draggable_clip,
        });
        loop {
            let told = self.see_the_next_before(waited_until, "answering the drag of a clip end");
            if matches!(told, ToldToTheWindow::Shown(ViewUpdate::ClipDragged { .. })) {
                return;
            }
        }
    }

    fn see_the_next_before(&mut self, waited_until: Instant, what: &str) -> ToldToTheWindow {
        let told = self.next_told_before(waited_until, what);
        self.see(&told);
        told
    }

    fn next_told_before(&self, waited_until: Instant, what: &str) -> ToldToTheWindow {
        let left = waited_until.saturating_duration_since(Instant::now());
        match self.shown.recv_timeout(left) {
            Ok(told) => told,
            Err(RecvTimeoutError::Timeout) => {
                panic!("the coordinator took longer than 20 s over {what}")
            }
            Err(RecvTimeoutError::Disconnected) => {
                panic!("the coordinator ended before {what}")
            }
        }
    }

    fn see_what_the_window_was_shown_so_far(&mut self) {
        loop {
            match self.shown.try_recv() {
                Ok(told) => self.see(&told),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    panic!("the coordinator ended while its window was still looked at")
                }
            }
        }
    }

    fn see(&mut self, told: &ToldToTheWindow) {
        match told {
            ToldToTheWindow::Opens(_) | ToldToTheWindow::GoesBackTo(_) => {
                self.label = None;
                self.times_told_since_it_was_opened.clear();
            }
            ToldToTheWindow::CouldNotBeOpened(_) => {}
            ToldToTheWindow::NothingIsOpen => panic!("nothing is open any more"),
            ToldToTheWindow::Shown(update) => self.see_the_update(update),
        }
    }

    fn see_the_update(&mut self, update: &ViewUpdate) {
        match update {
            ViewUpdate::Position {
                time,
                a_newer_one_is_wanted,
            } => {
                self.times_told_since_it_was_opened.push(*time);
                if !a_newer_one_is_wanted {
                    self.label = Some(*time);
                }
            }
            ViewUpdate::Transport { playing } => self.playing = Some(*playing),
            ViewUpdate::SeekTaken | ViewUpdate::Marks { .. } | ViewUpdate::ClipDragged { .. } => {}
        }
    }
}

impl Windowless {
    fn tell_the_coordinator_that_nothing_more_is_asked(&mut self) {
        drop(self.ask.take());
        self.close.tell();
    }
}

fn ended_within(longest_wait: Duration, ended: &Receiver<Ended>) -> Result<(), String> {
    match ended.recv_timeout(longest_wait) {
        Ok(_ended) => Ok(()),
        Err(RecvTimeoutError::Timeout) => Err(format!(
            "the coordinator did not end within {longest_wait:?} of being told to"
        )),
        Err(RecvTimeoutError::Disconnected) => Err("the coordinator panicked".to_owned()),
    }
}

impl Drop for Windowless {
    fn drop(&mut self) {
        self.tell_the_coordinator_that_nothing_more_is_asked();
        let ended = self.ended.take().map_or(Ok(()), |ended| {
            ended_within(LONGEST_WAIT_FOR_LIBMPV, &ended)
        });
        drop(self.listening_until_the_coordinator_has_ended.take());
        let (playloop, player) = (
            self.playloop.take(),
            self.player_told_to_quit_once_its_coordinator_ended.take(),
        );
        let let_go = answered_within(LONGEST_WAIT_FOR_LIBMPV, "being let go of", move || {
            drop(playloop);
            drop(player);
        });
        if !thread::panicking()
            && let Err(unended) = ended.and(let_go)
        {
            panic!("{unended}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Ended, LONGEST_WAIT_FOR_LIBMPV, Shown, Windowless, answered_within, ended_within, within,
    };
    use rc_player::Library;
    use rc_player::arrivals;
    use rc_player::asked::Command;
    use rc_player::commands;
    use rc_player::coordinator::{Arrived, Libmpv};
    use rc_player::counted::Counted;
    use rc_player::news::News;
    use rc_player::player::Player;
    use rc_player::volume::Volume;
    use rc_tools::folder;
    use rc_tools::sample::{self, Asked, FRAMES_ASKED_FOR, LAST_NUMBERED_FRAME};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    const PLAYERS_SIDE_BY_SIDE: usize = 4;
    const PLACES_LET_GO_AT: u64 = 20;
    const FAST_SEEKS_OF_A_DRAG: u32 = 12;
    const A_DRAG_STARTS_THIS_FAR_AWAY: Duration = Duration::from_secs(6);
    const A_DRAG_ENDS_THIS_NEAR: Duration = Duration::from_millis(200);
    const TIMES_BETWEEN_THE_SEEKS_OF_A_DRAG: [Duration; 5] = [
        Duration::from_millis(4),
        Duration::from_millis(8),
        Duration::from_millis(2),
        Duration::from_millis(16),
        Duration::ZERO,
    ];

    #[derive(Debug)]
    struct Answered {
        asked: Asked,
        expected: u64,
        shown: Shown,
    }

    #[derive(Debug, Default, PartialEq, Eq)]
    struct Expected {
        seeks: u64,
        steps_forward: u64,
        steps_back: u64,
        exact_seeks_sent: u64,
        steps_forward_sent: u64,
        steps_back_sent: u64,
    }

    impl Expected {
        fn count(&mut self, asked: Asked, stands_at: u64) {
            match (asked, stands_at) {
                (Asked::Seek, _) => {
                    self.seeks += 1;
                    self.exact_seeks_sent += 1;
                }
                (Asked::StepForward, LAST_NUMBERED_FRAME) => self.steps_forward += 1,
                (Asked::StepForward, _) => {
                    self.steps_forward += 1;
                    self.steps_forward_sent += 1;
                }
                (Asked::StepBack, 0) => self.steps_back += 1,
                (Asked::StepBack, LAST_NUMBERED_FRAME) => {
                    self.steps_back += 1;
                    self.exact_seeks_sent += 1;
                }
                (Asked::StepBack, _) => {
                    self.steps_back += 1;
                    self.steps_back_sent += 1;
                }
            }
        }

        fn counted_with(&self, clip_ends_dragged: u64) -> String {
            format!(
                "received: play=0 pause=0 seek_resting={} seek_dragging=0 step_forward={} \
                 step_back={} drag_clip_end={clip_ends_dragged} sent: pause_yes={} pause_no=0 \
                 seek_exact={} seek_keyframes=0 frame_step_forward={} frame_step_back={}",
                self.seeks,
                self.steps_forward,
                self.steps_back,
                self.steps_forward + self.steps_back,
                self.exact_seeks_sent,
                self.steps_forward_sent,
                self.steps_back_sent
            )
        }
    }

    #[test]
    fn a_coordinator_that_does_not_end_in_time_is_told_apart_from_one_that_ended_or_panicked() {
        let longest_wait = Duration::from_millis(20);
        let (tell_the_end, ended) = mpsc::sync_channel(1);

        assert_eq!(
            ended_within(longest_wait, &ended),
            Err("the coordinator did not end within 20ms of being told to".to_owned())
        );
        tell_the_end
            .send(Ended {
                well: Ok(()),
                counted: Counted::default(),
            })
            .unwrap();
        assert_eq!(ended_within(longest_wait, &ended), Ok(()));
        drop(tell_the_end);
        assert_eq!(
            ended_within(longest_wait, &ended),
            Err("the coordinator panicked".to_owned())
        );
    }

    #[test]
    fn a_libmpv_that_never_answers_is_left_behind_once_it_was_waited_for_long_enough() {
        let (answers_after_the_test, never_answers_during_it) = mpsc::channel::<()>();

        let answered = answered_within(Duration::from_millis(20), "being let go of", move || {
            never_answers_during_it.recv().is_err()
        });

        assert_eq!(
            answered,
            Err("libmpv took longer than 20ms over being let go of".to_owned())
        );
        drop(answers_after_the_test);
    }

    fn answered_by_a_paused_player(asked: &[(Asked, u64)]) -> Vec<Answered> {
        let mut player = Windowless::on_the_numbered_clip();
        let mut expected_to_be_counted = Expected::default();
        let mut stands_at = 0;
        let answered: Vec<Answered> = asked
            .iter()
            .map(|&(asked, expected)| {
                expected_to_be_counted.count(asked, stands_at);
                player.ask_for(asked, expected);
                let shown = player.shown_at_rest();
                stands_at = expected;
                Answered {
                    asked,
                    expected,
                    shown,
                }
            })
            .collect();
        let clip_ends_dragged = player.times_the_coordinator_was_asked_whether_it_keeps_up();
        let counted = player.end_and_tell_what_was_counted();
        if answered
            .iter()
            .all(|answered| answered.shown.is_frame(answered.expected))
        {
            assert_eq!(
                counted.to_string(),
                expected_to_be_counted.counted_with(clip_ends_dragged)
            );
        }
        answered
    }

    #[test]
    fn the_picture_libmpv_shows_without_a_window_is_the_decoded_frame_at_its_own_size() {
        let mut player = Windowless::on_the_numbered_clip();

        let shown = player.shown_at_rest();

        assert_eq!(
            shown,
            Shown {
                frame_of_the_label: Some(0),
                number_in_the_picture: Some(0),
            }
        );
        assert_eq!(player.is_shown_as_playing(), Some(false));
    }

    #[test]
    fn the_entry_read_right_after_each_load_is_the_one_libmpv_says_it_starts() {
        let (player, controls, unheard) = within("starting", || {
            Player::start_without_a_window(
                &Library::in_folder(&folder::in_development()),
                Volume::SILENT,
            )
        })
        .unwrap();
        let (tell, arrivals) = mpsc::sync_channel(arrivals::WAITING_AT_MOST);
        let listening = unheard.tell(tell).unwrap();
        let load = commands::to_load(&sample::numbered_frames_clip()).unwrap();

        let entries = [(); 2].map(|()| {
            let controls = controls.clone();
            let load = load.clone();
            let read = within("loading the clip and telling its entry", move || {
                controls.send(&load).unwrap();
                controls.entry_it_was_told_to_load()
            });
            let waited_until = Instant::now() + LONGEST_WAIT_FOR_LIBMPV;
            let started = loop {
                let left = waited_until.saturating_duration_since(Instant::now());
                match arrivals.recv_timeout(left).unwrap() {
                    Arrived::Heard(News::Started(entry)) => break entry,
                    Arrived::Troubled(trouble) => panic!("{trouble:?}"),
                    _ => {}
                }
            };
            assert_eq!(read, Ok(started));
            started
        });

        assert_ne!(entries[0], entries[1]);
        drop(listening);
        drop(player);
    }

    #[test]
    fn a_paused_seek_shows_exactly_the_frame_asked_for_and_steps_show_its_neighbours() {
        let asked = sample::seeks_and_steps_to_ask_of_a_paused_player();
        let share_of_a_player = asked.len().div_ceil(PLAYERS_SIDE_BY_SIDE);
        let started = Instant::now();

        let answered: Vec<Answered> = thread::scope(|scope| {
            let players: Vec<_> = asked
                .chunks(share_of_a_player)
                .map(|share| scope.spawn(move || answered_by_a_paused_player(&share.concat())))
                .collect();
            players
                .into_iter()
                .flat_map(|player| player.join().unwrap())
                .collect()
        });

        eprintln!(
            "{} seeks and steps answered by libmpv in {:?}",
            answered.len(),
            started.elapsed()
        );
        let count_of = |kind| {
            answered
                .iter()
                .filter(|answered| answered.asked == kind)
                .count()
        };
        assert_eq!(count_of(Asked::Seek), FRAMES_ASKED_FOR);
        assert_eq!(count_of(Asked::StepForward), 45);
        assert_eq!(count_of(Asked::StepBack), 90);
        let wrong: Vec<&Answered> = answered
            .iter()
            .filter(|answered| !answered.shown.is_frame(answered.expected))
            .collect();
        assert!(wrong.is_empty(), "{} wrong: {wrong:?}", wrong.len());
    }

    fn places_spread_over_the_clip() -> Vec<u64> {
        (0..PLACES_LET_GO_AT)
            .map(|place| place * LAST_NUMBERED_FRAME / (PLACES_LET_GO_AT - 1))
            .collect()
    }

    fn places_a_drag_passes_on_its_way_to(place: Duration, length: Duration) -> Vec<Duration> {
        let comes_from_later = place + A_DRAG_STARTS_THIS_FAR_AWAY < length;
        (0..FAST_SEEKS_OF_A_DRAG)
            .map(|seek| {
                let still_to_go = A_DRAG_STARTS_THIS_FAR_AWAY.saturating_sub(A_DRAG_ENDS_THIS_NEAR)
                    * (FAST_SEEKS_OF_A_DRAG - 1 - seek)
                    / (FAST_SEEKS_OF_A_DRAG - 1)
                    + A_DRAG_ENDS_THIS_NEAR;
                if comes_from_later {
                    place + still_to_go
                } else {
                    place.saturating_sub(still_to_go)
                }
            })
            .collect()
    }

    #[test]
    fn a_drag_is_12_places_that_come_ever_nearer_and_end_a_fifth_of_a_second_away() {
        let minute = Duration::from_secs(60);
        let seconds = Duration::from_secs_f64;

        let towards_the_start = places_a_drag_passes_on_its_way_to(seconds(10.0), minute);
        let towards_the_end = places_a_drag_passes_on_its_way_to(seconds(59.5), minute);
        let near_the_start = places_a_drag_passes_on_its_way_to(seconds(0.1), minute);

        assert_eq!(towards_the_start.len(), 12);
        assert_eq!(towards_the_start.first(), Some(&seconds(16.0)));
        assert_eq!(towards_the_start.last(), Some(&seconds(10.2)));
        assert!(towards_the_start.is_sorted_by(|earlier, later| earlier > later));
        assert_eq!(towards_the_end.first(), Some(&seconds(53.5)));
        assert_eq!(towards_the_end.last(), Some(&seconds(59.3)));
        assert!(towards_the_end.is_sorted_by(|earlier, later| earlier < later));
        assert_eq!(near_the_start.first(), Some(&seconds(6.1)));
        assert_eq!(near_the_start.last(), Some(&seconds(0.3)));
    }

    #[test]
    fn the_places_let_go_at_are_20_from_the_first_frame_to_the_last() {
        let places = places_spread_over_the_clip();

        assert_eq!(places.len(), 20);
        assert_eq!(places.first(), Some(&0));
        assert_eq!(places.last(), Some(&LAST_NUMBERED_FRAME));
        assert!(places.is_sorted_by(|earlier, later| earlier < later));
        let from_the_keyframe_before: Vec<u64> = places
            .iter()
            .map(|place| place % sample::NUMBERED_FRAMES_BETWEEN_KEYFRAMES)
            .collect();
        assert!(
            from_the_keyframe_before.iter().any(|frames| *frames > 60),
            "{from_the_keyframe_before:?}"
        );
    }

    #[test]
    fn letting_go_after_a_drag_rests_on_the_frame_of_the_place_let_go() {
        let mut player = Windowless::on_the_numbered_clip();
        let length = player.length_of_the_clip();
        let started = Instant::now();

        let rested: Vec<(u64, Duration, Shown)> = places_spread_over_the_clip()
            .into_iter()
            .zip(TIMES_BETWEEN_THE_SEEKS_OF_A_DRAG.iter().cycle())
            .map(|(place, between_seeks)| {
                let let_go_at = player.time_of_frame(place);
                for passed in places_a_drag_passes_on_its_way_to(let_go_at, length) {
                    player.ask(Windowless::seek_while_dragging_to(passed));
                    thread::sleep(*between_seeks);
                }
                player.ask(player.seek_to_rest_at_frame(place));
                (place, *between_seeks, player.shown_at_rest())
            })
            .collect();

        eprintln!(
            "{} drags let go and rested in {:?}",
            rested.len(),
            started.elapsed()
        );
        let clip_ends_dragged = player.times_the_coordinator_was_asked_whether_it_keeps_up();
        let counted = player.end_and_tell_what_was_counted();
        assert_eq!(rested.len(), 20);
        let wrong: Vec<&(u64, Duration, Shown)> = rested
            .iter()
            .filter(|(place, _between_seeks, shown)| !shown.is_frame(*place))
            .collect();
        assert!(wrong.is_empty(), "{} wrong: {wrong:?}", wrong.len());
        assert_eq!(
            counted.to_string(),
            format!(
                "received: play=0 pause=0 seek_resting=20 seek_dragging=240 step_forward=0 \
                 step_back=0 drag_clip_end={clip_ends_dragged} sent: pause_yes=0 pause_no=0 \
                 seek_exact=20 seek_keyframes=240 frame_step_forward=0 frame_step_back=0"
            )
        );
    }

    #[test]
    fn a_seek_and_a_step_asked_right_after_a_landing_rest_one_frame_from_the_place_sought() {
        let mut player = Windowless::on_the_numbered_clip();

        let rested: Vec<(u64, u64, Shown)> = (0..40)
            .map(|round| {
                let lands_first_at = 400 + 71 * round;
                let sought_then = 3300 - 73 * round;
                player.ask(player.seek_to_rest_at_frame(lands_first_at));
                player.wait_until_libmpv_itself_rests_whatever_its_coordinator_heard();
                player.ask(player.seek_to_rest_at_frame(sought_then));
                player.ask(Command::StepBack);
                (lands_first_at, sought_then - 1, player.shown_at_rest())
            })
            .collect();

        let wrong: Vec<&(u64, u64, Shown)> = rested
            .iter()
            .filter(|(_lands_first_at, expected, shown)| !shown.is_frame(*expected))
            .collect();
        assert!(wrong.is_empty(), "{} wrong: {wrong:?}", wrong.len());
    }

    #[test]
    fn steps_asked_a_few_milliseconds_apart_each_move_the_picture_one_frame() {
        let mut player = Windowless::on_the_numbered_clip();

        for (place, between_steps) in [(700, 3), (1890, 0), (2400, 12), (LAST_NUMBERED_FRAME, 5)] {
            player.ask(player.seek_to_rest_at_frame(place));
            assert!(player.shown_at_rest().is_frame(place), "frame {place}");
            let after_the_step_forward = (place + 1).min(LAST_NUMBERED_FRAME);
            for step in [
                Command::StepForward,
                Command::StepBack,
                Command::StepBack,
                Command::StepBack,
                Command::StepBack,
                Command::StepBack,
            ] {
                player.ask(step);
                thread::sleep(Duration::from_millis(between_steps));
            }

            let shown = player.shown_at_rest();
            assert!(
                shown.is_frame(after_the_step_forward - 5),
                "from frame {place} with {between_steps} ms between steps: {shown:?}"
            );
        }
    }

    #[test]
    fn steps_asked_while_a_seek_is_still_on_its_way_start_where_the_seek_lands() {
        let mut player = Windowless::on_the_numbered_clip();
        let asked: [(u64, &[Command], u64); 5] = [
            (500, &[Command::StepBack], 499),
            (1300, &[Command::StepForward], 1301),
            (
                2222,
                &[Command::StepBack, Command::StepBack, Command::StepBack],
                2219,
            ),
            (
                3000,
                &[Command::StepForward, Command::StepBack, Command::StepBack],
                2999,
            ),
            (
                120,
                &[
                    Command::StepBack,
                    Command::StepForward,
                    Command::StepForward,
                ],
                121,
            ),
        ];

        for (between_commands, (place, steps, expected)) in (0..).zip(asked) {
            player.ask(player.seek_to_rest_at_frame(place));
            for step in steps {
                thread::sleep(Duration::from_millis(between_commands));
                player.ask(*step);
            }

            let shown = player.shown_at_rest();
            assert!(
                shown.is_frame(expected),
                "seek to {place}, then {steps:?} {between_commands} ms apart: {shown:?}"
            );
        }
    }

    #[test]
    fn played_to_its_end_the_recording_rests_on_its_last_frame_and_play_starts_it_again() {
        let mut player = Windowless::on_the_numbered_clip();
        let half_a_second_before_the_end = LAST_NUMBERED_FRAME - 30;
        player.ask(player.seek_to_rest_at_frame(half_a_second_before_the_end));
        assert!(
            player
                .shown_at_rest()
                .is_frame(half_a_second_before_the_end)
        );

        player.ask(Command::Play);
        let waited_until = Instant::now() + Duration::from_secs(15);
        let mut shown = player.shown_now();
        while !(shown.is_frame(LAST_NUMBERED_FRAME) && player.is_shown_as_playing() == Some(false))
        {
            assert!(
                Instant::now() < waited_until,
                "the recording did not come to rest on its last frame: {shown:?}"
            );
            thread::sleep(Duration::from_millis(50));
            shown = player.shown_now();
        }

        player.ask(Command::StepBack);
        let one_back = player.shown_at_rest();
        assert!(one_back.is_frame(LAST_NUMBERED_FRAME - 1), "{one_back:?}");
        player.ask(Command::StepForward);
        let at_the_end_again = player.shown_at_rest();
        assert!(
            at_the_end_again.is_frame(LAST_NUMBERED_FRAME),
            "{at_the_end_again:?}"
        );

        player.ask(Command::Play);
        thread::sleep(Duration::from_millis(700));
        assert_eq!(player.is_shown_as_playing(), Some(true));
        player.ask(Command::Pause);
        let from_the_beginning = player.shown_at_rest();
        assert!(
            from_the_beginning
                .number_in_the_picture
                .is_some_and(|frame| frame < 300),
            "{from_the_beginning:?}"
        );
    }

    const ROUNDS_OF_OPENING_DURING_A_SEEK: u64 = 20;

    fn rests_on_frame_0_and_was_never_elsewhere(player: &mut Windowless, when: &str) {
        let shown = player.shown_at_rest();
        assert!(shown.is_frame(0), "{when}: {shown:?}");
        assert_eq!(player.is_shown_as_playing(), Some(false), "{when}");
        let times_told = player.times_told_since_it_was_opened();
        assert!(
            times_told.iter().all(Duration::is_zero),
            "{when}: {times_told:?}"
        );
    }

    #[test]
    fn a_recording_opened_while_another_plays_rests_on_its_first_frame_and_does_not_play() {
        let mut player = Windowless::on_the_numbered_clip();
        player.ask(Command::Play);
        let waited_until = Instant::now() + Duration::from_secs(15);
        let mut shown = player.shown_now();
        while !(shown.frame_of_the_label > Some(0) && player.is_shown_as_playing() == Some(true)) {
            assert!(
                Instant::now() < waited_until,
                "the recording was not shown to play: {shown:?}"
            );
            thread::sleep(Duration::from_millis(50));
            shown = player.shown_now();
        }

        player.open_the_numbered_clip();

        rests_on_frame_0_and_was_never_elsewhere(&mut player, "just opened");
        thread::sleep(Duration::from_millis(400));
        rests_on_frame_0_and_was_never_elsewhere(&mut player, "a moment later");
    }

    #[test]
    fn a_recording_opened_while_a_seek_in_another_is_on_its_way_rests_on_its_first_frame() {
        let mut player = Windowless::on_the_numbered_clip();

        for round in 0..ROUNDS_OF_OPENING_DURING_A_SEEK {
            let sought = 3400 - 160 * round;
            let milliseconds_later = round * 2;
            player.ask(Windowless::seek_while_dragging_to(
                player.time_of_frame(sought / 2),
            ));
            player.ask(player.seek_to_rest_at_frame(sought));
            thread::sleep(Duration::from_millis(milliseconds_later));

            player.open_the_numbered_clip();

            rests_on_frame_0_and_was_never_elsewhere(
                &mut player,
                &format!("{milliseconds_later} ms after a seek to frame {sought}"),
            );
        }
    }

    fn a_file_that_is_no_video(name: &str) -> PathBuf {
        let no_video = sample::folder().join(format!("{name}.mp4"));
        fs::write(&no_video, "These are notes and no video.").unwrap();
        no_video
    }

    fn brings_the_recording_before_it_back_on_the_frame_it_stood_on(will_not_play: &Path) {
        let stood_on = 1234;
        let mut player = Windowless::on_the_numbered_clip();
        player.ask(player.seek_to_rest_at_frame(stood_on));
        assert!(player.shown_at_rest().is_frame(stood_on));

        player.open_what_will_not_play_and_go_back(will_not_play);

        let back = player.shown_at_rest();
        assert!(back.is_frame(stood_on), "{back:?}");
        assert_eq!(player.is_shown_as_playing(), Some(false));
        let time_it_stood_at = player.time_of_frame(stood_on);
        let times_told = player.times_told_since_it_was_opened();
        assert!(
            times_told
                .iter()
                .all(|told| told.abs_diff(time_it_stood_at) < Duration::from_millis(1)),
            "{times_told:?}"
        );
    }

    #[test]
    fn a_file_that_will_not_play_brings_the_recording_before_it_back_on_the_frame_it_stood_on() {
        brings_the_recording_before_it_back_on_the_frame_it_stood_on(&a_file_that_is_no_video(
            "no-video-whatever-its-name-says",
        ));
    }

    #[test]
    fn a_recording_whose_video_no_decoder_knows_brings_the_one_before_it_back_on_its_frame() {
        brings_the_recording_before_it_back_on_the_frame_it_stood_on(
            &sample::clip_whose_video_no_decoder_knows("video-no-decoder-knows-after-another"),
        );
    }

    #[test]
    fn a_recording_whose_video_is_noise_brings_the_one_before_it_back_on_its_frame() {
        brings_the_recording_before_it_back_on_the_frame_it_stood_on(
            &sample::clip_whose_video_is_noise_to_its_decoder("video-of-noise-after-another"),
        );
    }

    #[test]
    fn whatever_will_not_play_with_nothing_open_before_leaves_nothing_open_and_nothing_loaded() {
        let mut player = Windowless::with_nothing_open();

        for will_not_play in [
            a_file_that_is_no_video("no-video-with-nothing-before"),
            sample::clip_whose_video_no_decoder_knows("video-no-decoder-knows"),
            sample::clip_whose_video_is_noise_to_its_decoder("video-of-noise"),
        ] {
            player.open_what_will_not_play_with_nothing_open_before(&will_not_play);
            player.wait_until_libmpv_has_nothing_loaded();
        }
    }

    #[test]
    fn a_pause_holds_the_picture_and_the_label_where_playing_stopped() {
        let mut player = Windowless::on_the_numbered_clip();
        player.ask(player.seek_to_rest_at_frame(600));
        assert!(player.shown_at_rest().is_frame(600));

        player.ask(Command::Play);
        thread::sleep(Duration::from_millis(1000));
        assert_eq!(player.is_shown_as_playing(), Some(true));
        player.ask(Command::Pause);
        let paused_at = player.shown_at_rest();

        let frames_played = paused_at
            .number_in_the_picture
            .expect("the picture paused at carries no number")
            .saturating_sub(600);
        assert!(
            (10..=150).contains(&frames_played),
            "{frames_played} frames played in one second"
        );
        assert_eq!(
            paused_at.frame_of_the_label,
            paused_at.number_in_the_picture
        );
        for _look in 0..4 {
            thread::sleep(Duration::from_millis(400));
            assert_eq!(player.shown_now(), paused_at);
        }
        assert_eq!(player.is_shown_as_playing(), Some(false));
        let clip_ends_dragged = player.times_the_coordinator_was_asked_whether_it_keeps_up();
        assert_eq!(
            player.end_and_tell_what_was_counted().to_string(),
            format!(
                "received: play=1 pause=1 seek_resting=1 seek_dragging=0 step_forward=0 \
                 step_back=0 drag_clip_end={clip_ends_dragged} sent: pause_yes=1 pause_no=1 \
                 seek_exact=1 seek_keyframes=0 frame_step_forward=0 frame_step_back=0"
            )
        );
    }
}
