# Tasks

Groups 1 to 5 run one after the other, never in parallel: groups 1 and 2 both edit
`crates/roughcut/src/app.rs`, and groups 2 and 3 both add tests to
`crates/roughcut/src/without_a_window.rs`. The change is not built at the same time as
`add-keyboard-controls`, which edits `app.rs` and `crates/roughcut/ui/main.slint` too.

## 1. Nothing of a recording stays once none is open

- [ ] 1.1 In the tests of `crates/roughcut/src/app.rs`, with Slint's testing backend, write a
  failing test: a window is told that a recording opens, a position far into it, that it plays,
  and its markers and clips; then that nothing is open. It then has the time, the position, the
  length, the Play/Pause text, the markers and the clips of a window that never opened a
  recording, and the message it had is still there. Run it and see it fail (design, "With nothing
  open, the window is put back to how it started").
- [ ] 1.2 Make 1.1 pass in `app.rs`: one function that `put_in` calls for
  `ForTheWindow::NothingIsOpen`. Done when 1.1 passes and every earlier test in `app.rs` still
  does.

## 2. The file chosen last is the one that opens

- [ ] 2.1 In a new `crates/roughcut/src/choices.rs`, write failing tests of what the loop is
  handed: numbers rise in the order files are chosen; of the sources that wait, the one chosen
  last is handed over, whatever order they arrived in; a source of an older choice that arrives
  after a newer one was handed over is not handed over; with nothing waiting, nothing is handed
  over. Run them and see them fail (design, "Every choice gets a rising number" and "The loop is
  handed only a choice newer than the last one it got").
- [ ] 2.2 Make 2.1 pass in `choices.rs`, and use it: `Source` in `crates/roughcut/src/source.rs`
  carries the number of its choice, `Opener::open` in `crates/roughcut/src/app/with_libmpv.rs`
  takes the number before it starts its thread, and `serve_one_recording_after_another` there
  gives the loop the new type in place of `sources.try_iter().last()`. Done when 2.1 passes and
  `cargo test -p roughcut` does.
- [ ] 2.3 In `crates/roughcut/src/without_a_window.rs`, with the real libmpv, write a test: two
  recordings reach the loop in the wrong order, the one chosen last first; at the end the one
  chosen last is open and the other was never told to the window. Make the harness there hand
  recordings to the loop through the type of 2.2. Run it against
  `recordings_asked_for.try_iter().last()` first and see it fail, then see it pass (design, "The
  loop is handed only a choice newer than the last one it got").
- [ ] 2.4 In the tests of `app.rs`, write failing tests of the message, each in both orders of
  arrival: a message of choice 2 and the opening of choice 1 leave the message shown; a message of
  choice 1 and the opening of choice 2 leave no message; two messages leave the one of the newer
  choice; a message for the recording that opened last (the same choice) is shown; going back to
  an earlier recording empties nothing. Run them and see them fail (design, "The message belongs
  to a choice").
- [ ] 2.5 Make 2.4 pass: `ForTheWindow::Opens` and `ForTheWindow::CouldNotBeOpened` in `app.rs`
  carry the choice, `main.slint` gets the property for the newest choice told, `put_in` follows
  the two rules, and in `with_libmpv.rs` `for_the_window` passes the choice on and the opener's
  refusal goes through `put_in`. Done when 2.4 passes, the earlier tests of the message in
  `app.rs` still do, and `cargo test -p roughcut` does.

## 3. A recording opens even when events were lost

- [ ] 3.1 In `crates/roughcut/src/without_a_window.rs`, beside the test that reads the entry
  libmpv was told to load, write a failing test with the real libmpv of a new question to libmpv,
  "is the entry I loaded the one playing": it is not before a recording is loaded, and it is once
  the recording's first frame is shown, when libmpv also says it is not seeking. Run it and see it
  fail (design, "Lost events are a reason to look at a recording that is on its way").
- [ ] 3.2 Make 3.1 pass: the method on the `Libmpv` trait in
  `crates/rc-player/src/coordinator.rs`, the property names in
  `crates/rc-player/src/commands.rs`, the answer of `Controls` in
  `crates/rc-player/src/player.rs`, and an answer of the scripted libmpv in `coordinator.rs` and
  of the one in `crates/rc-player/src/recordings.rs`. Done when 3.1 passes; if libmpv answers
  otherwise than the design says, stop and tell Kenny.
- [ ] 3.3 In the tests of `coordinator.rs`, with the scripted libmpv, write failing tests of a
  recording that is on its way when libmpv says it lost events: with its start never heard, its
  entry playing and libmpv not seeking, its first position is shown; with its entry not playing
  yet, nothing is shown, and it is shown after the start and the restart that follow; with its
  start heard and libmpv not seeking, its first position is shown; while `seeking` cannot be
  read, nothing is shown; a recording that lands this way without a picture is refused as one
  that lands by a restart is; with the entry unread at the load, `playing` alone decides. Run
  them and see them fail (design, "Lost events are a reason to look at a recording that is on its
  way").
- [ ] 3.4 Make 3.3 pass in `coordinator.rs`. Done when 3.3 passes, the tests of lost events
  during a seek still do, and `cargo test -p rc-player` does.

## 4. Checks in the app's window

- [ ] 4.1 Covered by tests, confirm they exist and pass: the window with nothing open after a
  recording (1.1); the order of what the loop is handed (2.1, 2.3); the message in every order
  (2.4); what libmpv says of the entry it plays (3.1); a recording that is on its way when events
  are lost (3.3) (no design section). Done when
  `cargo xtask gate` is green and each of these tests is named in the summary.
- [ ] 4.2 Manual: only the real window runs the file chooser, the opener's threads and the
  window together. With Kenny's go, in one run: open a recording; choose a file that is not a
  recording and see the message name it while the recording stays; choose another recording and
  see it open with the message gone; then choose two recordings as quickly as the file chooser
  allows and see the second one open (no design section).

## 5. Follow-up harvest

- [ ] 5.1 Fix each quick fix the earlier groups added to this group
- [ ] 5.2 List each other out-of-scope issue discovered during implementation as a follow-up
  candidate in the completion summary; record them (see openspec/followup/README.md) on Kenny's go.
