---
id: F23
title: The paused-seek test with the real libmpv fails now and then
found: 2027-01-02
source: steady-the-player
capability: recording-playback
location: crates/roughcut/src/without_a_window.rs:436
type: test-gap
size: M
---

## What
`a_paused_seek_shows_exactly_the_frame_asked_for_and_steps_show_its_neighbours` failed once in a
full gate run: for a seek to frame 730 the picture showed frame 730 and the label frame 1293.

The cause is in the test harness, not in the player. The harness decides that libmpv and its
coordinator are at rest by asking libmpv itself whether it still seeks and by sending the
coordinator a command to answer. libmpv's news takes another road: libmpv, the listener thread,
then the coordinator's queue. When the listener thread is late, the harness reads the label before
the coordinator has heard that the seek landed.

## Why it matters
A gate that fails without a fault in the app teaches everyone to run it again. Every test that
waits with `shown_at_rest` can fail this way, not only this one; it asks 335 times in a run, so it
is the likeliest. `add-keyboard-controls` adds tests that seek and step through the same wait.

## Notes
Looked at on 2027-01-02, in a scratch copy of the repository; nothing was changed in it.

- The frames the test asks for come from a fixed seed. The ask just before "seek to 730" is a step
  back to 1293, so the wrong label was the answer before, left standing.
- The test as it is, run 24 times with 8 side by side, passed 24 times. Load alone did not
  trigger it, and the failing gate run was not reproduced.
- With every 40th piece of libmpv's news held back 30 ms in the listener, the test failed: 7 of
  335 answers wrong, each with the right picture and the label of the answer before, each right
  300 ms later. `a_seek_and_a_step_asked_right_after_a_landing_rest_one_frame_from_the_place_sought`
  failed 10 of 10 with the same delay. So a late listener gives exactly this failure; that it is
  what happened in the gate run is an inference.
- Waiting until the label is where libmpv stands is not enough. It fixed the paused-seek test
  under the delay, but the seek-and-step test still failed 30 of 30: the label agrees for a
  moment while the coordinator still holds a step it has not sent. A seek to the frame already
  shown, followed by a step, has the same hole.

Two ways to let the harness know the coordinator has caught up:

- **A mark through libmpv's own news.** The harness sets a `user-data` property that the
  coordinator's libmpv client observes, and watches the listener receive it; everything libmpv
  said before has then been passed on, and the command the coordinator answers next proves it
  was taken. Prototyped in the scratch copy: with the delay, each of the two tests passed 10 of
  10 and the whole `roughcut` suite 5 of 5; without the delay the suite passed 3 of 3.
  - It needs one addition to rc-player behind `test-support`: a way for a test to watch the
    events the listener receives, and to observe one more property on the player's client. The
    coordinator is not touched.
  - The mark is set twice, because libmpv hands out property changes in a round over the
    properties (`gen_property_change_event` in `player/client.c` of the pinned build), and the
    harness also checks that the number of the newest seek did not move, which shows the
    coordinator sent nothing more.
  - The suite took about 27 s with it, against about 21 s before.
- **The coordinator says when nothing is on its way and no step waits.** Not prototyped; judged
  from the code. It needs a hook inside the coordinator, which is the most delicate code, and it
  covers only seeks and steps: news that arrives while nothing is on its way, such as the last
  position after a pause, would still race.

The first way is the one the session that looked recommends. Kenny has not decided.
