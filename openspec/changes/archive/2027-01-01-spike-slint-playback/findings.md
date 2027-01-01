# Findings

Numbers and verdicts from the spike, filled in as the groups finish. The thresholds are in design.md.

## Conclusion (2026-12-31)

Slint passes every row that is about Slint. Playing through FFmpeg pipes passes for 30-frame footage
and for exact frames, and fails for scrubbing and for 60 frames a second. By design.md's rule that
leads to a second spike with another playback route in the same window: `spike-libmpv-playback`.

| Row | Verdict | Evidence |
|---|---|---|
| Single exe | Pass, with one note | 16.1 MB with the static C runtime. The import check passed at 12.1 MB before sound was added; the final exe also imports `mmdevapi.dll`, which is Windows' own audio component but is missing from the checker's list of Windows 10 DLLs |
| Playing the recording | Pass on short runs | 0 frames dropped and the picture within 4.5 to 5 ms of the sound for 99% of frames, over 10 to 60 seconds; Kenny hears it in sync. The 5-minute run was not made |
| Playing the 1080p60 clip | **Fail** | About 32 frames a second shown, 47% dropped, 53 ms behind the sound. Cause not found; FFmpeg, the display and the coordinator's wait are ruled out |
| Starting to play | Pass on a short run | 251 ms at the median over 3 starts on the recording, threshold 300 ms |
| Seeking in the recording | **Fail**, narrowly | 253 to 280 ms at the median across runs, threshold 250 ms; slowest 299 ms against 500 ms |
| Seeking with sparse keyframes | Pass on a short run | 128 ms at the median, 153 ms at most |
| Dragging the playhead | **Fail** | 3.7 new frames a second on the recording, threshold 5; Kenny: not real time |
| Exact frame | Pass | 200 frames asked for and 135 steps on the numbered clip, every one right |
| Timeline | Pass | Kenny: stepping, the clip edge, zoom and scrolling all work; 80 elements cost playback nothing |
| Test and lints | Pass | A test clicks Play without a display; the strict lints pass with one scoped exception for Slint's generated code |
| Look | Pass for now | Kenny: good enough for now, many controls still missing |

Not done, because the playback route is being replaced: the full-length measurements (task 6.2), the
diagnosis of the 32 frames a second, the live-preview check (task 2.4) and the rest of the manual
checklist (task 7.1).

What carries over to the next spike and to the conversion: the Slint window and timeline, one
coordinator owning the state, the strict lint set and its one exception, driving the window from
tests and through its accessibility sliders, the numbered clip and the measuring mode, and FFmpeg's
command-line tools for single exact frames, for export and for reading recordings.

What the two reviews and the hang taught, beyond this code: look for an existing library before
building a player; a failure path, a teardown order and a test that cannot fail are found by a
reader, not by lints; test tooling must address a window by its title, never through
`MainWindowHandle`; and a measurement must say what "shown" means before its numbers are trusted.

## 1. Before building

### The recording (task 1.1)
`E:\Training\Output\Untitled.mp4`, read with ffprobe 9.0.2 on 2026-12-31:

| | |
|---|---|
| Video | H.264, 2720x1530, `r_frame_rate` 30000/1001 = `avg_frame_rate` 30000/1001 (constant) |
| Sound | AAC, stereo, 48000 Hz |
| Length | 6845.65 s (1 h 54 min), 17.8 GB |
| Keyframes | one every 1.001 s (30 frames), at the start and around the one-hour mark |
| Other | a third stream of type `data`; no chapters |

### FFmpeg (task 1.2)
`ffmpeg.exe` and `ffprobe.exe` in `D:\Projects\Combine & upload\target\ffmpeg` both report
`9.0.2-essentials_build`. The spike gets this folder through `ROUGHCUT_FFMPEG`, set per command; no
system setting is changed.

The exact documentation for this build ships inside its download
(`target\ffmpeg-download\ffmpeg-9.0.2-essentials_build.zip`, folder `doc/`); the website's filter
page is too long to fetch whole, so the filter sections below were read from there.

### Documentation read (task 1.3)

| Item | Source | Result |
|---|---|---|
| `-ss` as an input option | https://ffmpeg.org/ffmpeg.html, Main options | As assumed: seeks to the closest seek point before the position; "When transcoding and -accurate_seek is enabled (the default), this extra segment between the seek point and position will be decoded and discarded." With stream copy the segment is kept, which matters for export later, not for the spike. |
| `-accurate_seek` | https://ffmpeg.org/ffmpeg.html, Advanced options | As assumed: "It is enabled by default, so seeking is accurate when transcoding." |
| `scale` with `-2` | `doc/ffmpeg-filters.html` in the build's zip | As assumed: with one value `-n`, the filter keeps the aspect ratio and makes that dimension divisible by n. Tested: 320x240 scaled with `250:-2` gives 250x188. |
| `geq` | `doc/ffmpeg-filters.html` in the build's zip | As assumed: `lum`, `cb`, `cr` expressions; variables `N` (frame number from 0), `X`, `Y`, `W`, `H`, `T`. Tested: `lum='255*bitand(floor(N/pow(2,floor(X*16/W))),1)'` draws frame numbers 0 to 5 as binary blocks, lowest bit on the left. |
| `bitand`, `floor`, `mod`, `pow` | https://ffmpeg.org/ffmpeg-utils.html, Expression Evaluation | All exist as assumed. |
| `testsrc2`, `sine` | built-in help of the pinned build (`-h filter=...`) | `testsrc2`: `size`/`s`, `rate`/`r`, `duration`/`d`. `sine`: `frequency`/`f`, `sample_rate`/`r` (default 44100, so 48000 must be asked for), `duration`/`d`. |
| Keyframe spacing | built-in help (`-h full`, `-h encoder=libx264`) | `-g` sets the GOP size, `-keyint_min` the minimum, `-sc_threshold` the scene-change threshold, `-x264-params` passes x264 keys. The website text for these was not read; the generated clips are checked with ffprobe instead (tasks 4.1 and 6.1). |
| Light and dark at run time | https://docs.slint.dev/latest/docs/slint/reference/std-widgets/globals/palette/ | As assumed: `Palette.color-scheme` is an in-out `ColorScheme` (`unknown`, `dark`, `light`); "Set this property to force a dark or light color scheme." The style itself is fixed at compile time. |
| Repeated elements | https://docs.slint.dev/latest/docs/slint/guide/language/coding/repetition-and-data-models/ | `for item[index] in model : Element { }`; Rust supplies a `VecModel` / `ModelRc`. Nothing is said about how many elements are created or about speed, so the timeline tasks measure it. |
| Dragging | https://docs.slint.dev/latest/docs/slint/reference/gestures/toucharea/ | `TouchArea` has `pressed`, `mouse-x`, `pressed-x` and a `moved()` callback that fires while pressed. `DragArea` is for drag-and-drop payloads, not for moving an edge. |
| Labels for tests | https://docs.slint.dev/latest/docs/slint/reference/common/ | "`accessible-role` must be set in order to be able to set any other accessible property." The docs don't say how a `Button`'s text becomes its label; task 6.3 finds out. |
| Window snapshot | https://docs.rs/slint/latest/slint/struct.Window.html | Differs from what planning found: `Window::take_snapshot()` exists in 1.19.1 and returns an RGBA pixel buffer. |
| Calling the UI thread | https://docs.rs/slint/latest/slint/struct.Weak.html | As assumed: `Weak::upgrade_in_event_loop` queues a closure for the UI thread and can be called from any thread. What it returns when the event loop isn't running is not documented. |
| Windows notes | https://docs.slint.dev/latest/docs/slint/guide/platforms/desktop/windows/general/ | New: the main thread's default stack on MSVC can be too small; the documented fix is the linker argument `/STACK:8000000`. Nothing on the static C runtime, so task 2.3 stays the test. |
| Minimum Rust version | Slint's `Cargo.toml` on master (1.20.0) | 1.96, below the pinned 1.99.1. Not stated for 1.19.1 itself. |

## 2. Window and single exe

Checked on 2026-12-31 by re-running every command after the sub-agent finished.

### Single exe (threshold row "Single exe": pass)
- Release build with the static C runtime: `target\release\slint-playback.exe`, 12,713,984 bytes
  (12.1 MB). First full release build took 2 min 41 s.
- Combine & upload's `cargo xtask check-imports` passes: 22 imports, Windows system DLLs only.
- Renderer: Slint's default, winit with FemtoVG over OpenGL (`opengl32.dll` is among the imports).
  No fallback was needed.
- The exe starts, shows a window titled "RoughCut spike" and exits with code 0 when the window is
  closed. No `/STACK` linker setting was needed so far.

### Strict lints with Slint's generated code
- `unsafe_code = "forbid"` cannot hold for the whole crate: Slint's generated code contains an
  `unsafe impl` behind its own `#[allow(unsafe_code)]`, and `forbid` rejects any `allow`. The crate is
  on `deny`, and each hand-written module carries `#[forbid(unsafe_code)]`.
- Five of the strict lints fire on generated code: `unwrap_used` (124), `indexing_slicing` (43),
  `let_underscore_must_use` (26), `panic` (19), `todo` (5). The generated code silences clippy's
  `all`, `pedantic` and `nursery` groups for itself, which does not cover these.
- One scoped exception handles it: an `#[expect(...)]` naming those five lints, with a reason, on the
  module that holds nothing but `slint::include_modules!()`. No crate-wide exception, no lint dropped.
  Because it is `expect`, the list must be kept exact when the `.slint` file changes what is generated.
- For the conversion: keep generated code in a module of its own, and expect to maintain that list.

### Driving the window from a test
- Works without a display: `i_slint_backend_testing::init_no_event_loop()`,
  `ElementHandle::find_by_accessible_label`, `invoke_accessible_default_action()`. The theme-switch
  test asserts that `Palette.color-scheme` and `Palette.background` change.
- Finding elements needs debug info in the generated code, switched on in `build.rs` with
  `with_debug_info`, which is hidden from Slint's docs. It is off in release builds, so
  `cargo test --release` fails that test.
- The testing backend can be initialised once per process, so a second window test must share the
  same test function or run in its own process. Task 6.3 has to deal with this.
- `Button` and `Switch` take their accessible label from `text` unless one is set.

### State with one owner
- The window sends commands over a channel to a coordinator thread and gets view updates back through
  `Weak::upgrade_in_event_loop`. Counts so far in non-test code: 1 `.clone()` (the channel sender,
  once per callback), 0 shared wrappers, 1 `#[expect]`.

### Still open in this group
- Task 2.4 (live preview) and the look of the window need eyes; they are part of the first stop with
  Kenny after group 3. `slint-viewer` 1.19.1 is installed.
- Choices made by the implementer that design.md doesn't cover: stepping pauses playback; the window
  closes the coordinator by dropping its callbacks, with no quit command.

## 3. Playing

Checked on 2026-12-31 by re-running the gate and a muted run of the release exe on the recording.
Whether the picture looks right and the sound is in sync by ear is still to be checked by Kenny.

### What was measured (not yet the 5-minute threshold run of task 6.2)
| Run | Result |
|---|---|
| 60 s of playback (sub-agent) | time label advanced 60.026 s in 60.018 s of wall time; 2097 frames shown, 0 dropped; picture within 10.4 ms of the sound clock for 99% of frames, 11.1 ms at most |
| 20 s of playback (re-run) | label advanced 20.020 s in 20.027 s; 748 frames shown, 0 dropped; 10.6 ms for 99%, 17.1 ms at most |
| Pause, 2 s, resume | label stood still, then continued; the two FFmpeg processes stayed alive, held back by full pipes |
| Close while playing | exe exited with code 0 within 140 ms; both FFmpeg children gone |
| Exe killed while playing (sub-agent, once) | both children ended by themselves on the broken pipe |

The offset is taken when the window acknowledges a frame, before rendering and vsync, and the clock
moves in steps of about 10 ms, which is most of the 10 ms shown. The first label read 3.0 s after Play
showed 2.74 s, so starting takes roughly a quarter of a second; task 6.2 measures it properly.

### The commands that run
- Picture: `-nostdin -hide_banner -loglevel error -ss <t> -i <file> -map 0:v:0 -vf scale=<w>:-2
  -pix_fmt rgba -fps_mode passthrough -f rawvideo pipe:1`
- Sound: `-nostdin -hide_banner -loglevel error -ss <t> -i <file> -map 0:a:0 -ac <device channels>
  -ar <device rate> -f f32le pipe:1`

### Where it differs from design.md
- `-map 0:v:0` / `-map 0:a:0` instead of `-an` / `-vn`: the recording has a data stream, and with
  `-map` only the named stream is used.
- `-fps_mode passthrough` is needed. Without it a seek half a frame early gave 16 frames where 15
  remained, which would put "the k-th frame after a seek" off by one.
- Sound is produced in the output device's own format (8 channels at 96 kHz on this PC), not stereo
  48 kHz, so nothing is resampled a second time.
- The sound starts only once the window has shown the first frame. Starting both at once left the
  first picture about 200 ms late and dropped 6 frames at every start.
- The clock is the frames handed to the device minus the delay the device reports, not a plain count.
- Added `--volume`, so checks can run silently.

### Threads, queues, copies
- Threads: UI, coordinator, frame reader, sound reader, and the audio device's own. All are joined.
- Every queue is bounded: commands 64, frames at most 8 (and at most 64 MiB), samples a quarter
  second in a lock-free ring. Slint's own event queue has no bound, so the window acknowledges each
  frame before the next one is posted.
- A frame's bytes are copied twice: pipe into the pixel buffer, pixel buffer into the GPU texture.
- Shared between threads: one atomic counter (frames heard) and the sample ring, both for the audio
  callback, which can't take messages. No `Mutex`, `Rc` or `RefCell` outside tests.
- Counts in non-test code (1579 lines): 3 `.clone()`, 1 shared wrapper, 3 `#[expect]` (the generated
  code, and two functions task 3.1 asks for that only group 4 calls). 105 tests.

### Limits found
- A recording without sound can't be played: the sound is the clock.
- No Windows Job Object, because it needs `unsafe`. Children ended by themselves when the exe was
  killed, seen once.
- The picture's width is fixed at the first Play; resizing the window only rescales the image.
- Only this PC's output device was exercised; unplugging or switching it was not.
- No automated test covers the real session: process start and stop, the audio stream, teardown order.

### A bug found by running
With a wrong FFmpeg folder the coordinator failed before the window's event loop had started, Slint
ignored the quit sent that early, and the window stayed open with nothing behind it. The quit is now
posted into the event loop. Worth a test in the conversion: a failure during start must close the app.

## Review after group 3

A read-only review agent (`.claude/agents/rust-pitfall-reviewer.md`) read all hand-written code and
the pinned crates' sources on 2026-12-31. The gate was green before it started. 15 findings, none
"must fix"; the lines behind findings 1, 4, 5, 6, 12 and 13 were checked by hand and are as described.

### Findings that change what the spike measures
- **6. "Shown" means "property set".** The window acknowledges a frame right after setting it, before
  anything is painted, and the sound clock moves in steps of one device period (about 10 ms). The
  dropped-frame and 40 ms rows would be judged on numbers that say nothing about painting. Fix before
  task 6.2: acknowledge from the rendering notifier, interpolate the clock between callbacks.
- **13. Every frame's buffer is filled with default pixels before it is overwritten**, about 500 MB a
  second written twice at 1080p60. The first place to look if the 1080p60 row is tight.
- **12. The frame size is computed by the spike and again by FFmpeg**, and nothing notices if they
  disagree. A recording with rotation metadata (a phone video) would show garbage. Passing the
  computed height (`scale=W:H`) or `-noautorotate` removes the chance.
- **4. A dropped acknowledgement freezes the picture for good.** It goes through the same bounded,
  droppable command queue as button presses. Unlikely (64 queued commands), but permanent.

### Findings that are lessons for the conversion more than for throwaway code
- **1. A sound failure is judged as "the sound is over".** A lost output device or a failed pipe read
  ends the reader thread, and the coordinator asks "is the sound over" before "did the sound fail",
  so the user gets an FFmpeg error or a normal end instead of the real cause.
- **2. Teardown is deadlock-free only because of the order of struct fields**, and no test holds it.
  Reordering two fields makes closing while paused hang forever.
- **3, 15. Tests that cannot fail**: the "ends once all is played" test passes with the waiting code
  deleted; three smaller ones assert nothing that distinguishes right from wrong.
- **5. A field nobody reads** (`Recording.length`) hides from the dead-code lint behind a derived
  `PartialEq`, and makes the spike refuse a file with no usable duration.
- **7. Switching the Windows default output device closes the app**, because the audio crate reports
  it as a fatal error on Windows.
- **8. A panic in the coordinator leaves the window open with nothing behind it.**
- **9, 10, 11.** The last tens of milliseconds are cut at the end; two error messages blame FFmpeg for
  a thread or wait failure; one fallback value would be wrong if it were ever taken.
- **14.** design.md still shows the commands without `-map` and `-fps_mode passthrough`.

### What the review found clean
One owner for state as designed; every queue bounded; nothing blocks the UI thread; the audio
callback does not allocate, lock or block (checked against the audio and ring crates' sources); every
child process is killed and waited for and every thread joined on the paths traced; arithmetic guards
hold for zero rates, sizes and channels; the three `#[expect]` reasons are honest; no comments.

### Fixed afterwards (findings 6, 4, 12; 13 measured)
Re-checked by re-running the gate (123 tests, clippy clean, release build) and a muted run.

- **6. Shown now means rendered.** The window counts a frame from its rendering notifier, after the
  scene is drawn into the back buffer (buffer swap and display delay are not included). The clock is
  carried forward between audio callbacks, stops on pause, and is capped at 50 ms past a reading.
  With no test driver touching the window: 890 frames in 30 s, 0 dropped, 5.0 ms for 99% of frames
  and 6.0 ms at most, where the stepping clock gave 10 to 11 ms.
- **4. The acknowledgement can't be dropped.** It is a count the coordinator compares, not a command.
- **12. One frame size.** FFmpeg gets `scale=<w>:<h>` and `-noautorotate`. A recording with rotation
  metadata is shown sideways instead of as garbage; a test with a rotated clip holds this.
- **13. Blank-filling each frame buffer: measured, not changed.** At the spike's size it costs about
  0.45 ms a frame, at 1080p about 1 to 2.5 ms of a 6.8 to 7.4 ms allocate-and-read. Slint offers only
  a filling constructor and a copying one, so there is no safe way around it without another copy.
- design.md now shows the commands as they run (finding 14).

Reading the time label or pressing buttons through Windows UI Automation holds up the UI thread for
10 to 35 ms a call, which shows up as larger offsets now that a frame waits for its paint (24 ms for
99% in a run with several reads). Task 6.2 must measure without touching the window that way.

### A hang that was the test driver's fault
One of the sub-agent's runs ended with the window ignoring close and button presses, the picture
frozen and the exe still running. Reproduced and explained on 2026-12-31:

- The driver script found the window through .NET's `MainWindowHandle`. Once the spike's window is
  minimised, that property points at a hidden helper window of the windowing library
  (class `Winit Thread Event Target`), because it comes first among the visible top-level windows.
- The driver then sent its restore and its close to that helper window. Closing it destroys the
  channel the library uses to deliver wake-ups, so no queued work reaches the UI thread again.
- Sending a close to the helper window on purpose reproduces every symptom. Addressing the window by
  its title, the spike plays through a minimise, recovers on restore and exits with code 0, with no
  frames dropped. Rendering continues while minimised.
- Nothing in the spike changed for this. The driver now finds the window by title. For the
  conversion: test tooling must never use `MainWindowHandle` or `CloseMainWindow` on this kind of app.

Still untested: a window that is fully covered instead of minimised.

## 4. Seeking and exact frames

Checked on 2026-12-31 by re-running the gate (178 tests in 15.5 s, clippy clean, release build) and
a muted run of the final build. Dragging with the mouse and the picture itself are not checked yet.

### Exact frame (threshold row "Exact frame": pass on the test clip)
- The test clip: 60 s of 1920x1080 at 60 frames a second, H.264 with B-frames, 3600 frames, a keyframe
  exactly every 120 (checked with ffprobe in a test), each frame showing its number as 16 blocks.
- The test asks for 200 frame numbers (the first and last, 119 to 121 around a keyframe, and 193 from
  a fixed-seed generator) through the same path a paused seek uses, then steps forward once and back
  twice from 45 of them: 335 single-frame runs in about 14.5 s. Every picture carried the number
  asked for. The test fails when the seek is moved half a frame late, and fails instead of skipping
  when FFmpeg is missing.
- It also passes when the seek goes to the frame's own time instead of half a frame early, so on this
  clip the half-frame margin is not shown to be needed. It is kept as the safer choice.

### Seeking and stepping on the recording (muted run, final build)
| Step | Result |
|---|---|
| Paused seek to 3422.8265 s | label 00:57:02.819, the nearest frame |
| Step forward, back, back | 02.852, 02.819, 02.786: one frame each |
| Play from there | label advanced 5.005 s in 5.025 s |
| Seek to 1000 s while playing | kept playing; label 1002.67 s after 3.02 s, so the restart took about 0.35 s |
| Close | exit code 0, both children gone |
| At either end (sub-agent) | stepping back at frame 0 and forward at the last frame stays; playing to the end stops paused |

### Early figure for the seeking row
A paused seek took 254 to 259 ms at the median from the coordinator taking the request to the frame
being rendered, and 297 ms at most, over 4 to 11 seeks a run. The threshold is 250 ms at the median
and 500 ms for the slowest 5%, so the median sits right on the line. About 100 ms of it is FFmpeg
starting. Task 6.2 measures it over 50 positions, with and without hardware decoding.

### How scrubbing is ordered
One single-frame run at a time; while it runs only the newest request is kept and it runs next. A
seek while playing restarts both processes once, at the newest position. design.md now says so.

### The timeline can be driven without a mouse
The strip is exposed as a slider (label "Timeline", value in seconds, one frame as its step), so
Windows UI Automation and Slint's testing backend can seek through it. Tests and checks need no
mouse or keyboard input.

### Choices the implementer made
- A seek goes to the frame nearest the time asked for.
- Steps count from the last frame asked for, so two quick steps move two frames.
- Playing again after the end starts from the beginning.

### Noticed, not fixed
- Dragging while playing restarts both processes at every turn of the coordinator; a fast drag
  could fill the command queue and lose commands. Untested.
- A recording whose container gives no frame count (MKV, for instance) gets an estimate; a seek past
  the real last frame then shows nothing new.
- The timeline is as long as the container says (6845.653 s) but the last frame is at 6845.605 s.
- Nothing is shown before the first Play, seek or step.

## 5. Timeline

Checked on 2026-12-31 by re-running the gate (228 tests in 15.6 s, clippy clean, release build of
15.9 MB) and a muted run. The look, dragging with the mouse and scrolling in the real window are not
checked yet.

### What the muted run showed
| Step | Result |
|---|---|
| Clip end set to 300 s | reads back 300 |
| Set to 10 s, before its marker | reads back 57.047 s, the marker's time |
| Set to 99999 s, past the end | reads back 6845.653 s, the recording's length |
| Zoom to 20x with the end at 150 s | handle at 410 px of a 936 px strip (20 x 150 / 6845.653 x 936 = 410.2) |
| Seek to 3422.8265 s while zoomed | label 00:57:02.819, as without zoom |
| 12 s of playback with the timeline drawn | 356 frames shown, 0 dropped, 4.5 ms for 99% of frames, 5.0 ms at most |
| Close | exit code 0 after 109 ms, both children gone |

Drawing 60 markers and 20 clips changed nothing measurable in playback: the sub-agent's 30-second
runs gave 4.5 to 4.6 ms for 99% of frames and 0 dropped, at 1x and at 20x, the same as before.

### How it is built
- Markers and clips are made up from the recording's length by fixed patterns. The coordinator owns
  them; the window holds a model and gets one changed row per drag.
- A drag sends at most one command at a time. Positions arriving meanwhile only replace the waiting
  one, and the answer sends it on, so the queue can't grow and the newest position wins. Per mouse
  move no element is rebuilt; one row's bindings are re-evaluated.
- Zoom is a `ScrollView` whose content is 1 or 20 times the visible width. Times map to places in
  content coordinates, so the scroll offset appears in no formula.
- The clamp is the Python prototype's: an end never goes before its marker, a start never past it,
  nothing leaves the recording.
- The generated-code lint list did not change. Counts in non-test code (2293 lines): 4 `.clone()`,
  2 `Arc` around 5 atomics as before, 1 `#[expect]`.

### Where it differs from design.md
The playhead itself is not draggable; clicking or dragging anywhere on the strip seeks.

### Noticed, not fixed
- One of the sub-agent's four runs took 4.0 s to exit after the close, with exit code 0 and no
  children left; the same plan repeated exited in 0.11 s, as did the re-run above. Cause not known.
- A plain mouse wheel does not scroll the zoomed strip; Shift+wheel and the scrollbar do.
- Zooming in does not keep the playhead in view.
- The handle jumps by up to 4 px when grabbed, because the edge goes to the time under the pointer.
- When zoomed, the bottom 14 px of the strip belong to the scrollbar and do not seek.
- An element scrolled out of view is not found by Slint's testing backend.

## 6. Measuring, test and lints

Checked on 2026-12-31 by re-running the gate (350 tests in 16.7 s, clippy clean, release build of
16.1 MB), the clip generation and the Python gate (130 tests, OK). The full-length measurements have
not been run; the figures below come from 10-second smoke runs and one 12-second normal run.

### The measuring mode
- `--measure <file>` makes the exe drive itself through the window's own functions, so commands take
  the same path as a click, and no UI Automation holds up the UI thread. It prints one row per
  figure, judges nothing, and closes itself. `--hwaccel` adds `-hwaccel auto` to the picture's FFmpeg.
- `--make-measuring-clips` generates the 5-minute 1080p60 clip (284 MB, 35 s to make) and the
  60-second clip with a keyframe every 250 frames (57 MB), and checks both with ffprobe every time.
- "Request" is stamped just before the command is posted; "rendered" is when the coordinator sees the
  rendering count, after the scene is drawn and before the buffer swap.

### Smoke-run figures (10 s of playing, 3 starts, 5 seeks, 3 s of dragging)
| File | Start, median | Shown / dropped | Offset, 99% | Seek, median | Drag |
|---|---|---|---|---|---|
| Recording (2720x1530, 29.97) | 251 ms | 293 / 0 | 4.5 ms | 280 ms | 3.7 frames/s |
| Recording, hardware decoding | 311 ms | 291 / 0 | 4.6 ms | 366 ms | 2.7 frames/s |
| 1080p60, 5-minute clip | 163 ms | 314 / 278 (47%) | 53 ms | 150 ms | 8.0 frames/s |
| 1080p60, keyframe every 250 | 131 ms | 319 / 272 (46%) | 52 ms | 128 ms | 8.0 frames/s |

- **1080p60 is shown at about 32 frames a second.** Nearly half the frames are dropped and the
  picture runs 50 to 60 ms behind the sound. The same clip in normal mode, outside `--measure`, gave
  385 shown and 337 dropped in 12 s, so the measuring is not the cause.
- **Hardware decoding made the recording slower** in this short run, on every figure.
- **Dragging gives 3.7 frames a second on the recording**, below the 5 the row asks for, and Kenny
  has already judged it not real time.
- **The first seek into the recording took 4.78 s in one run** (a preparatory seek, the first access
  to the file in that session); 404 ms at most in the next run. Not explained.

### What is ruled out for the 32 frames a second (no code was changed to find out)
- Not FFmpeg: the same picture command delivers that clip at about 770 frames a second into a pipe
  (decoding alone about 2470).
- Not the display: it runs at 165 Hz.
- Not the coordinator's 1 ms wait: a 1 ms sleep takes about 1.5 ms on this PC.
- Not the measuring mode: normal mode shows the same.
The limit is somewhere between the frame arriving from the pipe and the window acknowledging its
paint, at about 31 ms a frame. The 29.97-frame recording needs 33 ms a frame, which would explain
why it just fits. Finding it needs per-stage timing, which means temporary diagnostic code.

### Test and lints (tasks 6.3 and 6.4)
- A headless test finds the button labelled "Play", clicks it and sees exactly one Play command.
- The strict lint set passes on the whole spike with one exception: the `#[expect]` for the five
  lints Slint's generated code trips, unchanged since group 2. No other `#[expect]` or `#[allow]`.
- Counts in non-test code (3904 lines): 8 `.clone()` (three command senders, one error text, four
  values copied into error messages), 3 `Arc::clone`, 2 `Arc` around 5 atomics for the audio callback
  and the rendering count. No `Arc<Mutex>`, no `Rc<RefCell>`, no `Mutex` at all.
- So the "one owner" shape held to the end with Slint: its callbacks needed cloned senders, nothing
  more.

## Review after group 5

The review agent read the whole spike again on 2026-12-31, with seeking, the timeline, the rendering
acknowledgement and the clock as its focus. The gate was green before it started. 12 findings, none
"must fix"; the lines behind findings 1, 2, 3, 4 and 11 were checked by hand and are as described.

### Findings that change what the spike measures or whether a threshold row can pass
- **2. A fetched frame waits for its FFmpeg to be torn down before it is shown.** The coordinator
  lets go of the finished single-frame run (kill, wait, join) and only then hands the frame to the
  window. Every paused seek and scrub frame is later by one process teardown, and that is inside the
  254 to 259 ms measured against a 250 ms threshold. Swapping two lines removes it.
- **3. The picture's FFmpeg starts only after the sound device is open.** Opening the device is
  added to the time to the first picture (threshold 300 ms) and to every restart on a seek while
  playing (about 0.35 s). Starting the picture first removes it.
- **4. The playhead follows the pictures, not the pointer.** It is drawn from the position of the
  last frame shown. While paused it trails the pointer by one fetch; while playing it does not move
  until the drag stops. The row "playhead and clip edge follow the pointer without visible lag"
  cannot pass as built. With one fetch at a time and about 255 ms a fetch, a drag also shows about 4
  frames a second where the row asks for 5.
- **11. When the command queue is full, the newest seek is the one dropped**, also while paused, so
  the last position of a drag can be lost. The gate that already protects the clip edge (one
  unanswered command, newest waiting position kept) would fix it for seeks.

### Findings that are lessons for the conversion
- **1. An error from the window's `run()` hangs the process.** The coordinator stops only when the
  window's callbacks are dropped, and Slint keeps them alive unless `hide()` ran, which the generated
  `run()` skips on an error. A renderer that fails to start gives a live process and no message.
  Calling `hide()` afterwards fixes the spike; the conversion should give the coordinator an explicit
  quit signal.
- **5. Three coordinator tests fail by hanging** instead of failing, if the coordinator ever blocks
  while playing. A helper with a 5-second limit exists and is not used in them.
- **6. Commands still queued at close are carried out**, up to 64, including a Play that starts two
  FFmpeg processes only to end them.
- **7. Two waits have no bound**: opening the sound device, and a single-frame run whose FFmpeg
  neither writes nor exits.
- **8. The audio crate turns the coordinator thread into a COM apartment** and opens and closes the
  device for every session. The conversion should keep one audio owner for the app's life and restart
  only the two FFmpeg processes on a seek.
- **9, 12.** The sliders accept "NaN", "inf" and negatives as numbers (harmless here); an estimated
  frame count can leave the coordinator's position on a frame that doesn't exist.
- **10.** Several tests assert only on their own helpers or pass with nothing sent; the rendering
  acknowledgement has no test.

### The 4-second exit
Nothing in the spike's own code waits for seconds on the close path. The review's candidates, most
likely first: dropping the audio stream (the only teardown step that talks to another process, on an
8-channel 96 kHz device), COM shutdown when the coordinator thread ends, destroying the window with a
UI Automation client attached, a session start still queued at close, waiting for a killed FFmpeg.
Printing the elapsed time at five points on the close path would settle it.

### Found clean
One owner for state; no lock outside tests; every channel bounded; every child killed and waited for
and every thread joined on all paths traced, also during a fetch, a restart or an unanswered drag;
the drag gate cannot deadlock; the clock's reading slot cannot give a torn value and time cannot go
backwards or leak from an earlier session; frame arithmetic holds at both ends; no comments.

### Fixed afterwards (findings 1, 2, 3, 4, 5, 11, and close timings added)
Re-checked by re-running the gate (255 tests in 16.0 s, clippy clean, release build) and a muted run
of the final build.

- **2 and 3 brought no measurable gain.** With the frame shown before its FFmpeg is let go and the
  picture started before the sound device, a paused seek is still 253 to 266 ms at the median, the
  start of playback about 0.28 s and a restart on a seek while playing about 0.35 s. Tearing down a
  finished FFmpeg and opening the sound device are small next to FFmpeg's own start, seek and decode.
  The order is right now, but the time is in FFmpeg.
- **4. The playhead is under the pointer while the strip is pressed**, stays at the place sought
  until that picture arrives, and never jumps back for a picture from an older fetch. Not yet seen
  under a real mouse.
- **11. Seeks go through the same gate as the clip edge.** A burst of four seeks within 70 ms ended
  on the last position, paused and playing.
- **1. `hide()` is called after `run()` whatever it returned**, so a window error can no longer leave
  the process waiting; the first error is the one reported. Checked with the testing backend only.
- **5. The three tests fail in 5 seconds instead of hanging** when the coordinator is broken.
- **Close timings** are printed after the summary. In four runs the whole close path took 22 to 33 ms,
  of which letting go of the session was 21 to 32 ms. The 4-second exit did not happen again.
- One paused seek took 733 ms in one run and 289 ms in the same plan repeated; not explained.

### Kenny's check of seeking and the timeline (2026-12-31)
On the group 5 build, with the mouse: everything works (stepping, the clip edge, zoom, scrolling).
Scrubbing is not real time: the picture shows the new place only after a short wait. That is his
verdict on the "Dragging the playhead" row, whatever the frames-per-second figure turns out to be.

### Kenny's check of playing (2026-12-31)
On the build with the fixes above, with sound: the picture looks good enough for now, the sound
seems in sync, and pause and play work without issue. Many controls are still missing, as expected
at this point. Live preview (task 2.4) is not confirmed yet.

### What this says about the review step
None of the 15 is something the strict lints catch, and none is the clone-everything or
`Arc<Mutex>` kind. They are about failure paths, ordering, tests that can't fail and what a
measurement really measures.
