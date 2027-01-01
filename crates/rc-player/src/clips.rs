use std::time::Duration;

pub const CLIP_WITH_THE_DRAGGABLE_END: usize = 0;

#[cfg(any(test, feature = "test-support"))]
const MADE_UP_MARKERS: u32 = 60;
#[cfg(any(test, feature = "test-support"))]
const EVERY_SO_MANY_MARKERS_HAS_A_CLIP: usize = 3;
#[cfg(any(test, feature = "test-support"))]
const PARTS_OF_A_SLOT: u32 = 8;
#[cfg(any(test, feature = "test-support"))]
const MARKER_PLACES_IN_A_SLOT: [u32; 5] = [4, 2, 5, 3, 6];
#[cfg(any(test, feature = "test-support"))]
const COLOURS: [Colour; 5] = [
    Colour::Red,
    Colour::Orange,
    Colour::Green,
    Colour::Blue,
    Colour::Purple,
];
#[cfg(any(test, feature = "test-support"))]
const PARTS_BEFORE_AND_AFTER_THE_MARKER: [(u32, u32); 4] = [(1, 4), (2, 2), (3, 6), (2, 3)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colour {
    Red,
    Orange,
    Green,
    Blue,
    Purple,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marker {
    pub time: Duration,
    pub colour: Colour,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clip {
    pub marker: Duration,
    pub start: Duration,
    pub end: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

pub fn clamped_edge(edge: Edge, to: Duration, marker: Duration, length: Duration) -> Duration {
    let marker = marker.min(length);
    match edge {
        Edge::Start => to.min(marker),
        Edge::End => to.max(marker).min(length),
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Marks {
    length: Duration,
    markers: Vec<Marker>,
    clips: Vec<Clip>,
}

impl Marks {
    pub fn new(length: Duration, markers: Vec<Marker>, clips: Vec<Clip>) -> Self {
        Self {
            length,
            markers,
            clips,
        }
    }

    pub fn markers(&self) -> &[Marker] {
        &self.markers
    }

    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }

    pub fn drag_clip_end(&mut self, clip: usize, to: Duration) -> Option<Clip> {
        let dragged = self.clips.get_mut(clip)?;
        dragged.end = clamped_edge(Edge::End, to, dragged.marker, self.length);
        Some(*dragged)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Marks {
    pub fn made_up_for(length: Duration) -> Self {
        let slot = length / MADE_UP_MARKERS;
        let parts_of_a_slot = |parts: u32| slot.saturating_mul(parts) / PARTS_OF_A_SLOT;
        let markers: Vec<Marker> = (0..MADE_UP_MARKERS)
            .zip(MARKER_PLACES_IN_A_SLOT.iter().cycle())
            .zip(COLOURS.iter().cycle())
            .map(|((slot_number, place), colour)| Marker {
                time: slot
                    .saturating_mul(slot_number)
                    .saturating_add(parts_of_a_slot(*place)),
                colour: *colour,
            })
            .collect();
        let clips = markers
            .iter()
            .step_by(EVERY_SO_MANY_MARKERS_HAS_A_CLIP)
            .zip(PARTS_BEFORE_AND_AFTER_THE_MARKER.iter().cycle())
            .map(|(marker, (before, after))| {
                let start = marker.time.saturating_sub(parts_of_a_slot(*before));
                let end = marker.time.saturating_add(parts_of_a_slot(*after));
                Clip {
                    marker: marker.time,
                    start: clamped_edge(Edge::Start, start, marker.time, length),
                    end: clamped_edge(Edge::End, end, marker.time, length),
                }
            })
            .collect();
        Self::new(length, markers, clips)
    }
}

#[cfg(test)]
mod tests {
    use super::{CLIP_WITH_THE_DRAGGABLE_END, Clip, Colour, Edge, Marker, Marks, clamped_edge};
    use std::collections::HashSet;
    use std::time::Duration;

    const THE_RECORDING: Duration = Duration::from_millis(6_845_653);

    fn seconds(time: u64) -> Duration {
        Duration::from_secs(time)
    }

    fn a_minute_with_one_clip() -> Marks {
        let marker = Marker {
            time: seconds(15),
            colour: Colour::Red,
        };
        let clip = Clip {
            marker: seconds(15),
            start: seconds(10),
            end: seconds(20),
        };
        Marks::new(seconds(60), vec![marker], vec![clip])
    }

    #[test]
    fn an_end_edge_goes_where_it_is_dragged_between_its_marker_and_the_end() {
        assert_eq!(
            clamped_edge(Edge::End, seconds(25), seconds(15), seconds(60)),
            seconds(25)
        );
        assert_eq!(
            clamped_edge(Edge::End, seconds(15), seconds(15), seconds(60)),
            seconds(15)
        );
        assert_eq!(
            clamped_edge(Edge::End, seconds(60), seconds(15), seconds(60)),
            seconds(60)
        );
    }

    #[test]
    fn an_end_edge_does_not_go_before_its_marker() {
        assert_eq!(
            clamped_edge(Edge::End, seconds(14), seconds(15), seconds(60)),
            seconds(15)
        );
        assert_eq!(
            clamped_edge(Edge::End, Duration::ZERO, seconds(15), seconds(60)),
            seconds(15)
        );
    }

    #[test]
    fn an_end_edge_does_not_go_past_the_end_of_the_recording() {
        assert_eq!(
            clamped_edge(Edge::End, seconds(61), seconds(15), seconds(60)),
            seconds(60)
        );
        assert_eq!(
            clamped_edge(Edge::End, Duration::MAX, seconds(15), seconds(60)),
            seconds(60)
        );
    }

    #[test]
    fn a_start_edge_goes_where_it_is_dragged_between_the_beginning_and_its_marker() {
        assert_eq!(
            clamped_edge(Edge::Start, seconds(5), seconds(15), seconds(60)),
            seconds(5)
        );
        assert_eq!(
            clamped_edge(Edge::Start, Duration::ZERO, seconds(15), seconds(60)),
            Duration::ZERO
        );
        assert_eq!(
            clamped_edge(Edge::Start, seconds(15), seconds(15), seconds(60)),
            seconds(15)
        );
    }

    #[test]
    fn a_start_edge_does_not_pass_its_marker() {
        assert_eq!(
            clamped_edge(Edge::Start, seconds(16), seconds(15), seconds(60)),
            seconds(15)
        );
        assert_eq!(
            clamped_edge(Edge::Start, Duration::MAX, seconds(15), seconds(60)),
            seconds(15)
        );
    }

    #[test]
    fn in_a_recording_without_length_every_edge_is_at_zero() {
        for edge in [Edge::Start, Edge::End] {
            for to in [Duration::ZERO, seconds(1), Duration::MAX] {
                assert_eq!(
                    clamped_edge(edge, to, Duration::ZERO, Duration::ZERO),
                    Duration::ZERO
                );
            }
        }
    }

    #[test]
    fn no_edge_leaves_the_recording_even_around_a_marker_that_lies_past_its_end() {
        for edge in [Edge::Start, Edge::End] {
            for to in [Duration::ZERO, seconds(30), seconds(70), Duration::MAX] {
                let edge_at = clamped_edge(edge, to, seconds(90), seconds(60));
                assert!(edge_at <= seconds(60), "{edge:?} dragged to {to:?}");
            }
        }
        assert_eq!(
            clamped_edge(Edge::End, seconds(30), seconds(90), seconds(60)),
            seconds(60)
        );
    }

    #[test]
    fn the_made_up_marks_are_60_markers_and_20_clips() {
        let marks = Marks::made_up_for(THE_RECORDING);

        assert_eq!(marks.markers().len(), 60);
        assert_eq!(marks.clips().len(), 20);
    }

    #[test]
    fn the_made_up_markers_are_spread_over_the_whole_recording_in_order() {
        let marks = Marks::made_up_for(THE_RECORDING);
        let times: Vec<Duration> = marks.markers().iter().map(|marker| marker.time).collect();

        assert!(times.is_sorted_by(|earlier, later| earlier < later));
        assert!(times.iter().all(|time| *time < THE_RECORDING));
        for sixtieth in 0..60 {
            let from = THE_RECORDING * sixtieth / 60;
            let until = THE_RECORDING * (sixtieth + 1) / 60;
            let in_this_sixtieth = times
                .iter()
                .filter(|time| (from..until).contains(time))
                .count();
            assert_eq!(in_this_sixtieth, 1, "sixtieth {sixtieth}");
        }
    }

    #[test]
    fn the_made_up_markers_have_a_handful_of_colours() {
        let marks = Marks::made_up_for(THE_RECORDING);
        let colours: HashSet<String> = marks
            .markers()
            .iter()
            .map(|marker| format!("{:?}", marker.colour))
            .collect();

        assert_eq!(colours.len(), 5);
    }

    #[test]
    fn each_made_up_clip_is_a_window_around_a_marker_of_its_own() {
        let marks = Marks::made_up_for(THE_RECORDING);
        let marker_times: Vec<Duration> =
            marks.markers().iter().map(|marker| marker.time).collect();

        for clip in marks.clips() {
            assert!(marker_times.contains(&clip.marker), "{clip:?}");
            assert!(clip.start < clip.marker, "{clip:?}");
            assert!(clip.marker < clip.end, "{clip:?}");
            assert!(clip.end <= THE_RECORDING, "{clip:?}");
        }
        let different_markers: HashSet<Duration> =
            marks.clips().iter().map(|clip| clip.marker).collect();
        assert_eq!(different_markers.len(), 20);
    }

    #[test]
    fn the_made_up_clips_are_in_order_and_do_not_overlap_or_touch() {
        let marks = Marks::made_up_for(THE_RECORDING);

        assert_eq!(marks.clips().len(), 20);
        assert!(
            marks
                .clips()
                .is_sorted_by(|earlier, later| earlier.end < later.start)
        );
    }

    #[test]
    fn the_made_up_clips_are_spread_over_the_whole_recording() {
        let marks = Marks::made_up_for(THE_RECORDING);
        let clips = marks.clips();

        assert!(clips.first().unwrap().end < THE_RECORDING / 20);
        assert!(clips.last().unwrap().start > THE_RECORDING * 9 / 10);
    }

    #[test]
    fn the_made_up_marks_are_the_same_every_time() {
        let marks = Marks::made_up_for(THE_RECORDING);

        assert_eq!(marks, Marks::made_up_for(THE_RECORDING));
        assert_ne!(marks.markers(), Marks::made_up_for(seconds(60)).markers());
        assert_ne!(marks.clips(), Marks::made_up_for(seconds(60)).clips());
    }

    #[test]
    fn the_clip_with_the_draggable_end_is_the_first_one_around_the_first_marker() {
        let marks = Marks::made_up_for(seconds(4800));
        let first_marker = marks.markers().first().unwrap().time;

        assert_eq!(
            marks.clips().get(CLIP_WITH_THE_DRAGGABLE_END),
            Some(&Clip {
                marker: first_marker,
                start: seconds(30),
                end: seconds(80),
            })
        );
        assert_eq!(first_marker, seconds(40));
    }

    #[test]
    fn the_made_up_marks_of_a_recording_without_length_all_lie_at_zero() {
        let marks = Marks::made_up_for(Duration::ZERO);

        assert_eq!(marks.markers().len(), 60);
        assert_eq!(marks.clips().len(), 20);
        assert!(
            marks
                .markers()
                .iter()
                .all(|marker| marker.time == Duration::ZERO)
        );
        assert!(
            marks
                .clips()
                .iter()
                .all(|clip| clip.start == Duration::ZERO && clip.end == Duration::ZERO)
        );
    }

    #[test]
    fn the_made_up_marks_of_the_longest_recording_stay_inside_it() {
        let marks = Marks::made_up_for(Duration::MAX);

        assert_eq!(marks.clips().len(), 20);
        assert!(marks.clips().iter().all(|clip| clip.start <= clip.end));
    }

    #[test]
    fn dragging_a_clips_end_moves_only_that_end_and_gives_the_clip_as_it_is_now() {
        let mut marks = a_minute_with_one_clip();

        let dragged = marks.drag_clip_end(0, seconds(42));

        let moved = Clip {
            marker: seconds(15),
            start: seconds(10),
            end: seconds(42),
        };
        assert_eq!(dragged, Some(moved));
        assert_eq!(marks.clips(), [moved]);
    }

    #[test]
    fn a_clips_end_dragged_before_its_marker_stops_at_the_marker() {
        let mut marks = a_minute_with_one_clip();

        let dragged = marks.drag_clip_end(0, seconds(12));

        assert_eq!(dragged.map(|clip| clip.end), Some(seconds(15)));
    }

    #[test]
    fn a_clips_end_dragged_past_the_recording_stops_at_its_end() {
        let mut marks = a_minute_with_one_clip();

        let dragged = marks.drag_clip_end(0, seconds(75));

        assert_eq!(dragged.map(|clip| clip.end), Some(seconds(60)));
    }

    #[test]
    fn dragging_a_clip_that_is_not_there_changes_nothing() {
        let mut marks = a_minute_with_one_clip();

        assert_eq!(marks.drag_clip_end(1, seconds(42)), None);
        assert_eq!(marks, a_minute_with_one_clip());
    }
}
