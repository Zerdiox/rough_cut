# Progress: steady-the-player

## State

Written: 2027-01-02 after 3340ec0
Goal: build the change with sub-agents and get a pull request ready against `main`
Uncommitted: none
In progress: none
Next:
1. Kenny answers the three questions under "Not checked" in the Log (the watchdog, the earlier
   picture while the next recording loads, a file whose picture cannot be decoded). A yes to one
   becomes a new task in `tasks.md`, built before 5.2.
2. Task 5.2, the manual check in the real window, with Kenny's go and Kenny at the screen.
3. Group 6: the quick fix 6.3, Kenny's answers on the follow-up candidates below, then the
   archive on this branch.

## Log

### 2027-01-02, groups 1 to 4 and task 5.1
- Kenny's go: create the branch, have sub-agents build groups 1 to 4, commit each group, push
  the branch and open a draft pull request. Several groups in one session, implementation in
  sub-agents and a commit per group without asking again were his choice for this change.
- Commits: b43d699 (group 1), bf06c62 (group 2), e84dcd1 (group 3), 1097ffb (group 4), 3340ec0
  (5.1, gap calls, layout line).
- Checked: `cargo xtask gate` green before each commit, last with 522 tests. Each group read by
  the `rust-pitfall-reviewer` agent: no "must fix" in any group. The whole diff read against the
  delta spec and the design by a read-only agent. The three real-libmpv tests of 3.5 passed five
  times in a row twice, as the builder reported; not rerun five times by the coordinating session.
- Decided: task 3.6 added (a seek the window still holds for the earlier recording), found by the
  review of group 2.
- Decided: going back is only for a newly opened recording that showed no frame yet, as the
  design says; the builder's first version also went back for a recording that failed long after
  it was shown. Written into the delta spec with two other gap calls.
- Decided: closing during the first unpacking of the tools gives up after 4 seconds. Read in
  `crates/rc-tools/src/bundle.rs`: unpacking goes into a `.partial-<pid>` folder that is renamed
  last, so a half-unpacked folder is never taken for complete. Not run.
- Gap calls not in the delta spec, because no user sees them or they are error cases:
  - libmpv refusing the pause before a load: the recording is not loaded.
  - A seek asked before the first frame is not done but is answered, so the window does not wait.
  - The pause before a load is not counted in `sent:` of the summary line.
  - libmpv's quit and destruction now fall under the 4 seconds.
  - `join_returned_ms` keeps its name though nothing is joined, and now includes letting go of the
    player.
  - If libmpv refuses the exact seek of a return, the recording rests on frame 0.
- Not checked: three questions for Kenny, each a place where the code does not yet meet the delta
  spec.
  - Freeing libmpv's render context runs on the window's thread with no limit, before the 4-second
    wait can start (`crates/roughcut/src/picture.rs`). With a stuck player and a recording open,
    "Closing when the player does not answer" is not guaranteed. Read from libmpv's `render.h` and
    Slint's source, not seen in a run. A watchdog started when the close is told would close it;
    it changes the design.
  - While the next recording loads, the viewer keeps showing the last picture of the one before,
    beside 00:00:00.000. The spec says the earlier picture is not shown for the new one. Hiding it
    until the first frame lands gives a short black moment at every open, and would also hide the
    brief frame 0 on a return. Read from `main.slint`, not seen in a window.
  - A file whose picture cannot be decoded but whose sound can would be shown as open, with no
    message and no return, because libmpv plays on with sound only. From mpv's manual, not
    reproduced with the pinned build; no sample file exists for it.
- Not checked: the design's sentence that the time stays hidden during a return is not what was
  built: the time reads 00:00:00.000 until the frame lands. Which of the two changes depends on
  the second question above.
- Not checked: follow-up candidates, not recorded yet, waiting for Kenny's go.
  - `a_paused_seek_shows_exactly_the_frame_asked_for_and_steps_show_its_neighbours` failed once in
    about ten gate runs: the picture showed the frame asked for, the label an earlier frame. It
    passed six times in a row on its own. Cause not looked at.
  - A seek of the earlier recording can still reach the new one when the window's thread stalls
    for a whole load; commands carry no sign of their recording.
  - Clip-end drags held for the earlier recording are not forgotten when another opens. Not
    reachable while recordings open without clips.
  - Events libmpv loses while a recording loads can leave it loading.
  - The hold-back of an earlier recording's news is proven only with the fake libmpv: with it
    switched off, the real-libmpv tests still passed 3 of 3, as the builder reported.
  - No test covers the joint between the loop and the window in `app/with_libmpv.rs`, nor the
    scenario "Closing when the player does not answer" as a whole.
  - `Closing` has one field left and could be folded into `Ran`.
  - The test build of rc-platform prints `LNK4199: /DELAYLOAD:libmpv-2.dll ignored`.
  - An `ffprobe` started by the opener thread is not stopped at close.
