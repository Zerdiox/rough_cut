use std::num::NonZeroU32;
use std::time::Duration;

const NANOSECONDS_IN_A_SECOND: u128 = 1_000_000_000;
const NANOSECONDS_IN_HALF_A_SECOND: u128 = NANOSECONDS_IN_A_SECOND / 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRate {
    frames: NonZeroU32,
    seconds: NonZeroU32,
}

impl FrameRate {
    pub fn new(frames: u32, seconds: u32) -> Option<Self> {
        Some(Self {
            frames: NonZeroU32::new(frames)?,
            seconds: NonZeroU32::new(seconds)?,
        })
    }

    pub fn parse(text: &str) -> Option<Self> {
        let (frames, seconds) = text.split_once('/')?;
        Self::new(frames.parse().ok()?, seconds.parse().ok()?)
    }

    pub fn equals(self, other: Self) -> bool {
        u64::from(self.frames.get()) * u64::from(other.seconds.get())
            == u64::from(other.frames.get()) * u64::from(self.seconds.get())
    }

    pub fn time_of_frame(self, frame: u64) -> Duration {
        self.time_of_half_frames(u128::from(frame) * 2)
    }

    pub fn seek_time_for_frame(self, frame: u64) -> Duration {
        self.time_of_half_frames((u128::from(frame) * 2).saturating_sub(1))
    }

    pub fn frame_nearest(self, time: Duration) -> u64 {
        let half_frames = time.as_nanos() * u128::from(self.frames.get())
            / (u128::from(self.seconds.get()) * NANOSECONDS_IN_HALF_A_SECOND);
        u64::try_from(half_frames.div_ceil(2)).unwrap_or(u64::MAX)
    }

    fn time_of_half_frames(self, half_frames: u128) -> Duration {
        time_of_nanoseconds(
            half_frames * u128::from(self.seconds.get()) * NANOSECONDS_IN_HALF_A_SECOND
                / u128::from(self.frames.get()),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
    pub frame_rate: FrameRate,
    pub last_frame: u64,
}

impl Timeline {
    pub fn frame_at(self, time: Duration) -> u64 {
        self.frame_rate.frame_nearest(time).min(self.last_frame)
    }
}

pub fn sound_position(frames_played: u64, sample_rate: NonZeroU32) -> Duration {
    time_of_nanoseconds(
        u128::from(frames_played) * NANOSECONDS_IN_A_SECOND / u128::from(sample_rate.get()),
    )
}

pub fn sound_frames_in(time: Duration, sample_rate: NonZeroU32) -> u64 {
    let frames = time.as_nanos() * u128::from(sample_rate.get()) / NANOSECONDS_IN_A_SECOND;
    u64::try_from(frames).unwrap_or(u64::MAX)
}

pub fn timecode(time: Duration) -> String {
    let milliseconds = time.as_millis();
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        milliseconds / 3_600_000,
        milliseconds / 60_000 % 60,
        milliseconds / 1000 % 60,
        milliseconds % 1000
    )
}

fn time_of_nanoseconds(nanoseconds: u128) -> Duration {
    let Ok(seconds) = u64::try_from(nanoseconds / NANOSECONDS_IN_A_SECOND) else {
        return Duration::MAX;
    };
    let Ok(rest) = u32::try_from(nanoseconds % NANOSECONDS_IN_A_SECOND) else {
        return Duration::MAX;
    };
    Duration::new(seconds, rest)
}

#[cfg(test)]
mod tests {
    use super::{FrameRate, sound_frames_in, sound_position, timecode};
    use std::num::NonZeroU32;
    use std::time::Duration;

    fn ntsc() -> FrameRate {
        FrameRate::new(30000, 1001).unwrap()
    }

    fn hertz(rate: u32) -> NonZeroU32 {
        NonZeroU32::new(rate).unwrap()
    }

    #[test]
    fn a_frame_rate_needs_frames_and_seconds() {
        assert_eq!(FrameRate::new(0, 0), None);
        assert_eq!(FrameRate::new(30, 0), None);
        assert_eq!(FrameRate::new(0, 1), None);
    }

    #[test]
    fn a_frame_rate_is_read_from_a_fraction() {
        assert_eq!(FrameRate::parse("30000/1001"), Some(ntsc()));
        assert_eq!(FrameRate::parse("0/0"), None);
        assert_eq!(FrameRate::parse("30"), None);
        assert_eq!(FrameRate::parse("a/b"), None);
    }

    #[test]
    fn frame_rates_are_equal_when_their_fractions_are() {
        let thirty = FrameRate::new(30, 1).unwrap();
        assert!(thirty.equals(FrameRate::new(60, 2).unwrap()));
        assert!(!thirty.equals(ntsc()));
    }

    #[test]
    fn frame_times_follow_the_rate_exactly() {
        assert_eq!(ntsc().time_of_frame(0), Duration::ZERO);
        assert_eq!(ntsc().time_of_frame(30000), Duration::from_secs(1001));
        assert_eq!(ntsc().time_of_frame(1), Duration::from_nanos(33_366_666));
    }

    #[test]
    fn a_frame_time_too_large_to_hold_is_the_largest_time() {
        let slow = FrameRate::new(1, u32::MAX).unwrap();
        assert_eq!(slow.time_of_frame(u64::MAX), Duration::MAX);
    }

    #[test]
    fn seeking_to_a_frame_aims_half_a_frame_early() {
        let thirty = FrameRate::new(30, 1).unwrap();
        assert_eq!(thirty.seek_time_for_frame(0), Duration::ZERO);
        assert_eq!(
            thirty.seek_time_for_frame(1),
            Duration::from_nanos(16_666_666)
        );
        assert_eq!(
            thirty.seek_time_for_frame(3),
            Duration::from_nanos(83_333_333)
        );
        assert_eq!(
            ntsc().seek_time_for_frame(60000),
            Duration::from_secs(2002) - Duration::from_nanos(16_683_334)
        );
    }

    #[test]
    fn the_frame_nearest_to_a_frames_own_time_is_that_frame() {
        let sixty = FrameRate::new(60, 1).unwrap();
        for frame in [0, 1, 2, 119, 120, 3599, 30000, 205_163] {
            assert_eq!(ntsc().frame_nearest(ntsc().time_of_frame(frame)), frame);
            assert_eq!(sixty.frame_nearest(sixty.time_of_frame(frame)), frame);
        }
    }

    #[test]
    fn a_time_between_two_frames_belongs_to_the_nearer_one() {
        let thirty = FrameRate::new(30, 1).unwrap();
        assert_eq!(thirty.frame_nearest(Duration::from_millis(16)), 0);
        assert_eq!(thirty.frame_nearest(Duration::from_millis(17)), 1);
        assert_eq!(thirty.frame_nearest(Duration::from_millis(49)), 1);
        assert_eq!(thirty.frame_nearest(Duration::from_millis(50)), 2);
        assert_eq!(thirty.frame_nearest(Duration::from_secs(60)), 1800);
    }

    #[test]
    fn a_time_too_late_to_number_its_frame_is_the_largest_frame() {
        let fast = FrameRate::new(u32::MAX, 1).unwrap();
        assert_eq!(fast.frame_nearest(Duration::MAX), u64::MAX);
    }

    #[test]
    fn the_sound_position_is_the_played_frames_over_the_sample_rate() {
        assert_eq!(sound_position(0, hertz(48000)), Duration::ZERO);
        assert_eq!(
            sound_position(72000, hertz(48000)),
            Duration::from_millis(1500)
        );
        assert_eq!(sound_position(44100, hertz(44100)), Duration::from_secs(1));
    }

    #[test]
    fn a_time_holds_as_many_sound_frames_as_the_sample_rate_gives() {
        assert_eq!(sound_frames_in(Duration::ZERO, hertz(48000)), 0);
        assert_eq!(
            sound_frames_in(Duration::from_millis(10), hertz(48000)),
            480
        );
        assert_eq!(sound_frames_in(Duration::MAX, hertz(48000)), u64::MAX);
    }

    #[test]
    fn a_timecode_shows_hours_minutes_seconds_and_milliseconds() {
        assert_eq!(timecode(Duration::ZERO), "00:00:00.000");
        assert_eq!(timecode(Duration::from_millis(3_723_045)), "01:02:03.045");
        assert_eq!(timecode(Duration::from_nanos(999_999_999)), "00:00:00.999");
        assert_eq!(timecode(Duration::from_hours(100)), "100:00:00.000");
    }
}
