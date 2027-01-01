---
id: F19
title: Closing sometimes takes a second longer with a recording without sound
found: 2027-01-01
source: turn-spike-into-app
capability: recording-playback
location: 
type: bug
size: S
resolved: 2027-01-01
resolved_by: wontfix
---

## What
With a recording that has no sound, closing the window sometimes takes one or two whole seconds
longer than the usual 30 ms.

## Why it matters
The window stays a moment longer; nothing is lost.

## Notes
- Seen on 2027-01-01 in about two of five closes. Freeing the render context took about 10 ms
  each time, so the wait is elsewhere; it was not found.
- Kenny said on 2027-01-01 that he does not care about a second more at close. Not worth doing.
