---
id: F15
title: Leftovers of the pipe player in the player crate
found: 2027-01-01
source: turn-spike-into-app
capability: 
location: crates/rc-player/src/asked.rs, timing.rs, volume.rs, coordinator.rs
type: tech-debt
size: S
resolved: 2027-01-02
resolved_by: steady-the-player
---

## What
A few things only the deleted FFmpeg-pipe player used are still there: `viewer_width` in four
commands, which the window writes and nobody reads; `sound_position` and `sound_frames_in`, used
only by their own tests; `Volume::applied_to` with its handling of samples that are no number,
which now only scales 100; `Closing.all_let_go_at`, printed as `session_dropped_ms` though no
session is dropped; two error codes nobody uses; and two test names that still say "spike".

## Why it matters
Dead parts make the player look like it does more than it does, and the next reader has to find
out that they are unused.

## Notes
- Found by the review agent on 2027-01-01 (note 8 of its report).
- Removing `viewer_width` touches the window's callbacks in `ui/main.slint` and many tests.
