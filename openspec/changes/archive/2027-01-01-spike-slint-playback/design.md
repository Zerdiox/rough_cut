# Design

## Context

See proposal.md for why. What shapes the approach:

- Slint 1.19.1 defaults to the winit backend with the FemtoVG renderer (OpenGL) and to the Fluent
  style on every platform. It has no canvas element: custom visuals are composed from `Rectangle`,
  `Path` and `TouchArea`. `slint::Image` is not `Send`; `SharedPixelBuffer` is. Its testing backend
  (`i-slint-backend-testing`) is an internal crate pinned to the exact Slint version. Nothing in its
  documentation covers linking with the static C runtime.
- FFmpeg 9.0.2 (the Gyan essentials build Combine & upload pins), checked on this PC:
  `-ss <t>` before `-i` with `-frames:v 1 -vf scale=<w>:-2 -pix_fmt rgba -f rawvideo pipe:1` writes
  exactly width x height x 4 bytes; `ffprobe -select_streams v:0 -show_entries
  stream=width,height,r_frame_rate,avg_frame_rate:format=duration -of json` returns those fields.
- FFmpeg's documentation: `-ss` as an input option is accurate by default when decoding
  (`-accurate_seek`); raw video and raw PCM output carry no timestamps.
- The recording is `E:\Training\Output\Untitled.mp4`: H.264, 2720x1530, constant 29.97 frames a
  second, a keyframe every second, AAC stereo at 48 kHz, 1 h 54 min, exported from DaVinci Resolve.
  It differs from an OBS recording in two ways that matter here. It decodes about as many pixels a
  second as 1080p60 but puts only 30 frames a second on screen. And its dense keyframes make seeking
  easier than a recording with sparse ones would. Azzey's OBS settings are not known.

## Goals / Non-Goals

**Goals:**
- Answer, with numbers fixed in advance, whether Slint plus FFmpeg child processes is good enough for
  playback, scrubbing and exact frames on a real recording.
- Learn whether Slint builds into a single exe with no extra DLLs, holds a timeline at RoughCut's
  scale, can be driven by a test without a display, and passes the strict lint set.
- End with one decision: convert on this route, try another playback route, or fall back to egui.

**Non-Goals:**
- Code that survives. Nothing from the spike is copied into the app; the conversion rewrites it
  tests-first under the real gate.
- Packaging FFmpeg into the exe, reading markers, exporting. Combine & upload already proves the
  first; the others need no player.
- Polish beyond what is needed to judge the look.

## Decisions

### The spike is its own Cargo project in `spike/slint-playback/`
It leaves the Python package and its gate untouched and can be deleted in one step. Starting the real
workspace now would commit to Slint before there is evidence; keeping the spike outside the
repository would separate the findings from the code that produced them.

### Frames come from the FFmpeg command-line tool through a pipe
It is the only route that adds nothing to the package: the exe already carries `ffmpeg.exe`. Linking
FFmpeg's libraries on Windows is a hard build, and libmpv means another large DLL to embed and
unpack. The cheapest route is measured first; the thresholds below decide whether a dearer one is
needed.

- Video: one process, `-nostdin -hide_banner -loglevel error -ss <t> -noautorotate -i <file>
  -map 0:v:0 -vf scale=<w>:<h> -pix_fmt rgba -fps_mode passthrough -f rawvideo pipe:1`. Scaling to
  the viewer keeps the pipe small: a 1080p RGBA frame is 8.3 MB, about 500 MB/s at 60 frames a
  second. The spike works out `<w>` and `<h>` and reads exactly that many bytes a frame, so FFmpeg
  is given both numbers and told not to rotate; a size FFmpeg worked out by itself could differ from
  the reader's. `-map` names the stream because a recording can carry others. `-fps_mode
  passthrough` keeps FFmpeg from adding or dropping a frame after a seek, which would move every
  frame time by one.
- Sound: a second process, `-ss <t> -i <file> -map 0:a:0 -ac <device channels> -ar <device rate>
  -f f32le pipe:1`, played through an audio output crate in the output device's own format, so
  nothing is resampled twice. It starts once the first frame is on screen; starting both together
  leaves the first picture late.
- Seeking ends both processes and starts them at the new time. Scrubbing asks for single frames
  (`-frames:v 1`). Only one single-frame run is in flight; when it finishes, the newest waiting
  request runs next and older ones are forgotten. Ending the run in flight on every mouse move would
  let a fast drag show nothing at all.
- The sound's position is the clock: the frames the device has taken, less the delay it reports,
  carried forward between the device's callbacks so the clock doesn't move in steps of ten
  milliseconds. The viewer shows the newest frame whose time is not after it and counts the frames it
  had to drop. Two processes can drift apart; a clock taken from what was actually played makes the
  drift visible instead of hiding it.
- A frame counts as shown once the window has rendered it, not when it was handed over; otherwise
  the measurements would say nothing about the screen. The window reports rendering through a
  counter, not through the command queue, so the report can't be dropped when the queue is full.
- Raw video has no timestamps, so the k-th frame after a seek to T is taken as T + k / rate. That
  holds only for a constant frame rate; the spike compares `r_frame_rate` with `avg_frame_rate` and
  reports a recording where they differ. It also needs the first frame after the seek to be exactly
  the frame asked for, which the half-frame-early seek below provides.
- To show frame N the spike seeks half a frame before N's time, so rounding can't land on N + 1.
- Each measurement also runs with `-hwaccel auto`; FFmpeg's documentation says hardware decoding is
  not necessarily faster.

### Frames reach the window as a pixel buffer
The reader thread fills a `SharedPixelBuffer`, hands it to the UI thread, and the UI thread wraps it
in an `Image`. Importing a GPU texture is behind an `unstable-` feature; it is tried only if copying
turns out to be the measured bottleneck.

### One thread owns the state
The window sends commands (play, pause, seek, step, drag edge) over a channel to a coordinator thread
and receives view updates back, the shape Combine & upload uses. Slint's callbacks need `'static`
closures, which invites `Rc<RefCell<...>>` around shared state; the spike records how many shared
wrappers and clones this shape still needs, because the conversion's lint rules depend on it.

### Renderer: FemtoVG first
It is the default and needs no extra build tool. `renderer-femtovg-wgpu` (Direct3D) is the second
choice if OpenGL gives trouble. Skia is excluded: it needs clang-cl on every build machine.

### The timeline is composed from Slint elements
60 markers and 20 clip blocks from made-up data, drawn with a `for` over rectangles, a draggable
playhead and one draggable clip edge with the same clamps the Python model has (not past the marker,
not past the recording). The gallery's largest story has 40-odd markers; the spike goes past that and
adds a 20x zoom with scrolling, since a composed timeline is where a toolkit without a canvas could
fall over.

### Thresholds are fixed before anything is built
So the result is not judged by feel afterwards. The spike's measuring mode prints each number.

| Question | Passes when |
|---|---|
| Single exe | release build with the static C runtime imports only DLLs that ship with Windows; size noted |
| Playing the recording for 5 minutes | under 1% of frames dropped; picture within 40 ms of the sound for 99% of frames |
| Playing the generated 1080p60 clip for 5 minutes | the same |
| Starting to play | first frame within 300 ms of pressing Play (median of 20) |
| Seeking in the recording (1 h 54 min) | frame shown within 250 ms (median) and 500 ms (95th percentile) over 50 random positions |
| Seeking in the generated clip with sparse keyframes | the same |
| Dragging the playhead | at least 5 new frames shown per second |
| Exact frame | for 200 random frame numbers the frame shown is the one asked for, every time; stepping gives N + 1 and N - 1 |
| Timeline | playhead and clip edge follow the pointer without visible lag while the video plays, also zoomed in |
| Test and lints | one test drives the window without a display; the strict lint set passes with no crate-wide exception for Slint's generated code |
| Look | Kenny accepts it next to the gallery's "Main (loaded)" |

### A test clip that names its own frames
FFmpeg generates a 60-second 1080p60 H.264 clip with a keyframe every 120 frames, where each frame
shows its number as a row of 16 black or white blocks. Blocks survive compression where a printed
number would need reading back, and sparse keyframes make sure seeks land between them.

### Two generated clips cover what the recording can't
- A 5-minute 1080p60 clip with sound, for the playing row: it puts 60 frames a second through the
  pipe and into the window, which the 29.97 recording does not. A generated pattern decodes more
  easily than footage, so this row tests delivery; decoding load is covered by the recording.
- A 60-second 1080p60 clip with a keyframe only every 250 frames, for the seeking row: a seek then
  decodes up to four seconds of video before its frame, the worst case a recording is likely to
  bring. The same thresholds apply, because Azzey's recordings may look like this.

Both are made by FFmpeg into the spike's build folder, like the test clip.

### FFmpeg is found, not embedded
The spike reads a folder from `ROUGHCUT_FFMPEG` and otherwise uses `PATH`. Whether the exe needs
extra DLLs is still checked, with Combine & upload's `cargo xtask check-imports`, because Slint is
the new part of that question.

### What the result leads to
- Every row passes: propose the conversion on Slint with piped frames.
- Slint rows pass, playback or seeking rows fail: a second spike with another playback route inside
  the same Slint window.
- A Slint row fails (single exe, timeline, test, lints): fall back to egui, which Combine & upload
  already shows working, and decide the playback route separately.
- Kenny rejects the look: stop and reconsider the toolkit before anything else.

## Risks / Trade-offs

- [A new process per seek decodes from the previous keyframe, up to several seconds of video] → that
  is exactly what the seeking rows measure, with and without hardware decoding; the fallback is named.
- [Slint's testing backend is an internal crate] → pinned to the exact version; the spike records how
  awkward it is, since the conversion would lean on it.
- [No official Slint plugin for JetBrains IDEs] → live preview is tried with the standalone
  `slint-viewer --auto-reload` and with `SLINT_LIVE_PREVIEW=1`; the spike records which is usable.
- [Throwaway code is tempting to keep] → the non-goal above; the conversion's tasks start from tests.
- [A real recording holds private footage] → it is passed as a path, never copied or committed, and
  findings.md holds numbers only.
- [Thresholds picked before measuring may be wrong for Azzey] → they are Kenny's to change before
  apply starts, not after the numbers are in.
