# Proposal

## Why

RoughCut is to move from Python + PySide6 to Rust so it ships as one exe that carries its own FFmpeg,
the way Combine & upload does. That project proves the packaging, but it never shows video and its
egui interface is plainer than RoughCut should be. Qt gives playback for free today; in Rust it has
to be built. Before any of the interface is ported, a throwaway spike has to show with numbers that
Slint (Fluent look, live preview) can play and scrub a real recording of about two hours from the
FFmpeg command-line tools and carry a timeline. Without it the conversion commits to a toolkit and a
playback route on guesswork.

## What Changes

- A throwaway Rust program in `spike/slint-playback/`, its own Cargo project, outside the Python
  package and its gate:
  - a Slint window in Fluent style with a light/dark switch, a video viewer, a transport row and a
    timeline strip;
  - plays a recording given on the command line, with sound, from FFmpeg child processes; pauses,
    seeks, steps one frame forward and back;
  - a timeline with made-up markers and clip blocks, a playhead that can be dragged, one clip edge
    that can be dragged, zoom and scroll;
  - a measuring mode that prints the numbers the decision rests on;
  - one test that drives the window without a display, and the strict lint set intended for the
    conversion, to learn whether both work with Slint.
- `findings.md` in this change: each measurement against the thresholds fixed in design.md, and the
  decision that follows from them.
- `.gitignore`: the spike's build folder.
- Nothing in `roughcut/`, `tests/`, `openspec/specs/` or the README changes. The Python gallery keeps
  working as it does.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

None. The spike changes no behaviour of the app, so this change sets `skip_specs: true`.

## Out of Scope / Deferred

- The conversion itself: the Rust workspace, the gate with the strict lint set, CI, FFmpeg compiled
  into the exe, porting the clip rules and the interface. Proposed as its own change, and only if the
  spike passes.
- Reading OBS chapter markers, writing clip files, saving work between sessions.
- Other playback routes (libmpv, Windows' own decoder, linked FFmpeg libraries). Tried in a spike of
  their own only if the thresholds here fail.
- F1 (single-binary release) and F2 (FFmpeg availability) stay open; the spike's result decides
  whether the conversion replaces them. F5, F7, F8 and F9 are untouched.

Candidates for Kenny to approve as follow-ups:
- OBS writes chapter markers only into Hybrid MP4 and Hybrid MOV recordings. RoughCut should say so
  when a recording has no markers, instead of showing an empty list without a reason.
- A note for F5: OBS forum users report Resolve showing Hybrid MP4 chapters as duplicate markers that
  can't be removed; check before handing markers to Resolve a second way.

## Resolves

None.

## Impact

- New: `spike/slint-playback/` (Rust 1.99.1, Slint 1.19.1, an audio output crate, Slint's testing
  backend as a test dependency). Needs the MSVC build tools already used for Combine & upload.
- Needs the pinned FFmpeg 9.0.2 folder (the one Combine & upload fetches) named in an environment
  variable; nothing is downloaded or bundled by the spike.
- The recording is Kenny's `E:\Training\Output\Untitled.mp4` (H.264, 2720x1530, constant 29.97
  frames a second, 1 h 54 min, 17.8 GB). It is passed as a path and never copied into the
  repository. It has no chapter markers and needs none: the spike reads no markers.
- Licence: Slint is used under its GPLv3 option, which matches RoughCut's licence.
