---
id: F27
title: No test closes RoughCut as a whole, or joins the loop to the window
found: 2027-01-02
source: steady-the-player
capability: recording-playback
location: crates/roughcut/src/app/with_libmpv.rs
type: test-gap
size: M
---

## What
`run` opens a window, so no test calls it. What it joins together is held by reading only:

- the two places where the process is ended at once (the watchdog's, and the wait for the
  coordinator giving up);
- that both places that tell of the close also start the watchdog's count;
- that what the loop tells reaches the window in order;
- the scenario "Closing when the player does not answer" from the close to the process being gone.

The hold-back of an earlier recording's news is proven only with the fake libmpv: with it switched
off, the tests with the real libmpv still passed 3 of 3.

## Why it matters
Each of these can be broken by an edit to `run` while every test stays green. The two endings are
the last line of defence at close, and they are the least tested part of it.

## Notes
- `crates/rc-platform/src/process.rs` shows a way to test an ending: the test starts its own test
  binary again as a child and reads its exit code.
- The wiring could be held by the types: if the watchdog took the `Close` and gave back the only
  thing that tells of it, `run` could not tell one without the other.
- The test in `process.rs` throws away the child's stderr when it hits its limit, and its control
  relies on a thread-local destructor running at an ordinary exit, which the standard library
  calls best effort.
- F20 and F14 are about the real window and the real picture; this one needs neither.
