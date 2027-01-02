# Tasks

Groups 1 to 4 run one after the other, never in parallel: groups 1 and 2 both edit
`crates/roughcut/ui/main.slint` and the tests in `crates/roughcut/src/app.rs`. `steady-the-player`
is merged, so the callbacks used here no longer take the viewer's width.

## 1. Keys that do what the controls do

- [ ] 1.1 In the tests of `crates/roughcut/src/app.rs`, with Slint's testing backend and a window
  showing a recording, add a way to press, hold and release a key, and write failing tests: Space
  while paused asks to play and, shown as playing, asks to pause; K does the same; L asks to play
  while paused and asks nothing while playing. Run them and see them fail (design, "The window's
  root takes the playback keys before any control" and "Each key calls what the matching control
  calls").
- [ ] 1.2 Make 1.1 pass in `crates/roughcut/ui/main.slint`: wrap the window's content in one
  `FocusScope` that the window forwards its focus to, take Space, K and L in its
  `capture-key-pressed` while `the-recording-can-be-used`, and move the Play/Pause choice into one
  function that the button and the keys both call. Done when 1.1 passes and every earlier test in
  `app.rs` still does.
- [ ] 1.3 In `app.rs`, write failing tests: Right asks for one step forward and Left for one step
  back; a Right that is held asks for a step at the first press and at every repeat; an uppercase
  K and L do what the lowercase ones do. Run them and see them fail (design, "Each key calls what
  the matching control calls" and "Only the arrow keys repeat").
- [ ] 1.4 Make 1.3 pass in `main.slint`. Done when 1.3 passes.
- [ ] 1.5 In `app.rs`, write failing tests: after a click on Step forward, Space asks to play and
  asks for no second step; a held Space asks once; Space, K, L and the arrows ask nothing before a
  recording is open, while the first frame is not shown yet, when nothing is open after a
  recording failed, and while About is shown; Space on the focused Open button still opens when
  no recording can be used; a key pressed with Ctrl or Alt asks nothing. Run them and see which
  fail (design, "The window's root takes the playback keys before any control" and "Only the
  arrow keys repeat").
- [ ] 1.6 Make the failing tests of 1.5 pass in `main.slint`. Done when all of 1.5 pass and
  `cargo test -p roughcut` does.

## 2. Keys that move along the recording

- [ ] 2.1 In `app.rs`, write failing tests: Shift+Right at second 10 asks for a seek to second 11
  that rests there, and Shift+Left for second 9; Shift+Left at half a second asks for zero, and
  Shift+Right less than a second before the end asks for the length; two Shift+Right presses
  before the first seek is answered end at two seconds further, not one; a held Shift+Right keeps
  moving a second at each repeat. Run them and see them fail (design, "Each key calls what the
  matching control calls" and "Only the arrow keys repeat").
- [ ] 2.2 Make 2.1 pass in `main.slint`, through `want-seek` and `playhead-time`. Done when 2.1
  passes and the tests of clicking and dragging the timeline still do.
- [ ] 2.3 In `app.rs`, write failing tests: Home asks for a seek to zero and End for a seek to the
  length, each once when held; neither asks anything while no recording can be used, also when
  nothing is open after a recording failed. Run them and see them fail (design, "Each key calls
  what the matching control calls" and "Only the arrow keys repeat").
- [ ] 2.4 Make 2.3 pass in `main.slint`. Done when 2.3 passes.
- [ ] 2.5 In `crates/roughcut/src/without_a_window.rs`, with the real libmpv, write a test that a
  seek to the clip's length rests on its last frame and a seek to zero on its first, label and
  picture both, as End and Home ask for them. Done when it passes; if a test there already shows
  both, name it in the summary and add none (no design section: it holds what "Each key calls
  what the matching control calls" relies on).
- [ ] 2.6 Add the keys to the README's description of how RoughCut is used, in `README.md`. Done
  when each key of the proposal's "What Changes" is named there once.

## 3. Checks in the app's window

- [ ] 3.1 Covered by tests, confirm they exist and pass: each key asks what its control asks (1.1,
  1.3, 2.1, 2.3); Space after a click on a button (1.5); no key does anything while no recording
  can be used (1.5, 2.3); the last and the first frame are reached exactly (2.5) (no design
  section). Done when `cargo xtask gate` is green and each of these tests is named in the summary.
- [ ] 3.2 Manual: only the real window shows whether the real keyboard reaches it and how a held
  key feels. With Kenny's go, in one run on a recording: hold Right for two seconds and see the
  picture step smoothly and stop when the key is let go; press Space, K and L; press Shift+Right
  five times quickly and see the time five seconds on; press End and Home; click Step forward and
  then press Space (no design section).

## 4. Follow-up harvest

- [ ] 4.1 Fix each quick fix the earlier groups added to this group
- [ ] 4.2 List each other out-of-scope issue discovered during implementation as a follow-up
  candidate in the completion summary; record them (see openspec/followup/README.md) on Kenny's go.
