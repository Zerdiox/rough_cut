---
id: F26
title: A window thread stuck inside libmpv never tells of the close
found: 2027-01-02
source: steady-the-player
capability: recording-playback
location: crates/roughcut/src/picture.rs:122
type: bug
size: M
---

## What
Both limits at close count from a moment the window's thread reaches: the watchdog from the close
being told, the wait for the coordinator from the window having stopped running. If the window's
thread is already stuck in a call into libmpv when the user closes, such as the render or the
report of a swap, the close is never told and neither limit starts.

## Why it matters
The spec says the window goes away at once and RoughCut has ended within 5 seconds of the close,
also when the player does not answer. In this case the window stays, not responding, until Windows
offers to end the program.

## Notes
- Read from the code, not seen in a run.
- This note said before that libmpv's `render.h` promises the draw calls never wait without a
  limit. The source of the pinned build does not bear that out (`video/out/vo_libmpv.c`, read on
  2027-01-02): `mpv_render_context_render` waits for its frame's display time with no timeout,
  and `mpv_render_context_free` waits for the core and the video output with no timeout. The
  200 ms limit in `flip_page` frees libmpv's own side, not the caller. How long `render` waits
  with the real video output was not run. See `docs/libmpv.md`, section 8.
- A watchdog that counts from a sign of life of the window's thread, in place of the telling of
  the close, would cover it. It also has to tell a stuck thread from one that is busy unpacking
  or opening the file chooser.
