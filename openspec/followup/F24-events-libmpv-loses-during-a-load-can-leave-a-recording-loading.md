---
id: F24
title: Events libmpv loses during a load can leave a recording loading
found: 2027-01-02
source: steady-the-player
capability: recording-playback
location: crates/rc-player/src/coordinator.rs:377
type: bug
size: S
---

## What
A coordinator takes a recording as its own only once it has heard that recording's start. When
libmpv's event queue overflows, libmpv drops events and says so. If the start of a file is among
what was dropped, the coordinator keeps waiting for it and the recording stays loading.

## Why it matters
The window would show nothing usable until another recording is opened, with no message.

## Notes
- Read from the code, not seen in a run. libmpv's queue has to overflow during a load for it to
  happen, which means the listener thread did not read for a while.
- The coordinator already hears that events were lost (`News::EventsLost`). Asking libmpv for the
  entry that plays when that is heard while still waiting for a start would close it.
