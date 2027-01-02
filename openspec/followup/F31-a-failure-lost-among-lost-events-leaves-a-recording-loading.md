---
id: F31
title: A failure lost among lost events leaves a recording loading
found: 2027-01-02
source: keep-opening-in-order
capability: recording-playback
location: crates/rc-player/src/coordinator.rs:436
type: bug
size: S
---

## What
When libmpv cannot open a file it says so with one event. If that event is among the ones libmpv
drops when its queue overflows, the coordinator never hears of the failure and keeps waiting for
the recording.

## Why it matters
The window would show a recording that loads without end, with no message, until another file is
chosen. The spec says a file that will not play gets a message and leaves what was open.

## Notes
- Read from the code while planning keep-opening-in-order; not seen in a run. It takes a file
  libmpv refuses and an overflow of its queue at the same moment.
- keep-opening-in-order covers a recording that did load and whose start or restart was lost. It
  leaves this case out on purpose.
- libmpv's `idle-active` can tell it. Checked on 2027-01-02 for `docs/libmpv.md`, section 3, in
  the source of the pinned build (`mp_property_idle` in `player/command.c`) and in a run without
  a window: after a load it says `no` at once and keeps saying `no` until the file has ended, so
  it does not say "idle" between the command and the start of the file. After a file that could
  not be opened it says `yes` once the end of the file was sent.
- So `idle-active=yes`, with no `stop` sent since the load, says the file has ended. After a
  `stop` it says `yes` at once, while the file is still closing, and the coordinator sends a
  `stop` for a recording without a picture.
- Related: F24, the lost start.
