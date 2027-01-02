# Design

## Context

See proposal.md for why. What shapes the approach:

- One libmpv core plays every recording of a run. One listener thread reads its events and puts
  them, as news, into the same bounded queue (64 places) that the window's commands and the
  request to open a recording go into. A coordinator is made per recording and reads that queue
  (`crates/rc-player/src/coordinator.rs`, `listener.rs`).
- News carries no sign of the recording it is about. A coordinator made for the next recording
  reads whatever is still in the queue, and whatever libmpv still says about the recording it is
  unloading, as its own.
- The loop that serves one recording after another lives in the window's wiring
  (`crates/roughcut/src/app/with_libmpv.rs`, `serve_one_recording_after_another`). The tests that
  run the real libmpv (`crates/roughcut/src/without_a_window.rs`) call `coordinator::run` once and
  so never open a second recording.
- libmpv's `pause` belongs to the core, not to a file: a recording loaded while another plays
  starts playing. Nothing pauses before a load today, while the spec says a recording opens paused.
  This is a finding of this plan, read from the code and not yet seen in the window; the first
  test of group 2 shows whether it is real.
- At close, the window's thread sends into the queue twice with a send that waits for room
  (`AskedByTheWindow::drop` in `crates/roughcut/src/app.rs`, and the picture's teardown in
  `with_libmpv.rs`), `run` joins the coordinator's thread, `Listening::drop` joins the listener's
  thread, and the coordinator asks libmpv for its volume to print it.
- The dependency rules decide where things go: rc-platform knows libmpv's C types and nothing of
  RoughCut; rc-player holds everything about playing that needs no window toolkit; `roughcut` holds
  the Slint window. `Source` (what ffprobe found) lives in `roughcut`, because rc-player may not
  depend on rc-tools.

## Goals / Non-Goals

**Goals:**

- News of one recording is never taken for another's.
- A recording that will not play costs Azzey nothing he had open.
- No wait at close is without a limit.
- The same loop serves recordings in the window and in the tests with the real libmpv.

**Non-Goals:**

- Finding out why a close sometimes takes a second or two longer without sound.
- Drawing the real picture in a test (F14) or driving the real window (F20).
- Trying a file in a second player before the open one is let go.

## Decisions

### News says which recording it is about

libmpv gives every file it loads a playlist entry id, unique for the life of the core, and names
it in the event that starts a file and the event that ends one (`mpv_event_start_file` and
`mpv_event_end_file` in `client.h` at the pinned build). The property `playlist/N/id` gives the id
of an entry; after `loadfile`, which replaces the playlist, entry 0 is the one just loaded.

- **rc-platform** (`mpv.rs`): `Event::StartFile` and `Event::EndFile` carry that id. This is the
  crate that reads libmpv's structs, so the id is read here, next to `end_of_file`.
- **rc-player** (`news.rs`, `commands.rs`, `player.rs`, `coordinator.rs`): the start of a file
  becomes news with its id, and a failed file names its id. Right after it asks for the load, the
  coordinator reads the id of its own recording through the `Libmpv` trait. Until it hears the
  start of that id, it takes no position, restart, seeking or end-reached news. A failed file with
  another id is not its failure. News about the core as a whole (paused, frames dropped, events
  lost) is always taken, since it arrives in order and is true whatever is loaded.
- If the id cannot be read, the coordinator says so on stderr and takes the first start it hears.
  That is no worse than today.

Alternatives: counting loads against starts fails when a second load replaces an entry that never
started. Giving each recording its own libmpv client means a listener thread and six observers per
recording. Numbering recordings through a `user-data` property, as seeks are numbered, marks a
place in the queue but not which file a later restart belongs to.

### A recording opens paused, and is asked nothing before its first frame

Before it asks for the load, the coordinator pauses the core and shows the window that nothing
plays. Play, Pause, steps and seeks that arrive before the recording's first frame has landed are
counted and not done: the window already disables its controls while a recording loads, so such a
command was meant for the recording before. A seek is still told as taken, so the window does not
wait for an answer that never comes. Dragging a clip's end is still answered, because it changes
no picture.

Alternative: libmpv's `reset-on-next-file=pause` would restore the pause at each load, but to the
value of the start option and only between files, which leaves the first load and the order of
news to reason about. One explicit pause is plainer and is visible in the tests with a fake libmpv.

### One loop for one recording after another, in rc-player

The loop moves from `with_libmpv.rs` into a new module of rc-player, beside the coordinator it
drives. It is generic over the recording it is handed and over what it tells the window, so it
needs neither `Source` nor Slint. `with_libmpv.rs` keeps the opener thread, hands the loop the
newest probed recording when it asks for one, and turns what the loop tells into window
properties. `without_a_window.rs` runs the same loop, which lets a test open a second recording.

The loop owns the rule this change adds. It keeps the recording that was open before: what it was
opened from, where it stood, and its marks as the coordinator left them (`Ran` hands back the last
position it knew and the marks). When a newly opened recording stops with a playback failure:

- it tells the window that the file could not be opened;
- if there was a recording before, and libmpv has not shut down, it opens that one again and asks
  for the frame where it stood;
- if there was none, or going back fails too, nothing is open. Going back is tried once.

Going back shows the frame by the coordinator's own exact seek, sent when the first frame has
landed and before any position is shown. That path is already proven frame-exact by the tests in
`without_a_window.rs`. The window is told of a return separately from an open, because an open
clears the could-not-be-opened message and a return must leave it.

The window shows no picture from the moment a recording is opened or gone back to until its first
position arrives (`ui/main.slint`): the texture still holds the last frame of the recording before,
which is not the new one's. The viewer is black for that moment.

Alternatives: `loadfile`'s options argument takes `start=<seconds>` and would avoid drawing frame
0 for a moment, but how exact that start is depends on libmpv's default seek rule, which no test
here covers; it can replace the seek later if the moment is noticed. Loading the new file in a
second core first, and letting go of the open one only when it plays, costs a second player per
open for a case not seen in practice.

### A picture that cannot be decoded

mpv's manual says a file whose picture cannot be set up plays on with its sound alone, unless
`stop-playback-on-init-failure` is set. That switch is not used: it also stops a recording whose
sound cannot be set up, which on a PC without a working sound device is every recording.

Two generated samples show what the pinned build does (`crates/rc-tools/src/sample.rs`, run with
the real libmpv in `without_a_window.rs`): one whose video no decoder knows, and one whose decoder
opens but gives no frame. `ffprobe` accepts both. libmpv starts both and tells a position, so each
would be shown as open. Play and pause are answered; a seek lands on the sound and not on a frame;
a step moves nothing, and on the second sample a step ends the process with an access violation
inside libmpv. So such a recording is a file that will not play, and is not played with its sound
alone.

When the recording's first restart has landed, and before any position is shown, the coordinator
asks libmpv through the `Libmpv` trait (rc-player) whether it has a picture for it. The answer is
read from `video-dec-params/w`, what the decoder itself gave out: the selected video track and the
size the container names are both still there for the second sample. With none, the coordinator
asks libmpv to stop, which unloads the file as an ordinary failed file is unloaded, and ends as a
failed file does. The loop then tells the window and goes back, with nothing new in it. When
libmpv cannot say, the recording is served and a line goes to stderr, because refusing a recording
that plays costs more than showing one that does not.

### The close never waits without a limit

- **Telling of the close** (rc-player, a small type shared by the window's wiring and the
  coordinator): a flag that is set, then a send that does not wait. The coordinator looks at the
  flag after every arrival. If the queue is full the send is lost, but a full queue means arrivals
  are waiting, so the coordinator wakes and sees the flag. Both sends on the window's thread use
  it, and so do the two loops that wait for a recording or for the close. It lives in rc-player
  because the coordinator must read it and the toolkit is not involved.
- **Waiting for the coordinator's thread** (`roughcut`, `with_libmpv.rs`): the thread hands its
  result over a channel, and `run` waits for it until 4 seconds after the window stopped running.
  Past that it writes the failure to stderr and ends the process at once, the way the watchdog
  below does and for the same reason: an ordinary exit unloads libmpv, and the unload can wait on
  what is stuck. The exit code is 1, and neither the close-timings nor the summary line is
  written. The player and the listener are owned by that thread in this case and are not
  touched. Four seconds leaves a second to leave within the spec's five.
- **A watchdog for what the window's thread itself waits on** (`roughcut`, beside
  `with_libmpv.rs`; the ending in rc-platform): the wait above starts only when the window has
  stopped running, and before that the window's thread frees libmpv's render context
  (`Leaving::free_the_render_context` in `crates/roughcut/src/picture.rs`), which waits for the
  core without a limit. So a thread of its own starts counting when the close is told, from
  either place that tells it. If RoughCut still runs 4.5 seconds later, it writes one line to
  stderr and ends the process. Half a second more than the wait above lets that one end first and
  tell its failures when the window's own teardown was quick, and stays within the spec's five;
  after a slow teardown the watchdog is first, and the process ends the same way. The process is
  ended with Windows's `TerminateProcess`, not an ordinary exit: an exit unloads libmpv first, and
  the unload can wait on the very thing that is stuck. The call is a Windows call, so it lives in
  rc-platform behind a safe function; the watchdog takes the ending as a parameter, which lets its
  tests run without ending anything. What is written to stderr before the ending is given a tenth
  of a second, since a stderr nobody reads must not hold the process either. A thread and a timed
  wait need no library.
- **Waiting for the listener's thread** (rc-player, `listener.rs`): the thread says when it ends,
  and `Listening::drop` waits for that for one second before it joins; past it, a line on
  stderr and the thread is left behind. This also ends the one hang the test harness could have:
  `Windowless::drop` letting go of the listener while the coordinator never read the queue. A
  coordinator that has not ended by then fails the test instead of printing a line.
- **No question to libmpv at close**: the volume read goes, with `Libmpv::volume`, the `volume`
  property name and the `volume=` field of the summary line. The volume RoughCut asked for is
  already held by the tests of the start options. What is left to tell at the end is the count of
  dropped frames, which the coordinator heard as news.

Alternative: `crossbeam-channel` has a send with a timeout and a `select`, which would do the
first point without a flag. It is a new dependency for one flag, and the std channel's
`recv_timeout` covers the two waits.

### The leftovers go before anything else is touched

`viewer_width` leaves the four commands (`asked.rs`), the counting, the window's callbacks in
`ui/main.slint` and their wiring in `app.rs`, and the tests that pass it. `sound_position` and
`sound_frames_in` leave `timing.rs`. `Volume` gives the number libmpv takes, 0 to 100, in place of
scaling a sample. `Closing.all_let_go_at` and the `session_dropped_ms` field of the close-timings
line go. The two error codes nothing reads leave rc-platform (`EVENT_QUEUE_FULL` and
`PROPERTY_NOT_FOUND`; confirm by search before deleting). The two names that say "spike" in
`crates/rc-player/src/lib.rs` are reworded.

This comes first because it shrinks the commands and the tests that every later group edits.

## Risks / Trade-offs

- [The id of the loaded entry is read one call after the load, and a start could be heard in
  between] → the start is news in the queue, read only after the coordinator has its id; nothing is
  lost.
- [Going back draws the earlier recording's first frame for a moment before the frame it stood on]
  → the picture is not shown and the controls cannot be used until the right frame has landed,
  while the time reads 00:00:00.000; `start=` is the way out if it is noticed.
- [The picture is shown when the first position arrives, which can be one redraw before libmpv
  has drawn the new frame] → the earlier picture could show for that one redraw; it was not seen
  in the real window, and showing the picture only once libmpv has drawn is the way out if it is.
- [A close that hits the limit leaves libmpv without its quit] → the process ends anyway, and
  Windows takes back what it held; the stderr line says it happened.
- [Four seconds could cut a slow but healthy close] → closes measured so far took about 30 ms, and
  one or two seconds at worst without sound.
- [The close-timings and summary lines change shape] → nothing in the repository reads them; their
  own tests are updated with them.
- [Commands dropped before the first frame could drop one the user meant for the new recording] →
  the window shows its controls as unusable until that frame, so none can be meant for it.
