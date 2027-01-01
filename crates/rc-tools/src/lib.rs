#![forbid(unsafe_code)]

pub mod ffmpeg;
pub mod probe;
#[cfg(any(test, feature = "test-support"))]
#[expect(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "these make and read the clips that tests play, and a test that cannot get its clip has to stop with the reason"
)]
pub mod sample;
