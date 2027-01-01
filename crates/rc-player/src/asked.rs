use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Play {
        viewer_width: u32,
    },
    Pause,
    StepBack {
        viewer_width: u32,
    },
    StepForward {
        viewer_width: u32,
    },
    Seek {
        to: Duration,
        viewer_width: u32,
        sought: Sought,
    },
    DragClipEnd {
        clip: usize,
        to: Duration,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sought {
    WhileDragging,
    ToRestThere,
}
