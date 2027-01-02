---
id: F18
title: A file libmpv refuses after ffprobe accepted it closes what was open
found: 2027-01-01
source: turn-spike-into-app
capability: recording-playback
location: crates/roughcut/src/app/with_libmpv.rs
type: bug
size: S
resolved: 2027-01-02
resolved_by: steady-the-player
---

## What
A chosen file is probed with ffprobe before anything is replaced, so a file that is no recording
leaves the open one as it was. If ffprobe accepts a file and libmpv then refuses it, the
recording that was open is already gone: the window names the file and shows nothing open.

## Why it matters
The spec says the window stays usable with whatever was open before. This case breaks that,
though only for a file ffprobe can read and libmpv cannot.

## Notes
- Not seen in practice; found by reading the flow on 2027-01-01.
- A fix would load the earlier recording again and go back to where it stood.
