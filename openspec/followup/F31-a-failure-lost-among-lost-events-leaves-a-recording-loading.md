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
- libmpv's `idle-active` says whether a file is loaded. Whether it also says "idle" between the
  command to load and the start of the file was not checked; if it does, reading it there would
  refuse a healthy recording.
- Related: F24, the lost start.
