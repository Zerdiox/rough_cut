---
id: F29
title: Files chosen close together are probed apart, so a message can be lost and the order can turn
found: 2027-01-02
source: steady-the-player
capability: recording-playback
location: crates/roughcut/src/app/with_libmpv.rs:198
type: bug
size: M
---

## What
Each chosen file is probed with `ffprobe` on a thread of its own, and only a file the probe takes
reaches the loop that serves recordings. Two things follow when files are chosen close together:

- A file the probe refuses gets its message straight from its own thread. If an earlier file's
  probe finishes after that, its `Opens` clears the message, so the user never reads which file
  could not be opened.
- Two files the probe takes reach the loop in the order their probes finish, not the order they
  were chosen in, so the one chosen first can end up open.

## Why it matters
The user can be left looking at a recording they did not choose last, or with no word about a file
that was refused. Both need two choices within the time one probe takes, so they are rare by hand.

## Notes
- Read from the code by the whole-diff review of steady-the-player; neither was seen to happen.
- Both are older than steady-the-player, as the review read it.
- steady-the-player narrowed its scenario "A file chosen while another was still loading" to a
  second file that has video in it, because a file the probe refuses never reaches the loop and
  the first file carries on loading.
- One way out is to hand every chosen file to one place that probes them in the order chosen and
  tells of a refusal through the same queue as the loop's news.
