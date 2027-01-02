# Proposal

## Why

Finding the exact frame where a clip should start or end is what Azzey does most in RoughCut, and
today every step is a click on a button. Going twenty frames back means aiming at Step back and
clicking twenty times. With keys, as in DaVinci Resolve, he keeps his eyes on the picture and
holds an arrow key until the frame is right.

## What Changes

- Space and K play or pause, wherever Azzey last clicked in the window.
- L plays.
- Left and Right step one frame back or forward. Holding the key steps frame after frame.
- Shift+Left and Shift+Right move one second back or forward.
- Home and End go to the first and the last frame.
- The keys do nothing while no recording can be used: before one is open, while one loads, and
  while About is shown.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `recording-playback`: two requirements are added, for the keys that do what the playback
  controls do and for the keys that move along the recording.

## Resolves

- F22: playing, pausing, stepping and seeking could only be done with the pointer.

## Out of Scope / Deferred

- Playing backward with J, and faster with a second press of J or L, as Resolve does. Kenny
  decided on 2027-01-01 that a rough-cut tool does not need it as long as stepping back works.
- F14, no automated check draws the real picture: open, to be explored with F20.
- F23, a seek test with the real player that failed once without a known cause: its own work.
  Shift+arrows pressed quickly send seeks close together, which is what that test guards.
- F25, a recording that is damaged further on: a held arrow key steps through such a part frame by
  frame. What a step does there needs a real damaged recording to find out.

New follow-up candidates, for Kenny to approve or drop:

- Show in the window which key does what: nothing tells Azzey the keys exist unless someone
  tells him.
- Ctrl+O to open a recording: the one control that stays pointer-only after this change. It makes
  choosing files in quick succession easier, which is what F29 is about.

## Impact

- `crates/roughcut/ui/main.slint`: the window takes the keys and turns them into the calls its
  buttons and its timeline already make.
- `crates/roughcut/src/app.rs`: tests of the keys with Slint's testing backend.
- No change to rc-player, rc-platform, rc-tools or the dependencies: every key ends in a command
  the player already takes.
