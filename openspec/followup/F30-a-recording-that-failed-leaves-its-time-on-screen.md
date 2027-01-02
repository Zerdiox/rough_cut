---
id: F30
title: A recording that failed leaves its time, playhead and length on screen
found: 2027-01-02
source: steady-the-player
capability: recording-playback
location: crates/roughcut/src/app.rs:272
type: bug
size: S
---

## What
When nothing is open any more after a recording failed, the window only learns that no recording
is open. The time, the playhead and the length of the recording that failed stay where they were,
and the disabled control can still read "Pause".

## Why it matters
Beside the message and the words on how to open a recording, the window shows numbers that belong
to nothing. It is cosmetic: the controls are disabled and the next recording opened sets them all.

## Notes
- Read from the code by the whole-diff review of steady-the-player; not looked at in a window.
- Older than steady-the-player, as the review read it. The state is reached by a recording that
  stops playing after it was shown, or by one that fails with nothing to go back to.
