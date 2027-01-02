# Tasks

Groups 1 to 6 run one after the other, never in parallel: groups 1 to 4 all edit
`crates/rc-player/src/coordinator.rs`, and groups 3 and 4 both edit
`crates/roughcut/src/app/with_libmpv.rs` and `crates/roughcut/src/without_a_window.rs`.

## 1. The leftovers go

- [x] 1.1 Remove `viewer_width` from `Command::Play`, `StepBack`, `StepForward` and `Seek` in
  `crates/rc-player/src/asked.rs`, from `coordinator.rs` and `counted.rs`, from the callbacks
  `play`, `step-back`, `step-forward` and `seek` in `crates/roughcut/ui/main.slint` with their
  wiring in `crates/roughcut/src/app.rs`, and from the tests in `app.rs`, `app/with_libmpv.rs`,
  `picture.rs` and `without_a_window.rs`; drop the window's `viewer-width-in-pixels` and
  `pixels_of` if nothing else reads them (design, "The leftovers go before anything else is
  touched"). Done when a search for `viewer_width` and `viewer-width` in `crates/` finds only what
  the picture itself needs, and `cargo test --workspace` passes.
- [x] 1.2 Remove `sound_position` and `sound_frames_in` with their two tests from
  `crates/rc-player/src/timing.rs` (design, "The leftovers go before anything else is touched").
  Done when a search for both names finds nothing and `cargo test -p rc-player` passes.
- [x] 1.3 In `crates/rc-player/src/volume.rs`, write a failing test that a volume gives the number
  libmpv takes: 0 for silent, 100 for full, 50 for a half; run it and see it fail (design, "The
  leftovers go before anything else is touched").
- [x] 1.4 Make 1.3 pass: give `Volume` that number, use it in `crates/rc-player/src/options.rs`,
  and remove `applied_to` with its three tests. Done when 1.3 and the tests of `options.rs` pass.
- [x] 1.5 In `crates/roughcut/src/app.rs`, change the three close-timings tests to expect the line
  without `session_dropped_ms`; run them and see them fail (design, "The leftovers go before
  anything else is touched").
- [x] 1.6 Make 1.5 pass: remove `all_let_go_at` from `Closing` in `crates/rc-player/src/ended.rs`,
  from `coordinator.rs` and from `CloseTimings` in `app.rs`. Done when 1.5 passes.
- [x] 1.7 Search the workspace for `code::EVENT_QUEUE_FULL` and `code::PROPERTY_NOT_FOUND`; remove
  each from `crates/rc-platform/src/mpv.rs` if nothing reads it, and keep and name in the summary
  any that is read (design, "The leftovers go before anything else is touched"). Done when
  `cargo xtask gate` passes.
- [x] 1.8 Reword the test name and the temporary folder name that say "spike" in
  `crates/rc-player/src/lib.rs` (design, "The leftovers go before anything else is touched"). Done
  when a search for `spike` in `crates/` and `xtask/` finds nothing and the test passes.

## 2. A recording opens paused and hears only its own news

- [x] 2.1 In `crates/rc-platform/src/mpv.rs`, write failing tests that a start-file event and an
  end-file event read from libmpv's structs carry their playlist entry id; run them and see them
  fail (design, "News says which recording it is about").
- [x] 2.2 Make 2.1 pass: `Event::StartFile` and `Event::EndFile` carry the id; adjust
  `crates/rc-player/src/news.rs`, `listener.rs` and their tests to the new shape without changing
  what they tell. Done when `cargo test -p rc-platform -p rc-player` passes.
- [x] 2.3 In `crates/rc-player/src/news.rs`, write failing tests that the start of a file is told
  as news with its id, and that a failed file names its id; run them and see them fail (design,
  "News says which recording it is about").
- [x] 2.4 Make 2.3 pass in `news.rs`, and let `listener.rs` tell the new news. Done when 2.3 and
  the listener's tests pass.
- [x] 2.5 In the tests of `crates/rc-player/src/coordinator.rs`, with the fake libmpv, write a
  failing test that the core is paused and the window is shown that nothing plays before the load
  is asked for; run it and see it fail. If it passes at once, the code already pauses: say so in
  the summary and skip 2.6 (design, "A recording opens paused, and is asked nothing before its
  first frame").
- [x] 2.6 Make 2.5 pass in `coordinator.rs`. Done when 2.5 passes and the test
  `a_second_recording_on_the_same_player_is_not_observed_again_and_its_seeks_are_numbered_on`
  still does.
- [x] 2.7 In the tests of `coordinator.rs`, write failing tests that after the load the coordinator
  reads the id of its own recording, and that before the start of that id is heard: a restart is
  not taken for the recording having loaded, a position is not shown, and a failed file with
  another id does not stop the serving; and that a failed file with its own id does. Run them and
  see them fail (design, "News says which recording it is about").
- [x] 2.8 Make 2.7 pass: add the read of `playlist/0/id` to the `Libmpv` trait
  (`coordinator.rs`), to `Controls` in `crates/rc-player/src/player.rs` and to the property names
  in `commands.rs`, and hold back the per-recording news in `coordinator.rs`. Done when 2.7 passes.
- [x] 2.9 In the tests of `coordinator.rs`, write a failing test that when the id cannot be
  read, the first start heard is taken as the recording's own; and failing
  tests that Play, Pause, a step and a seek asked before the first frame has landed are counted
  and send nothing to libmpv, while a drag of a clip's end is still answered. Run them and see them
  fail (design, "News says which recording it is about" and "A recording opens paused, and is
  asked nothing before its first frame").
- [x] 2.10 Make 2.9 pass in `coordinator.rs`. Done when 2.9 passes and `cargo test --workspace`
  does, including the tests with the real libmpv in `crates/roughcut/src/without_a_window.rs`.

## 3. One recording after another, and back

- [x] 3.1 In a new module of rc-player for the loop (`crates/rc-player/src/`, registered in
  `lib.rs`), write failing tests with the fake libmpv and a scripted queue: a second recording
  asked for is served after the first; the window closing ends the loop; a recording that fails
  with nothing before it leaves nothing open and tells the window which file; a recording that
  fails after another is told to the window and the earlier one is opened again, asked for the
  frame where it stood and with its marks as they were; a return that fails too leaves nothing
  open and is not tried twice; no return is tried after libmpv shut down. Run them and see them
  fail (design, "One loop for one recording after another, in rc-player").
- [x] 3.2 Make 3.1 pass: write the loop, let `Ran` in `coordinator.rs` hand back the last position
  it knew and the marks, and let a recording be asked to show a frame other than its first by the
  coordinator's own exact seek once the first frame has landed, with no position shown before it.
  Done when 3.1 passes and a new test in `coordinator.rs` shows the exact seek and the held-back
  position.
- [x] 3.3 Move the window's wiring onto the loop: `serve_one_recording_after_another` and
  `wait_for_a_recording` leave `crates/roughcut/src/app/with_libmpv.rs`, which hands the loop the
  newest probed recording and turns what the loop tells into window properties. Write first, with
  Slint's testing backend in `crates/roughcut/src/app.rs` or `with_libmpv.rs`, failing tests that
  a return keeps the could-not-be-opened message and keeps a recording open, while an open clears
  the message; run them and see them fail, then make them pass (design, "One loop for one recording
  after another, in rc-player"). Done when those tests and `cargo test -p roughcut` pass.
- [x] 3.4 Run the loop in `crates/roughcut/src/without_a_window.rs` in place of the single
  `coordinator::run`, and give `Windowless` a way to open another file. Done when every existing
  test in that file still passes.
- [x] 3.5 In `without_a_window.rs`, with the real libmpv, write tests that: the numbered clip
  opened again while it plays rests on frame 0, shown as not playing; opened again right after a
  seek that is still on its way, it rests on frame 0 with the label at 0; a file that is no video,
  given straight to the player after a seek to a frame in the middle, is told as not opened and
  the clip rests again on that frame, label and picture both. Done when they pass five times in a
  row (`cargo test -p roughcut without_a_window`); a failure here goes back to group 2 or task 3.2
  (design, "News says which recording it is about" and "One loop for one recording after
  another, in rc-player").
- [x] 3.6 Added while building, found by the review of group 2: a seek the window still holds for
  the recording before must not reach the new one. In `crates/roughcut/src/app.rs`, with Slint's
  testing backend, write failing tests that when another recording is opened a seek that waits is
  forgotten, the playhead no longer stands at the time that was sought, and an answer to a seek
  sends no waiting seek while the recording cannot be used; run them and see them fail, then make
  them pass in `crates/roughcut/ui/main.slint` and its wiring (no design section; spec, "Opening
  another while the first is moving"). Done when those tests and `cargo test -p roughcut` pass.
- [x] 3.7 Added after the whole-diff review, on Kenny's yes: the earlier recording's picture must
  not be shown for the new one. In `crates/roughcut/src/app.rs`, with Slint's testing backend,
  write failing tests that the picture is not shown from the moment another recording is opened
  or gone back to until its first position arrives, and is shown from then on; run them and see
  them fail (design, "One loop for one recording after another, in rc-player").
- [x] 3.8 Make 3.7 pass in `crates/roughcut/ui/main.slint`, with as little as it takes. Done when
  3.7 and `cargo test -p roughcut` pass.
- [x] 3.9 Added on Kenny's yes: find out what the pinned libmpv does with a recording whose
  picture it cannot decode while its sound plays. Generate such a sample with FFmpeg beside the
  other test samples (one `ffprobe` accepts as video), and in
  `crates/roughcut/src/without_a_window.rs`, with the real libmpv, open it and ask for play,
  pause, a seek and a step. Report what is answered and what is left waiting before building
  anything; if no such sample can be made, stop and say so (design, "A picture that cannot be
  decoded").
- [x] 3.10 By what 3.9 showed, and by Kenny's rule (sound only if it is easy, a message
  otherwise): either keep the sound-only playing and hold it with the test of 3.9, or write
  failing tests with the fake libmpv in `crates/rc-player/src/coordinator.rs` that a recording
  libmpv has no picture for is stopped as a file that will not play, see them fail, and make them
  pass through the `Libmpv` trait, `player.rs` and `commands.rs`, with a real-libmpv test in
  `without_a_window.rs` that the sample is told as not opened and the recording before it comes
  back (design, "A picture that cannot be decoded"). Done when those tests and
  `cargo test --workspace` pass.

## 4. The close never waits without a limit

- [x] 4.1 In rc-player, in a new small module for telling of the close, write failing tests: once
  told, the next arrival read is the close, also when the queue was full when it was told; telling
  never waits on a full queue; telling twice is the same as once. Run them and see them fail
  (design, "The close never waits without a limit").
- [x] 4.2 Make 4.1 pass, and use it for both sends on the window's thread (`AskedByTheWindow` in
  `crates/roughcut/src/app.rs`, the picture's teardown in `app/with_libmpv.rs`), in the
  coordinator's `serve` and in the loop of group 3 where it waits for a recording or for the
  close. Done when 4.1 passes, a new test in `coordinator.rs` shows a close told while the queue
  is full ends the serving, and `cargo test --workspace` passes.
- [x] 4.3 In `crates/rc-player/src/listener.rs`, write a failing test that letting go of the
  listener returns within its limit when the listener's thread never ends, through a seam that
  lets a test supply such a thread; run it and see it fail (design, "The close never waits without
  a limit").
- [x] 4.4 Make 4.3 pass in `listener.rs`, and in `crates/roughcut/src/without_a_window.rs` make
  `Windowless::drop` fail the test, unless it is already panicking, when the coordinator has not
  ended in time. Done when 4.3 passes and the tests of `without_a_window.rs` do.
- [x] 4.5 In `crates/roughcut/src/app/with_libmpv.rs`, write a failing test of the wait for the
  coordinator's thread as a function of its own: a result handed over in time is returned; none
  within the limit gives the error that the player did not end, without waiting longer. Run it and
  see it fail (design, "The close never waits without a limit").
- [x] 4.6 Make 4.5 pass and use it in `run`: the thread hands its result over a channel, the wait
  ends 4 seconds after the window stopped running, and the error reaches `main` through
  `crates/roughcut/src/app.rs`. Done when 4.5 passes and the close-timings line is still written
  on a close in time.
- [x] 4.7 In `coordinator.rs` and `app/with_libmpv.rs`, change the tests of the summary line to
  expect it without `volume=`; run them and see them fail. Then remove the volume read from
  `coordinator.rs`, `Libmpv::volume` from the trait and from `player.rs`, and the `volume`
  property name from `commands.rs` (design, "The close never waits without a limit"). Done when
  those tests pass and a search for `fn volume` in `crates/rc-player` finds nothing.
- [x] 4.8 Added after the whole-diff review, on Kenny's yes: in `crates/rc-platform/src/`, write a
  failing test that a process asked to end at once is gone with the exit code it was given,
  without running what an ordinary exit runs; the test starts its own test binary again as a
  child and opens no window. Run it and see it fail, then make it pass with Windows's
  `TerminateProcess` behind a safe function (design, "The close never waits without a limit").
- [x] 4.9 In `crates/roughcut/src/app/`, write failing tests of the watchdog as a function of its
  own, with the ending passed in: told of the close and not ended within the limit, it ends
  RoughCut once; ended in time, it does not; never told of the close, it does not. Run them and
  see them fail (design, "The close never waits without a limit").
- [x] 4.10 Make 4.9 pass and use it in `run` in `crates/roughcut/src/app/with_libmpv.rs`: both
  places that tell of the close (`AskedByTheWindow` in `app.rs`, the picture's teardown) also
  start the watchdog's count, and past 4.5 seconds it writes one line to stderr and ends the
  process through 4.8. Done when 4.9 passes, the close-timings line is still written on a close
  in time, and `cargo test --workspace` passes.
- [x] 4.11 Added while building 4.10, on Kenny's yes: when the 4-second wait for the coordinator's
  thread gives up, `run` in `crates/roughcut/src/app/with_libmpv.rs` writes the failure to stderr
  and ends the process through 4.8, in place of returning it to `main`. No test can run this
  without ending its own process; the test of 4.5 still holds the wait itself (design, "The close
  never waits without a limit"). Done when `cargo test --workspace` passes.

## 5. Checks in the app's window

- [x] 5.1 Covered by tests, confirm they exist and pass: a return keeps the message and the
  recording (3.3); another recording opened while the first plays or moves rests on its first
  frame, paused (3.5); a file that will not play brings the earlier recording back on its frame
  (3.5); a close told on a full queue ends the serving (4.2); a player that does not end is not
  waited for past the limit (4.5) (no design section). Done when `cargo xtask gate` is green and
  each of these tests is named in the summary.
- [x] 5.2 Manual: only the real window shows the picture and the real file chooser. With Kenny's
  go, in one run: open a recording, play it, open a second one while it plays and see its first
  frame paused at 00:00:00.000 with no sound; drag on the timeline and open the first again at
  once, and see frame 0; close while playing and see the process gone at once (no design section).

## 6. Follow-up harvest

- [x] 6.1 Fix each quick fix the earlier groups added to this group
- [x] 6.2 List each other out-of-scope issue discovered during implementation as a follow-up
  candidate in the completion summary; record them (see openspec/followup/README.md) on Kenny's go.
- [x] 6.3 Quick fix added by group 4: in the tests of `crates/rc-player/src/coordinator.rs`,
  `a_window_that_closed_after_asking` sends with a wait into its own 64-place queue before anyone
  reads it; use a send that does not wait, as the other helpers there do.
- [x] 6.4 Quick fix added by the review of 3.7: the four tests of `the-picture-is-shown` in
  `crates/roughcut/src/app.rs` read the window's property, not the picture. Name the `Image` in
  `crates/roughcut/ui/main.slint` and let the tests also look for it, so they fail when the
  `Image` stops using the property.
- [x] 6.5 Quick fix added by the review of 3.10: in the tests of
  `crates/rc-player/src/coordinator.rs`, add one where a recording gone back to has no picture:
  it ends for want of a picture, `stop` is the last thing sent and no seek is sent.
- [x] 6.6 Quick fix added by the review of 3.10: in the tests of `coordinator.rs`, add one where
  libmpv has no picture any more when a later seek lands on a recording already shown: nothing
  is stopped and the position is shown, so the question stays asked once per recording.
