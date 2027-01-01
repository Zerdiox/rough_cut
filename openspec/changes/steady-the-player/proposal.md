# Proposal

## Why

Opening a second recording and closing the window are the two moments where RoughCut can still let
Azzey down. If he picks a file that looks like a video but will not play, the recording he was
working on is gone and the window shows nothing. If he opens another recording while the first is
still playing or moving, what the first one was doing can be taken for the new one. And closing,
which normally takes about 30 ms, has waits in it that nothing limits. Every later change (keys,
markers, clips) builds on these two moments, so they are made dependable first.

## What Changes

- A file that turns out not to play no longer closes what was open. A message names the file, and
  the recording Azzey was working on is shown again, paused on the frame where it stood.
- Opening another recording always starts clean: its first frame, paused, at 00:00:00.000, also
  when the recording before it was playing or moving to another moment.
- Closing always ends RoughCut. The window goes away at once, and RoughCut has ended within
  5 seconds even when its player does not answer.
- Parts left over from an earlier way of playing are removed. Azzey sees no difference from this.
  Two of the lines RoughCut writes for developers when it closes lose a field each: the volume, and
  a time that no longer measures anything.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `recording-playback`: two requirements are added, for a chosen file that will not play after
  all and for another recording opened while the first is busy; "Closing leaves nothing running"
  gains a limit on how long closing may take.

## Resolves

- F17: what the player told about the recording that was open could reach the one opened after it.
- F18: a file that passed the first check and then would not play closed the recording that was
  open.
- F16: closing waited in four places with no limit on the wait.
- F15: parts only the earlier player used were still in the code, unused.

## Out of Scope / Deferred

- F22, keys for playing, pausing and stepping: its own change, `add-keyboard-controls`, built
  after this one because both touch the same controls of the window.
- F14, no automated check draws the real picture, and F20, checking the real window without
  showing it on the desktop: to be explored together, after this change.
- Finding out why closing a recording without sound sometimes takes a second or two longer (F19,
  dropped on 2027-01-01). The 5 second limit is set well above it.

No new follow-up candidates came up while planning.

## Impact

- `crates/rc-platform`: the events read from libmpv say which recording a start and an end belong
  to; two unused error codes go.
- `crates/rc-player`: the coordinator tells news of its own recording from news of another; the
  loop that serves one recording after another moves here and learns to go back; telling of the
  close and waiting for the listener get a limit; the leftovers go.
- `crates/roughcut`: the window's wiring uses that loop, waits a limited time for the player at
  close, and its four playback callbacks in `ui/main.slint` lose the viewer's width.
- No new dependency. No change to the tools, the bundle or the release exe's imports.
