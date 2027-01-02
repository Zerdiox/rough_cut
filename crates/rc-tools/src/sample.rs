use crate::ffmpeg::{PictureSize, Tools};
use crate::folder;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

const BLOCKS_IN_A_NUMBERED_FRAME: u32 = 16;
pub const NUMBERED_FRAMES: u64 = 3600;
pub const NUMBERED_FRAMES_BETWEEN_KEYFRAMES: u64 = 120;

pub const LAST_NUMBERED_FRAME: u64 = NUMBERED_FRAMES - 1;
pub const FRAMES_ASKED_FOR: usize = 200;
const FRAMES_AT_THE_ENDS_AND_AROUND_A_KEYFRAME: [u64; 7] = [
    0,
    1,
    119,
    120,
    121,
    LAST_NUMBERED_FRAME - 1,
    LAST_NUMBERED_FRAME,
];
const EVERY_SO_MANY_FRAMES_IS_STEPPED_FROM: usize = 5;

struct FixedSeedGenerator(u64);

impl FixedSeedGenerator {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

pub fn frames_to_ask_for() -> Vec<u64> {
    let mut generator = FixedSeedGenerator(0x5EED_0FA5_91CE);
    let mut frames = FRAMES_AT_THE_ENDS_AND_AROUND_A_KEYFRAME.to_vec();
    while frames.len() < FRAMES_ASKED_FOR {
        frames.push(generator.next() % NUMBERED_FRAMES);
    }
    frames
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Seek,
    StepForward,
    StepBack,
}

pub fn seek_then_step_forward_back_and_back(frame: u64) -> [(Asked, u64); 4] {
    let after_the_step_forward = (frame + 1).min(LAST_NUMBERED_FRAME);
    let after_one_step_back = after_the_step_forward.saturating_sub(1);
    [
        (Asked::Seek, frame),
        (Asked::StepForward, after_the_step_forward),
        (Asked::StepBack, after_one_step_back),
        (Asked::StepBack, after_one_step_back.saturating_sub(1)),
    ]
}

pub fn seeks_and_steps_to_ask_of_a_paused_player() -> Vec<Vec<(Asked, u64)>> {
    frames_to_ask_for()
        .iter()
        .enumerate()
        .map(|(place, &frame)| {
            let stepped_from = FRAMES_AT_THE_ENDS_AND_AROUND_A_KEYFRAME.contains(&frame)
                || place % EVERY_SO_MANY_FRAMES_IS_STEPPED_FROM == 0;
            if stepped_from {
                seek_then_step_forward_back_and_back(frame).to_vec()
            } else {
                vec![(Asked::Seek, frame)]
            }
        })
        .collect()
}

const NUMBERED_PATTERN: &str = "color=c=black:s=64x36:r=60:d=60,\
    geq=lum='255*bitand(floor(N/pow(2,floor(X*16/W))),1)':cb=128:cr=128,\
    scale=1920:1080:flags=neighbor";
const NUMBERED_SOUND: &str = "sine=frequency=440:sample_rate=48000:duration=60";

pub fn numbered_frames_clip() -> PathBuf {
    static GENERATED: OnceLock<PathBuf> = OnceLock::new();
    GENERATED
        .get_or_init(|| {
            let clip = folder().join("numbered-1080p60-3600-frames-keyframe-every-120.mp4");
            if !clip.exists() {
                let unfinished = clip.with_extension("unfinished.mp4");
                let made = Command::new(tools().ffmpeg)
                    .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"])
                    .args(["-f", "lavfi", "-i", NUMBERED_PATTERN])
                    .args(["-f", "lavfi", "-i", NUMBERED_SOUND])
                    .args([
                        "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p",
                    ])
                    .args(["-g", "120", "-keyint_min", "120", "-sc_threshold", "0"])
                    .args(["-c:a", "aac"])
                    .arg(&unfinished)
                    .output()
                    .expect(FFMPEG_IS_NEEDED);
                assert_succeeded(&made);
                fs::rename(&unfinished, &clip).unwrap();
            }
            clip
        })
        .clone()
}

pub fn probed(asked: &[&str], clip: &Path) -> String {
    let answered = Command::new(tools().ffprobe)
        .args(["-v", "error"])
        .args(asked)
        .arg(clip)
        .output()
        .expect(FFMPEG_IS_NEEDED);
    assert_succeeded(&answered);
    String::from_utf8(answered.stdout).unwrap()
}

const LIGHTEST_BLACK: u8 = 64;
const DARKEST_WHITE: u8 = 192;

pub fn frame_number_in(pixels: &[u8], picture: PictureSize) -> Option<u64> {
    let width = usize::try_from(picture.width()).ok()?;
    let middle_row = usize::try_from(picture.height() / 2).ok()?;
    let blocks = usize::try_from(BLOCKS_IN_A_NUMBERED_FRAME).ok()?;
    (0..blocks).try_fold(0, |number, block| {
        let middle_column = (2 * block + 1) * width / (2 * blocks);
        let pixel = (middle_row * width + middle_column) * 4;
        let colour = pixels.get(pixel..pixel + 3)?;
        if colour.iter().all(|level| *level >= DARKEST_WHITE) {
            Some(number | 1 << block)
        } else if colour.iter().all(|level| *level <= LIGHTEST_BLACK) {
            Some(number)
        } else {
            None
        }
    })
}

const FFMPEG_IS_NEEDED: &str = "this test needs FFmpeg: run `cargo xtask fetch-tools`, or set ROUGHCUT_TOOLS to the folder \
     holding ffmpeg.exe and ffprobe.exe";

pub fn tools() -> Tools {
    Tools::in_folder(&folder::in_development())
}

pub fn folder() -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join("test-samples");
    fs::create_dir_all(&folder).unwrap();
    folder
}

pub fn clip(name: &str, picture: PictureSize, frames_a_second: u32, seconds: u32) -> PathBuf {
    let clip = folder().join(format!("{name}.mp4"));
    let picture_source = format!(
        "testsrc2=size={}x{}:rate={frames_a_second}:duration={seconds}",
        picture.width(),
        picture.height()
    );
    let sound_source = format!("sine=frequency=440:sample_rate=48000:duration={seconds}");
    let made = Command::new(tools().ffmpeg)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"])
        .args(["-f", "lavfi", "-i", &picture_source])
        .args(["-f", "lavfi", "-i", &sound_source])
        .args(["-pix_fmt", "yuv420p"])
        .arg(&clip)
        .output()
        .expect(FFMPEG_IS_NEEDED);
    assert_succeeded(&made);
    clip
}

pub fn clip_whose_video_no_decoder_knows(name: &str) -> PathBuf {
    two_seconds_with_a_sound_that_plays(
        &format!("{name}.avi"),
        &["-c:v", "mpeg4", "-vtag", "ZZZZ", "-strict", "unofficial"],
        &["-c:a", "pcm_s16le"],
    )
}

pub fn clip_whose_video_is_noise_to_its_decoder(name: &str) -> PathBuf {
    two_seconds_with_a_sound_that_plays(
        &format!("{name}.mp4"),
        &["-c:v", "libx264", "-bsf:v", "noise=amount=1"],
        &["-c:a", "aac"],
    )
}

fn two_seconds_with_a_sound_that_plays(
    file_name: &str,
    video_coded_by: &[&str],
    sound_coded_by: &[&str],
) -> PathBuf {
    let clip = folder().join(file_name);
    let made = Command::new(tools().ffmpeg)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=30:duration=2",
        ])
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
        ])
        .args(["-pix_fmt", "yuv420p"])
        .args(video_coded_by)
        .args(sound_coded_by)
        .arg(&clip)
        .output()
        .expect(FFMPEG_IS_NEEDED);
    assert_succeeded(&made);
    clip
}

pub fn clip_red_on_the_left_blue_on_the_right_marked_as_turned(
    name: &str,
    stored: PictureSize,
) -> PathBuf {
    let clip = folder().join(format!("{name}.mp4"));
    let picture_source = format!(
        "color=red:size={}x{}:rate=30:duration=1,pad={}:{}:0:0:blue",
        stored.width() / 2,
        stored.height(),
        stored.width(),
        stored.height()
    );
    let made = Command::new(tools().ffmpeg)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"])
        .args(["-display_rotation", "90", "-noautorotate"])
        .args(["-f", "lavfi", "-i", &picture_source])
        .args(["-pix_fmt", "yuv420p"])
        .arg(&clip)
        .output()
        .expect(FFMPEG_IS_NEEDED);
    assert_succeeded(&made);
    clip
}

fn assert_succeeded(ran: &Output) {
    assert!(
        ran.status.success(),
        "FFmpeg failed: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
}

#[cfg(test)]
mod tests {
    use super::{
        Asked, BLOCKS_IN_A_NUMBERED_FRAME, LAST_NUMBERED_FRAME, NUMBERED_FRAMES,
        NUMBERED_FRAMES_BETWEEN_KEYFRAMES, frame_number_in, frames_to_ask_for,
        numbered_frames_clip, probed, seek_then_step_forward_back_and_back,
        seeks_and_steps_to_ask_of_a_paused_player,
    };
    use crate::ffmpeg::PictureSize;

    const BLACK: u8 = 0;
    const WHITE: u8 = 255;

    fn size(width: u32, height: u32) -> PictureSize {
        PictureSize::new(width, height).unwrap()
    }

    fn numbered(number: u64, picture: PictureSize, dark: u8, light: u8) -> Vec<u8> {
        let mut pixels = Vec::new();
        for _row in 0..picture.height() {
            for column in 0..picture.width() {
                let block = column * BLOCKS_IN_A_NUMBERED_FRAME / picture.width();
                let level = if number >> block & 1 == 1 {
                    light
                } else {
                    dark
                };
                pixels.extend([level, level, level, 255]);
            }
        }
        pixels
    }

    #[test]
    fn a_frame_number_is_read_back_from_its_blocks() {
        for picture in [
            size(936, 526),
            size(1920, 1080),
            size(250, 140),
            size(48, 2),
        ] {
            for number in [0, 1, 2, 119, 120, 3599, 0x8000, 0xFFFF] {
                assert_eq!(
                    frame_number_in(&numbered(number, picture, BLACK, WHITE), picture),
                    Some(number),
                    "frame {number} at {picture:?}"
                );
            }
        }
    }

    #[test]
    fn the_lowest_bit_is_the_block_on_the_left() {
        let picture = size(160, 2);
        let mut pixels = numbered(0, picture, BLACK, WHITE);
        for byte in &mut pixels[..10 * 4] {
            *byte = WHITE;
        }
        for byte in &mut pixels[160 * 4..170 * 4] {
            *byte = WHITE;
        }

        assert_eq!(frame_number_in(&pixels, picture), Some(1));
    }

    #[test]
    fn blocks_dulled_by_compression_are_still_read() {
        let picture = size(320, 180);

        assert_eq!(
            frame_number_in(&numbered(0b1010_0101, picture, 40, 215), picture),
            Some(0b1010_0101)
        );
    }

    #[test]
    fn a_picture_with_a_grey_block_carries_no_number() {
        let picture = size(320, 180);

        assert_eq!(
            frame_number_in(&numbered(5, picture, BLACK, 128), picture),
            None
        );
        assert_eq!(
            frame_number_in(&numbered(5, picture, 128, WHITE), picture),
            None
        );
    }

    #[test]
    fn a_picture_with_a_coloured_block_carries_no_number() {
        let picture = size(320, 180);
        let mut pixels = numbered(0, picture, BLACK, WHITE);
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[0] = WHITE;
        }

        assert_eq!(frame_number_in(&pixels, picture), None);
    }

    #[test]
    fn fewer_pixels_than_the_picture_has_carry_no_number() {
        let picture = size(320, 180);
        let pixels = numbered(5, picture, BLACK, WHITE);

        assert_eq!(frame_number_in(&pixels[..pixels.len() / 4], picture), None);
        assert_eq!(frame_number_in(&[], picture), None);
    }

    #[test]
    fn the_numbered_clip_is_1080p60_h264_with_sound() {
        let streams = probed(
            &[
                "-show_entries",
                "stream=codec_type,codec_name,width,height,r_frame_rate,avg_frame_rate",
                "-of",
                "csv=p=0",
            ],
            &numbered_frames_clip(),
        );

        let streams: Vec<&str> = streams.lines().collect();
        assert_eq!(streams.len(), 2, "{streams:?}");
        assert_eq!(streams[0], "h264,video,1920,1080,60/1,60/1");
        assert!(streams[1].ends_with(",audio,0/0,0/0"), "{streams:?}");
    }

    #[test]
    fn the_numbered_clip_has_3600_frames_and_a_keyframe_exactly_every_120() {
        let packets = probed(
            &[
                "-select_streams",
                "v:0",
                "-show_entries",
                "packet=pts,flags",
                "-of",
                "csv=p=0",
            ],
            &numbered_frames_clip(),
        );

        let mut shown_at_and_flags: Vec<(u64, &str)> = packets
            .lines()
            .map(|packet| packet.split_once(',').unwrap())
            .map(|(shown_at, flags)| (shown_at.parse().unwrap(), flags))
            .collect();
        shown_at_and_flags.sort_unstable();
        let keyframes: Vec<u64> = (0..)
            .zip(&shown_at_and_flags)
            .filter(|(_frame, (_shown_at, flags))| flags.contains('K'))
            .map(|(frame, _packet)| frame)
            .collect();
        let every_120th: Vec<u64> = (0..NUMBERED_FRAMES)
            .step_by(usize::try_from(NUMBERED_FRAMES_BETWEEN_KEYFRAMES).unwrap())
            .collect();
        assert_eq!(u64::try_from(shown_at_and_flags.len()), Ok(NUMBERED_FRAMES));
        assert_eq!(every_120th.len(), 30);
        assert_eq!(keyframes, every_120th);
    }

    #[test]
    fn the_frames_asked_for_are_200_within_the_clip_with_its_ends_and_a_keyframes_neighbours() {
        let frames = frames_to_ask_for();

        assert_eq!(frames.len(), 200);
        assert!(frames.iter().all(|frame| *frame <= LAST_NUMBERED_FRAME));
        for needed in [0, 119, 120, 121, 3599] {
            assert!(frames.contains(&needed), "frame {needed} is not asked for");
        }
        let mut different = frames.clone();
        different.sort_unstable();
        different.dedup();
        assert!(different.len() > 180, "only {} different", different.len());
        assert_eq!(frames, frames_to_ask_for());
    }

    #[test]
    fn stepping_from_the_first_and_the_last_frame_stays_inside_the_clip() {
        assert_eq!(
            seek_then_step_forward_back_and_back(0).map(|(_asked, expected)| expected),
            [0, 1, 0, 0]
        );
        assert_eq!(
            seek_then_step_forward_back_and_back(LAST_NUMBERED_FRAME)
                .map(|(_asked, expected)| expected),
            [
                LAST_NUMBERED_FRAME,
                LAST_NUMBERED_FRAME,
                LAST_NUMBERED_FRAME - 1,
                LAST_NUMBERED_FRAME - 2
            ]
        );
        assert_eq!(
            seek_then_step_forward_back_and_back(120).map(|(_asked, expected)| expected),
            [120, 121, 120, 119]
        );
    }

    #[test]
    fn every_frame_asked_for_is_sought_once_and_45_of_them_are_stepped_from() {
        let asked = seeks_and_steps_to_ask_of_a_paused_player();

        let sought: Vec<u64> = asked
            .iter()
            .map(|of_one_frame| {
                assert_eq!(of_one_frame[0].0, Asked::Seek);
                of_one_frame[0].1
            })
            .collect();
        assert_eq!(sought, frames_to_ask_for());
        let stepped_from: Vec<&Vec<(Asked, u64)>> = asked
            .iter()
            .filter(|of_one_frame| of_one_frame.len() > 1)
            .collect();
        assert_eq!(stepped_from.len(), 45);
        for of_one_frame in stepped_from {
            assert_eq!(
                of_one_frame.as_slice(),
                seek_then_step_forward_back_and_back(of_one_frame[0].1)
            );
        }
        for at_an_end_or_a_keyframe in [0, 1, 119, 120, 121, 3598, 3599] {
            assert!(
                asked
                    .iter()
                    .any(|of_one_frame| of_one_frame[0].1 == at_an_end_or_a_keyframe
                        && of_one_frame.len() == 4),
                "frame {at_an_end_or_a_keyframe} is not stepped from"
            );
        }
    }
}
