# Design

## Context

See proposal.md for why. What shapes the approach:

- The window (`crates/roughcut/ui/main.slint`) has no key handling. Its three transport buttons
  call `play`, `pause`, `step-back` and `step-forward`; the timeline calls `want-seek`, which
  already holds back a seek while an earlier one is unanswered.
- Slint 1.19.1, the pinned version, delivers a key first to the element that has focus and then,
  if that element rejects it, to each parent `FocusScope`. Before that it walks from the window
  down and offers the key to each scope's `capture-key-pressed`.
- Slint's `Button` is a `FocusScope` that takes focus on a click and accepts Space and Return
  (`widgets/fluent/button.slint` in the pinned compiler). After a click on Step forward, Space
  presses Step forward again.
- Slint 1.19.1 has its own `KeyBinding` element with `@keys(...)`. A scope matches its bindings in
  the same pass as `key-pressed`, so only after the focused element has rejected the key
  (`FocusScope::key_event` in the pinned `i-slint-core`).
- A key event says whether it is a repeat of a held key (`KeyEvent.repeat`).
- `steady-the-player` is merged: the playback callbacks no longer take the viewer's width, and
  `the-recording-can-be-used` is also false when nothing is open after a recording failed.

## Goals / Non-Goals

**Goals:**

- Every key ends in a call the window already makes, so the player needs no new command.
- The keys work whatever has focus in the window.

**Non-Goals:**

- Playing backward, or faster than the recording's own speed.
- Keys that the user can change.
- Telling in the window which key does what.

## Decisions

### The window's root takes the playback keys before any control

One `FocusScope` wraps the window's content in `ui/main.slint` and the window forwards its focus
to it. Its `capture-key-pressed` accepts the playback keys while `the-recording-can-be-used` and
rejects everything else, so Tab, Return and the About view behave as before. Because a capture
runs before the focused element sees the key, Space plays or pauses also right after a click on a
button.

It lives in `roughcut` because it is Slint markup; rc-player has no part in it.

Alternative: Slint's own `KeyBinding` is the ready-made way to declare a shortcut and would be the
choice for a key no control wants. It cannot serve here, because it is matched after the focused
button has taken Space. Using it for the other keys only would split one list of keys over two
mechanisms. Alternative: keep the buttons from taking focus on a click. That is not a property of
`Button` in 1.19.1, and it would take the keyboard away from someone who uses Tab.

### Each key calls what the matching control calls

- Space and K: what the Play/Pause button does, by `root.playing`.
- L: `play` when not playing, nothing when playing.
- Left and Right, without Shift: `step-back` and `step-forward`.
- Shift+Left and Shift+Right: `want-seek` to `playhead-time` minus or plus one second, clamped
  between zero and `length`. `playhead-time` is the time sought while a seek is still awaited, so
  presses in quick succession add up instead of starting again from the frame on screen.
- Home and End: `want-seek` to zero and to `length`. The coordinator already rests on the last
  frame for a time at or past the end.
- Letters match in either case, so Caps Lock changes nothing. A key pressed with Ctrl, Alt or the
  Windows key is rejected, which leaves those for shortcuts of later changes.

The key handling calls functions of the window that the buttons call too (the Play/Pause choice
moves into one function), so a key and its control cannot drift apart.

### Only the arrow keys repeat

A repeated press of Left or Right, with or without Shift, is taken like a first press: a held
arrow steps frame after frame, and the coordinator already queues steps that arrive faster than
frames land (`steps_waiting`). A repeated press of Space, K, L, Home or End is accepted and does
nothing, so a held Space does not flicker between playing and paused.

## Risks / Trade-offs

- [Space no longer presses a focused button while a recording can be used] → Return still does,
  and the capture is off while no recording can be used, so Open and About keep Space then.
- [A held arrow asks for steps faster than libmpv shows them] → the queue of commands holds 64 and
  a command that finds it full is dropped with a line on stderr, as for the buttons; the picture
  then lags the key by what is queued, and stops within that many frames of letting go. The test
  with the real libmpv for steps a few milliseconds apart already covers the stepping itself.
- [The timeline's scroll view or the zoom switch could want the arrow keys] → the capture takes
  them first while a recording can be used; scrolling the zoomed timeline stays with the pointer.
- [Shift+arrows pressed quickly send seeks close together, the path of the seek test that failed
  once without a known cause (F23)] → nothing in the player changes here. If a test of group 2
  with the real libmpv fails, it is checked against F23 before anything in this change is altered.
- [A held arrow steps frame by frame through a part of a recording that cannot be decoded (F25)]
  → a step there may end RoughCut, as it did on a generated sample. This change does not make that
  step safer, it only makes it easier to take.
- [Keys by character, not by place on the keyboard] → K and L sit in the same places on the
  AZERTY and QWERTY layouts, and the other keys are not letters.
