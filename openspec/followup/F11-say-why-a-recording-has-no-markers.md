---
id: F11
title: Say why a recording has no markers
found: 2026-12-31
source: spike-slint-playback
capability: clip-marking
location:
type: idea
size: S
---

## What
When a recording carries no chapter markers, RoughCut should say so and say why that can happen,
instead of showing an empty marker list without a reason.

## Why it matters
OBS writes chapter markers only into recordings made in its Hybrid MP4 or Hybrid MOV format. Azzey
pressing the marker hotkey while recording to MKV or plain MP4 gets a file with no markers and no
warning from OBS. An empty list then looks like RoughCut lost them.

## Notes
- OBS's knowledge base describes Hybrid MP4 as introduced in OBS 30.2, with chapters added by a
  hotkey labelled "Add chapter marker"; chapters made by the hotkey are named "Unnamed <N>".
- The message can name the fix: record in Hybrid MP4, or add markers in RoughCut.
- RoughCut's own unnamed-marker handling should treat OBS's "Unnamed <N>" as unnamed.
- Not checked: which recording format OBS uses by default in the version Azzey runs.
- Not to be built on the spike: this belongs to the change that makes the app read a recording's
  markers, after `turn-spike-into-app`. The timeline in `spike/slint-playback/` shows made-up
  markers only.
