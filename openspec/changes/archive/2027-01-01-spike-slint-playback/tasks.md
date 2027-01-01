# Tasks

## 1. Before building

- [x] 1.1 Run ffprobe on the recording `E:\Training\Output\Untitled.mp4` and verify it still reports H.264 at 2720x1530, a sound stream, a length of 1 h 54 min, and equal `r_frame_rate` and `avg_frame_rate`; note codec, size, rate, length and keyframe spacing in `findings.md`
- [x] 1.2 Set `ROUGHCUT_FFMPEG` for the session to the folder holding the pinned `ffmpeg.exe` and `ffprobe.exe`; verify `ffmpeg -version` from that folder reports 9.0.2
- [x] 1.3 Read the documentation not read during planning: FFmpeg's `scale` and `geq` filters and the `-ss` / `-accurate_seek` text itself; Slint's `Palette` color scheme, repeated elements, and Windows notes; verify `findings.md` lists each with its link and "as assumed" or what differs

## 2. Window and single exe

- [x] 2.1 Create the Cargo project in `spike/slint-playback/` (pinned toolchain, static C runtime, Slint 1.19.1, the strict lint set as errors) and add its build folder to `.gitignore`; verify `cargo build` succeeds and `git status` lists no build output
- [x] 2.2 Build the window in Fluent style: light/dark switch, viewer area, transport row (Play/Pause, step back, step forward, time), empty timeline strip; verify by running it that the window opens and the switch changes the theme
- [x] 2.3 Build for release and run Combine & upload's `cargo xtask check-imports` on the exe; verify it passes and note the exe size and the renderer used in `findings.md`; if FemtoVG fails to build or run, switch to `renderer-femtovg-wgpu` and note that
- [ ] 2.4 Try live preview with `slint-viewer --auto-reload` and with `SLINT_LIVE_PREVIEW=1`; verify a color changed in a `.slint` file shows within about a second without restarting, and note in `findings.md` which route works and how editing `.slint` files goes in Kenny's IDE

## 3. Playing

- [x] 3.1 Write failing tests for the pure parts: the FFmpeg arguments for video, sound and a single frame; the byte size of a scaled frame; the time of the k-th frame after a seek; the half-frame-early seek time for frame N; then implement and verify they pass
- [x] 3.2 Write a failing test that reads size, rate and length from ffprobe's JSON for a generated sample, including a sample whose two rates differ; implement and verify it passes
- [x] 3.3 Show piped frames in the viewer through the coordinator thread; verify by running on the recording that the picture plays and the time label stays within a second of a stopwatch over one minute
- [x] 3.4 Add sound and make its position the clock, dropping and counting late frames; verify by ear and eye on a stretch with speech that sound and picture match
- [x] 3.5 Add pause and resume, and end the child processes with the window; verify `tasklist` shows no `ffmpeg.exe` started by the spike after closing it mid-playback

## 4. Seeking and exact frames

- [x] 4.1 Generate the test clip (frame number as 16 black/white blocks, 1080p60, 60 s, H.264, keyframe every 120 frames) into the spike's build folder; write a failing test that reads the number back from a frame, implement, and verify it reads frames 0, 1, 119, 120 and 3599 of the clip
- [x] 4.2 Add seeking by clicking and dragging on the timeline (single frames, newest request wins) and stepping one frame; verify by running that the picture follows a drag and each step changes the picture once
- [x] 4.3 Write a test against the real FFmpeg that asks for 200 random frame numbers of the test clip and for N + 1 and N - 1 after a step; verify every frame shown carries the number asked for, and that the test fails, not skips, when FFmpeg is missing

## 5. Timeline

- [x] 5.1 Write failing tests for the edge clamp (not past its marker, not past the recording's ends), then draw 60 made-up markers and 20 clip blocks with a playhead that follows playback and one draggable clip edge; verify the tests pass and the edge stops at its marker when dragged in the window
- [x] 5.2 Add a 20x zoom with horizontal scrolling; verify by running that the strip scrolls and the playhead stays on its time

## 6. Measuring, test and lints

- [x] 6.1 Generate the two measuring clips into the spike's build folder: 5 minutes of 1080p60 with sound, and 60 seconds of 1080p60 with a keyframe every 250 frames; verify with ffprobe that the first reports 60 frames a second and 300 seconds, and that the second's keyframes are 250 frames apart
- [ ] 6.2 Add `--measure <file>`: dropped frames and picture-to-sound offset over 5 minutes, time to first frame over 20 starts, seek time over 50 random positions, frames per second over a 10-second simulated drag, each with and without `-hwaccel auto`; run it on the recording, on the 1080p60 clip (playing) and on the sparse-keyframe clip (seeking); verify the output has a number for every row of design.md's table that is measurable
- [x] 6.3 Write a test with Slint's testing backend that finds Play by its accessible label, clicks it and checks the coordinator received Play; verify it passes under `cargo test` with no window appearing
- [x] 6.4 Run `cargo clippy --all-targets -- -D warnings`; verify it passes, and note in `findings.md` every `#[expect]` that was needed, whether Slint's generated code needed any, and how many `Rc<RefCell>`, `Arc<Mutex>` and `.clone()` the spike ended up with
- [x] 6.5 Run `python -m unittest discover -s tests` and verify it is green

## 7. Manual check in the spike's window

- [ ] 7.1 Start the spike on the recording, then tick each:
  - [ ] Light and dark both read well; the switch changes every part of the window
  - [ ] Five minutes of playback with sound shows no stutter and stays in sync
  - [ ] Dragging the playhead from start to end keeps showing new pictures
  - [ ] On the test clip, stepping forward and back shows consecutive block patterns
  - [ ] Dragging the clip edge and the playhead while the video plays stays smooth
  - [ ] Zoomed in, the timeline scrolls smoothly
  - [ ] Closing the window leaves no `ffmpeg.exe` running
  - [ ] Next to the gallery's "Main (loaded)": Kenny's verdict on the look is noted
- [x] 7.2 Complete `findings.md`: every threshold row with its number or verdict, pass or fail, and the decision that design.md's rule gives; verify no row is empty

## 8. Follow-up harvest

- [x] 8.1 List each out-of-scope issue discovered during implementation as a follow-up candidate in the completion summary; record them (see openspec/followup/README.md) on Kenny's go.

## Dropped on Kenny's decision, 2027-01-01

The pipe player failed scrubbing and 60 frames a second and was replaced by libmpv, so its remaining
checks were not worth making.

- 2.4, the live-preview check: not done. `slint-viewer` is installed.
- 6.2, the full-length measurements: not done. The smoke runs in findings.md are the figures.
- 7.1, the manual checklist: Kenny checked playing, seeking, stepping, the clip edge, zoom and
  scrolling in passing; the checklist itself was not gone through.
