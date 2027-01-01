use std::time::Instant;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Stopped<P, W> {
    #[error("{0}")]
    Playback(P),
    #[error("the window could not be reached: {0}")]
    Window(W),
}

#[derive(Debug, Clone, Copy)]
pub struct Closing {
    pub served_until: Instant,
    pub all_let_go_at: Instant,
}
