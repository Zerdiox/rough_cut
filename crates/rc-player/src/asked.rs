use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Play,
    Pause,
    StepBack,
    StepForward,
    Seek { to: Duration, sought: Sought },
    DragClipEnd { clip: usize, to: Duration },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sought {
    WhileDragging,
    ToRestThere,
}
