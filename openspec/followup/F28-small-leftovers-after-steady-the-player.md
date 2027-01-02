---
id: F28
title: Small leftovers after steady-the-player
found: 2027-01-02
source: steady-the-player
capability: recording-playback
location: crates/rc-player/src/ended.rs:12
type: tech-debt
size: S
---

## What
Five small things seen while building steady-the-player and left as they were:

- `Closing` in `crates/rc-player/src/ended.rs` has one field left and could be folded into `Ran`.
- The test build of rc-platform prints `LNK4199: /DELAYLOAD:libmpv-2.dll ignored`.
- An `ffprobe` started by the opener thread is not stopped when the window closes.
- `main` writes a failure to stderr after `run` has returned, with no limit on the write
  (`crates/roughcut/src/main.rs`). A stderr that is a pipe nobody reads would hold the process.
- If the close is told between a recording's restart and the question whether libmpv has a picture
  for it, a healthy recording is stopped and stderr says it has no picture.

## Why it matters
None of them is seen by Azzey today. Together they are noise in the build output and in stderr,
and two of them are waits at close that the rule "no wait at close without a limit" does not
reach yet.

## Notes
- All five are from reading the code or the build output; none was seen to cause trouble.
- Whether an `ffprobe` left running outlives RoughCut was not checked.
