---
id: F10
title: Fix the libmpv player's open review findings in the app
found: 2027-01-01
source: spike-libmpv-playback
capability:
location: the libmpv player; in spike/slint-playback/src/mpv/ and src/mpv_platform/ until it is moved
type: tech-debt
size: M
resolved: 2027-01-01
resolved_by: turn-spike-into-app
---

## What
A read-only review of the libmpv player found 16 issues. Two were fixed at once (a picture left
stale after libmpv's 200 ms timeout, and a seek taken as landed too early). The other 14 are still
in the code. That player is not thrown away: it is kept and becomes RoughCut's player, so these are
faults in code RoughCut will ship.

**Not to be built on the spike.** The fixes are made in the app, after the change
`turn-spike-into-app` has moved the player out of `spike/`. Nothing more is built in
`spike/slint-playback/`.

## Why it matters
None of them is caught by the compiler or by the strict lint set; a reader found them. Three are in
`unsafe` code or on shutdown paths, where a fault is undefined behaviour and not a wrong answer, and
the rest show as wrong pictures, lost steps or false error messages to the user.

## Notes
File names below are the spike's, relative to `spike/slint-playback/src/`; the same files exist
under other paths once the player has been moved.

Should fix:
- **The proof that Slint's OpenGL context is current can be forged.** `mpv_platform/opengl.rs` makes
  its proof type from Slint's `GraphicsAPI::NativeOpenGL`, a public variant safe code can construct
  on any thread. Handing out the borrowed texture and deleting it are safe functions; only a
  function's name says no `Image` may outlive the texture. Fix: let the platform module install the
  rendering notifier itself and keep the constructor private, or mark both functions `unsafe`.
- **Dropping the picture without teardown frees the render context unguarded.** `mpv/picture.rs`'s
  `Drop` runs the binding's drop, which frees the callback closure before
  `mpv_render_context_free`, and does so without the OpenGL context current, which libmpv's
  `render.h` calls undefined behaviour. Reached when Slint drops the notifier without tearing
  rendering down, or on a panic. Fix: swap in an empty callback and leak the context there; the
  player is told to quit right after.
- **Releasing the mouse over the timeline seeks even when the press was elsewhere.** Slint calls a
  `TouchArea`'s `pointer-event(up)` for every release over it. Fix: seek on release only while a drag
  on the strip is in progress.
- **Closing a recording without sound can be reported as a failure.** Freeing the render context
  ends video; with no sound track libmpv then ends the file with "video output could not be
  started", and the coordinator may read that event before it learns the window closed. Every
  libmpv event error is also reported as "the recording was refused", whatever its cause. Fix: stop
  listening for failures once the window is closing, and keep the causes apart.
- **The coordinator polls every 5 ms where it could block.** Each landing, held step and label
  update waits for the next turn, and a rest interval and a count of quiet turns exist only to make
  polling cheap. Fix: one thread blocked in libmpv's `wait_event` that forwards news into the same
  channel as the window's commands. Positions are also posted to the window without a bound; merge
  them the way redraw requests are merged.

Smaller:
- A held step or seek has no way out if libmpv drops the step, returns early from a seek or loses an
  event; steps are then held and positions hidden until the next seek. libmpv's event-queue overflow
  is ignored without a word.
- After a step that lands between two turns, a position from before the landing can be shown for up
  to 50 ms: libmpv delivers events before property changes.
- Stepping at the end of the file is decided from the position alone. If the frame count read from
  ffprobe is one above libmpv's last frame, Step back at the natural end does nothing.
- The tests that run libmpv without a window use no video output, so they cannot see anything in
  the render path, and their harness compensates for the landing lag instead of testing it. Nothing
  tests the order of calls when drawing or tearing down. On their failure path two threads can wait
  for libmpv's events at once, which `client.h` forbids.
- Left in the libmpv run: a shared counter nobody reads, the pipe player's all-zero summary line,
  and a match arm that cannot occur.
- The reason on the `unsafe` exception does not cover the blocks added later for reading a
  screenshot.
- The compile-time guard on the binding's three-integer framebuffer struct holds for one libmpv
  build, and nothing checks that the DLL loaded is that build. Compare `mpv-version` with the pinned
  one at start.
- With no folder named for the DLL, Windows' own search order decides which `libmpv-2.dll` is
  loaded; the DLL's own imports, such as `vulkan-1.dll`, always follow that order.
- "Only one thread waits for libmpv's events" holds by the order of the program, not by its types:
  the handle used for commands can be copied, and a panic between starting and joining the
  coordinator would have two threads waiting.

Related, from the same spike: the `libmpv2` crate's safe render wrapper hands libmpv a struct of
the wrong shape and frees a callback while libmpv may still call it, and the spike keeps the player
alive with a leak to satisfy that wrapper. The app should call libmpv's C functions directly in its
platform crate, or use a fixed binding, and own the player handle so it is destroyed properly.
