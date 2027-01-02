---
id: F25
title: A recording that turns undecodable after its first frames still opens
found: 2027-01-02
source: steady-the-player
capability: recording-playback
location: crates/rc-player/src/coordinator.rs
type: bug
size: M
---

## What
Whether libmpv has a picture for a recording is asked once, when the recording's first restart
has landed. A recording whose first frames decode and whose later part does not is shown as open.
In the part that cannot be decoded, seeks land on the sound and not on a frame.

## Why it matters
On a generated sample whose decoder gave no frame at all, a frame step ended the whole process
with an access violation inside libmpv. If the same happens in the damaged part of a recording
that opened, RoughCut goes away without a word while Azzey steps through it.

## Notes
- The crash was seen 4 of 4 runs on the sample that is noise from its first byte, before that
  kind of file was refused at the open. On a sample that is noise only later, one step in the
  noisy part did not crash in the one run that tried it.
- A large file whose decoder gives no frame may take a while to be refused, because libmpv reads
  to the end of the video before it restarts. Not measured.
- libavcodec writes `no frame!` lines to stderr while such a file loads.
- A real damaged recording, such as one cut off by a crash of the recorder, would say more than
  the generated samples.
- A likely cause of the crash, read in the source of the pinned build on 2027-01-02 and not
  provoked: a frame step works out its target from `past_frames[num_past_frames - 1]`
  (`calculate_framestep_pts` in `player/playloop.c`), and that count is 0 after every seek until
  a frame is shown (`reset_video_state` in `player/video.c`). A step after a landing that gave no
  frame reads before the array; before the first frame ever the pointer is said to be null.
- The coordinator holds a step back while a seek is on its way (`take_a_step_that_waits`), but
  not after a landing without a frame. See `docs/libmpv.md`, section 6.
