use rc_player::timing::sound_position;
use std::hint;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const LONGEST_GUESS_PAST_A_READING: Duration = Duration::from_millis(50);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub frames_heard: u64,
    pub taken_at: Duration,
}

#[derive(Debug, Default)]
struct Slot {
    writes_begun_and_ended: AtomicU64,
    frames_heard: AtomicU64,
    taken_at_nanoseconds: AtomicU64,
}

#[derive(Debug)]
pub struct ReadingWriter(Arc<Slot>);

#[derive(Debug)]
pub struct ReadingReader(Arc<Slot>);

pub fn reading_slot() -> (ReadingWriter, ReadingReader) {
    let slot = Arc::new(Slot::default());
    (ReadingWriter(Arc::clone(&slot)), ReadingReader(slot))
}

impl ReadingWriter {
    pub fn write(&mut self, reading: Reading) {
        let taken_at = u64::try_from(reading.taken_at.as_nanos()).unwrap_or(u64::MAX);
        self.0.writes_begun_and_ended.fetch_add(1, Ordering::SeqCst);
        self.0
            .frames_heard
            .store(reading.frames_heard, Ordering::SeqCst);
        self.0
            .taken_at_nanoseconds
            .store(taken_at, Ordering::SeqCst);
        self.0.writes_begun_and_ended.fetch_add(1, Ordering::SeqCst);
    }
}

impl ReadingReader {
    pub fn newest(&self) -> Reading {
        loop {
            let before = self.0.writes_begun_and_ended.load(Ordering::SeqCst);
            let reading = Reading {
                frames_heard: self.0.frames_heard.load(Ordering::SeqCst),
                taken_at: Duration::from_nanos(self.0.taken_at_nanoseconds.load(Ordering::SeqCst)),
            };
            let after = self.0.writes_begun_and_ended.load(Ordering::SeqCst);
            let no_write_was_under_way = before.is_multiple_of(2) && after == before;
            if no_write_was_under_way {
                return reading;
            }
            hint::spin_loop();
        }
    }
}

#[derive(Debug)]
pub struct Clock {
    sample_rate: NonZeroU32,
    released_at: Option<Duration>,
    position: Duration,
}

impl Clock {
    pub fn held(sample_rate: NonZeroU32) -> Self {
        Self {
            sample_rate,
            released_at: None,
            position: Duration::ZERO,
        }
    }

    pub fn release(&mut self, now: Duration) {
        self.released_at = Some(now);
    }

    pub fn hold(&mut self, reading: Reading, now: Duration) {
        self.follow(reading, now);
        self.released_at = None;
    }

    pub fn position_at(&mut self, reading: Reading, now: Duration) -> Duration {
        self.follow(reading, now);
        self.position
    }

    fn follow(&mut self, reading: Reading, now: Duration) {
        let heard = sound_position(reading.frames_heard, self.sample_rate);
        let since_the_reading = if self.the_sound_was_moving_at(reading) {
            now.saturating_sub(reading.taken_at)
                .min(LONGEST_GUESS_PAST_A_READING)
        } else {
            Duration::ZERO
        };
        self.position = self.position.max(heard.saturating_add(since_the_reading));
    }

    fn the_sound_was_moving_at(&self, reading: Reading) -> bool {
        let something_was_heard = reading.frames_heard > 0;
        let taken_since_the_release = self
            .released_at
            .is_some_and(|released_at| reading.taken_at >= released_at);
        something_was_heard && taken_since_the_release
    }
}

#[cfg(test)]
mod tests {
    use super::{Clock, LONGEST_GUESS_PAST_A_READING, Reading, reading_slot};
    use std::num::NonZeroU32;
    use std::thread;
    use std::time::Duration;

    const FRAMES_A_SECOND: u64 = 48000;

    fn milliseconds(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    fn heard(sound: u64, taken_at: u64) -> Reading {
        Reading {
            frames_heard: sound * FRAMES_A_SECOND / 1000,
            taken_at: milliseconds(taken_at),
        }
    }

    fn held() -> Clock {
        Clock::held(NonZeroU32::new(48000).unwrap())
    }

    fn released_at(now: u64) -> Clock {
        let mut clock = held();
        clock.release(milliseconds(now));
        clock
    }

    #[test]
    fn the_newest_reading_is_the_one_written_last() {
        let (mut writer, reader) = reading_slot();
        assert_eq!(reader.newest(), Reading::default());

        writer.write(heard(1000, 5000));
        writer.write(heard(1010, 5010));

        assert_eq!(reader.newest(), heard(1010, 5010));
    }

    #[test]
    fn a_reading_is_never_read_half_written() {
        const WRITES: u64 = 2_000_000;
        let (mut writer, reader) = reading_slot();
        let writing = thread::spawn(move || {
            for count in 1..=WRITES {
                writer.write(Reading {
                    frames_heard: count,
                    taken_at: Duration::from_nanos(count),
                });
            }
        });

        loop {
            let reading = reader.newest();
            assert_eq!(Duration::from_nanos(reading.frames_heard), reading.taken_at);
            if reading.frames_heard == WRITES {
                break;
            }
        }
        writing.join().unwrap();
    }

    #[test]
    fn between_readings_the_clock_moves_with_the_time_since_the_newest_one() {
        let mut clock = released_at(4000);

        assert_eq!(
            clock.position_at(heard(1000, 5000), milliseconds(5000)),
            milliseconds(1000)
        );
        assert_eq!(
            clock.position_at(heard(1000, 5000), milliseconds(5004)),
            milliseconds(1004)
        );
        assert_eq!(
            clock.position_at(heard(1010, 5010), milliseconds(5013)),
            milliseconds(1013)
        );
    }

    #[test]
    fn the_clock_stops_a_little_past_a_reading_that_no_other_follows() {
        let mut clock = released_at(4000);

        let long_after = clock.position_at(heard(1000, 5000), milliseconds(9000));

        assert_eq!(
            long_after,
            milliseconds(1000) + LONGEST_GUESS_PAST_A_READING
        );
    }

    #[test]
    fn the_clock_never_goes_back() {
        let mut clock = released_at(4000);
        clock.position_at(heard(1000, 5000), milliseconds(5009));

        let after_a_reading_that_lags = clock.position_at(heard(1005, 5010), milliseconds(5010));

        assert_eq!(after_a_reading_that_lags, milliseconds(1009));
    }

    #[test]
    fn a_clock_that_was_never_released_stands_at_what_was_heard() {
        let mut clock = held();

        assert_eq!(
            clock.position_at(Reading::default(), milliseconds(3000)),
            Duration::ZERO
        );
        assert_eq!(
            clock.position_at(heard(1000, 5000), milliseconds(5004)),
            milliseconds(1000)
        );
    }

    #[test]
    fn the_clock_stands_still_until_the_first_sound_is_heard() {
        let mut clock = released_at(4000);

        let nothing_heard_yet = clock.position_at(heard(0, 4010), milliseconds(4015));

        assert_eq!(nothing_heard_yet, Duration::ZERO);
    }

    #[test]
    fn holding_stops_the_clock_where_the_sound_was() {
        let mut clock = released_at(4000);

        clock.hold(heard(1000, 5000), milliseconds(5004));

        assert_eq!(
            clock.position_at(heard(1000, 5000), milliseconds(5030)),
            milliseconds(1004)
        );
        assert_eq!(
            clock.position_at(heard(1000, 5000), milliseconds(9000)),
            milliseconds(1004)
        );
    }

    #[test]
    fn after_a_release_the_clock_waits_for_a_reading_taken_since() {
        let mut clock = released_at(4000);
        clock.hold(heard(1000, 5000), milliseconds(5004));

        clock.release(milliseconds(8000));

        assert_eq!(
            clock.position_at(heard(1000, 5000), milliseconds(8003)),
            milliseconds(1004)
        );
        assert_eq!(
            clock.position_at(heard(1004, 8010), milliseconds(8013)),
            milliseconds(1007)
        );
    }
}
