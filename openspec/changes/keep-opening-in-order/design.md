# Design

## Context

See proposal.md for why. What shapes the approach:

- `Opener::open` in `crates/roughcut/src/app/with_libmpv.rs` starts one thread per chosen file.
  The thread checks the file with `ffprobe` (`Source::open`). A file that passes goes into a
  channel of sources and wakes the loop with `Arrived::Open`; a file that is refused is told to
  the window straight from that thread.
- The loop in `crates/rc-player/src/recordings.rs` asks for the newest recording through a closure.
  Today that closure takes the source that arrived last (`sources.try_iter().last()`), which is
  the check that finished last, not the file chosen last.
- What the loop tells reaches the window through an `Outbox` and `put_in` in
  `crates/roughcut/src/app.rs`. `ForTheWindow::Opens` empties the message. The opener's own
  message does not pass the outbox, so the two can arrive in either order.
- `ForTheWindow::NothingIsOpen` only sets `a-recording-is-open` to false. `main.slint` shows the
  time and the Play/Pause text whether a recording is open or not.
- The coordinator in `crates/rc-player/src/coordinator.rs` takes a recording as its own once it
  hears the start of the playlist entry it loaded (`ItsStart`), and as landed once it hears a
  restart after that. When libmpv says it lost events (`News::EventsLost`), the coordinator looks
  again only at a seek or a step that is on its way, not at a recording that is.
- In the mpv manual of the pinned build, `playlist/N/playing` is true for the entry that is being
  loaded, played or unloaded, and is set with the start of the file. In its source
  (`mp_property_seeking` in `player/command.c`), `seeking` cannot be read until playback of a file
  is set up, and is false only once its restart is complete.

## Goals / Non-Goals

**Goals:**

- The order of choosing decides, not the order in which checks or messages arrive.
- rc-player's loop keeps taking "the newest recording" without knowing how files are chosen.

**Non-Goals:**

- Stopping a check that nobody waits for any more.
- Recovering a failure of a file that was lost among lost events (proposal, new candidates).
- Checking files one at a time. A slow check of an older file must not hold up a newer one.

## Decisions

### Every choice gets a rising number

`Opener::open` takes the next number from a counter it shares with its clones, before it starts
the thread, so the numbers follow the order of choosing: the Open control on the window's thread,
and the recording RoughCut was started with. `Source` carries the number of its choice.

It lives in `roughcut`, in a new `crates/roughcut/src/choices.rs`, because choosing a file is the
window's business. rc-player may not know the window and needs no change for it.

Alternative: one thread that checks the files one after another in the order chosen. It keeps the
order without numbers, but a slow check of a file Azzey has already moved on from would hold up
the one he wants, and the opener's message would still race the loop's.

### The loop is handed only a choice newer than the last one it got

The closure that `serve_one_recording_after_another` gives the loop becomes a small type in
`choices.rs`: of the sources that wait it takes the one with the highest number, and hands it over
only if that number is higher than the last one it handed over. A check of an older file that
finishes late is dropped there, with a line on stderr.

A type of its own, so that it is tested without a window and without a player.

### The message belongs to a choice

`ForTheWindow::Opens` and `ForTheWindow::CouldNotBeOpened` carry the number of their choice. The
window keeps the number of the newest choice it was told of, as a property of `MainWindow` beside
the message. `put_in` follows two rules:

- A message is shown only if its choice is not older than that number, and then becomes it.
- `Opens` empties the message only if its choice is newer than that number, and then becomes it.

`GoesBackTo` empties nothing, as today. With these rules the result is the same in whatever order
the opener's message and the loop's news arrive. The opener's refusal goes through `put_in` too,
in place of setting the message itself.

The number is kept in the window because `put_in` is a function of the window and what it is
told, which is what lets Slint's testing backend test every order.

Alternative: send the opener's refusal through rc-player's loop, so that one queue orders
everything. It would teach the loop about files that never became a recording, for a concern that
is only the window's.

### With nothing open, the window is put back to how it started

`put_in` handles `ForTheWindow::NothingIsOpen` with one function in `app.rs` that sets what a
recording had put there back to the values of a window that never opened one: the time and the
position to zero, the length to zero, `playing` to false, no markers and no clips, and what was
sought forgotten (`forget-what-was-sought`, which opening a recording already calls). The message
is left alone.

It is in `roughcut` because it is about properties of the Slint window. The loop already tells
`NothingIsOpen` at the right moments.

### Lost events are a reason to look at a recording that is on its way

When the coordinator hears `News::EventsLost` while `OnItsWay::TheRecording`:

1. If it has not heard its start, it asks libmpv whether the entry it loaded is the one playing.
   If so, the start is taken as heard. If not, it keeps waiting: the start is still to come.
2. If its start is heard, now or before, it asks whether libmpv is seeking. Only a clear "no"
   means the restart was among what was lost, and the recording is then taken as landed the way a
   restart does it, with the question about its picture. A `seeking` that cannot be read means
   the file is still being set up, so it keeps waiting. That differs from a seek on its way, where
   a `seeking` that cannot be read is taken as landed.

The question "is the entry I loaded the one playing" is one more method of the `Libmpv` trait,
answered by `Controls` in `crates/rc-player/src/player.rs` from `playlist/0/id` and
`playlist/0/playing`; the property names go into `commands.rs` beside `ENTRY_JUST_LOADED`. It
stays in rc-player, which reads libmpv only through rc-platform's safe surface.

When the entry could not be read at the load (`AwaitedWithoutKnowingItsEntry`), `playlist/0/playing`
alone decides: after a load that replaces the playlist, the first entry is the one loaded.

Alternative: ask on a timer while a recording loads. It would also catch a loss libmpv does not
tell of, but libmpv does tell, and a timer adds a wait to every open.

## Risks / Trade-offs

- [No test makes the real libmpv lose events] → its queue overflows only when nothing reads it for
  a long time. The coordinator's behaviour is tested with the scripted libmpv; one test with the
  real libmpv holds what the two properties say before a load and once a recording is shown.
- [`playlist/N/playing` and `seeking` are read from the manual and the source the review fetched
  for the pinned build, not from the fetched DLL] → the test with the real libmpv is written
  first; if it shows otherwise, the builder stops and says so.
- [A message about an older file is dropped when a newer choice was already told] → that is the
  rule the spec asks for; the line on stderr still names the older file.
- [Two checks still run at once] → each is a short `ffprobe`; only the newest result is used.
- [The number lives in a Slint property, which is an `int`] → it counts choices in one run of
  RoughCut and cannot run out in practice.
