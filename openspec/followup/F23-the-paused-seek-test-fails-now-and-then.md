---
id: F23
title: The paused-seek test with the real libmpv fails now and then
found: 2027-01-02
source: steady-the-player
capability: recording-playback
location: crates/roughcut/src/without_a_window.rs:821
type: test-gap
size: S
---

## What
`a_paused_seek_shows_exactly_the_frame_asked_for_and_steps_show_its_neighbours` failed once in a
full gate run: for a seek to frame 730 the picture showed frame 730 and the label frame 1293.

## Why it matters
A gate that fails without a cause teaches everyone to run it again. And the failure may be real:
a label that names an earlier seek's frame while the picture is right is what the seek counting
exists to prevent.

## Notes
- Seen once in about ten gate runs while building group 1 of steady-the-player, and in none of the
  later gate runs of that change. Run on its own it passed six times in a row.
- The cause was not looked at. The failure came under the load of the whole test run, which
  points at timing between the answer to a seek and the position that is told for it.
