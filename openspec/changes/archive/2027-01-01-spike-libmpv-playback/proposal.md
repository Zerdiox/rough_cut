# Proposal

## Why

The first spike showed that Slint works for RoughCut and that playing through FFmpeg child processes
does not: scrubbing shows about four pictures a second, which Kenny judges not real time, and
1080p60 video is shown at 32 frames a second. A search for what already exists then found libmpv,
the mpv player as a library, and a public project that runs it inside a Slint window on the same
renderer the spike uses. Before the conversion commits to it, a second throwaway spike has to show
with the same thresholds that libmpv in this window plays, scrubs and steps frames well enough, and
what it costs to ship.

## What Changes

- The existing throwaway program in `spike/slint-playback/` gets a second player, chosen on the
  command line, next to the FFmpeg-pipe player:
  - libmpv decodes, keeps sound and picture in sync and draws each frame into the Slint window;
  - Play, Pause, seeking, dragging on the timeline and stepping one frame drive libmpv instead of
    FFmpeg processes;
  - the window, the timeline with its markers, clips and draggable edge, the dark/light switch and
    the measuring mode stay as they are and serve both players.
- The measuring mode reports the same rows for the libmpv player, plus the exact-frame check on the
  numbered clip, so the two routes can be compared figure by figure.
- A pinned Windows build of libmpv is downloaded into the spike's build folder, checked against its
  SHA-256. Nothing is installed on the PC.
- Answers to what shipping it would take: the DLL's size raw and compressed, whether it can be loaded
  from a folder the app unpacks into, how it links with the MSVC toolchain, how much `unsafe` code
  the app itself needs, and what the build's licence asks for.
- `findings.md` in this change: each measurement against the thresholds in design.md, side by side
  with the first spike's, and the decision that follows.
- Nothing in `roughcut/`, `tests/`, `openspec/specs/` or the README changes.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

None. The spike changes no behaviour of the app, so this change sets `skip_specs: true`.

## Out of Scope / Deferred

- The conversion itself, as before: workspace, gate, CI, packaging into one exe, porting the clip
  rules and the interface. Proposed only once a playback route has passed.
- Finding why the pipe player shows 1080p60 at 32 frames a second. That code is being replaced; the
  first spike's findings record what was ruled out.
- Export, reading OBS chapter markers, saving work. They stay on FFmpeg's command-line tools, which
  the first spike already exercised.
- Compiling a private libmpv build (smaller, or under the LGPL). The spike uses a published build
  and records its size and licence.
- Other players found in the search (`videox`, GStreamer, linked FFmpeg libraries, Windows' own
  `MediaPlayer`). design.md says why libmpv is tried first; they are tried only if it fails.
- F1 (single-binary release) and F2 (FFmpeg availability) stay open. This spike adds one fact to
  them: whether a second bundled binary, the libmpv DLL, fits the same scheme.

Candidates for Kenny to approve as follow-ups:
- The published libmpv builds for Windows are kept for about a month. If RoughCut ships libmpv, the
  pinned build and its source have to be kept somewhere RoughCut controls.
- Combine & upload's import check lists the DLLs of Windows 10 by hand and has no audio ones; an exe
  with sound fails it on `mmdevapi.dll`, which is part of Windows. The list needs that entry before
  the conversion reuses the check.

## Resolves

None.

## Impact

- `spike/slint-playback/`: new dependencies (`libmpv2`, and an OpenGL binding for the texture the
  frames are drawn into); the first `unsafe` code in the spike, confined to one module.
- A download of about 31 MB from the build that mpv's own site points to, into the spike's build
  folder.
- Uses the same recording, `E:\Training\Output\Untitled.mp4`, and the clips the first spike
  generated. Needs Kenny's eyes for scrubbing and stepping.
- Licence: mpv is GPL version 2 or later by default, which a GPLv3 program can include.
- The first spike's change, `spike-slint-playback`, stays open with its unfinished tasks until Kenny
  decides how to close it; this spike builds on its code.
