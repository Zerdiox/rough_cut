---
id: F17
title: News of the recording that was open reaches the one opened after it
found: 2027-01-01
source: turn-spike-into-app
capability: recording-playback
location: crates/roughcut/src/app/with_libmpv.rs, crates/rc-player/src/coordinator.rs
type: bug
size: S
resolved: 2027-01-02
resolved_by: steady-the-player
---

## What
When another recording is opened, what libmpv told about the one before can still be waiting in
the queue, and the coordinator of the new recording hears it as its own.

## Why it matters
A restart of playback from the old recording can be taken for the new one having loaded, so a
position is read before there is one. No wrong behaviour was seen; a message on stderr is the
likely effect.

## Notes
- Found by the review agent on 2027-01-01 while the opening of a second recording was being
  written.
- The observers and the numbering of seeks are already carried from one recording to the next.
