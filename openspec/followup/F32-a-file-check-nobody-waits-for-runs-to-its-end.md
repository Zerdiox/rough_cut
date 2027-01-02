---
id: F32
title: A file check nobody waits for any more runs to its end
found: 2027-01-02
source: keep-opening-in-order
capability: recording-playback
location: crates/roughcut/src/app/with_libmpv.rs:198
type: tech-debt
size: S
---

## What
Every chosen file is checked with `ffprobe` on a thread of its own. When a newer file is chosen
before the check has finished, the check of the older file is not stopped. After
keep-opening-in-order its result is only not used.

## Why it matters
One check is short, so it costs little today. On a slow disk or a network folder several checks
can run side by side for files nobody is waiting for.

## Notes
- Found while planning keep-opening-in-order, which lists stopping such a check as a non-goal.
- Whether a check has a time limit was not looked at.
- F28 holds the neighbouring item: a check that is still running is not stopped when the window
  closes. One way to stop the child process would serve both.
