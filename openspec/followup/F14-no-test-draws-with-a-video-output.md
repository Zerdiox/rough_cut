---
id: F14
title: No test draws a picture through libmpv's render path
found: 2027-01-01
source: turn-spike-into-app
capability: recording-playback
location: crates/rc-platform/src/mpv.rs, crates/rc-platform/src/opengl.rs, crates/roughcut/src/picture.rs
type: test-gap
size: M
---

## What
The tests that run the real libmpv do so without a video output, and the window's tests run
without a graphics context. Nothing automated creates the render context, lets libmpv draw into
the canvas or puts OpenGL's state aside and back.

## Why it matters
A fault in the one path that shows the picture is only found by opening the real window. The
order of calls is tested against fakes, which cannot see a wrong framebuffer or a state that was
not put back.

## Notes
- Found by the review agent on 2027-01-01 (finding 5 of its report).
- The only test in `opengl.rs` is of `Size::new`; the player without a window still starts with
  `vo=null`.
- A test would need an OpenGL context without a visible window, for example an off-screen one.
- Still safe by name only: the `Image` that `Canvas::image` hands out can be cloned and kept. The
  canvas can no longer be deleted by its user, so today nothing frees the texture under it before
  the window's context goes.
