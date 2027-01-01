use std::fmt;
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub struct Due<F> {
    pub newest: Option<F>,
    pub skipped: u64,
    pub waiting: Option<F>,
}

pub fn take_due<F>(
    frames: impl IntoIterator<Item = F>,
    time_of: impl Fn(&F) -> Duration,
    clock: Duration,
) -> Due<F> {
    let mut due = Due {
        newest: None,
        skipped: 0,
        waiting: None,
    };
    for frame in frames {
        if time_of(&frame) > clock {
            due.waiting = Some(frame);
            break;
        }
        if due.newest.replace(frame).is_some() {
            due.skipped += 1;
        }
    }
    due
}

#[derive(Debug, Default)]
pub struct Statistics {
    shown: u64,
    dropped: u64,
    offsets: Vec<Duration>,
    paused_seeks: Vec<Duration>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub shown: u64,
    pub dropped: u64,
    pub largest_offset: Option<Duration>,
    pub offset_99th_percentile: Option<Duration>,
    pub paused_seeks_shown: u64,
    pub median_paused_seek: Option<Duration>,
    pub longest_paused_seek: Option<Duration>,
}

impl Statistics {
    pub fn frame_shown(&mut self, offset_from_sound: Option<Duration>) {
        self.shown += 1;
        self.offsets.extend(offset_from_sound);
    }

    pub fn frames_dropped(&mut self, count: u64) {
        self.dropped += count;
    }

    pub fn dropped_so_far(&self) -> u64 {
        self.dropped
    }

    pub fn paused_seek_shown(&mut self, took: Duration) {
        self.paused_seeks.push(took);
    }

    pub fn summary(&mut self) -> Summary {
        self.offsets.sort_unstable();
        self.paused_seeks.sort_unstable();
        let rank_of_99th_percentile = (self.offsets.len() * 99).div_ceil(100);
        Summary {
            shown: self.shown,
            dropped: self.dropped,
            largest_offset: self.offsets.last().copied(),
            offset_99th_percentile: rank_of_99th_percentile
                .checked_sub(1)
                .and_then(|index| self.offsets.get(index))
                .copied(),
            paused_seeks_shown: u64::try_from(self.paused_seeks.len()).unwrap_or(u64::MAX),
            median_paused_seek: self.paused_seeks.get(self.paused_seeks.len() / 2).copied(),
            longest_paused_seek: self.paused_seeks.last().copied(),
        }
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            line,
            "playback summary: frames_shown={} frames_dropped={} largest_offset_ms={} p99_offset_ms={} \
             paused_seeks_shown={} median_paused_seek_ms={} longest_paused_seek_ms={}",
            self.shown,
            self.dropped,
            milliseconds(self.largest_offset),
            milliseconds(self.offset_99th_percentile),
            self.paused_seeks_shown,
            milliseconds(self.median_paused_seek),
            milliseconds(self.longest_paused_seek)
        )
    }
}

fn milliseconds(offset: Option<Duration>) -> String {
    offset.map_or_else(
        || "none".to_owned(),
        |offset| format!("{:.3}", offset.as_secs_f64() * 1000.0),
    )
}

#[cfg(test)]
mod tests {
    use super::{Due, Statistics, Summary, take_due};
    use std::cell::Cell;
    use std::time::Duration;

    fn milliseconds(times: &[u64]) -> Vec<Duration> {
        times.iter().copied().map(Duration::from_millis).collect()
    }

    fn due_of(times: &[u64], clock: u64) -> Due<Duration> {
        take_due(
            milliseconds(times),
            |time| *time,
            Duration::from_millis(clock),
        )
    }

    #[test]
    fn the_newest_frame_not_after_the_clock_is_due() {
        assert_eq!(
            due_of(&[0, 33, 67, 100], 70),
            Due {
                newest: Some(Duration::from_millis(67)),
                skipped: 2,
                waiting: Some(Duration::from_millis(100)),
            }
        );
    }

    #[test]
    fn a_frame_exactly_at_the_clock_is_due() {
        assert_eq!(
            due_of(&[33, 67], 33),
            Due {
                newest: Some(Duration::from_millis(33)),
                skipped: 0,
                waiting: Some(Duration::from_millis(67)),
            }
        );
    }

    #[test]
    fn a_frame_after_the_clock_waits() {
        assert_eq!(
            due_of(&[33, 67], 10),
            Due {
                newest: None,
                skipped: 0,
                waiting: Some(Duration::from_millis(33)),
            }
        );
    }

    #[test]
    fn when_every_frame_is_due_none_waits() {
        assert_eq!(
            due_of(&[0, 33], 500),
            Due {
                newest: Some(Duration::from_millis(33)),
                skipped: 1,
                waiting: None,
            }
        );
        assert_eq!(
            due_of(&[], 500),
            Due {
                newest: None,
                skipped: 0,
                waiting: None,
            }
        );
    }

    #[test]
    fn no_frame_is_taken_beyond_the_first_that_waits() {
        let taken = Cell::new(0);
        let counted = milliseconds(&[0, 33, 67, 100]).into_iter().inspect(|_| {
            taken.set(taken.get() + 1);
        });

        take_due(counted, |time| *time, Duration::from_millis(10));

        assert_eq!(taken.get(), 2);
    }

    #[test]
    fn nothing_shown_has_no_offsets() {
        assert_eq!(Statistics::default().summary(), Summary::default());
    }

    #[test]
    fn shown_and_dropped_frames_are_counted() {
        let mut statistics = Statistics::default();
        statistics.frame_shown(Some(Duration::from_millis(4)));
        statistics.frame_shown(None);
        statistics.frames_dropped(2);
        statistics.frames_dropped(1);

        let dropped_before_the_summary = statistics.dropped_so_far();
        let summary = statistics.summary();

        assert_eq!(summary.shown, 2);
        assert_eq!(summary.dropped, 3);
        assert_eq!(dropped_before_the_summary, 3);
    }

    #[test]
    fn the_largest_offset_and_the_99th_percentile_are_reported() {
        let mut statistics = Statistics::default();
        for offset in (1..=200).rev() {
            statistics.frame_shown(Some(Duration::from_millis(offset)));
        }

        let summary = statistics.summary();

        assert_eq!(summary.largest_offset, Some(Duration::from_millis(200)));
        assert_eq!(
            summary.offset_99th_percentile,
            Some(Duration::from_millis(198))
        );
    }

    #[test]
    fn paused_seeks_are_counted_with_their_median_and_longest_time() {
        let mut statistics = Statistics::default();
        for took in [400, 100, 300, 900, 200] {
            statistics.paused_seek_shown(Duration::from_millis(took));
        }

        let summary = statistics.summary();

        assert_eq!(summary.paused_seeks_shown, 5);
        assert_eq!(summary.median_paused_seek, Some(Duration::from_millis(300)));
        assert_eq!(
            summary.longest_paused_seek,
            Some(Duration::from_millis(900))
        );
        assert_eq!(summary.shown, 0);
    }

    #[test]
    fn the_median_of_an_even_number_of_paused_seeks_is_the_upper_middle_one() {
        let mut statistics = Statistics::default();
        for took in [400, 100, 300, 200] {
            statistics.paused_seek_shown(Duration::from_millis(took));
        }

        assert_eq!(
            statistics.summary().median_paused_seek,
            Some(Duration::from_millis(300))
        );
    }

    #[test]
    fn with_one_frame_the_99th_percentile_is_its_offset() {
        let mut statistics = Statistics::default();
        statistics.frame_shown(Some(Duration::from_millis(7)));

        assert_eq!(
            statistics.summary().offset_99th_percentile,
            Some(Duration::from_millis(7))
        );
    }

    #[test]
    fn the_summary_is_one_line_with_offsets_in_milliseconds() {
        let summary = Summary {
            shown: 1798,
            dropped: 2,
            largest_offset: Some(Duration::from_micros(14_250)),
            offset_99th_percentile: Some(Duration::from_millis(11)),
            paused_seeks_shown: 12,
            median_paused_seek: Some(Duration::from_micros(380_500)),
            longest_paused_seek: Some(Duration::from_millis(512)),
        };

        assert_eq!(
            summary.to_string(),
            "playback summary: frames_shown=1798 frames_dropped=2 largest_offset_ms=14.250 p99_offset_ms=11.000 \
             paused_seeks_shown=12 median_paused_seek_ms=380.500 longest_paused_seek_ms=512.000"
        );
    }

    #[test]
    fn a_summary_without_frames_says_there_are_no_offsets() {
        assert_eq!(
            Summary::default().to_string(),
            "playback summary: frames_shown=0 frames_dropped=0 largest_offset_ms=none p99_offset_ms=none \
             paused_seeks_shown=0 median_paused_seek_ms=none longest_paused_seek_ms=none"
        );
    }
}
