use crate::coordinator::{Arrival, Frame};
use crate::worker::Worker;
use rc_player::timing::FrameRate;
use rc_tools::ffmpeg::{
    Decoding, PictureSize, RunningTool, Tools, read_until_full_or_end, single_frame_arguments,
    video_arguments,
};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::process::ExitStatus;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::time::Duration;

const QUEUED_FRAMES_BYTE_BUDGET: usize = 64 * 1024 * 1024;
const MOST_QUEUED_FRAMES: usize = 8;
const TOOL_NAME: &str = "the FFmpeg that decodes the picture";

pub fn queue_bound(frame_bytes: usize) -> usize {
    QUEUED_FRAMES_BYTE_BUDGET
        .checked_div(frame_bytes)
        .map_or(1, |frames| frames.clamp(1, MOST_QUEUED_FRAMES))
}

pub fn deliver_frames(
    pipe: &mut impl Read,
    picture: PictureSize,
    first_frame: u64,
    time_of: impl Fn(u64) -> Duration,
    frames: &SyncSender<io::Result<Frame>>,
) {
    for number in first_frame.. {
        let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(picture.width(), picture.height());
        let frame_bytes = pixels.make_mut_bytes();
        let delivery = match read_until_full_or_end(pipe, frame_bytes) {
            Ok(0) => return,
            Ok(filled) if filled == frame_bytes.len() => Ok(Frame {
                pixels,
                number,
                time: time_of(number),
            }),
            Ok(_part_of_a_frame) => Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Err(failure) => Err(failure),
        };
        let more_can_follow = delivery.is_ok();
        if frames.send(delivery).is_err() || !more_can_follow {
            return;
        }
    }
}

#[derive(Debug)]
pub struct VideoFeed {
    tool: RunningTool,
    frames: Receiver<io::Result<Frame>>,
    _reader: Worker,
    pipe_has_ended: bool,
}

impl VideoFeed {
    pub fn start(
        tools: &Tools,
        recording: &Path,
        first_frame: u64,
        picture: PictureSize,
        frame_rate: FrameRate,
        frame_bytes: usize,
        decoding: Decoding,
    ) -> io::Result<Self> {
        let from = frame_rate.seek_time_for_frame(first_frame);
        let arguments = video_arguments(recording, from, picture, decoding);
        Self::reading(
            tools,
            &arguments,
            first_frame,
            picture,
            frame_rate,
            frame_bytes,
        )
    }

    pub fn single_frame(
        tools: &Tools,
        recording: &Path,
        frame: u64,
        picture: PictureSize,
        frame_rate: FrameRate,
        frame_bytes: usize,
        decoding: Decoding,
    ) -> io::Result<Self> {
        let at = frame_rate.seek_time_for_frame(frame);
        let arguments = single_frame_arguments(recording, at, picture, decoding);
        Self::reading(tools, &arguments, frame, picture, frame_rate, frame_bytes)
    }

    fn reading(
        tools: &Tools,
        arguments: &[OsString],
        first_frame: u64,
        picture: PictureSize,
        frame_rate: FrameRate,
        frame_bytes: usize,
    ) -> io::Result<Self> {
        let (tool, mut pipe) = RunningTool::piping(TOOL_NAME, &tools.ffmpeg, arguments)?;
        let (delivered, frames) = mpsc::sync_channel(queue_bound(frame_bytes));
        let reader = Worker::spawn("frame reader", move || {
            let time_of = |frame| frame_rate.time_of_frame(frame);
            deliver_frames(&mut pipe, picture, first_frame, time_of, &delivered);
            Ok(())
        })?;
        Ok(Self {
            tool,
            frames,
            _reader: reader,
            pipe_has_ended: false,
        })
    }

    pub fn next_frame(&mut self) -> io::Result<Arrival> {
        match self.frames.try_recv() {
            Ok(delivery) => delivery.map(Arrival::Frame),
            Err(TryRecvError::Empty) => Ok(Arrival::NothingYet),
            Err(TryRecvError::Disconnected) => {
                self.pipe_has_ended = true;
                Ok(Arrival::Ended)
            }
        }
    }

    pub fn exit_status_if_ended(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.pipe_has_ended {
            self.tool.exit_status().map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn tool_name(&self) -> &'static str {
        self.tool.name()
    }
}

#[cfg(test)]
mod tests {
    use super::{deliver_frames, queue_bound};
    use crate::coordinator::Frame;
    use rc_tools::ffmpeg::PictureSize;
    use std::io::{self, Read};
    use std::sync::mpsc;
    use std::time::Duration;

    struct Broken;

    impl Read for Broken {
        fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    fn two_pixels() -> PictureSize {
        PictureSize::new(2, 1).unwrap()
    }

    fn delivered_from(pipe: impl Read) -> Vec<io::Result<Frame>> {
        delivered_from_frame(0, pipe)
    }

    fn delivered_from_frame(first_frame: u64, mut pipe: impl Read) -> Vec<io::Result<Frame>> {
        let (frames, delivered) = mpsc::sync_channel(8);
        deliver_frames(
            &mut pipe,
            two_pixels(),
            first_frame,
            Duration::from_secs,
            &frames,
        );
        drop(frames);
        delivered.iter().collect()
    }

    #[test]
    fn the_queue_holds_a_few_frames_within_its_byte_budget() {
        assert_eq!(queue_bound(960 * 540 * 4), 8);
        assert_eq!(queue_bound(1920 * 1080 * 4), 8);
        assert_eq!(queue_bound(3840 * 2160 * 4), 2);
    }

    #[test]
    fn the_queue_always_holds_one_frame() {
        assert_eq!(queue_bound(usize::MAX), 1);
        assert_eq!(queue_bound(0), 1);
    }

    #[test]
    fn each_whole_frame_from_the_pipe_is_delivered_with_its_time() {
        let pipe: &[u8] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

        let delivered = delivered_from(pipe);

        let frames: Vec<_> = delivered
            .iter()
            .map(|frame| frame.as_ref().unwrap())
            .map(|frame| (frame.pixels.as_bytes().to_vec(), frame.time))
            .collect();
        assert_eq!(
            frames,
            [
                (vec![1, 2, 3, 4, 5, 6, 7, 8], Duration::from_secs(0)),
                (vec![9, 10, 11, 12, 13, 14, 15, 16], Duration::from_secs(1)),
            ]
        );
    }

    #[test]
    fn frames_are_numbered_and_timed_from_the_first_one_asked_for() {
        let pipe: &[u8] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

        let delivered = delivered_from_frame(119, pipe);

        let frames: Vec<_> = delivered
            .iter()
            .map(|frame| frame.as_ref().unwrap())
            .map(|frame| (frame.number, frame.time))
            .collect();
        assert_eq!(
            frames,
            [
                (119, Duration::from_secs(119)),
                (120, Duration::from_secs(120)),
            ]
        );
    }

    #[test]
    fn a_pipe_that_ends_inside_a_frame_delivers_that_as_an_error() {
        let pipe: &[u8] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

        let delivered = delivered_from(pipe);

        assert_eq!(delivered.len(), 2);
        assert!(delivered[0].is_ok());
        assert_eq!(
            delivered[1].as_ref().unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn a_broken_pipe_delivers_its_error_and_nothing_more() {
        let delivered = delivered_from(Broken);

        assert_eq!(delivered.len(), 1);
        assert_eq!(
            delivered[0].as_ref().unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn delivery_ends_when_nobody_takes_the_frames() {
        let (frames, delivered) = mpsc::sync_channel(1);
        drop(delivered);
        let endless = io::repeat(7);

        deliver_frames(
            &mut { endless },
            two_pixels(),
            0,
            Duration::from_secs,
            &frames,
        );
    }
}
