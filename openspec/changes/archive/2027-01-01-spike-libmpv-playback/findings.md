# Findings

Numbers and verdicts from the libmpv spike, filled in as the groups finish. The thresholds are in
design.md; the first spike's figures are in `spike-slint-playback/findings.md`.

## 1. Before building

### The libmpv build (task 1.1)
`mpv-dev-x86_64-20261210-git-afd386480c.7z` from shinchiro's release 20261210, downloaded on
2026-12-31 into `spike/slint-playback/target/mpv/`. Its SHA-256 matches the one pinned in design.md.
Windows' own `tar` (bsdtar 3.8.9) unpacked it.

| File | Size |
|---|---|
| The archive | 32,156,873 bytes (30.7 MB) |
| `libmpv-2.dll` | 123,267,584 bytes (117.6 MB) |
| `libmpv-2.dll` compressed with zstd, level 19 | 38,574,568 bytes (36.8 MB) |
| `libmpv.dll.a` (MinGW import library) | 53,308 bytes |
| `include/mpv/client.h`, `render.h`, `render_gl.h`, `stream_cb.h` | 139 KB together |

- The archive ships **no licence text, no readme and no source notice**. A release that includes this
  DLL has to supply them itself. mpv's own `Copyright` file says the whole is "GPL version 2 or
  later" by default, and that linked libraries "can affect the final license".
- For shipping: compressed like FFmpeg's tools (35 MB for both), the DLL would add about 37 MB to
  the exe, and 118 MB to what is unpacked on first start.

### Linking and loading from another folder (task 1.3; threshold row "Shipping": the loading part passes)
Checked on 2026-12-31 by re-running the gate (358 tests, clippy clean, release build) and the version
mode, with no copy of the DLL beside the exe.

- **No MSVC import library has to be made.** The archive's MinGW `libmpv.dll.a`, copied under the
  name `mpv.lib`, links with MSVC's `link.exe` as it is: it holds the same short-format import
  members an MSVC import library holds, one per export (206). `build.rs` does the copy with
  `fs::copy`; no Visual Studio tool is run. Vuly's `dumpbin` and `lib.exe` steps are not needed.
- **`libmpv2-sys` asks the linker for `mpv` and nothing else**, so `build.rs` adds
  `cargo:rustc-link-search=native=<target\mpv>`.
- **Delayed loading works, also with the static C runtime**: `cargo:rustc-link-arg-bins=/DELAYLOAD:libmpv-2.dll`
  and `cargo:rustc-link-arg-bins=delayimp.lib`. `dumpbin /DEPENDENTS` lists `libmpv-2.dll` under
  "delay load dependencies" only.
- **The folder is used by loading the DLL by its full path before the first libmpv call**
  (`LoadLibraryW`), not by changing Windows' search path. The later delay-load by bare name then
  finds the module already loaded. Microsoft: "If the string specifies a full path, the function
  searches only that path for the module." This differs from design.md, which spoke of pointing
  Windows at the folder: `SetDllDirectory` would change the search for the whole process and be
  inherited by the FFmpeg child processes, and it would not turn a missing DLL into a readable error.
- **One `unsafe` block so far**, the `LoadLibraryW` call, in the one module allowed to hold `unsafe`.
- **Results:**
  - `ROUGHCUT_MPV=<target\mpv>` and `--mpv-version`: prints `mpv v0.42.0-269-gafd386480`, exit code 0.
  - `ROUGHCUT_MPV` unset: "Windows could not find and load libmpv-2.dll: The specified module could
    not be found. (os error 126); set ROUGHCUT_MPV to the folder that holds it", exit code 1.
  - Modes that need no libmpv start without the DLL anywhere.
  - Without the up-front load a missing DLL ends the process silently with exit code `0xC06D007E`,
    the delay-load helper's exception. The up-front load is what makes the failure readable.
- **Not handled:** a DLL that loads but lacks a function would still end the process that way.
- **For shipping, not tested:** `libmpv-2.dll` itself imports `vulkan-1.dll`, which is not part of
  Windows; it is in `System32` on this PC, where a graphics driver put it. A PC without it could not
  load libmpv. The same DLL exports 206 functions, 32 of them from a Blu-ray library it carries.
- **A consequence for building:** the spike no longer builds without `target\mpv\libmpv.dll.a`,
  because the binding always links, and `cargo clean` deletes that folder together with the download.

## 2. Picture in the window

Checked on 2027-01-01 by re-running the gate (414 tests in 17.1 s, clippy clean, release build) and
a muted run with `--player mpv`. Nobody has looked at the window yet: that the picture is right and
the interface intact is still to be checked by Kenny.

### What the muted run showed
The window opened on the recording, the time label read 00:00:00.000, the dark/light switch toggled
both ways, closing gave exit code 0 within 130 ms with nothing left running, and stderr held
`mpv summary: frames_rendered=3 opengl_errors=0`. The pipe player still plays as before: 234 frames
shown, 0 dropped, 4.9 ms for 99% of frames in an untouched 8-second run.

### How it is built
- `--player mpv` selects libmpv; `pipes` stays the default and its code is unchanged.
- In Slint's rendering notifier: at setup an RGBA texture and framebuffer and libmpv's render context;
  before each scene, ask libmpv whether a frame is ready, render it into the framebuffer with Slint's
  OpenGL state put aside and restored, and hand the texture to the viewer; after the scene, report
  the swap; at teardown clear the image, free the render context, then delete the texture.
- libmpv's wait for a frame's display time is switched off with `video-timing-offset=0`, so the UI
  thread never waits. The crate's render call has no way to pass the per-call switch Vuly uses.
- libmpv's new-frame callback, on libmpv's thread, sets one flag and posts at most one redraw request.
- libmpv is started with its own configuration, scripts, key bindings, on-screen controls and
  terminal output off, so nothing from an mpv installation on the PC is read.
- The file is loaded only after the render context exists, as `render.h` requires.

### The cost in `unsafe`
26 `unsafe` blocks, each holding one call, all in the one module tree allowed to have them:
24 OpenGL calls (creating and resizing the texture, saving and restoring state, handing the texture
to Slint), one pointer dereference to lend Slint's OpenGL function lookup to the binding, and the
`LoadLibraryW` from task 1.3. Every other module still forbids `unsafe`. The rest of the code calls
a safe surface whose functions can only be reached with proof that Slint made its context current.

### The binding crate is the weak part
Reading `libmpv2` 7.0.1 and mpv's source at the pinned commit turned up defects in the safe wrapper:
- **A struct of the wrong shape is handed to libmpv.** The crate's framebuffer struct has three
  integers and no C layout; libmpv's has four. It works with this build because libmpv reads only
  the first three, and a compile-time assertion in the spike pins their offsets. A libmpv that read
  the fourth would read past the allocation. This is why Vuly bypasses the wrapper.
- **A race when the render context is dropped**: the callback's closure is freed before libmpv stops
  calling it. The spike swaps in an empty callback first.
- **Its render context borrows the player**, and Slint's notifier needs a `'static` closure. The
  spike keeps the player alive for the whole program (one `Box::leak`) and tells libmpv to quit
  before the process ends; libmpv's destroy call is never made. Calling the raw functions instead, as
  Vuly does, would have cost about nine more `unsafe` blocks and two C callbacks.
- Smaller ones: a handle leaked when an option is refused; a C `int` read as `bool` in events.
For the conversion this means: either call libmpv's C functions directly in the platform crate, or
fix the crate. The wrapper as published is not something to build a product on.

### Not yet exercised
Closing while playing or seeking (after group 3), resizing the window, a render context that fails
to be created, a file ffprobe accepts and libmpv refuses.

## 3. Playing, seeking, stepping

Checked on 2027-01-01 by re-running the gate (503 tests in 25.1 s, clippy clean, release build,
still 26 `unsafe` blocks) and a muted run on the second screen. Nobody has watched or heard it yet,
and no mouse has dragged the timeline.

### Early answer on 60 frames a second
The 1080p60 clip, played untouched for 12.02 s on the second screen: libmpv rendered 722 new frames
into the window's texture (about 721 expected) and reported 1 dropped. The pipe player showed that
clip at about 32 frames a second. `frames_rendered` counts passes in which libmpv had a new frame and
its render call succeeded, before Slint draws the scene; it is not yet "shown on screen". The second
screen's refresh rate has not been read. The full measurement is task 5.3.

### What the muted runs showed on the recording
| Step | Result |
|---|---|
| Exact seek to 3422.8265 s while paused | 00:57:02.819, the same frame the pipe player shows |
| Step forward, then Step back four times (re-run) | .852, .819, .786, .752, .719: one frame each |
| Play | label advanced 3.036 s in 3.032 s |
| Seek to 1000 s while playing (sub-agent) | kept playing from there |
| Pause (re-run) | label stood still over three reads in 3 s |
| Seek to the end (sub-agent) | 01:54:05.605, the last frame; Step forward stays; Play starts again from the beginning |
| Clip end set before its marker (sub-agent) | reads back 57.047 s, clamped as in the pipe player |
| Close while playing, and 36 to 40 ms after a seek (sub-agent) | exit code 0, nothing left running |
| Idle and paused for 5 s (sub-agent) | no measurable processor time |

### An anomaly seen once and not explained
In one of the sub-agent's six runs, three of five Step back presses moved two frames and a Pause did
not hold (the label crept on by 1 s over 1.7 s). Its other runs and the re-run above, which repeated
the sequence, were exact. libmpv alone, driven without a window, stepped exactly one frame 150 times
out of 150, and the coordinator's unit tests send one step per command. Two explanations remain:
input reaching the spike's window from elsewhere while the PC was in use, or a race in the
coordinator that only shows with real timing. Task 4.1's test steps the real libmpv hundreds of
times without a window, and the summary line is to count commands received against commands sent.

### How it works
- Play and Pause set libmpv's `pause`; the button follows the `pause` libmpv reports, not the command.
- A resting seek is `seek <t> absolute+exact`, with t half a frame before the wanted frame. mpv's
  source at the pinned commit shows the first frame at or after the target minus 5 ms, so the
  half-frame margin is safe below 100 frames a second; the manual itself does not say.
- While the strip is dragged, seeks are `absolute+keyframes`; letting go sends one exact seek. The
  window tells the coordinator which kind a seek is; the pipe player ignores that.
- Steps are `frame-step 1 seek` and `frame-step -1 seek`. libmpv ignores a step sent during an exact
  seek, so a step asked meanwhile is held and sent when the seek lands.
- `frame-step -1` does nothing at the natural end of the file; stepping back from the last frame is
  an exact seek to the frame before it.
- A seek has landed when libmpv sends `PLAYBACK_RESTART` and `seeking` reads `no`; the position is
  then read directly, because the observed `time-pos` arrives up to 50 ms later.
- The coordinator waits on the window's command channel for 5 ms while libmpv may have news and
  100 ms otherwise, and polls libmpv's events each turn.

### More of the binding crate's defects, avoided
Reading a yes/no property as `bool` lets libmpv write four bytes into a one-byte slot, and setting
one hands over the wrong type; the spike reads and sets such properties as text. Node formats hit an
`unimplemented!()`; nothing is observed as a node.

### Where it differs from design.md
- libmpv's `time-pos` at the very end can read the end of the sound (01:54:05.653) while the picture
  is the last frame (.605); the label is not corrected.
- Play restarts from the beginning whenever the position is at or past the last frame.
- `mpv_dropped` in the summary is the last value libmpv reported, because the property is gone once
  the render context is freed.

## 4. Exact frames

Checked on 2027-01-01 by re-running the gate (542 tests in 42.4 s, clippy clean, release build). No
window was opened for this group. The tests run the real coordinator against the real libmpv with no
video or sound output, so they do not cover the drawing into the window.

### Exact frame (threshold rows "Exact frame" and "Resting frame after a drag": pass without a window)
- **200 exact seeks, 45 steps forward and 90 steps back on the numbered clip: every picture carried
  the frame asked for**, in 22 runs of the test (4,400 seeks and 2,970 steps in all). The label must
  match too, and the coordinator must have sent exactly one libmpv command per window command.
- **Letting go after a drag rests on the frame of the place let go**: 20 places, each a run of 12
  fast seeks a few milliseconds apart followed by the exact one, right every time in 11 runs.
- The pixels come from libmpv's `screenshot-raw video rgba` with `vo=null`: the decoded frame at the
  video's own size, 1920x1080, not scaled. `vo=libmpv` without a render context has no video at all
  and refuses the command.
- The tests fail, not skip, without the DLL or FFmpeg, each with a one-line message. They add about
  21 s to the suite, which now takes about 45 s.
- Reading the screenshot needs 13 more `unsafe` blocks, compiled only for tests. The release exe
  still has 26.

### A race found and fixed: a seek taken as landed too early
This is the review's second "must fix" finding, found independently by running.
- libmpv's `seeking` property reads "no" between taking a seek command and starting the seek:
  measured, 167 times of 300 straight after an exact seek.
- The coordinator took "restart event heard and `seeking` is no" as a landing. A restart from the
  previous operation, heard just after a new seek was sent, was therefore taken for the new seek's
  landing, and a step held for that landing was sent too early: the picture rested on the wrong
  frame in 18 of 60 rounds of "seek, then step, right after an earlier landing".
- A user reaches it by dragging, letting go, and stepping within about 100 ms.
- Fix: after each seek or step libmpv accepts, the coordinator writes a rising number into a libmpv
  user property and ignores restarts until libmpv reports that number back. After the fix: 480
  rounds, none wrong, plus scripted tests of the ordering.
- The fix rests on the order of mpv's playloop (a queued seek begins before property changes are
  sent), read in its source at the pinned commit and not documented. The review's suggestion, to use
  libmpv's documented "seek started" event, is the alternative for the conversion.

### The Step back and Pause anomaly was not reproduced
Without a window: 102 runs of "seek, step forward, step back five times" 900 ms apart, 108 more with
0 to 20 ms between commands, 360 rounds of steps during a seek in flight, and 102 runs of "play,
pause, read the position six times over two seconds", 30 of each kind with the real sound device at
volume 0. Every step moved one frame and every pause held. The race above needs a stale restart,
which a 900 ms sequence never has, so it does not explain that run. What remains is input the
window received from elsewhere; the summary line now counts commands received and sent per kind, so
the next occurrence shows which it was.

### The summary line now reads
`mpv summary: frames_rendered=.. opengl_errors=.. volume=.. mpv_dropped=.. received: play=..
pause=.. seek_resting=.. seek_dragging=.. step_forward=.. step_back=.. drag_clip_end=.. sent:
pause_yes=.. pause_no=.. seek_exact=.. seek_keyframes=.. frame_step_forward=.. frame_step_back=..`

## Review after group 3

The review agent read the libmpv player on 2027-01-01, from the code, the pinned crates' sources,
libmpv's headers and mpv's C source at the pinned commit. Nothing was run. The gate was green before
it started. 16 findings; two are "must fix". The lines behind them are still to be checked by hand
once group 4's edits to the same files have landed.

### On the anomaly
No path in the coordinator or the window's wiring sends two `frame-step -1` for one Step back, and
none un-pauses after a Pause: steps are counted in one place and subtracted where they are sent, and
`pause=no` is sent only for a Play command. What fits the symptoms, most likely first:
- **Real input reaching the window.** A focused Slint button fires on Space or Return, key repeat
  included. One extra activation of Step back gives exactly two frames; one on Play/Pause gives a
  Pause that does not hold.
- **libmpv repeating a step itself**, if something makes it refresh the seek in flight.
The command counts in the summary line tell the two apart: more Step back commands received than
pressed means outside input; equal counts and more movement means libmpv.

### Must fix
- **1. The window can keep an old picture while libmpv and the time label are on a new frame.** The
  spike renders only when libmpv reports a pending frame. If the UI thread does not render within
  200 ms, libmpv makes that frame its current one and stops reporting it, so the next pass renders
  nothing and, while paused, nothing more arrives. A minimised window that is sought and restored,
  or a paused step during any stall over 200 ms, shows the wrong picture. Fix: remember that the
  new-frame callback fired and render whenever it did.
- **2. A seek is taken as landed too early.** Landing is "a restart event arrived and `seeking` reads
  no", but `seeking` only turns yes once libmpv starts the seek, not when the command returns. A
  restart from the previous operation, heard just after a new seek was sent, counts as the new one's
  landing: the playhead jumps to the old place for a moment, and a step sent in that window is
  silently dropped by libmpv. Fix: use libmpv's own "seek started" event and count a restart as a
  landing only after one.

### Should fix
- **3. The proof that Slint's OpenGL context is current can be forged** by safe code, and handing out
  and deleting the borrowed texture are safe functions whose rule lives only in a name.
- **4. Dropping the picture without teardown frees the render context unguarded**: without the
  context current, and with the callback race the normal path avoids. Reached if Slint drops the
  notifier without tearing rendering down, or on a panic.
- **5. Releasing the mouse over the timeline seeks even when the press was elsewhere.**
- **6. Closing on a recording without sound can be reported as a failure**, because freeing the
  render context ends a video-only file with an error the coordinator may still read.
- **7. The coordinator polls every 5 ms where it could block** on libmpv's events; each landing, held
  step and label update waits for the next turn.

### Notes
A held operation has no way out if libmpv drops a step or loses an event; a stale position can show
for up to 50 ms after a step; stepping at the end goes by position only; the tests without a window
run with no video output and so cannot see findings 1, 2 or 4; an unused shared counter and the pipe
player's all-zero summary line are left in the libmpv run; the pinned DLL is not checked against the
version the compile-time guard was written for.

### Found sound
The 26 `unsafe` blocks apart from finding 3; the OpenGL state saved and restored (nothing Slint's
renderer needs is left out); the empty-callback swap before the render context is freed; render
calls only on the UI thread and no other libmpv call there; the compile-time guard on the wrapper's
framebuffer struct, which does fail the build if fields move; redraw merging; the drag and release
seeks in the window; the pipe player, unchanged.

### Documentation read (task 1.2)

| Item | Source | Result |
|---|---|---|
| Rendering in a Slint window | Vuly, `src/player/gl_renderer.rs` (https://github.com/Noyrayzz/vuly) | As assumed, with detail: backend selected with `require_opengl()`; in `RenderingSetup` an own framebuffer and RGBA texture and the render context; in `BeforeRendering` resize if needed, ask libmpv whether a new frame is ready, render into the framebuffer, hand the texture to Slint as an image; in `AfterRendering` report the swap; in `RenderingTeardown` clear the image, free the render context, then delete the texture and framebuffer, and only then let go of the player. |
| OpenGL state | the same file, and Slint's `RenderingState` docs | Slint: "it is crucial that the state of the context is preserved". Vuly saves and restores the framebuffer binding, viewport, program, vertex array, buffers, texture and pixel-store state around libmpv's render call. |
| Waiting in the render call | mpv `render.h`; `--video-timing-offset` | The render call blocks "for up to the amount specified with the video-timing-offset global option", 0.050 s by default. Vuly switches that off so the UI thread never waits. The manual says the option "is interesting for client API users using the render API because you can stop it from limiting your FPS". |
| New-frame callback | mpv `render.h`; Vuly | As assumed: it may come from any thread and "must not call any mpv API". Vuly sets a flag and posts one redraw request, merging bursts. |
| `libmpv2` 7.0.1 render API | https://docs.rs/libmpv2/latest/libmpv2/render/struct.RenderContext.html | Differs from planning in one way that matters: `Mpv::create_render_context(&self, ..) -> RenderContext<'_>` borrows the player, while Slint's notifier needs a `'static` closure. Vuly avoids the crate's safe wrapper and calls the raw functions in `libmpv2-sys`. The spike has to choose between that and keeping the player alive for the whole program. |
| `libmpv2` core API | https://docs.rs/libmpv2/latest/libmpv2/struct.Mpv.html | As assumed: `with_initializer`, `command`, `set_property`, `get_property`, `observe_property`, `wait_event` are safe; `Mpv` is `Send + Sync`. It has no asynchronous command; Vuly calls `mpv_command_async` from the sys crate for seeks. |
| Linking on Windows | Vuly's README | Differs: an MSVC import library has to be made by hand from the DLL's exports (`dumpbin /EXPORTS`, a `.def` file, `lib.exe /def`), and Vuly ships the DLL beside its exe. Nobody was found who delay-loads it; task 1.3 tries. |
| Borrowed texture | https://docs.rs/slint/latest/slint/struct.BorrowedOpenGLTextureBuilder.html | `new_gl_2d_rgba_texture` is `unsafe`: the texture must be RGBA, from the context current in the notifier, and stay valid while the image is used. Default origin is top-left. |
| `seek` | mpv `input.rst` | As assumed: `absolute` seeks are exact by default; `keyframes` is "fast", `exact` is "slow". |
| `frame-step` | mpv `input.rst` | As assumed: with the `seek` flag and -1 it "will go exactly to the previous frame"; it "can still be very slow" and "sometimes fails to behave as expected". `frame-back-step` is `frame-step -1 seek`. |
| `screenshot-raw` | mpv `input.rst` | Returns `w`, `h`, `stride`, `format` and `data`; formats `bgr0` (default), `bgra`, `rgba`, `rgba64`. Whether it needs a video output is not documented; task 4.1 finds out. |
| `--video-sync` | mpv `options.rst`, Video Sync | Default `audio`: "Time video frames to audio." The `display-` modes need a vsync-blocked presentation and a known refresh rate, so the spike stays on the default. |
| `--framedrop` | mpv `options.rst` | Default `vo`: "Drop late frames on video output." Those are counted by the `frame-drop-count` property. |
| Hardware decoding | mpv `render_gl.h` and `options.rst` | As assumed: through this API on Windows "ANGLE is required"; `auto-copy` "selects only modes that copy the video data back to system memory". `no` is the default. |
| Frame numbers | mpv `input.rst` | As assumed: `estimated-frame-number` "is only an estimate", `container-fps` "can easily contain bogus values". Frame numbers come from pixels. |
| Seek finished | mpv `client.h` | `MPV_EVENT_PLAYBACK_RESTART`: its "main purpose is allowing the client to detect when a seek request is finished". |
| Threads | mpv `client.h` | "The client API is generally fully thread-safe"; only one thread may wait for events on a handle. |
| Published builds | https://mpv.io/installation/ and the two build repositories | mpv's site points to shinchiro's and zhongfly's builds. zhongfly also publishes an LGPL build and keeps "the last 30 days of builds". SourceForge keeps shinchiro's builds for about a year but lags a month behind. |

## Kenny's check of scrubbing (2027-01-01)
On the build from before the stale-picture fix, with the mouse and sound: scrubbing is good. That is
his verdict on the row "Dragging the playhead", which the pipe player failed. libmpv is the player.

## The two "must fix" findings, fixed (2027-01-01)

Checked by re-running the gate: 554 tests in 48.8 s, clippy clean, release build, still 26 `unsafe`
blocks in the exe and 13 more for tests only.

- **The stale picture.** Confirmed in mpv's `vo_libmpv.c`: a frame not rendered within 200 ms becomes
  the current frame and is no longer reported as pending, and a render call with nothing pending
  redraws the current frame. The spike now remembers that libmpv's new-frame callback fired and
  renders whenever it did. In a muted run the window was minimised, sought from 100 s to 2000 s and
  restored: one pass rendered for that reason (`rendered_without_a_pending_frame=1`, with libmpv
  counting one dropped frame) and the label read 00:33:19.998. Nobody looked at the picture itself.
- **The seek taken as landed too early** was already fixed in group 4. Its two effects are now each
  held by a scripted test that fails without the guard: an old restart no longer shows the old
  position, and a step asked in that window is held until the new seek has landed and is sent once.
- **A clean run of the counters.** One seek, one step forward, two steps back, a play and a pause,
  driven on the second screen: the window received exactly those six commands and libmpv was sent
  exactly the matching ones. No outside input in that run.

## Closing checks (tasks 5.4 and 5.5)

- Clippy passes on the whole program with the strict lint set. Two `#[expect]` attributes: the five
  lints Slint's generated code trips, and `unsafe_code` on the one module tree that may hold it.
- Combine & upload's import check on the final exe lists 24 DLLs and rejects two: `libmpv-2.dll`,
  which it lists although it is delay-loaded, and `mmdevapi.dll`, Windows' own audio DLL, which the
  pipe player's sound output needs. Everything else is Windows' own.
- The Python tests pass: 130 tests.

## Conclusion (2027-01-01)

libmpv is RoughCut's player, on Kenny's decision after scrubbing with it. The measuring mode and the
full measurements were dropped once that was clear; the rows below say what rests on a number and
what on a short run or a check by eye.

| Row | Verdict | Evidence |
|---|---|---|
| Playing the recording | Pass on short runs | Plays in real time (label +3.036 s in 3.032 s), libmpv reports 0 dropped frames; Kenny: plays with sound |
| Playing the 1080p60 clip | Pass on a short run | 722 new frames rendered in 12.02 s where about 721 were expected, 1 dropped; the pipe player showed 32 a second |
| Starting to play | Not measured | |
| Seeking, exact | Not measured in milliseconds | Lands on the frame asked for; Kenny found it responsive |
| Dragging the playhead | **Pass** | Kenny: scrubbing is good. The pipe player failed this row |
| Exact frame | **Pass** without a window | 200 seeks and 135 steps on the numbered clip, every picture right, in 22 runs |
| Resting frame after a drag | **Pass** without a window | 20 places, a burst of fast seeks then the exact one, right in 11 runs |
| Window stays responsive | Not measured | libmpv's wait for a frame's display time is off, so the render call does not block |
| Shipping | Loads from another folder: pass | 118 MB, 37 MB compressed; 26 `unsafe` blocks; the archive ships no licence text; libmpv needs `vulkan-1.dll`, which graphics drivers install |
| Look and feel | Pass for scrubbing | The rest of the manual checklist was not gone through |

By design.md's rule this leads to the conversion with Slint, libmpv for viewing and FFmpeg's tools
for the rest. It is proposed as `turn-spike-into-app`, and it keeps this code instead of rewriting
it, because it was written and tested to the standard of the real thing. The open review findings
are F10; the pinned build's upkeep is F12; the import check is F13.

What the `libmpv2` wrapper crate cost is the main lesson for the conversion: call libmpv's own
functions in the platform crate.
