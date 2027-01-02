---
id: F16
title: The close path blocks on sends, a join and a libmpv read
found: 2027-01-01
source: turn-spike-into-app
capability: recording-playback
location: crates/roughcut/src/app.rs, crates/rc-player/src/listener.rs, crates/rc-player/src/coordinator.rs
type: tech-debt
size: S
resolved: 2027-01-02
resolved_by: steady-the-player
---

## What
At close the window's thread does two blocking sends into the queue, the listener thread is
joined without a bound, and the coordinator reads libmpv's volume only to print a summary line.
No hang was found, but each is a wait that nothing limits.

## Why it matters
A wait without a bound on the window's thread is how a close that normally takes milliseconds
becomes a window that does not go away.

## Notes
- Found by the review agent on 2027-01-01 (notes 7 and 9 of its report); it rated a hang as
  plausible only.
- The one place it saw a hang as possible is the test harness: `Windowless::drop` lets go of the
  listener after its 20 s wait even when the coordinator has not ended, so a full queue would hang
  the test instead of failing it.
- Two behaviours hold by libmpv's implementation and not by its header: no lookup of OpenGL
  functions after the render context is made, and no call of a replaced callback after
  `set_update_callback` returns. The version pin covers both.
