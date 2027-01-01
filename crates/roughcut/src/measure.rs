use crate::coordinator::{Rendered, Shown};
use rc_tools::ffmpeg::Decoding;
use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const DRAG_REQUESTS_A_SECOND: u32 = 60;
const SEED_OF_THE_SEEK_POSITIONS: u64 = 0x5EED_0FA5_91CE;
const NANOSECONDS_IN_A_SECOND: u128 = 1_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub play_seconds: u32,
    pub starts: u32,
    pub seeks: u32,
    pub drag_seconds: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            play_seconds: 300,
            starts: 20,
            seeks: 50,
            drag_seconds: 10,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    PlaySeconds,
    Starts,
    Seeks,
    DragSeconds,
}

impl Part {
    pub const ALL: [Self; 4] = [
        Self::PlaySeconds,
        Self::Starts,
        Self::Seeks,
        Self::DragSeconds,
    ];

    pub fn option(self) -> &'static str {
        match self {
            Self::PlaySeconds => "--play-seconds",
            Self::Starts => "--starts",
            Self::Seeks => "--seeks",
            Self::DragSeconds => "--drag-seconds",
        }
    }
}

impl Options {
    pub fn with(mut self, part: Part, number: u32) -> Self {
        match part {
            Part::PlaySeconds => self.play_seconds = number,
            Part::Starts => self.starts = number,
            Part::Seeks => self.seeks = number,
            Part::DragSeconds => self.drag_seconds = number,
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragRequest {
    pub after: Duration,
    pub to: Duration,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Plan {
    pub starts: Vec<Duration>,
    pub play_from: Duration,
    pub play_for: Duration,
    pub seeks: Vec<Duration>,
    pub drag: Vec<DragRequest>,
    pub drag_lasts: Duration,
}

impl Plan {
    pub fn for_recording(length: Duration, options: Options) -> Self {
        Self {
            starts: spread_positions(length, options.starts),
            play_from: Duration::ZERO,
            play_for: Duration::from_secs(u64::from(options.play_seconds)).min(length),
            seeks: random_positions(length, options.seeks, SEED_OF_THE_SEEK_POSITIONS),
            drag: sweep(length, options.drag_seconds),
            drag_lasts: Duration::from_secs(u64::from(options.drag_seconds)),
        }
    }
}

pub fn spread_positions(length: Duration, count: u32) -> Vec<Duration> {
    let parts = count.saturating_add(1);
    (1..=count)
        .map(|part| length.saturating_mul(part) / parts)
        .collect()
}

pub fn random_positions(length: Duration, count: u32, seed: u64) -> Vec<Duration> {
    let length_in_nanoseconds = u64::try_from(length.as_nanos()).unwrap_or(u64::MAX);
    let mut state = seed.max(1);
    (0..count)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            Duration::from_nanos(state.checked_rem(length_in_nanoseconds).unwrap_or(0))
        })
        .collect()
}

pub fn sweep(length: Duration, seconds: u32) -> Vec<DragRequest> {
    let requests = seconds.saturating_mul(DRAG_REQUESTS_A_SECOND);
    (0..requests)
        .map(|number| DragRequest {
            after: Duration::from_secs(u64::from(number)) / DRAG_REQUESTS_A_SECOND,
            to: length.saturating_mul(number) / requests,
        })
        .collect()
}

fn sorted(times: &[Duration]) -> Vec<Duration> {
    let mut sorted = times.to_vec();
    sorted.sort_unstable();
    sorted
}

pub fn median(times: &[Duration]) -> Option<Duration> {
    let sorted = sorted(times);
    let upper_middle = sorted.len() / 2;
    let upper = sorted.get(upper_middle).copied()?;
    if sorted.len() % 2 == 1 {
        return Some(upper);
    }
    let lower = sorted.get(upper_middle.checked_sub(1)?).copied()?;
    Some(lower + upper.saturating_sub(lower) / 2)
}

pub fn percentile(times: &[Duration], percent: usize) -> Option<Duration> {
    let sorted = sorted(times);
    let last = sorted.len().checked_sub(1)?;
    let rank = sorted.len().saturating_mul(percent).div_ceil(100);
    sorted.get(rank.saturating_sub(1).min(last)).copied()
}

fn longest(times: &[Duration]) -> Option<Duration> {
    times.iter().max().copied()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thousandths(pub u64);

impl fmt::Display for Thousandths {
    fn fmt(&self, number: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(number, "{}.{:03}", self.0 / 1000, self.0 % 1000)
    }
}

fn rounded_thousandths(thousandths_times_whole: u128, whole: u128) -> Option<Thousandths> {
    let rounded = thousandths_times_whole
        .checked_add(whole / 2)?
        .checked_div(whole)?;
    u64::try_from(rounded).ok().map(Thousandths)
}

pub fn dropped_share_in_percent(shown: u64, dropped: u64) -> Option<Thousandths> {
    let due = u128::from(shown) + u128::from(dropped);
    rounded_thousandths(u128::from(dropped) * 100_000, due)
}

pub fn a_second(count: u64, over: Duration) -> Option<Thousandths> {
    rounded_thousandths(
        u128::from(count) * 1000 * NANOSECONDS_IN_A_SECOND,
        over.as_nanos(),
    )
}

pub fn distinct(frames: &[u64]) -> u64 {
    let mut different = frames.to_vec();
    different.sort_unstable();
    different.dedup();
    count_of(&different)
}

fn count_of<T>(counted: &[T]) -> u64 {
    u64::try_from(counted.len()).unwrap_or(u64::MAX)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Playing {
    pub shown: u64,
    pub dropped: u64,
    pub offsets: Vec<Duration>,
    pub from_the_first_to_the_last_frame: Duration,
}

impl Playing {
    pub fn from_reports(frames_dropped_before: u64, reports: &[Rendered]) -> Self {
        let played: Vec<(&Rendered, Option<Duration>)> = reports
            .iter()
            .filter_map(|rendered| match rendered.shown {
                Shown::Played { offset_from_sound } => Some((rendered, offset_from_sound)),
                Shown::Fetched => None,
            })
            .collect();
        let (Some((first, _)), Some((last, _))) = (played.first(), played.last()) else {
            return Self::default();
        };
        Self {
            shown: count_of(&played),
            dropped: last
                .frames_dropped_so_far
                .saturating_sub(frames_dropped_before),
            offsets: played.iter().filter_map(|(_, offset)| *offset).collect(),
            from_the_first_to_the_last_frame: last.seen_at.saturating_duration_since(first.seen_at),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Dragging {
    pub frames: Vec<u64>,
    pub lasted: Duration,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Measured {
    pub starts: Vec<Duration>,
    pub playing: Playing,
    pub seeks: Vec<Duration>,
    pub dragging: Dragging,
    pub seeks_before_a_start_or_playing: Vec<Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub figure: &'static str,
    pub value: String,
    pub unit: &'static str,
}

fn or_none(value: Option<String>) -> String {
    value.unwrap_or_else(|| "none".to_owned())
}

fn milliseconds(time: Option<Duration>) -> String {
    or_none(time.map(|time| format!("{:.1}", time.as_secs_f64() * 1000.0)))
}

fn thousandths(number: Option<Thousandths>) -> String {
    or_none(number.map(|number| number.to_string()))
}

impl Measured {
    pub fn rows(&self) -> Vec<Row> {
        let playing = &self.playing;
        let new_frames = distinct(&self.dragging.frames);
        [
            (
                "starting to play: starts measured",
                count_of(&self.starts).to_string(),
                "starts",
            ),
            (
                "starting to play: median",
                milliseconds(median(&self.starts)),
                "ms",
            ),
            (
                "starting to play: longest",
                milliseconds(longest(&self.starts)),
                "ms",
            ),
            ("playing: frames shown", playing.shown.to_string(), "frames"),
            (
                "playing: frames dropped",
                playing.dropped.to_string(),
                "frames",
            ),
            (
                "playing: dropped share",
                thousandths(dropped_share_in_percent(playing.shown, playing.dropped)),
                "%",
            ),
            (
                "playing: picture-to-sound offset, 99% of frames",
                milliseconds(percentile(&playing.offsets, 99)),
                "ms",
            ),
            (
                "playing: picture-to-sound offset, largest",
                milliseconds(longest(&playing.offsets)),
                "ms",
            ),
            (
                "playing: first to last frame shown",
                format!(
                    "{:.3}",
                    playing.from_the_first_to_the_last_frame.as_secs_f64()
                ),
                "s",
            ),
            (
                "seeking: seeks measured",
                count_of(&self.seeks).to_string(),
                "seeks",
            ),
            ("seeking: median", milliseconds(median(&self.seeks)), "ms"),
            (
                "seeking: 95th percentile",
                milliseconds(percentile(&self.seeks, 95)),
                "ms",
            ),
            ("seeking: longest", milliseconds(longest(&self.seeks)), "ms"),
            (
                "dragging: new frames rendered",
                new_frames.to_string(),
                "frames",
            ),
            (
                "dragging: new frames a second",
                thousandths(a_second(new_frames, self.dragging.lasted)),
                "frames/s",
            ),
            (
                "before a start or playing: seeks made",
                count_of(&self.seeks_before_a_start_or_playing).to_string(),
                "seeks",
            ),
            (
                "before a start or playing: longest seek",
                milliseconds(longest(&self.seeks_before_a_start_or_playing)),
                "ms",
            ),
        ]
        .into_iter()
        .map(|(figure, value, unit)| Row {
            figure,
            value,
            unit,
        })
        .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub recording: PathBuf,
    pub decoding: Decoding,
    pub options: Options,
    pub measured: Measured,
}

impl fmt::Display for Report {
    fn fmt(&self, table: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            table,
            "measured: file=\"{}\" hardware_decoding={} play_seconds={} starts={} seeks={} \
             drag_seconds={}\n{:<48}{:>12}  unit",
            self.recording.display(),
            match self.decoding {
                Decoding::Software => "off",
                Decoding::Hardware => "on",
            },
            self.options.play_seconds,
            self.options.starts,
            self.options.seeks,
            self.options.drag_seconds,
            "figure",
            "value"
        )?;
        self.measured.rows().iter().try_for_each(|row| {
            write!(table, "\n{:<48}{:>12}  {}", row.figure, row.value, row.unit)
        })
    }
}

pub trait Controls {
    type Failure;

    fn seek(&self, to: Duration) -> Result<(), Self::Failure>;
    fn play(&self) -> Result<(), Self::Failure>;
    fn pause(&self) -> Result<(), Self::Failure>;
    fn close(&self) -> Result<(), Self::Failure>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patience {
    pub for_the_window_to_settle: Duration,
    pub for_a_frame: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Seek(Duration),
    Play(Duration),
}

impl fmt::Display for Request {
    fn fmt(&self, words: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Seek(to) => write!(words, "a seek to {to:?}"),
            Self::Play(from) => write!(words, "Play at {from:?}"),
        }
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error<F> {
    #[error("the window could not be driven: {0}")]
    Controls(F),
    #[error("no frame was rendered within {waited:?} of {after}")]
    NothingRendered { after: Request, waited: Duration },
    #[error("the window was closed before the measuring was done")]
    CutShort,
}

pub fn drive<C>(
    plan: &Plan,
    controls: &C,
    reports: &Receiver<Rendered>,
    patience: Patience,
) -> Result<Measured, Error<C::Failure>>
where
    C: Controls,
    C::Failure: fmt::Display,
{
    let driver = Driver {
        controls,
        reports,
        patience,
    };
    let measured = driver.measured(plan);
    if matches!(measured, Err(Error::CutShort)) {
        return measured;
    }
    match (measured, controls.close()) {
        (measured, Ok(())) => measured,
        (Ok(_), Err(unclosed)) => Err(Error::Controls(unclosed)),
        (Err(failure), Err(unclosed)) => {
            eprintln!("the window could also not be told to close: {unclosed}");
            Err(failure)
        }
    }
}

struct Driver<'a, C> {
    controls: &'a C,
    reports: &'a Receiver<Rendered>,
    patience: Patience,
}

impl<C: Controls> Driver<'_, C> {
    fn measured(&self, plan: &Plan) -> Result<Measured, Error<C::Failure>> {
        self.rendered_until(Instant::now() + self.patience.for_the_window_to_settle)?;
        let (mut seeks_before, starts): (Vec<Duration>, Vec<Duration>) =
            self.starts(&plan.starts)?.into_iter().unzip();
        let (seek_before_playing, playing) = self.playing(plan.play_from, plan.play_for)?;
        seeks_before.extend(seek_before_playing);
        Ok(Measured {
            starts,
            playing,
            seeks: self.seeks(&plan.seeks)?,
            dragging: self.dragging(&plan.drag, plan.drag_lasts)?,
            seeks_before_a_start_or_playing: seeks_before,
        })
    }

    fn starts(
        &self,
        positions: &[Duration],
    ) -> Result<Vec<(Duration, Duration)>, Error<C::Failure>> {
        positions
            .iter()
            .map(|&position| {
                let (sought_at, fetched) = self.sought(position)?;
                let asked_at = Instant::now();
                self.controls.play().map_err(Error::Controls)?;
                let first = self.next_rendered(was_played, Request::Play(position))?;
                self.controls.pause().map_err(Error::Controls)?;
                Ok((
                    fetched.seen_at.saturating_duration_since(sought_at),
                    first.seen_at.saturating_duration_since(asked_at),
                ))
            })
            .collect()
    }

    fn playing(
        &self,
        from: Duration,
        lasting: Duration,
    ) -> Result<(Option<Duration>, Playing), Error<C::Failure>> {
        if lasting.is_zero() {
            return Ok((None, Playing::default()));
        }
        let (sought_at, fetched) = self.sought(from)?;
        let asked_at = Instant::now();
        self.controls.play().map_err(Error::Controls)?;
        let rendered = self.rendered_until(asked_at + lasting)?;
        self.controls.pause().map_err(Error::Controls)?;
        Ok((
            Some(fetched.seen_at.saturating_duration_since(sought_at)),
            Playing::from_reports(fetched.frames_dropped_so_far, &rendered),
        ))
    }

    fn seeks(&self, positions: &[Duration]) -> Result<Vec<Duration>, Error<C::Failure>> {
        positions
            .iter()
            .map(|&position| {
                let (asked_at, fetched) = self.sought(position)?;
                Ok(fetched.seen_at.saturating_duration_since(asked_at))
            })
            .collect()
    }

    fn dragging(
        &self,
        requests: &[DragRequest],
        lasting: Duration,
    ) -> Result<Dragging, Error<C::Failure>> {
        if requests.is_empty() {
            return Ok(Dragging::default());
        }
        let began = Instant::now();
        let ended = began + lasting;
        let mut rendered = Vec::new();
        for request in requests {
            rendered.extend(self.rendered_until(began + request.after)?);
            self.controls.seek(request.to).map_err(Error::Controls)?;
        }
        rendered.extend(self.rendered_until(ended)?);
        Ok(Dragging {
            frames: rendered
                .iter()
                .filter(|rendered| !was_played(rendered.shown))
                .filter(|rendered| (began..=ended).contains(&rendered.seen_at))
                .map(|rendered| rendered.frame)
                .collect(),
            lasted: lasting,
        })
    }

    fn sought(&self, position: Duration) -> Result<(Instant, Rendered), Error<C::Failure>> {
        let asked_at = Instant::now();
        self.controls.seek(position).map_err(Error::Controls)?;
        let fetched = self.next_rendered(|shown| !was_played(shown), Request::Seek(position))?;
        Ok((asked_at, fetched))
    }

    fn next_rendered(
        &self,
        wanted: impl Fn(Shown) -> bool,
        after: Request,
    ) -> Result<Rendered, Error<C::Failure>> {
        let give_up_at = Instant::now() + self.patience.for_a_frame;
        loop {
            let left = give_up_at.saturating_duration_since(Instant::now());
            match self.reports.recv_timeout(left) {
                Ok(rendered) if wanted(rendered.shown) => return Ok(rendered),
                Ok(_rendered_for_something_asked_earlier) => {}
                Err(RecvTimeoutError::Timeout) => {
                    return Err(Error::NothingRendered {
                        after,
                        waited: self.patience.for_a_frame,
                    });
                }
                Err(RecvTimeoutError::Disconnected) => return Err(Error::CutShort),
            }
        }
    }

    fn rendered_until(&self, moment: Instant) -> Result<Vec<Rendered>, Error<C::Failure>> {
        let mut rendered = Vec::new();
        loop {
            let left = moment.saturating_duration_since(Instant::now());
            match self.reports.recv_timeout(left) {
                Ok(report) => rendered.push(report),
                Err(RecvTimeoutError::Timeout) => return Ok(rendered),
                Err(RecvTimeoutError::Disconnected) => return Err(Error::CutShort),
            }
        }
    }
}

fn was_played(shown: Shown) -> bool {
    matches!(shown, Shown::Played { .. })
}

#[cfg(test)]
mod tests {
    use super::{
        Controls, DragRequest, Dragging, Error, Measured, Options, Patience, Plan, Playing, Report,
        Request, Row, Thousandths, a_second, distinct, drive, dropped_share_in_percent, median,
        percentile, random_positions, spread_positions, sweep,
    };
    use crate::coordinator::{Rendered, Shown};
    use rc_tools::ffmpeg::Decoding;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::sync::mpsc::{self, Receiver, SyncSender};
    use std::thread;
    use std::time::{Duration, Instant};

    const REPORTS_HELD: usize = 64;
    const PATIENT: Patience = Patience {
        for_the_window_to_settle: Duration::ZERO,
        for_a_frame: Duration::from_secs(5),
    };
    const IMPATIENT: Patience = Patience {
        for_the_window_to_settle: Duration::ZERO,
        for_a_frame: Duration::from_millis(200),
    };
    const A_SLOW_STEP_OF_THE_TEST_ITSELF: Duration = Duration::from_millis(400);

    fn milliseconds(times: &[u64]) -> Vec<Duration> {
        times.iter().copied().map(Duration::from_millis).collect()
    }

    fn seconds(time: u64) -> Duration {
        Duration::from_secs(time)
    }

    fn frame_at(position: Duration) -> u64 {
        u64::try_from(position.as_millis()).unwrap()
    }

    #[test]
    fn positions_to_start_at_are_spread_evenly_and_keep_off_both_ends() {
        assert_eq!(
            spread_positions(seconds(100), 4),
            [seconds(20), seconds(40), seconds(60), seconds(80)]
        );
        assert_eq!(spread_positions(seconds(100), 1), [seconds(50)]);
        assert_eq!(spread_positions(seconds(100), 0), []);
    }

    #[test]
    fn positions_to_seek_to_are_the_same_every_time_and_lie_all_over_the_recording() {
        let length = seconds(6_845);

        let positions = random_positions(length, 50, 7);

        assert_eq!(positions.len(), 50);
        assert_eq!(positions, random_positions(length, 50, 7));
        assert!(positions.iter().all(|position| *position < length));
        let in_quarter = |quarter: u32| {
            positions
                .iter()
                .filter(|position| {
                    **position >= length * quarter / 4 && **position < length * (quarter + 1) / 4
                })
                .count()
        };
        for quarter in 0..4 {
            assert!(
                in_quarter(quarter) >= 5,
                "only {} of {positions:?} lie in quarter {quarter}",
                in_quarter(quarter)
            );
        }
        let mut different = positions.clone();
        different.sort_unstable();
        different.dedup();
        assert_eq!(different.len(), 50);
    }

    #[test]
    fn another_seed_gives_other_positions_and_a_recording_without_length_only_its_beginning() {
        assert_ne!(
            random_positions(seconds(6_845), 5, 7),
            random_positions(seconds(6_845), 5, 8)
        );
        assert_eq!(random_positions(Duration::ZERO, 3, 7), [Duration::ZERO; 3]);
        assert_eq!(random_positions(seconds(60), 0, 7), []);
    }

    #[test]
    fn a_drag_asks_60_times_a_second_and_sweeps_steadily_across_the_recording() {
        let requests = sweep(seconds(120), 2);

        assert_eq!(requests.len(), 120);
        assert_eq!(
            requests[..3],
            [
                DragRequest {
                    after: Duration::ZERO,
                    to: Duration::ZERO,
                },
                DragRequest {
                    after: Duration::from_nanos(16_666_666),
                    to: seconds(1),
                },
                DragRequest {
                    after: Duration::from_nanos(33_333_333),
                    to: seconds(2),
                },
            ]
        );
        assert_eq!(
            requests[119],
            DragRequest {
                after: Duration::from_nanos(1_983_333_333),
                to: seconds(119),
            }
        );
        assert_eq!(sweep(seconds(120), 0), []);
    }

    #[test]
    fn the_plan_holds_as_many_starts_seeks_and_seconds_as_were_asked_for() {
        let plan = Plan::for_recording(
            seconds(6_845),
            Options {
                play_seconds: 300,
                starts: 20,
                seeks: 50,
                drag_seconds: 10,
            },
        );

        assert_eq!(plan.starts, spread_positions(seconds(6_845), 20));
        assert_eq!(plan.play_from, Duration::ZERO);
        assert_eq!(plan.play_for, seconds(300));
        assert_eq!(plan.seeks.len(), 50);
        assert_eq!(
            plan.seeks,
            Plan::for_recording(seconds(6_845), Options::default()).seeks
        );
        assert_eq!(plan.drag, sweep(seconds(6_845), 10));
        assert_eq!(plan.drag.len(), 600);
        assert_eq!(plan.drag_lasts, seconds(10));
    }

    #[test]
    fn a_recording_shorter_than_the_playing_asked_for_is_played_for_its_own_length() {
        let plan = Plan::for_recording(seconds(60), Options::default());

        assert_eq!(plan.play_for, seconds(60));
    }

    #[test]
    fn parts_asked_for_zero_times_are_planned_empty() {
        let plan = Plan::for_recording(
            seconds(60),
            Options {
                play_seconds: 0,
                starts: 0,
                seeks: 0,
                drag_seconds: 0,
            },
        );

        assert_eq!(plan, Plan::default());
    }

    #[test]
    fn the_median_is_the_middle_time_or_halfway_between_the_two_middle_ones() {
        assert_eq!(
            median(&milliseconds(&[400, 100, 300, 900, 200])),
            Some(Duration::from_millis(300))
        );
        assert_eq!(
            median(&milliseconds(&[400, 100, 300, 200])),
            Some(Duration::from_millis(250))
        );
        assert_eq!(median(&milliseconds(&[7])), Some(Duration::from_millis(7)));
        assert_eq!(median(&[]), None);
    }

    #[test]
    fn a_percentile_is_the_smallest_time_that_so_many_percent_do_not_exceed() {
        let one_to_fifty: Vec<u64> = (1..=50).rev().collect();
        let one_to_two_hundred: Vec<u64> = (1..=200).collect();

        assert_eq!(
            percentile(&milliseconds(&one_to_fifty), 95),
            Some(Duration::from_millis(48))
        );
        assert_eq!(
            percentile(&milliseconds(&one_to_two_hundred), 99),
            Some(Duration::from_millis(198))
        );
        assert_eq!(
            percentile(&milliseconds(&one_to_fifty), 100),
            Some(Duration::from_millis(50))
        );
        assert_eq!(
            percentile(&milliseconds(&[7]), 95),
            Some(Duration::from_millis(7))
        );
        assert_eq!(
            percentile(&milliseconds(&[7, 9]), 0),
            Some(Duration::from_millis(7))
        );
        assert_eq!(percentile(&[], 95), None);
    }

    #[test]
    fn the_dropped_share_is_dropped_frames_in_a_hundred_frames_due() {
        assert_eq!(dropped_share_in_percent(99, 1), Some(Thousandths(1_000)));
        assert_eq!(dropped_share_in_percent(17_990, 10), Some(Thousandths(56)));
        assert_eq!(dropped_share_in_percent(8_990, 0), Some(Thousandths(0)));
        assert_eq!(dropped_share_in_percent(0, 3), Some(Thousandths(100_000)));
        assert_eq!(dropped_share_in_percent(0, 0), None);
        assert_eq!(
            dropped_share_in_percent(u64::MAX, u64::MAX),
            Some(Thousandths(50_000))
        );
    }

    #[test]
    fn frames_a_second_are_the_frames_over_the_time_they_took() {
        assert_eq!(a_second(42, seconds(10)), Some(Thousandths(4_200)));
        assert_eq!(
            a_second(10, Duration::from_millis(3_000)),
            Some(Thousandths(3_333))
        );
        assert_eq!(a_second(0, seconds(10)), Some(Thousandths(0)));
        assert_eq!(a_second(5, Duration::ZERO), None);
    }

    #[test]
    fn thousandths_are_written_with_three_decimals() {
        assert_eq!(Thousandths(4_200).to_string(), "4.200");
        assert_eq!(Thousandths(56).to_string(), "0.056");
        assert_eq!(Thousandths(100_000).to_string(), "100.000");
    }

    #[test]
    fn a_frame_rendered_twice_is_one_new_frame() {
        assert_eq!(distinct(&[10, 20, 20, 30, 10]), 3);
        assert_eq!(distinct(&[]), 0);
    }

    fn played(frame: u64, seen_at: Instant, offset: Option<u64>, dropped: u64) -> Rendered {
        Rendered {
            frame,
            shown: Shown::Played {
                offset_from_sound: offset.map(Duration::from_millis),
            },
            seen_at,
            frames_dropped_so_far: dropped,
        }
    }

    fn fetched(frame: u64, seen_at: Instant, dropped: u64) -> Rendered {
        Rendered {
            frame,
            shown: Shown::Fetched,
            seen_at,
            frames_dropped_so_far: dropped,
        }
    }

    #[test]
    fn playing_counts_the_frames_played_their_offsets_and_the_frames_dropped_meanwhile() {
        let began = Instant::now();
        let after = |milliseconds| began + Duration::from_millis(milliseconds);
        let reports = [
            played(0, after(10), Some(4), 5),
            played(1, after(27), None, 5),
            fetched(900, after(30), 5),
            played(4, after(77), Some(9), 7),
        ];

        assert_eq!(
            Playing::from_reports(5, &reports),
            Playing {
                shown: 3,
                dropped: 2,
                offsets: milliseconds(&[4, 9]),
                from_the_first_to_the_last_frame: Duration::from_millis(67),
            }
        );
    }

    #[test]
    fn playing_that_showed_nothing_counts_nothing() {
        assert_eq!(Playing::from_reports(5, &[]), Playing::default());
        assert_eq!(
            Playing::from_reports(5, &[fetched(900, Instant::now(), 9)]),
            Playing::default()
        );
    }

    fn measured_on_a_good_day() -> Measured {
        Measured {
            starts: milliseconds(&[300, 280, 260, 310]),
            playing: Playing {
                shown: 17_990,
                dropped: 10,
                offsets: milliseconds(&[4, 5, 6, 40]),
                from_the_first_to_the_last_frame: Duration::from_millis(299_950),
            },
            seeks: milliseconds(&[250, 240, 600, 260, 255]),
            dragging: Dragging {
                frames: vec![10, 20, 20, 30],
                lasted: seconds(3),
            },
            seeks_before_a_start_or_playing: milliseconds(&[4_800, 270, 265, 280, 275]),
        }
    }

    #[test]
    fn every_figure_is_a_row_with_its_unit() {
        let rows: Vec<(&str, String, &str)> = measured_on_a_good_day()
            .rows()
            .into_iter()
            .map(
                |Row {
                     figure,
                     value,
                     unit,
                 }| (figure, value, unit),
            )
            .collect();

        assert_eq!(
            rows,
            [
                (
                    "starting to play: starts measured",
                    "4".to_owned(),
                    "starts"
                ),
                ("starting to play: median", "290.0".to_owned(), "ms"),
                ("starting to play: longest", "310.0".to_owned(), "ms"),
                ("playing: frames shown", "17990".to_owned(), "frames"),
                ("playing: frames dropped", "10".to_owned(), "frames"),
                ("playing: dropped share", "0.056".to_owned(), "%"),
                (
                    "playing: picture-to-sound offset, 99% of frames",
                    "40.0".to_owned(),
                    "ms"
                ),
                (
                    "playing: picture-to-sound offset, largest",
                    "40.0".to_owned(),
                    "ms"
                ),
                (
                    "playing: first to last frame shown",
                    "299.950".to_owned(),
                    "s"
                ),
                ("seeking: seeks measured", "5".to_owned(), "seeks"),
                ("seeking: median", "255.0".to_owned(), "ms"),
                ("seeking: 95th percentile", "600.0".to_owned(), "ms"),
                ("seeking: longest", "600.0".to_owned(), "ms"),
                ("dragging: new frames rendered", "3".to_owned(), "frames"),
                (
                    "dragging: new frames a second",
                    "1.000".to_owned(),
                    "frames/s"
                ),
                (
                    "before a start or playing: seeks made",
                    "5".to_owned(),
                    "seeks"
                ),
                (
                    "before a start or playing: longest seek",
                    "4800.0".to_owned(),
                    "ms"
                ),
            ]
        );
    }

    #[test]
    fn a_figure_nothing_was_measured_for_says_none() {
        let values: Vec<String> = Measured::default()
            .rows()
            .into_iter()
            .map(|row| row.value)
            .collect();

        assert_eq!(
            values,
            [
                "0", "none", "none", "0", "0", "none", "none", "none", "0.000", "0", "none",
                "none", "none", "0", "none", "0", "none"
            ]
        );
    }

    #[test]
    fn the_report_names_the_file_the_decoding_and_the_options_above_a_table_of_the_figures() {
        let report = Report {
            recording: PathBuf::from("E:/clips/a clip.mp4"),
            decoding: Decoding::Hardware,
            options: Options {
                play_seconds: 10,
                starts: 3,
                seeks: 5,
                drag_seconds: 3,
            },
            measured: measured_on_a_good_day(),
        };

        let written = report.to_string();
        let lines: Vec<&str> = written.lines().collect();

        assert_eq!(
            lines[0],
            "measured: file=\"E:/clips/a clip.mp4\" hardware_decoding=on play_seconds=10 starts=3 \
             seeks=5 drag_seconds=3"
        );
        assert_eq!(
            lines[1],
            "figure                                                 value  unit"
        );
        assert_eq!(
            lines[2],
            "starting to play: starts measured                          4  starts"
        );
        assert_eq!(
            lines[8],
            "playing: picture-to-sound offset, 99% of frames         40.0  ms"
        );
        assert_eq!(
            lines[16],
            "dragging: new frames a second                          1.000  frames/s"
        );
        assert_eq!(
            lines[18],
            "before a start or playing: longest seek               4800.0  ms"
        );
        assert_eq!(lines.len(), 19);
        assert!(!written.ends_with('\n'));
    }

    #[test]
    fn a_report_of_software_decoding_says_hardware_decoding_is_off() {
        let report = Report {
            recording: PathBuf::from("clip.mp4"),
            decoding: Decoding::Software,
            options: Options::default(),
            measured: Measured::default(),
        };

        assert!(
            report.to_string().starts_with(
                "measured: file=\"clip.mp4\" hardware_decoding=off play_seconds=300 starts=20 \
                 seeks=50 drag_seconds=10\n"
            ),
            "{report}"
        );
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Call {
        Seek(Duration),
        Play,
        Pause,
        Close,
    }

    struct Scripted {
        calls: RefCell<Vec<(Call, Instant)>>,
        reports: Option<SyncSender<Rendered>>,
        a_fetch_takes: Duration,
        frames_dropped_before: u64,
        stale_frame_before_each_fetch: bool,
        fetches_nothing: bool,
        played_on_play: Vec<(Duration, Option<u64>, u64)>,
        seek_failure: Option<&'static str>,
        close_failure: Option<&'static str>,
    }

    impl Scripted {
        fn window() -> (Self, Receiver<Rendered>) {
            let (reports, reported) = mpsc::sync_channel(REPORTS_HELD);
            let window = Self {
                calls: RefCell::default(),
                reports: Some(reports),
                a_fetch_takes: Duration::ZERO,
                frames_dropped_before: 0,
                stale_frame_before_each_fetch: false,
                fetches_nothing: false,
                played_on_play: vec![(Duration::ZERO, Some(0), 0)],
                seek_failure: None,
                close_failure: None,
            };
            (window, reported)
        }

        fn called(&self, call: Call) {
            self.calls.borrow_mut().push((call, Instant::now()));
        }

        fn calls(&self) -> Vec<Call> {
            self.calls
                .borrow()
                .iter()
                .map(|(call, _at)| *call)
                .collect()
        }

        fn time_between_calls(&self, earlier: usize, later: usize) -> Duration {
            let calls = self.calls.borrow();
            calls[later].1.duration_since(calls[earlier].1)
        }

        fn report(&self, rendered: Rendered) {
            if let Some(reports) = &self.reports {
                reports.try_send(rendered).unwrap();
            }
        }
    }

    impl Controls for Scripted {
        type Failure = &'static str;

        fn seek(&self, to: Duration) -> Result<(), Self::Failure> {
            self.called(Call::Seek(to));
            if let Some(failure) = self.seek_failure {
                return Err(failure);
            }
            if self.stale_frame_before_each_fetch {
                self.report(played(0, Instant::now(), None, self.frames_dropped_before));
            }
            if !self.fetches_nothing {
                self.report(fetched(
                    frame_at(to),
                    Instant::now() + self.a_fetch_takes,
                    self.frames_dropped_before,
                ));
            }
            Ok(())
        }

        fn play(&self) -> Result<(), Self::Failure> {
            self.called(Call::Play);
            let now = Instant::now();
            for (frame, (after, offset, dropped)) in (0..).zip(&self.played_on_play) {
                self.report(played(frame, now + *after, *offset, *dropped));
            }
            Ok(())
        }

        fn pause(&self) -> Result<(), Self::Failure> {
            self.called(Call::Pause);
            Ok(())
        }

        fn close(&self) -> Result<(), Self::Failure> {
            self.called(Call::Close);
            self.close_failure.map_or(Ok(()), Err)
        }
    }

    fn starting_at(starts: &[u64]) -> Plan {
        Plan {
            starts: starts.iter().copied().map(seconds).collect(),
            ..Plan::default()
        }
    }

    fn seeking_to(seeks: &[u64]) -> Plan {
        Plan {
            seeks: seeks.iter().copied().map(seconds).collect(),
            ..Plan::default()
        }
    }

    fn assert_took_about(took: Duration, expected: Duration) {
        assert!(
            took >= expected && took < expected + A_SLOW_STEP_OF_THE_TEST_ITSELF,
            "took {took:?}, not about {expected:?}"
        );
    }

    #[test]
    fn nothing_planned_only_closes_the_window() {
        let (window, reports) = Scripted::window();

        let measured = drive(&Plan::default(), &window, &reports, PATIENT);

        assert_eq!(measured, Ok(Measured::default()));
        assert_eq!(window.calls(), [Call::Close]);
    }

    #[test]
    fn the_window_is_given_time_to_settle_before_the_first_command() {
        let (window, reports) = Scripted::window();
        let patient = Patience {
            for_the_window_to_settle: Duration::from_millis(60),
            for_a_frame: Duration::from_secs(5),
        };
        let began = Instant::now();

        drive(&seeking_to(&[1]), &window, &reports, patient).unwrap();

        let first_call_at = window.calls.borrow()[0].1;
        assert!(first_call_at.duration_since(began) >= Duration::from_millis(60));
    }

    #[test]
    fn each_start_seeks_there_and_plays_once_that_frame_is_rendered_then_pauses_at_the_first_frame_played()
     {
        let (window, reports) = Scripted::window();

        let measured = drive(&starting_at(&[10, 20]), &window, &reports, PATIENT).unwrap();

        assert_eq!(
            window.calls(),
            [
                Call::Seek(seconds(10)),
                Call::Play,
                Call::Pause,
                Call::Seek(seconds(20)),
                Call::Play,
                Call::Pause,
                Call::Close,
            ]
        );
        assert_eq!(measured.starts.len(), 2);
        assert_eq!(measured.seeks_before_a_start_or_playing.len(), 2);
        assert_eq!(measured.seeks, []);
    }

    #[test]
    fn a_start_takes_from_the_play_command_until_the_first_frame_played_was_seen_rendered() {
        let (mut window, reports) = Scripted::window();
        window.played_on_play = vec![
            (Duration::from_millis(250), Some(3), 0),
            (Duration::from_millis(267), Some(3), 0),
        ];

        let measured = drive(&starting_at(&[10]), &window, &reports, PATIENT).unwrap();

        assert_eq!(measured.starts.len(), 1);
        assert_took_about(measured.starts[0], Duration::from_millis(250));
    }

    #[test]
    fn the_seeks_before_each_start_and_before_playing_are_timed_apart_from_the_seeks_measured() {
        let (mut window, reports) = Scripted::window();
        window.a_fetch_takes = Duration::from_millis(120);
        let plan = Plan {
            starts: vec![seconds(10), seconds(20)],
            play_from: seconds(3),
            play_for: Duration::from_millis(20),
            ..Plan::default()
        };

        let measured = drive(&plan, &window, &reports, PATIENT).unwrap();

        assert_eq!(measured.seeks, []);
        assert_eq!(measured.seeks_before_a_start_or_playing.len(), 3);
        for took in measured.seeks_before_a_start_or_playing {
            assert_took_about(took, Duration::from_millis(120));
        }
    }

    #[test]
    fn a_frame_played_before_the_play_command_is_not_taken_for_the_first_frame_of_that_start() {
        let (mut window, reports) = Scripted::window();
        window.stale_frame_before_each_fetch = true;
        window.played_on_play = vec![(Duration::from_millis(250), Some(3), 0)];

        let measured = drive(&starting_at(&[10]), &window, &reports, PATIENT).unwrap();

        assert_took_about(measured.starts[0], Duration::from_millis(250));
    }

    #[test]
    fn a_seek_takes_from_its_request_until_its_frame_was_seen_rendered() {
        let (mut window, reports) = Scripted::window();
        window.a_fetch_takes = Duration::from_millis(120);
        window.stale_frame_before_each_fetch = true;

        let measured = drive(&seeking_to(&[5, 50, 30]), &window, &reports, PATIENT).unwrap();

        assert_eq!(
            window.calls(),
            [
                Call::Seek(seconds(5)),
                Call::Seek(seconds(50)),
                Call::Seek(seconds(30)),
                Call::Close,
            ]
        );
        assert_eq!(measured.seeks.len(), 3);
        for took in measured.seeks {
            assert_took_about(took, Duration::from_millis(120));
        }
    }

    struct SeeksAnsweredByAnotherThread(SyncSender<Duration>);

    impl Controls for SeeksAnsweredByAnotherThread {
        type Failure = &'static str;

        fn seek(&self, to: Duration) -> Result<(), Self::Failure> {
            self.0
                .try_send(to)
                .map_err(|_| "the answering thread is gone")
        }

        fn play(&self) -> Result<(), Self::Failure> {
            Ok(())
        }

        fn pause(&self) -> Result<(), Self::Failure> {
            Ok(())
        }

        fn close(&self) -> Result<(), Self::Failure> {
            Ok(())
        }
    }

    #[test]
    fn a_seek_is_only_asked_for_once_the_frame_of_the_one_before_was_rendered() {
        let (sought, seeks) = mpsc::sync_channel(REPORTS_HELD);
        let (reports, reported) = mpsc::sync_channel(REPORTS_HELD);
        let window = SeeksAnsweredByAnotherThread(sought);
        let rendering_takes = Duration::from_millis(40);

        let asked_meanwhile = thread::scope(|scope| {
            let renderer = scope.spawn(move || {
                let mut asked_meanwhile = Vec::new();
                while let Ok(to) = seeks.recv_timeout(Duration::from_secs(2)) {
                    asked_meanwhile.extend(seeks.recv_timeout(rendering_takes).ok());
                    if reports
                        .send(fetched(frame_at(to), Instant::now(), 0))
                        .is_err()
                    {
                        break;
                    }
                }
                asked_meanwhile
            });
            let measured = drive(&seeking_to(&[5, 50, 30]), &window, &reported, PATIENT);
            drop(window);
            assert_eq!(measured.map(|measured| measured.seeks.len()), Ok(3));
            renderer.join().unwrap()
        });

        assert_eq!(asked_meanwhile, []);
    }

    #[test]
    fn playing_seeks_to_its_beginning_plays_for_the_time_planned_and_counts_what_was_rendered() {
        let (mut window, reports) = Scripted::window();
        window.frames_dropped_before = 5;
        window.played_on_play = vec![
            (Duration::from_millis(1), Some(4), 5),
            (Duration::from_millis(2), Some(9), 5),
            (Duration::from_millis(3), Some(2), 7),
        ];
        let plan = Plan {
            play_from: seconds(3),
            play_for: Duration::from_millis(80),
            ..Plan::default()
        };

        let measured = drive(&plan, &window, &reports, PATIENT).unwrap();

        assert_eq!(
            window.calls(),
            [Call::Seek(seconds(3)), Call::Play, Call::Pause, Call::Close]
        );
        assert_took_about(window.time_between_calls(1, 2), Duration::from_millis(80));
        assert_eq!(
            measured.playing,
            Playing {
                shown: 3,
                dropped: 2,
                offsets: milliseconds(&[4, 9, 2]),
                from_the_first_to_the_last_frame: Duration::from_millis(2),
            }
        );
    }

    #[test]
    fn a_drag_asks_for_each_place_at_its_time_and_counts_the_frames_rendered_until_it_ends() {
        let (window, reports) = Scripted::window();
        let request = |after, to| DragRequest {
            after: Duration::from_millis(after),
            to: Duration::from_millis(to),
        };
        let plan = Plan {
            drag: vec![
                request(0, 100),
                request(20, 200),
                request(40, 200),
                request(60, 300),
            ],
            drag_lasts: Duration::from_millis(80),
            ..Plan::default()
        };
        let began = Instant::now();

        let measured = drive(&plan, &window, &reports, PATIENT).unwrap();

        let lasted = began.elapsed();
        assert_eq!(
            window.calls(),
            [
                Call::Seek(Duration::from_millis(100)),
                Call::Seek(Duration::from_millis(200)),
                Call::Seek(Duration::from_millis(200)),
                Call::Seek(Duration::from_millis(300)),
                Call::Close,
            ]
        );
        assert_took_about(window.time_between_calls(0, 3), Duration::from_millis(60));
        assert_took_about(lasted, Duration::from_millis(80));
        assert_eq!(
            measured.dragging,
            Dragging {
                frames: vec![100, 200, 200, 300],
                lasted: Duration::from_millis(80),
            }
        );
    }

    #[test]
    fn a_frame_rendered_only_after_the_drag_ended_is_not_counted() {
        let (mut window, reports) = Scripted::window();
        window.a_fetch_takes = Duration::from_millis(50);
        let request = |after, to| DragRequest {
            after: Duration::from_millis(after),
            to: Duration::from_millis(to),
        };
        let plan = Plan {
            drag: vec![request(0, 100), request(170, 200)],
            drag_lasts: Duration::from_millis(200),
            ..Plan::default()
        };

        let measured = drive(&plan, &window, &reports, PATIENT).unwrap();

        assert_eq!(measured.dragging.frames, [100]);
    }

    #[test]
    fn a_frame_that_is_never_rendered_ends_the_measuring_and_closes_the_window() {
        let (mut window, reports) = Scripted::window();
        window.fetches_nothing = true;
        let began = Instant::now();

        let measured = drive(&seeking_to(&[5, 50]), &window, &reports, IMPATIENT);

        assert_eq!(
            measured,
            Err(Error::NothingRendered {
                after: Request::Seek(seconds(5)),
                waited: Duration::from_millis(200),
            })
        );
        assert_took_about(began.elapsed(), Duration::from_millis(200));
        assert_eq!(window.calls(), [Call::Seek(seconds(5)), Call::Close]);
    }

    #[test]
    fn a_start_whose_first_frame_is_never_played_says_which_start_it_was() {
        let (mut window, reports) = Scripted::window();
        window.played_on_play = Vec::new();

        let measured = drive(&starting_at(&[10]), &window, &reports, IMPATIENT);

        assert_eq!(
            measured,
            Err(Error::NothingRendered {
                after: Request::Play(seconds(10)),
                waited: Duration::from_millis(200),
            })
        );
        assert_eq!(
            window.calls(),
            [Call::Seek(seconds(10)), Call::Play, Call::Close]
        );
    }

    #[test]
    fn a_window_that_is_already_closed_is_asked_nothing_and_is_not_closed_again() {
        let (mut window, reports) = Scripted::window();
        window.reports = None;
        let began = Instant::now();

        let measured = drive(&seeking_to(&[5, 50]), &window, &reports, PATIENT);

        assert_eq!(measured, Err(Error::CutShort));
        assert!(began.elapsed() < Duration::from_millis(200));
        assert_eq!(window.calls(), []);
    }

    struct TakingEveryCommand;

    impl Controls for TakingEveryCommand {
        type Failure = &'static str;

        fn seek(&self, _to: Duration) -> Result<(), Self::Failure> {
            Ok(())
        }

        fn play(&self) -> Result<(), Self::Failure> {
            Ok(())
        }

        fn pause(&self) -> Result<(), Self::Failure> {
            Ok(())
        }

        fn close(&self) -> Result<(), Self::Failure> {
            Ok(())
        }
    }

    #[test]
    fn a_window_closed_while_it_settles_or_plays_or_is_dragged_ends_the_measuring_at_once() {
        let playing = Plan {
            play_for: seconds(30),
            ..Plan::default()
        };
        let dragging = Plan {
            drag: sweep(seconds(60), 30),
            drag_lasts: seconds(30),
            ..Plan::default()
        };
        let settling = Patience {
            for_the_window_to_settle: seconds(30),
            for_a_frame: Duration::from_secs(5),
        };

        for (plan, patience) in [
            (playing, PATIENT),
            (dragging, PATIENT),
            (seeking_to(&[1]), settling),
        ] {
            let (reports, reported) = mpsc::sync_channel(REPORTS_HELD);
            reports.send(fetched(0, Instant::now(), 0)).unwrap();
            let began = Instant::now();

            let measured = thread::scope(|scope| {
                scope.spawn(move || {
                    thread::sleep(Duration::from_millis(50));
                    drop(reports);
                });
                drive(&plan, &TakingEveryCommand, &reported, patience)
            });

            assert_eq!(measured, Err(Error::CutShort), "{plan:?}");
            assert!(
                began.elapsed() < seconds(5),
                "{plan:?} went on for {:?}",
                began.elapsed()
            );
        }
    }

    #[test]
    fn a_window_that_cannot_be_driven_ends_the_measuring_and_is_still_asked_to_close() {
        let (mut window, reports) = Scripted::window();
        window.seek_failure = Some("the window is gone");

        let measured = drive(&seeking_to(&[5]), &window, &reports, PATIENT);

        assert_eq!(measured, Err(Error::Controls("the window is gone")));
        assert_eq!(window.calls(), [Call::Seek(seconds(5)), Call::Close]);
    }

    #[test]
    fn a_window_that_cannot_be_closed_after_the_measuring_is_a_failure() {
        let (mut window, reports) = Scripted::window();
        window.close_failure = Some("it will not close");

        let measured = drive(&seeking_to(&[5]), &window, &reports, PATIENT);

        assert_eq!(measured, Err(Error::Controls("it will not close")));
    }

    #[test]
    fn of_a_measuring_and_a_closing_that_both_fail_the_measuring_is_the_failure_told() {
        let (mut window, reports) = Scripted::window();
        window.seek_failure = Some("the window is gone");
        window.close_failure = Some("it will not close");

        let measured = drive(&seeking_to(&[5]), &window, &reports, PATIENT);

        assert_eq!(measured, Err(Error::Controls("the window is gone")));
    }

    #[test]
    fn what_was_asked_for_is_told_in_words() {
        assert_eq!(
            Error::<&str>::NothingRendered {
                after: Request::Seek(Duration::from_millis(12_500)),
                waited: seconds(30),
            }
            .to_string(),
            "no frame was rendered within 30s of a seek to 12.5s"
        );
        assert_eq!(
            Error::<&str>::NothingRendered {
                after: Request::Play(seconds(3)),
                waited: seconds(30),
            }
            .to_string(),
            "no frame was rendered within 30s of Play at 3s"
        );
    }
}
