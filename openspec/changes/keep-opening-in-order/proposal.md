# Proposal

## Why

Azzey goes through a folder of recordings by opening one after another. RoughCut should then show
the recording he chose last, say so when a file could not be opened, and never be left waiting.
Three things can still go wrong there. Each was read from the code; none has been seen to happen.

- Each chosen file is checked on its own, and the checks can finish in another order than the files
  were chosen in. The recording chosen first can end up open, and the message about a file that
  could not be opened can be wiped by a recording chosen before it.
- When a recording fails and nothing is open, its time, its length and a control that reads Pause
  stay on screen beside the words on how to open a recording.
- When the PC is very busy while a recording loads, RoughCut can miss the player's word that the
  recording has started, and then waits for it without end.

## What Changes

- The recording that ends up open is the last one Azzey chose that can be played, whichever file
  RoughCut finishes checking first.
- The message that a file could not be opened names the last such file he chose, and stays until a
  file he chose after it opens. A recording chosen before it no longer wipes it.
- When nothing is open after a recording failed, the window looks as it did before any recording
  was opened: the time reads 00:00:00.000, the timeline is empty and the control shows Play.
- A recording still opens on its first frame when RoughCut missed part of what its player told it
  while the recording loaded.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `recording-playback`: three requirements are added, for the order of files chosen shortly after
  one another, for what the window shows once nothing is open, and for a recording that loads while
  RoughCut is too busy to follow its player.

## Resolves

- F29: files chosen close together were checked apart, so a message could be lost and the order
  could turn.
- F30: a recording that failed left its time, playhead and length on screen.
- F24: word the player lost while a recording loaded could leave the recording loading.

## Out of Scope / Deferred

- F14, no automated check draws the real picture: open, to be explored with F20.
- F22, keys for playing and stepping: built by `add-keyboard-controls`.
- F23, a seek test with the real player that failed once without a known cause: its own work.
- F25, a recording that is damaged further on: needs a real damaged recording first.
- F26 and F27, the close when the window itself is stuck and the tests of the close as a whole:
  to be explored together.
- F28, small leftovers: tidy work without a change. Its item on a file check that is not stopped
  when the window closes stays there.

New follow-up candidates, for Kenny to approve or drop:

- A failure that is lost with the player's other word: if the player refuses a file while RoughCut
  misses what it says, the recording still stays loading. This change only covers a recording that
  did load.
- A file check that nobody waits for any more runs to its end: when a newer file was chosen, the
  check of the older one is not stopped, it is only not used.

## Impact

- `crates/roughcut/src/app/with_libmpv.rs`, `crates/roughcut/src/app.rs`,
  `crates/roughcut/src/source.rs`, `crates/roughcut/ui/main.slint` and a new
  `crates/roughcut/src/choices.rs`: the order of what was chosen, and what the window shows.
- `crates/rc-player/src/coordinator.rs`, `commands.rs` and `player.rs`: one more question to
  libmpv when it says it lost events while a recording loads.
- `crates/roughcut/src/without_a_window.rs`: tests with the real libmpv.
- No new dependency, and nothing changes in rc-platform or rc-tools.
- It shares `app.rs` and `main.slint` with `add-keyboard-controls`, so the two are not built at
  the same time.
