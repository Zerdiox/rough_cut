use super::commands::transport::Transport;
use crate::coordinator::{Command, Sought};
use std::fmt;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counted {
    received: Received,
    sent: Sent,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Received {
    play: u64,
    pause: u64,
    seek_resting: u64,
    seek_dragging: u64,
    step_forward: u64,
    step_back: u64,
    drag_clip_end: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Sent {
    pause_yes: u64,
    pause_no: u64,
    seek_exact: u64,
    seek_keyframes: u64,
    frame_step_forward: u64,
    frame_step_back: u64,
}

impl Counted {
    pub fn the_window_asked(&mut self, command: Command) {
        let received = &mut self.received;
        let counted = match command {
            Command::Play { .. } => &mut received.play,
            Command::Pause => &mut received.pause,
            Command::Seek {
                sought: Sought::ToRestThere,
                ..
            } => &mut received.seek_resting,
            Command::Seek {
                sought: Sought::WhileDragging,
                ..
            } => &mut received.seek_dragging,
            Command::StepForward { .. } => &mut received.step_forward,
            Command::StepBack { .. } => &mut received.step_back,
            Command::DragClipEnd { .. } => &mut received.drag_clip_end,
        };
        *counted += 1;
    }

    pub fn libmpv_took(&mut self, asked: Transport) {
        let sent = &mut self.sent;
        let counted = match asked {
            Transport::Pause => &mut sent.pause_yes,
            Transport::Play => &mut sent.pause_no,
            Transport::SeekExactly(_) => &mut sent.seek_exact,
            Transport::SeekFast(_) => &mut sent.seek_keyframes,
            Transport::StepForward => &mut sent.frame_step_forward,
            Transport::StepBack => &mut sent.frame_step_back,
        };
        *counted += 1;
    }
}

impl fmt::Display for Counted {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(line, "{} {}", self.received, self.sent)
    }
}

impl fmt::Display for Received {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            line,
            "received: play={} pause={} seek_resting={} seek_dragging={} step_forward={} \
             step_back={} drag_clip_end={}",
            self.play,
            self.pause,
            self.seek_resting,
            self.seek_dragging,
            self.step_forward,
            self.step_back,
            self.drag_clip_end
        )
    }
}

impl fmt::Display for Sent {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            line,
            "sent: pause_yes={} pause_no={} seek_exact={} seek_keyframes={} \
             frame_step_forward={} frame_step_back={}",
            self.pause_yes,
            self.pause_no,
            self.seek_exact,
            self.seek_keyframes,
            self.frame_step_forward,
            self.frame_step_back
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Counted;
    use crate::coordinator::{Command, Sought};
    use crate::mpv::commands::transport::Transport;
    use std::time::Duration;

    const NOTHING_RECEIVED: &str = "received: play=0 pause=0 seek_resting=0 seek_dragging=0 \
                                    step_forward=0 step_back=0 drag_clip_end=0";
    const NOTHING_SENT: &str = "sent: pause_yes=0 pause_no=0 seek_exact=0 seek_keyframes=0 \
                                frame_step_forward=0 frame_step_back=0";

    fn seek(sought: Sought) -> Command {
        Command::Seek {
            to: Duration::from_secs(7),
            viewer_width: 936,
            sought,
        }
    }

    fn after_the_window_asked(commands: &[Command]) -> String {
        let mut counted = Counted::default();
        for command in commands {
            counted.the_window_asked(*command);
        }
        counted.to_string()
    }

    fn after_libmpv_took(asked: &[Transport]) -> String {
        let mut counted = Counted::default();
        for asked in asked {
            counted.libmpv_took(*asked);
        }
        counted.to_string()
    }

    #[test]
    fn before_anything_happened_every_kind_is_told_with_nothing_counted() {
        assert_eq!(
            Counted::default().to_string(),
            format!("{NOTHING_RECEIVED} {NOTHING_SENT}")
        );
    }

    #[test]
    fn what_the_window_asked_is_counted_by_its_kind() {
        let asked = [
            Command::Play { viewer_width: 936 },
            Command::Pause,
            Command::Pause,
            seek(Sought::ToRestThere),
            seek(Sought::ToRestThere),
            seek(Sought::ToRestThere),
            seek(Sought::WhileDragging),
            seek(Sought::WhileDragging),
            seek(Sought::WhileDragging),
            seek(Sought::WhileDragging),
            Command::StepForward { viewer_width: 936 },
            Command::StepForward { viewer_width: 936 },
            Command::StepForward { viewer_width: 936 },
            Command::StepForward { viewer_width: 936 },
            Command::StepForward { viewer_width: 936 },
            Command::StepBack { viewer_width: 936 },
            Command::StepBack { viewer_width: 936 },
            Command::StepBack { viewer_width: 936 },
            Command::StepBack { viewer_width: 936 },
            Command::StepBack { viewer_width: 936 },
            Command::StepBack { viewer_width: 936 },
            Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(9),
            },
            Command::DragClipEnd {
                clip: 3,
                to: Duration::from_secs(9),
            },
            Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(8),
            },
            Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(7),
            },
            Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(6),
            },
            Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(5),
            },
            Command::DragClipEnd {
                clip: 0,
                to: Duration::from_secs(4),
            },
        ];

        assert_eq!(
            after_the_window_asked(&asked),
            format!(
                "received: play=1 pause=2 seek_resting=3 seek_dragging=4 step_forward=5 \
                 step_back=6 drag_clip_end=7 {NOTHING_SENT}"
            )
        );
    }

    #[test]
    fn what_libmpv_took_is_counted_by_the_command_it_was_sent() {
        let at = Duration::from_secs(7);
        let took = [
            Transport::Pause,
            Transport::Play,
            Transport::Play,
            Transport::SeekExactly(at),
            Transport::SeekExactly(at),
            Transport::SeekExactly(at),
            Transport::SeekFast(at),
            Transport::SeekFast(at),
            Transport::SeekFast(at),
            Transport::SeekFast(at),
            Transport::StepForward,
            Transport::StepForward,
            Transport::StepForward,
            Transport::StepForward,
            Transport::StepForward,
            Transport::StepBack,
            Transport::StepBack,
            Transport::StepBack,
            Transport::StepBack,
            Transport::StepBack,
            Transport::StepBack,
        ];

        assert_eq!(
            after_libmpv_took(&took),
            format!(
                "{NOTHING_RECEIVED} sent: pause_yes=1 pause_no=2 seek_exact=3 seek_keyframes=4 \
                 frame_step_forward=5 frame_step_back=6"
            )
        );
    }

    #[test]
    fn what_was_received_and_what_was_sent_are_counted_apart() {
        let mut counted = Counted::default();

        counted.the_window_asked(Command::StepBack { viewer_width: 936 });
        counted.libmpv_took(Transport::Pause);
        counted.libmpv_took(Transport::StepBack);

        assert_eq!(
            counted.to_string(),
            "received: play=0 pause=0 seek_resting=0 seek_dragging=0 step_forward=0 step_back=1 \
             drag_clip_end=0 sent: pause_yes=1 pause_no=0 seek_exact=0 seek_keyframes=0 \
             frame_step_forward=0 frame_step_back=1"
        );
    }
}
