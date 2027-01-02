# Progress: steady-the-player

## State

Closed: 2027-01-02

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

### 2027-01-02, Kenny's three answers (tasks 3.7 to 3.10 and 4.8 to 4.11)
- Kenny's go: build his three answers with sub-agents on this branch, commit each and push to
  the draft pull request. His answers: yes to the watchdog; the earlier picture may turn black,
  without much complexity; sound only for an undecodable picture if it is easy, a message
  otherwise. Later, on the builder's finding: yes, the 4-second wait ends the process at once too.
- Commits: 98cfe80 (the watchdog), 7e04267 (the picture), d6a4bc0 (a recording without a picture).
- Checked: `cargo xtask gate` green before each commit, run by the coordinating session, last with
  544 tests. The watchdog read twice by the `rust-pitfall-reviewer` agent, the other two once: one
  "must fix", fixed (the 4-second wait still ended with an ordinary exit). The three real-libmpv
  tests with the undecodable samples passed five times in a row, as the builder reported; not
  rerun five times by the coordinating session.
- Decided: sound only was not the easy option, so such a recording is refused with the message.
  Seen by the builder with the real libmpv: seeks land on the sound, steps move nothing, and on
  the sample whose decoder gives no frame a step ended the process with an access violation
  inside libmpv, 4 of 4 runs. Written into the delta spec as a scenario.
- Decided: the question about the picture reads `video-dec-params/w`, because the selected track
  and the container's size are both still there for the noise sample. That a healthy recording
  always has it at its first restart is read from mpv's source at the pinned commit by the
  reviewer, not from the fetched DLL.
- Decided: `stop-playback-on-init-failure` is not used; it also refuses a recording whose sound
  cannot be set up.
- Decided: the process is ended with `TerminateProcess`, because an ordinary exit unloads libmpv
  first. Read from Windows's documentation of `ExitProcess`, not seen in a run.
- Gap calls not in the delta spec: when libmpv cannot say whether it has a picture, the recording
  is served; after a slow teardown the watchdog can be first and a failure of the window itself is
  then not told.
- Not checked: nothing was run in a real window. The two endings of the process and the wiring in
  `run` are held by reading only. The three later commits were not read against the delta spec by
  a whole-diff agent.
- Not checked: review findings left as they are.
  - No test runs the two endings themselves; a test that starts a child process could.
  - That both places that tell of the close tell the watchdog is held by the types in `run`.
  - The test of the process ending throws away the child's stderr at its limit, and its control
    relies on a thread-local destructor running at an ordinary exit.
  - A close told between a recording's restart and the question about its picture stops a healthy
    recording with a wrong line on stderr.
- Not checked: follow-up candidates, not recorded yet, waiting for Kenny's go. The nine of the
  entry above, still open, and four new ones:
  - `a_paused_seek_shows_exactly_the_frame_asked_for_and_steps_show_its_neighbours` failed once in
    about ten gate runs; it failed in none of the gate runs of this entry. Cause not looked at.
  - A seek of the earlier recording can still reach the new one when the window's thread stalls
    for a whole load.
  - Clip-end drags held for the earlier recording are not forgotten when another opens.
  - Events libmpv loses while a recording loads can leave it loading.
  - The hold-back of an earlier recording's news is proven only with the fake libmpv.
  - No test covers the joint between the loop and the window in `app/with_libmpv.rs`, nor the
    scenario "Closing when the player does not answer" as a whole.
  - `Closing` has one field left and could be folded into `Ran`.
  - The test build of rc-platform prints `LNK4199: /DELAYLOAD:libmpv-2.dll ignored`.
  - An `ffprobe` started by the opener thread is not stopped at close.
  - New: if the window's thread is already stuck in a libmpv call when the user closes, the close
    is never told and neither limit starts.
  - New: a recording that decodes at first and cannot be decoded later still opens; a step there
    may end the process as it did on the noise sample. Not reproduced.
  - New: a large file whose decoder gives no frame may take a while to be refused. Not measured.
  - New: `main` writes a failure to stderr after `run` has returned, without a limit.

### 2027-01-02, task 5.2 and the follow-up harvest
- Kenny's go: run the manual check; then tick 5.2, have a sub-agent build the quick fixes, and
  record the follow-ups except one. His go did not name the whole-diff review, the archive or
  marking the pull request ready, so none of those was started.
- Commits: e6bf411 (5.2 and the follow-ups F23 to F28), a71b567 (the quick fixes 6.3 to 6.6).
- Checked: task 5.2, run by Kenny in the real window. In his words everything worked as expected;
  he saw no flash of the earlier picture and the black moment is fine. Seen by the coordinating
  session: exit code 0, no RoughCut process left, everything ended 46 ms after the window stopped
  running, the close-timings and summary lines written, nothing refused and no other line on
  stderr.
- Checked: `cargo xtask gate` green before a71b567, with 546 tests. Each of the three new checks
  was seen by the builder to fail against the code broken on purpose.
- Decided: the candidate "a seek or a clip-end drag held for the earlier recording can reach the
  new one" is not recorded, on Kenny's word: he did not see it happen. The other candidates are
  F23 to F28; Next ID is F29.
- Not checked: the quick fixes were not read by the `rust-pitfall-reviewer` agent; they are test
  code, read by the coordinating session.

### 2027-01-02, the whole-diff read and the archive
- Kenny's go: run the whole-diff read, archive the change with its specs synced, commit and push
  that to this branch, and mark pull request 2 ready for review. On the read's findings: narrow
  the scenario's words and record both follow-ups.
- Commits: 6523a8a (the test for the other half of the scenario, five wording fixes in the
  design), 24bf031 (the scenario narrowed, F29 and F30).
- Checked: the whole diff at c29651e read against the delta spec and the design by a read-only
  agent. It found no contradiction on the main paths and no broken rule, and the commits 98cfe80,
  7e04267 and d6a4bc0 match the spec and the design.
- Checked: `cargo xtask gate` green before 6523a8a and again before the archive, both with 547
  tests. `pnpm exec openspec validate --all --strict` passed before 24bf031. The new test was seen
  by its builder to fail against the loop changed on purpose to go back; not rerun that way by the
  coordinating session.
- Decided: the scenario "A file chosen while another was still loading" now speaks of a second
  file that has video in it but cannot be played. A file refused before it reaches the player
  leaves the first file loading, which is part of F29.
- Decided: F29 (files chosen close together are probed apart) and F30 (a recording that failed
  leaves its time on screen) are recorded; Next ID is F31. F15 to F18 are resolved by this change.
- Not checked: findings of the read left as they are, none of them seen to happen.
  - "The frame where it stood" is near, not exact, when the recording before was playing or being
    sought at the moment the other file was chosen.
  - If the position cannot be read when a recording's first frame lands, the viewer stays black.
  - The watchdog stops watching when `run` returns, a moment before the process ends by itself.
  - The earlier picture could show for one redraw if the first position arrives before libmpv has
    drawn. Kenny saw no flash in the manual check.
- Not checked: a stuck player was not tried in the real window.
