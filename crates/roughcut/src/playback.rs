use crate::arguments::Arguments;
use crate::coordinator::{self, Arrival, Command, Ran, Timeline, ViewUpdate};
use crate::sound::{self, SoundFeed, Volume};
use crate::video::VideoFeed;
use rc_player::clips::Marks;
use rc_tools::ffmpeg::{Decoding, PictureSize, Tools};
use rc_tools::probe::{self, Recording, probe};
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::mpsc::Receiver;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Probe(#[from] probe::Error),
    #[error("a picture {viewer_width} pixels wide cannot be made from this recording")]
    PictureUnusable { viewer_width: u32 },
    #[error("the FFmpeg that decodes the picture could not be run or read: {0}")]
    Picture(#[from] io::Error),
    #[error(transparent)]
    Sound(#[from] sound::Error),
    #[error("{tool} stopped with {status}")]
    ToolFailed {
        tool: &'static str,
        status: ExitStatus,
    },
}

#[derive(Debug)]
pub struct Source {
    tools: Tools,
    recording: PathBuf,
    facts: Recording,
    volume: Volume,
    decoding: Decoding,
}

impl Source {
    pub fn open(arguments: Arguments) -> Result<Self, Error> {
        let tools = Tools::from_environment();
        let facts = probe(&tools, &arguments.recording)?;
        Ok(Self {
            tools,
            recording: arguments.recording,
            facts,
            volume: arguments.volume,
            decoding: arguments.decoding,
        })
    }

    pub fn recording(&self) -> &Path {
        &self.recording
    }

    pub fn decoding(&self) -> Decoding {
        self.decoding
    }

    pub fn frame_rate_is_constant(&self) -> bool {
        self.facts.frame_rate_is_constant
    }

    pub fn length(&self) -> Duration {
        self.facts.length
    }

    pub fn time_between_frames(&self) -> Duration {
        self.facts.frame_rate.time_of_frame(1)
    }

    pub fn timeline(&self) -> Timeline {
        Timeline {
            frame_rate: self.facts.frame_rate,
            last_frame: self.facts.frame_count.saturating_sub(1),
        }
    }

    fn picture_for(&self, viewer_width: u32) -> Result<(PictureSize, usize), Error> {
        let width = viewer_width.min(self.facts.picture.width());
        self.facts
            .picture
            .scaled_to_width(width)
            .and_then(|picture| Some((picture, picture.rgba_byte_count()?)))
            .ok_or(Error::PictureUnusable { viewer_width })
    }
}

pub fn run<W>(
    source: &Source,
    commands: &Receiver<Command>,
    show: impl FnMut(ViewUpdate) -> Result<(), W>,
    frames_painted: impl Fn() -> u64,
) -> Ran<Error, W> {
    coordinator::run(
        commands,
        source.timeline(),
        Marks::made_up_for(source.length()),
        |frame, viewer_width| Session::start(source, frame, viewer_width),
        |frame, viewer_width| Still::fetch(source, frame, viewer_width),
        show,
        frames_painted,
    )
}

struct Session {
    video: VideoFeed,
    sound: SoundFeed,
}

impl Session {
    fn start(source: &Source, frame: u64, viewer_width: u32) -> Result<Self, Error> {
        let (picture, frame_bytes) = source.picture_for(viewer_width)?;
        let video = VideoFeed::start(
            &source.tools,
            &source.recording,
            frame,
            picture,
            source.facts.frame_rate,
            frame_bytes,
            source.decoding,
        )?;
        let sound = SoundFeed::start(
            &source.tools,
            &source.recording,
            source.facts.frame_rate.time_of_frame(frame),
            source.volume,
        )?;
        Ok(Self { video, sound })
    }
}

struct Still {
    frame: u64,
    video: VideoFeed,
}

impl Still {
    fn fetch(source: &Source, frame: u64, viewer_width: u32) -> Result<Self, Error> {
        let (picture, frame_bytes) = source.picture_for(viewer_width)?;
        let video = VideoFeed::single_frame(
            &source.tools,
            &source.recording,
            frame,
            picture,
            source.facts.frame_rate,
            frame_bytes,
            source.decoding,
        )?;
        Ok(Self { frame, video })
    }
}

impl coordinator::Still for Still {
    type Failure = Error;

    fn frame(&mut self) -> Result<Arrival, Error> {
        let arrival = self.video.next_frame()?;
        if matches!(arrival, Arrival::Ended) {
            ended_well(self.video.tool_name(), self.video.exit_status_if_ended()?)?;
            eprintln!("the recording has no frame {}", self.frame);
        }
        Ok(arrival)
    }
}

impl coordinator::Session for Session {
    type Failure = Error;

    fn release_sound(&mut self) -> Result<(), Error> {
        Ok(self.sound.release()?)
    }

    fn hold_sound(&mut self) -> Result<(), Error> {
        Ok(self.sound.hold()?)
    }

    fn clock(&mut self) -> Duration {
        self.sound.position()
    }

    fn sound_is_over(&self) -> bool {
        self.sound.is_over()
    }

    fn next_frame(&mut self) -> Result<Arrival, Error> {
        self.sound.fault()?;
        Ok(self.video.next_frame()?)
    }

    fn finish(mut self) -> Result<(), Error> {
        let picture_tool = self.video.tool_name();
        let sound_tool = self.sound.tool_name();
        ended_well(picture_tool, self.video.exit_status_if_ended()?)?;
        ended_well(
            sound_tool,
            self.sound
                .exit_status_if_ended()
                .map_err(sound::Error::Tool)?,
        )
    }
}

fn ended_well(tool: &'static str, status: Option<ExitStatus>) -> Result<(), Error> {
    match status {
        Some(status) if !status.success() => Err(Error::ToolFailed { tool, status }),
        Some(_) | None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Source, Still, run};
    use crate::arguments::{Arguments, Player};
    use crate::coordinator::{Arrival, Command, Frame, Sought, Still as _, ViewUpdate};
    use crate::sound::Volume;
    use rc_tools::ffmpeg::Decoding;
    use rc_tools::sample::{self, Asked, FRAMES_ASKED_FOR};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    const VIEWER_WIDTH: u32 = 936;
    const LONGEST_WAIT_FOR_A_FRAME: Duration = Duration::from_secs(20);
    const PLAYERS_SIDE_BY_SIDE: usize = 8;

    #[derive(Debug, PartialEq, Eq)]
    struct Shown {
        asked: Asked,
        expected: u64,
        number_of_the_frame: u64,
        number_in_the_picture: Option<u64>,
    }

    impl Shown {
        fn is_the_frame_asked_for(&self) -> bool {
            self.number_of_the_frame == self.expected
                && self.number_in_the_picture == Some(self.expected)
        }
    }

    fn shown_by_a_paused_player(source: &Source, asked: &[(Asked, u64)]) -> Vec<Shown> {
        let (picture, _frame_bytes) = source.picture_for(VIEWER_WIDTH).unwrap();
        let (commands, received) = mpsc::sync_channel(4);
        let (window, pictures) = mpsc::sync_channel::<Frame>(1);
        let frames_painted = AtomicU64::new(0);
        let frames_painted = &frames_painted;
        thread::scope(|scope| {
            let player = scope.spawn(move || {
                run(
                    source,
                    &received,
                    |update| match update {
                        ViewUpdate::Picture { frame, .. } => window.send(frame),
                        ViewUpdate::Transport { .. }
                        | ViewUpdate::SeekTaken
                        | ViewUpdate::Marks { .. }
                        | ViewUpdate::ClipDragged { .. }
                        | ViewUpdate::Rendered(_) => Ok(()),
                    },
                    || frames_painted.load(Ordering::SeqCst),
                )
            });
            let shown: Vec<Shown> = asked
                .iter()
                .map(|&(asked, expected)| {
                    let command = match asked {
                        Asked::Seek => Command::Seek {
                            to: source.facts.frame_rate.time_of_frame(expected),
                            viewer_width: VIEWER_WIDTH,
                            sought: Sought::ToRestThere,
                        },
                        Asked::StepForward => Command::StepForward {
                            viewer_width: VIEWER_WIDTH,
                        },
                        Asked::StepBack => Command::StepBack {
                            viewer_width: VIEWER_WIDTH,
                        },
                    };
                    commands.send(command).unwrap();
                    let frame = pictures
                        .recv_timeout(LONGEST_WAIT_FOR_A_FRAME)
                        .unwrap_or_else(|_| panic!("no picture after {asked:?} to {expected}"));
                    frames_painted.fetch_add(1, Ordering::SeqCst);
                    Shown {
                        asked,
                        expected,
                        number_of_the_frame: frame.number,
                        number_in_the_picture: sample::frame_number_in(
                            frame.pixels.as_bytes(),
                            picture,
                        ),
                    }
                })
                .collect();
            drop(commands);
            player.join().unwrap().ended.unwrap();
            shown
        })
    }

    fn numbered_clip() -> Source {
        numbered_clip_decoded_in(Decoding::Software)
    }

    fn numbered_clip_decoded_in(decoding: Decoding) -> Source {
        Source::open(Arguments {
            recording: sample::numbered_frames_clip(),
            volume: Volume::FULL,
            decoding,
            measuring: None,
            player: Player::Pipes,
        })
        .unwrap()
    }

    fn number_shown_by_a_single_frame_run(source: &Source, frame: u64) -> Option<u64> {
        let (picture, _frame_bytes) = source.picture_for(VIEWER_WIDTH).unwrap();
        let mut still = Still::fetch(source, frame, VIEWER_WIDTH).unwrap();
        let asked_at = Instant::now();
        loop {
            match still.frame().unwrap() {
                Arrival::Frame(fetched) => {
                    assert_eq!(fetched.number, frame);
                    return sample::frame_number_in(fetched.pixels.as_bytes(), picture);
                }
                Arrival::Ended => return None,
                Arrival::NothingYet => {
                    assert!(
                        asked_at.elapsed() < LONGEST_WAIT_FOR_A_FRAME,
                        "frame {frame} did not arrive"
                    );
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }

    #[test]
    fn a_single_frame_run_gives_the_frame_asked_for_at_and_next_to_keyframes() {
        let source = numbered_clip();

        for frame in [0, 1, 119, 120, 3599] {
            assert_eq!(
                number_shown_by_a_single_frame_run(&source, frame),
                Some(frame),
                "frame {frame}"
            );
        }
    }

    #[test]
    fn a_single_frame_run_decoding_in_hardware_gives_the_frame_asked_for_all_the_same() {
        let source = numbered_clip_decoded_in(Decoding::Hardware);

        for frame in [0, 1, 119, 120, 3599] {
            assert_eq!(
                number_shown_by_a_single_frame_run(&source, frame),
                Some(frame),
                "frame {frame}"
            );
        }
    }

    #[test]
    fn a_single_frame_run_past_the_last_frame_gives_no_frame() {
        let source = numbered_clip();

        assert_eq!(
            number_shown_by_a_single_frame_run(&source, sample::NUMBERED_FRAMES),
            None
        );
    }

    #[test]
    fn a_paused_seek_shows_exactly_the_frame_asked_for_and_steps_show_its_neighbours() {
        let source = numbered_clip();
        let asked = sample::seeks_and_steps_to_ask_of_a_paused_player();
        let share_of_a_player = asked.len().div_ceil(PLAYERS_SIDE_BY_SIDE);

        let shown: Vec<Shown> = thread::scope(|scope| {
            let players: Vec<_> = asked
                .chunks(share_of_a_player)
                .map(|share| {
                    let source = &source;
                    scope.spawn(move || shown_by_a_paused_player(source, &share.concat()))
                })
                .collect();
            players
                .into_iter()
                .flat_map(|player| player.join().unwrap())
                .collect()
        });

        let seeks = shown.iter().filter(|shown| shown.asked == Asked::Seek);
        let steps_forward = shown
            .iter()
            .filter(|shown| shown.asked == Asked::StepForward);
        let steps_back = shown.iter().filter(|shown| shown.asked == Asked::StepBack);
        assert_eq!(seeks.count(), FRAMES_ASKED_FOR);
        assert!(steps_forward.count() >= 40);
        assert!(steps_back.count() >= 80);
        let wrong: Vec<&Shown> = shown
            .iter()
            .filter(|shown| !shown.is_the_frame_asked_for())
            .collect();
        assert!(wrong.is_empty(), "{} wrong: {wrong:?}", wrong.len());
    }
}
