# Design

## Context

See proposal.md for why. What shapes the approach:

- What the search for existing players found, and why libmpv is first:
  - **libmpv** keeps the file and decoder open, so seeking is a call and not a new process; it has
    frame stepping in both directions, exact and fast seeks, and its own sound output. The project
    Vuly runs it in Slint 1.19 with the winit backend and the FemtoVG OpenGL renderer, which is what
    the spike uses.
  - `videox` offers playback and seek previews but is installed from git only and unproven.
  - Slint's FFmpeg example links FFmpeg's libraries, the hard Windows build, and still leaves the
    player to write. Its GStreamer example needs a runtime with plugins, which breaks the single exe.
  - Windows' own `MediaPlayer` documents its step back as 0.042 seconds, not one frame.
- The `libmpv2` crate 7.0.1 (LGPL-2.1): `Mpv` is `Send + Sync`; the render context is neither and is
  made with `Mpv::create_render_context`; its `render`, `update` and `report_swap` are safe functions.
- mpv's documentation:
  - `seek <t> absolute` is exact by default; `absolute+keyframes` restarts at a keyframe and is fast.
  - `frame-step <n> seek` "attempts to seek by the desired amount of frames", and with -1 "will go
    exactly to the previous frame"; it "can still be very slow" and stepping by seeks "will probably
    not work correctly" on a variable frame rate except for -1.
  - `estimated-frame-number` "is only an estimate". `screenshot-raw` returns the current picture's
    pixels.
  - The render functions must be called with the OpenGL context current and never from the update
    callback, which "must not call any mpv API". The render context must be freed before the player.
  - Hardware decoding through the OpenGL render API on Windows "requires ANGLE"; the copy-back modes
    (`auto-copy`) do not.
- Windows builds: mpv's site points to shinchiro's builds. Release 20261210 has
  `mpv-dev-x86_64-20261210-git-afd386480c.7z`, 30.7 MB, SHA-256
  `9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5`. The `-v3` variant needs a newer
  processor than Azzey's is known to be. Releases are kept for about a month. The archive holds a
  MinGW import library, not an MSVC one. Windows' own `tar` (bsdtar 3.8.9) reads `.7z`.
- From the first spike: the window, the timeline, the measuring mode, the numbered clip, and the
  lesson that a measurement must say what "shown" means.

## Goals / Non-Goals

**Goals:**
- The same rows as the first spike, measured for libmpv in the same window, with numbers.
- Real-time scrubbing by Kenny's judgement, and 60 frames a second without drops.
- Know what shipping libmpv costs before the conversion is planned.

**Non-Goals:**
- Code that survives; the conversion rewrites it under the real gate.
- Removing or repairing the pipe player. It stays selectable so both can be measured.
- Packaging the DLL into the exe. The spike only establishes whether the existing scheme would fit.

## Decisions

### libmpv becomes a second player in the same program
`--player mpv` selects it; the pipe player stays the default until this spike is judged. One window,
one timeline and one measuring mode for both make the figures comparable and keep what already works
out of the experiment. A separate program would mean copying the window and timeline and then
comparing two things that differ in more than the player.

### libmpv owns timing; the coordinator only translates
With pipes the coordinator chose each frame by the sound clock. libmpv does that itself, better.
The libmpv player gets its own small coordinator that owns the player handle, turns the window's
commands into libmpv commands and turns libmpv's property changes and events into the same view
updates the window already understands. The pipe coordinator is not bent to fit.

- Play and Pause set `pause`.
- A paused seek is `seek <t> absolute+exact`.
- While the strip is being dragged, seeks are `absolute+keyframes`; the release sends one exact seek
  to the place let go. Fast seeks make the picture follow the pointer; the exact one makes the
  resting frame the frame asked for.
- Step forward and back are `frame-step 1 seek` and `frame-step -1 seek`.
- The position shown comes from `time-pos`. The frame number is never taken from
  `estimated-frame-number`.
- `keep-open=yes`, so reaching the end pauses instead of unloading the file.
- The length, frame rate and frame count still come from ffprobe, as now.

### Frames are drawn into a texture the window shows
libmpv renders into a framebuffer texture the spike owns, inside Slint's rendering notifier where
the OpenGL context is current; the viewer shows that texture as an image. This is Vuly's
arrangement. Drawing straight into the window's framebuffer underneath the interface is simpler but
leaves Slint no say in where the picture goes.

- libmpv's update callback only raises a flag and asks the window to redraw; it calls nothing in
  libmpv. Requests are merged so a burst of updates costs one redraw.
- After rendering, the spike reports the swap to libmpv, which its documentation says helps timing.
- By default libmpv's render call may wait for the frame's target time. That wait would be on the UI
  thread, so the spike measures with it on and off and keeps whichever leaves the window responsive.
- The render context is freed on the UI thread before the player handle is dropped.

### Shared state: the player handle, and nothing else new
The render context has to be created on the UI thread from the player handle the coordinator owns,
so the handle is shared between the two threads. libmpv's client API is thread-safe by its own
documentation and the crate marks the handle `Send + Sync`. Everything else stays with one owner.

### `unsafe` is allowed in exactly one module
Creating the texture and handing it to Slint need OpenGL calls and Slint's borrowed-texture builder,
both `unsafe`. That module carries an `#[expect(unsafe_code, reason = ...)]`; every other
hand-written module keeps `#[forbid(unsafe_code)]`. The spike counts the `unsafe` blocks, because
the conversion's rule is `unsafe` in one platform crate only.

### Software decoding first, copy-back hardware decoding as a variant
`hwdec=no` is libmpv's default and needs nothing. `hwdec=auto-copy` is measured as a variant; the
direct modes need ANGLE, which the FemtoVG renderer does not use.

### The same thresholds, with scrubbing raised to what Kenny asked for
"Rendered" keeps its meaning: counted by the rendering notifier after the scene is drawn. A frame is
new when libmpv's update says a new frame is ready.

| Question | Passes when |
|---|---|
| Playing the recording for 5 minutes | under 1% of frames not rendered; libmpv's `avsync` within 40 ms for 99% of samples |
| Playing the generated 1080p60 clip for 5 minutes | the same |
| Starting to play | first new frame within 300 ms of Play (median of 20) |
| Seeking in the recording, exact | new frame within 250 ms (median) and 500 ms (95th percentile) over 50 random positions |
| Seeking in the clip with sparse keyframes, exact | the same |
| Dragging the playhead | at least 20 new frames a second with fast seeks, and Kenny judges it real time |
| Exact frame | for 200 random frame numbers of the numbered clip the picture is the one asked for, every time; a step gives N + 1 and N - 1 |
| Resting frame after a drag | the frame shown after the release is the frame at the place let go |
| Window stays responsive | no UI-thread stall over 50 ms while playing 1080p60 |
| Shipping | the DLL loads from a folder other than the exe's; sizes, `unsafe` count and licence terms are recorded |
| Look and feel | Kenny accepts scrubbing, stepping and playback by eye and ear |

The offset row uses libmpv's own `avsync`, which is not the first spike's measure (picture time
against the sound clock at rendering). findings.md says so next to the numbers.

### The exact-frame check reads pixels
After each seek or step on the numbered clip the spike asks libmpv for the current picture with
`screenshot-raw` and reads the 16 blocks with the function the first spike wrote. Properties are
estimates by libmpv's own documentation; pixels are not. If `screenshot-raw` does not work with the
render API, the picture is read back from the texture instead.

### The DLL is downloaded into the build folder, pinned and checked
The spike fetches the pinned shinchiro archive, checks its SHA-256, and unpacks it with Windows' own
`tar` into `spike/slint-playback/target/mpv/`. Nothing leaves that folder. The non-`v3` build is
used because it runs on any 64-bit processor.

### Linking, and loading from another folder
The `libmpv2` crate links at build time, so the exe would need the DLL beside it at start. RoughCut
unpacks its bundled tools into a folder under the user's profile on first start, so the spike builds
with delayed loading of `libmpv-2.dll` and points Windows at the folder before the first libmpv
call. If the MSVC linker will not take the archive's MinGW import library, the spike makes an MSVC
one from the DLL's exports and records the steps. If delayed loading does not work, that is a
finding for the conversion's packaging, not a reason to stop.

### What the result leads to
- Every row passes: propose the conversion with Slint, libmpv for viewing and FFmpeg's tools for
  export and probing.
- Playing and scrubbing pass but an exact-frame row fails: keep libmpv for viewing and take resting
  frames from FFmpeg's single-frame run, which the first spike proved exact.
- Playing or scrubbing fails: try the next player from the search, starting with `videox`.
- Shipping fails (the DLL cannot be loaded from the unpack folder or its licence cannot be met):
  decide whether a folder beside the exe is acceptable before going further.

## Risks / Trade-offs

- [The published builds disappear after about a month] → the archive is kept in the build folder for
  the spike; keeping pinned builds for releases is a follow-up candidate in the proposal.
- [The licence of the published binary is not stated in its README] → mpv is GPL version 2 or later
  unless built otherwise; the spike reads what the archive itself ships and records it.
- [`frame-step` by seeking "sometimes fails to behave as expected"] → the exact-frame row tests it on
  200 frames with pixels, and the second outcome above covers a failure.
- [The render call can block the UI thread] → measured with libmpv's wait on and off, and the
  "window stays responsive" row.
- [OpenGL state left changed after libmpv renders can corrupt Slint's own drawing] → follow Vuly's
  sequence and Slint's rules for the rendering notifier; Kenny checks the interface looks intact.
- [The spike's first `unsafe` code] → one module, counted, with reasons on the expectation.
- [libmpv's sound goes to the speakers during checks] → `--volume` maps to libmpv's volume and every
  automated run uses 0, as before.
- [Two players in one program blur which code is measured] → the measuring mode prints which player
  ran, and findings.md keeps the two side by side.
