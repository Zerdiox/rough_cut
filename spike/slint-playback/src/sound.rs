use crate::clock::{Clock, Reading, ReadingReader, reading_slot};
use crate::ffmpeg::{RunningTool, SoundFormat, Tools, read_until_full_or_end, sound_arguments};
use crate::timing::sound_frames_in;
use crate::worker::Worker;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, OutputCallbackInfo, StreamInstant};
use rtrb::{Consumer, Producer, RingBuffer};
use std::io::{self, Read};
use std::num::{NonZeroU32, NonZeroUsize};
use std::path::Path;
use std::process::ExitStatus;
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::thread;
use std::time::Duration;

const SILENCE: f32 = 0.0;
const BYTES_IN_A_SAMPLE: usize = 4;
const SOUND_BLOCK_BYTES: usize = 16 * 1024;
const RING_FRACTION_OF_A_SECOND: u64 = 4;
const FAULTS_KEPT_AT_MOST: usize = 8;
const TIME_BETWEEN_LOOKS_AT_THE_RING: Duration = Duration::from_millis(5);
const TOOL_NAME: &str = "the FFmpeg that decodes the sound";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volume(f32);

impl Volume {
    pub const FULL: Self = Self(1.0);
    pub const SILENT: Self = Self(0.0);

    pub fn new(level: f32) -> Option<Self> {
        (0.0..=1.0).contains(&level).then_some(Self(level))
    }

    pub fn applied_to(self, sample: f32) -> f32 {
        let scaled = sample * self.0;
        if scaled.is_finite() { scaled } else { SILENCE }
    }
}

pub fn samples_from(bytes: &[u8], volume: Volume, samples: &mut Vec<f32>) {
    let (whole_samples, _stray_bytes) = bytes.as_chunks();
    samples.extend(
        whole_samples
            .iter()
            .map(|sample| volume.applied_to(f32::from_le_bytes(*sample))),
    );
}

pub fn play_from(ring: &mut Consumer<f32>, output: &mut [f32], channels: NonZeroUsize) -> u64 {
    let whole_frames = ring.slots().min(output.len()) / channels;
    let Some((played, silent)) = output.split_at_mut_checked(whole_frames * channels.get()) else {
        output.fill(SILENCE);
        return 0;
    };
    let frames_played = match ring.pop_entire_slice(played) {
        Ok(()) => u64::try_from(whole_frames).unwrap_or(u64::MAX),
        Err(_fewer_samples_than_promised) => {
            played.fill(SILENCE);
            0
        }
    };
    silent.fill(SILENCE);
    frames_played
}

pub fn heard_frames(handed_over: u64, until_heard: Duration, sample_rate: NonZeroU32) -> u64 {
    handed_over.saturating_sub(sound_frames_in(until_heard, sample_rate))
}

fn time_on_the_stream_clock(instant: StreamInstant) -> Duration {
    instant.saturating_duration_since(StreamInstant::ZERO)
}

pub fn pump(
    pipe: &mut impl Read,
    ring: &mut Producer<f32>,
    volume: Volume,
    channels: NonZeroUsize,
) -> io::Result<()> {
    let mut block = [0; SOUND_BLOCK_BYTES];
    let mut samples = Vec::with_capacity(SOUND_BLOCK_BYTES / BYTES_IN_A_SAMPLE);
    loop {
        let filled = read_until_full_or_end(pipe, &mut block)?;
        samples.clear();
        samples_from(block.get(..filled).unwrap_or(&block), volume, &mut samples);
        if hand_over(ring, &samples) == Device::Gone {
            return Ok(());
        }
        if filled < block.len() {
            wait_until_played(ring, channels);
            return Ok(());
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Device {
    Listening,
    Gone,
}

fn hand_over(ring: &mut Producer<f32>, mut samples: &[f32]) -> Device {
    while !samples.is_empty() {
        let (handed_over, left) = ring.push_partial_slice(samples);
        if handed_over.is_empty() {
            if ring.is_abandoned() {
                return Device::Gone;
            }
            thread::sleep(TIME_BETWEEN_LOOKS_AT_THE_RING);
        }
        samples = left;
    }
    Device::Listening
}

fn wait_until_played(ring: &Producer<f32>, channels: NonZeroUsize) {
    let a_whole_frame_is_left =
        |ring: &Producer<f32>| ring.buffer().capacity() - ring.slots() >= channels.get();
    while a_whole_frame_is_left(ring) && !ring.is_abandoned() {
        thread::sleep(TIME_BETWEEN_LOOKS_AT_THE_RING);
    }
}

pub fn stops_the_sound(fault: ErrorKind) -> bool {
    !matches!(
        fault,
        ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied
    )
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("there is no sound output device")]
    NoOutputDevice,
    #[error(
        "the sound output device asks for {channels} channels at {sample_rate} Hz, which cannot be played"
    )]
    FormatUnusable { sample_rate: u32, channels: u16 },
    #[error("the sound output failed: {0}")]
    Output(#[from] cpal::Error),
    #[error("the FFmpeg that decodes the sound could not be run: {0}")]
    Tool(#[from] io::Error),
}

pub struct SoundFeed {
    tool: RunningTool,
    output: cpal::Stream,
    reader: Worker,
    faults: Receiver<cpal::Error>,
    heard: ReadingReader,
    clock: Clock,
    started_at: Duration,
}

impl SoundFeed {
    pub fn start(
        tools: &Tools,
        recording: &Path,
        from: Duration,
        volume: Volume,
    ) -> Result<Self, Error> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(Error::NoOutputDevice)?;
        let device_format = device.default_output_config()?.config();
        let unusable = Error::FormatUnusable {
            sample_rate: device_format.sample_rate,
            channels: device_format.channels,
        };
        let (Some(sample_rate), Some(channels), Some(ring_size)) = (
            NonZeroU32::new(device_format.sample_rate),
            NonZeroUsize::new(usize::from(device_format.channels)),
            ring_size(device_format.sample_rate, device_format.channels),
        ) else {
            return Err(unusable);
        };
        let format = SoundFormat {
            sample_rate,
            channels: device_format.channels,
        };
        let arguments = sound_arguments(recording, from, format);
        let (tool, mut pipe) = RunningTool::piping(TOOL_NAME, &tools.ffmpeg, &arguments)?;
        let (mut written, mut ring) = RingBuffer::new(ring_size);
        let (fault_seen, faults) = mpsc::sync_channel(FAULTS_KEPT_AT_MOST);
        let (mut heard_by_the_device, heard) = reading_slot();
        let mut frames_handed_over = 0;
        let output = device.build_output_stream(
            device_format,
            move |output: &mut [f32], moment: &OutputCallbackInfo| {
                let timestamp = moment.timestamp();
                let until_heard = timestamp
                    .playback
                    .saturating_duration_since(timestamp.callback);
                heard_by_the_device.write(Reading {
                    frames_heard: heard_frames(frames_handed_over, until_heard, sample_rate),
                    taken_at: time_on_the_stream_clock(timestamp.callback),
                });
                frames_handed_over += play_from(&mut ring, output, channels);
            },
            move |fault| match fault_seen.try_send(fault) {
                Ok(()) => {}
                Err(TrySendError::Full(fault) | TrySendError::Disconnected(fault)) => {
                    eprintln!("a sound output fault could not be passed on: {fault}");
                }
            },
            None,
        )?;
        let reader = Worker::spawn("sound reader", move || {
            pump(&mut pipe, &mut written, volume, channels)
        })?;
        Ok(Self {
            tool,
            output,
            reader,
            faults,
            heard,
            clock: Clock::held(sample_rate),
            started_at: from,
        })
    }

    pub fn release(&mut self) -> Result<(), Error> {
        let before_the_sound_moves = self.now();
        self.output.play()?;
        self.clock.release(before_the_sound_moves);
        Ok(())
    }

    pub fn hold(&mut self) -> Result<(), Error> {
        self.output.pause()?;
        self.clock.hold(self.heard.newest(), self.now());
        Ok(())
    }

    pub fn position(&mut self) -> Duration {
        let since_the_start = self.clock.position_at(self.heard.newest(), self.now());
        self.started_at.saturating_add(since_the_start)
    }

    fn now(&self) -> Duration {
        time_on_the_stream_clock(self.output.now())
    }

    pub fn is_over(&self) -> bool {
        self.reader.has_finished()
    }

    pub fn fault(&self) -> Result<(), Error> {
        for fault in self.faults.try_iter() {
            if stops_the_sound(fault.kind()) {
                return Err(Error::Output(fault));
            }
            eprintln!("the sound output reported: {fault}");
        }
        Ok(())
    }

    pub fn exit_status_if_ended(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.is_over() {
            self.tool.exit_status().map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn tool_name(&self) -> &'static str {
        self.tool.name()
    }
}

fn ring_size(sample_rate: u32, channels: u16) -> Option<usize> {
    let samples_a_second = u64::from(sample_rate) * u64::from(channels);
    let size = usize::try_from(samples_a_second / RING_FRACTION_OF_A_SECOND).ok()?;
    (size > 0).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::{
        Volume, heard_frames, play_from, pump, samples_from, stops_the_sound,
        time_on_the_stream_clock,
    };
    use cpal::{ErrorKind, StreamInstant};
    use rtrb::{Consumer, RingBuffer};
    use std::io::{self, Read};
    use std::num::{NonZeroU32, NonZeroUsize};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    fn full() -> Volume {
        Volume(1.0)
    }

    fn stereo() -> NonZeroUsize {
        NonZeroUsize::new(2).unwrap()
    }

    fn bytes_of(samples: &[f32]) -> Vec<u8> {
        samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect()
    }

    fn played_while<T>(ring: &mut Consumer<f32>, pumping: &JoinHandle<T>) -> Vec<f32> {
        let mut played = Vec::new();
        loop {
            let pump_had_ended = pumping.is_finished();
            match ring.pop() {
                Ok(sample) => played.push(sample),
                Err(_nothing_left) if pump_had_ended => return played,
                Err(_nothing_yet) => thread::yield_now(),
            }
        }
    }

    struct Broken;

    impl Read for Broken {
        fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    #[test]
    fn a_volume_lies_between_silence_and_full() {
        assert_eq!(Volume::new(0.0), Some(Volume(0.0)));
        assert_eq!(Volume::new(0.0), Some(Volume::SILENT));
        assert_eq!(Volume::new(1.0), Some(Volume(1.0)));
        assert_eq!(Volume::new(1.1), None);
        assert_eq!(Volume::new(-0.1), None);
        assert_eq!(Volume::new(f32::NAN), None);
        assert_eq!(Volume::new(f32::INFINITY), None);
    }

    #[test]
    fn the_volume_scales_a_sample() {
        assert_eq!(Volume(0.5).applied_to(0.5).to_bits(), 0.25_f32.to_bits());
        assert_eq!(full().applied_to(-0.75).to_bits(), (-0.75_f32).to_bits());
    }

    #[test]
    fn no_volume_is_silence_whatever_the_sample() {
        for sample in [0.9, -0.9, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(Volume(0.0).applied_to(sample).abs().to_bits(), 0);
        }
    }

    #[test]
    fn a_sample_that_is_no_number_becomes_silence() {
        assert_eq!(full().applied_to(f32::NAN).to_bits(), 0);
        assert_eq!(full().applied_to(f32::INFINITY).to_bits(), 0);
    }

    #[test]
    fn samples_are_read_as_little_endian_floats_and_stray_bytes_left_out() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&1.0_f32.to_le_bytes());
        bytes.extend_from_slice(&(-0.5_f32).to_le_bytes());
        bytes.extend_from_slice(&[7, 7]);
        let mut samples = vec![0.125];

        samples_from(&bytes, Volume(0.5), &mut samples);

        assert_eq!(samples, [0.125, 0.5, -0.25]);
    }

    #[test]
    fn whole_frames_are_played_and_the_rest_is_silence() {
        let (mut written, mut ring) = RingBuffer::new(16);
        written
            .push_entire_slice(&[0.1, 0.2, 0.3, 0.4, 0.5])
            .unwrap();
        let mut output = [9.0; 8];

        let played = play_from(&mut ring, &mut output, stereo());

        assert_eq!(played, 2);
        assert_eq!(output, [0.1, 0.2, 0.3, 0.4, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(ring.slots(), 1);
    }

    #[test]
    fn no_more_is_played_than_the_device_asks_for() {
        let (mut written, mut ring) = RingBuffer::new(16);
        written
            .push_entire_slice(&[0.1, 0.2, 0.3, 0.4, 0.5, 0.6])
            .unwrap();
        let mut output = [9.0; 4];

        let played = play_from(&mut ring, &mut output, stereo());

        assert_eq!(played, 2);
        assert_eq!(output, [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(ring.slots(), 2);
    }

    #[test]
    fn an_empty_ring_plays_silence() {
        let (_written, mut ring) = RingBuffer::new(16);
        let mut output = [9.0; 4];

        let played = play_from(&mut ring, &mut output, stereo());

        assert_eq!(played, 0);
        assert_eq!(output, [0.0; 4]);
    }

    #[test]
    fn what_is_still_on_its_way_to_the_speaker_has_not_been_heard() {
        let rate = NonZeroU32::new(48000).unwrap();
        assert_eq!(heard_frames(48000, Duration::from_millis(10), rate), 47520);
        assert_eq!(heard_frames(100, Duration::from_millis(10), rate), 0);
    }

    #[test]
    fn a_moment_of_the_stream_is_the_time_since_its_clock_began() {
        assert_eq!(
            time_on_the_stream_clock(StreamInstant::from_millis(1500)),
            Duration::from_millis(1500)
        );
        assert_eq!(
            time_on_the_stream_clock(StreamInstant::ZERO),
            Duration::ZERO
        );
    }

    #[test]
    fn the_pump_hands_every_sample_over_through_a_small_ring_and_ends_once_all_is_played() {
        let samples: Vec<f32> = (0..1000_u16).map(f32::from).collect();
        let piped = bytes_of(&samples);
        let (mut written, mut ring) = RingBuffer::new(6);
        let pumping =
            thread::spawn(move || pump(&mut piped.as_slice(), &mut written, Volume(0.5), stereo()));

        let played = played_while(&mut ring, &pumping);
        pumping.join().unwrap().unwrap();

        let halved: Vec<f32> = samples.iter().map(|sample| sample * 0.5).collect();
        assert_eq!(played, halved);
    }

    #[test]
    fn the_pump_ends_when_the_device_is_gone_while_the_ring_is_full() {
        let piped = bytes_of(&[0.5; 1000]);
        let (mut written, ring) = RingBuffer::new(6);
        drop(ring);

        pump(&mut piped.as_slice(), &mut written, Volume::FULL, stereo()).unwrap();

        assert!(written.is_full());
    }

    #[test]
    fn the_pump_passes_on_the_error_of_a_broken_pipe() {
        let (mut written, _ring) = RingBuffer::new(6);

        let failure = pump(&mut Broken, &mut written, Volume::FULL, stereo()).unwrap_err();

        assert_eq!(failure.kind(), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn a_rerouted_or_late_device_does_not_stop_the_sound_but_a_lost_one_does() {
        assert!(!stops_the_sound(ErrorKind::DeviceChanged));
        assert!(!stops_the_sound(ErrorKind::Xrun));
        assert!(!stops_the_sound(ErrorKind::RealtimeDenied));
        assert!(stops_the_sound(ErrorKind::DeviceNotAvailable));
        assert!(stops_the_sound(ErrorKind::StreamInvalidated));
    }
}
