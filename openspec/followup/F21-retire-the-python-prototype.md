---
id: F21
title: Retire the Python prototype once the app covers it
found: 2027-01-01
source: turn-spike-into-app
capability: component-gallery
location: roughcut/, tests/, gallery.bat, requirements.txt
type: idea
size: M
---

## What
The Python gallery stays the reference for the look and the clip rules until the Rust app has
taken them over. After that it can go, with its tests and its second gate.

## Why it matters
Two code bases and two gates for one tool cost attention, and the README has to explain both.

## Notes
- Named as out of scope in the proposal of `turn-spike-into-app`.
- F7, F8 and F9 concern the gallery and go with it.
