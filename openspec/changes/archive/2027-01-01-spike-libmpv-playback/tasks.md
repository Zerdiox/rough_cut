# Tasks

## 1. Before building

- [x] 1.1 Download `mpv-dev-x86_64-20261210-git-afd386480c.7z` from shinchiro's release 20261210 into `spike/slint-playback/target/mpv/`, check its SHA-256 against design.md, and unpack it there with Windows' own `tar`; verify `libmpv-2.dll` is present, and note in `findings.md` the DLL's size, its size compressed with zstd, what else the archive holds, and every licence or source notice it ships
- [x] 1.2 Read what planning did not: the `libmpv2` 7.0.1 source for the render context and for linking on Windows; Vuly's source for the order of render calls and teardown; Slint's rules for the rendering notifier and its borrowed-texture builder; mpv's manual on `--video-sync`, `video-timing-offset` and `screenshot-raw`; verify `findings.md` lists each with its link and "as assumed" or what differs
- [x] 1.3 Make the spike link against libmpv with the MSVC toolchain and load `libmpv-2.dll` from `target/mpv/` by delayed loading, with a start mode that only prints libmpv's version; verify it builds and prints the version while no copy of the DLL lies beside the exe, and write the exact steps (import library, linker arguments, how Windows is pointed at the folder) in `findings.md`; if delayed loading cannot be made to work, record why and continue with the DLL beside the exe

## 2. Picture in the window

- [x] 2.1 Write failing tests for the pure parts: the options libmpv is started with, the libmpv command for each window command (play, pause, exact seek, fast seek, step forward, step back), and the merging of redraw requests; then implement and verify they pass
- [x] 2.2 Add `--player mpv`: create the player, create the render context inside the rendering notifier, draw into a texture the viewer shows, load the recording paused; keep every `unsafe` block in one module carrying an `#[expect(unsafe_code, reason = ...)]`; verify with a muted run through the driver that the window opens, the time label reads 00:00:00.000, nothing is printed about OpenGL or libmpv errors, and the pipe player still runs without the option
- [x] 2.3 Free the render context on the UI thread before the player handle goes, on every exit path; verify by closing the window while paused, while playing and during a seek that the exe exits with code 0 each time and the close timings are printed

## 3. Playing, seeking, stepping

- [x] 3.1 Write failing tests for the libmpv coordinator against a scripted player: Play and Pause, an exact seek while paused, fast seeks during a drag followed by one exact seek at the release, steps in both directions, pausing at the end of the file, positions turned into view updates, and every seek answered so the window's seek gate keeps working; then implement and verify they pass
- [x] 3.2 Connect the coordinator to the real libmpv; verify with a muted run through the driver on the recording that a seek to 3422.8265 s shows 00:57:02.819, a step forward and a step back each move the label by one frame, Play advances the label in real time, a seek while playing keeps playing, and Pause holds the label
- [x] 3.3 Map `--volume` to libmpv's volume; verify a run with `--volume 0` reads back a volume of 0 from libmpv, and use 0 in every automated run

## 4. Exact frames

- [x] 4.1 Write a test against the real libmpv on the numbered clip that seeks exactly to the first spike's 200 frame numbers, reads the picture's pixels back and decodes the frame number, then steps forward once and back twice from 45 of them; verify every picture carries the number asked for, that the test fails instead of skipping when the DLL is missing, and note in `findings.md` whether the pixels came from `screenshot-raw` or from the texture
- [x] 4.2 Write a test that makes a run of fast seeks and then the exact seek a release sends; verify the resting picture carries the frame number of the place let go, for 20 places on the numbered clip

## 5. Measuring

- [ ] 5.1 Write failing tests for the libmpv figures: the share of frames not rendered from frames expected and frames rendered, the 99% value of sampled `avsync`, new frames a second during a drag, and the longest gap between two turns of the UI thread; then implement and verify they pass
- [ ] 5.2 Make `--measure` work with `--player mpv`, printing which player ran, with `--hwdec auto-copy` and libmpv's wait for the target time as options; verify with smoke runs of at most 10 seconds on the recording, the 1080p60 clip and the sparse-keyframe clip that every row of design.md's table that can be measured has a number and the exe closes itself with code 0
- [ ] 5.3 When Kenny says the screen is free, run the full measurements: the recording and the 1080p60 clip for 5 minutes each, the sparse-keyframe clip for seeking, each with software decoding and with `auto-copy`; verify `findings.md` holds every figure next to the first spike's
- [x] 5.4 Run `cargo clippy --all-targets -- -D warnings` and Combine & upload's `cargo xtask check-imports` on the release exe; verify clippy passes, and note in `findings.md` the imports beyond Windows' own, the number of `unsafe` blocks, every `#[expect]`, and the counts of `.clone()` and shared wrappers
- [x] 5.5 Run `python -m unittest discover -s tests` and verify it is green

## 6. Manual check in the spike's window

- [ ] 6.1 Start the spike with `--player mpv` on the recording, with sound, then tick each:
  - [ ] The picture is right and the rest of the window is intact in light and dark
  - [ ] Sound and picture are in sync, also after a seek
  - [x] Dragging along the timeline: the picture follows the pointer; Kenny's verdict on "real time" is noted
  - [ ] Letting go rests on the place let go
  - [ ] On the numbered clip, Step forward and Step back show consecutive block patterns
  - [ ] The 1080p60 clip plays smoothly
  - [ ] The clip edge and the zoom still work while the video plays
  - [ ] Resizing the window scales the picture
  - [ ] Closing the window leaves nothing running
- [x] 6.2 Complete `findings.md`: every threshold row with its number or verdict beside the first spike's, pass or fail, the cost of shipping libmpv, and the decision design.md's rule gives; verify no row is empty

## 7. Follow-up harvest

- [x] 7.1 List each out-of-scope issue discovered during implementation as a follow-up candidate in the completion summary; record them (see openspec/followup/README.md) on Kenny's go.

## Dropped on Kenny's decision, 2027-01-01

Once Kenny had scrubbed with libmpv and chosen it, nothing more was to be built in the spike.

- 5.1, 5.2 and 5.3, the measuring mode for libmpv and the full measurements: not done. The 12-second
  run of the 1080p60 clip and Kenny's own check stand in for them.
- 6.1, the manual checklist: only the scrubbing item was gone through. The conversion's own manual
  check covers the rest on the real exe.
