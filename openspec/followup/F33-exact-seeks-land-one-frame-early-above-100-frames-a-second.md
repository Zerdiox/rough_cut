---
id: F33
title: Exact seeks land one frame early on recordings of more than 100 frames a second
found: 2027-01-02
source: conversation
capability: recording-playback
location: crates/rc-player/src/timing.rs:35
type: bug
size: S
---

## What
For an exact seek, libmpv shows the first frame whose time is at or after the time sought minus
5 ms (`video_output_image` in `player/video.c` of the pinned build). RoughCut aims half a frame
before the frame it wants (`seek_time_for_frame`). Above 100 frames a second half a frame is less
than 5 ms, so the frame before falls inside that margin and is the one shown.

## Why it matters
The spec says a click on the timeline shows the frame nearest that moment and that letting go
rests on the frame under the pointer. On a recording of 120 frames a second every such seek rests
one frame early. The picture and the time still agree with each other, so nothing looks broken;
the frame is simply not the one asked for.

## Notes
- Found on 2027-01-02 by the research for `docs/libmpv.md` (section 5). The arithmetic was checked
  in both sources. On a generated clip of 120 frames a second, run without a window, 6 of 6 exact
  seeks landed one frame early; at 30 and 60 frames a second none did.
- No test uses a recording of more than 60 frames a second: the numbered clip is 60.
- A step back has no margin (`hrseek_backstep`). A step forward has the 5 ms margin against a
  whole frame, so by the same arithmetic it would only go wrong above 200 frames a second.
- A fix has to aim closer to the frame than 5 ms and still early enough that rounding cannot land
  on the frame after. Not designed.
