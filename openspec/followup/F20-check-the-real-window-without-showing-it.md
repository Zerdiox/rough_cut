---
id: F20
title: Check the real window without showing it on the desktop
found: 2027-01-01
source: turn-spike-into-app
capability: 
location: 
type: idea
size: S
---

## What
The script that drives RoughCut's real window through UI Automation lives outside the repository,
and every run shows the window and its file chooser on the desktop.

## Why it matters
What only the real window can show (the picture, the file chooser, a first start) has no check
that can run while someone is using the PC, and the script is lost with the session that wrote it.

## Notes
- Kenny stopped these runs on 2027-01-01 because the windows kept popping up. He later allowed one
  batch on his main screen.
- This PC is Windows 11 Home with no virtual machine software. A posted mouse click reaches the
  window; a drag does not, because Windows cancels it when the real pointer is elsewhere, and
  moving the real pointer disturbs whoever is at the PC.
- GitHub's Windows runner loads libmpv and passes the whole gate, so it has the graphics component
  libmpv needs; whether a window can be driven there was not tried.
