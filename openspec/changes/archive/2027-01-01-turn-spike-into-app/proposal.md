# Proposal

## Why

Two spikes settled what RoughCut is built on: a Slint window, libmpv for watching a recording, and
FFmpeg's command-line tools for everything else. They were run to production standard, so what they
left behind is not a sketch: a tested libmpv player with exact seeking, frame stepping and scrubbing
Kenny judged good, a timeline, and a strict lint setup. It sits in `spike/`, next to a second player
that failed, with a DLL downloaded by hand and no way to ship. This change turns it into the
RoughCut app: one program Azzey can download and run, that opens a recording and plays it.

## What Changes

- The code moves out of `spike/slint-playback/` into a Rust workspace at the repository root, split
  so that `unsafe` code lives in one crate and the player's logic does not depend on the window.
- The FFmpeg-pipe player and everything that only served it are deleted, with the sound and
  ring-buffer dependencies it needed. libmpv is the only player.
- The libmpv player is hardened: it stops using the faulty binding wrapper and calls libmpv's own
  functions, owns and properly shuts down the player, and gets the open review findings fixed.
- RoughCut becomes one exe with its tools built in. FFmpeg, ffprobe and libmpv are packed into the
  exe and unpacked into RoughCut's own folder on first start, with a message while that happens and
  plain words when it fails. The scheme and its developer commands are taken over from Combine &
  upload.
- The window opens a recording chosen by the user, or given when the program is started, instead of
  needing one on the command line. Until a recording is open it says what to do.
- The made-up markers and clips leave the app; the timeline shows the recording and the playhead.
- An About view shows RoughCut's version, the built-in tools' versions and licences, and where their
  sources can be had.
- A gate command runs every check with one line of output, and runs on GitHub for every push.
- RoughCut's own copy of the pinned libmpv build and its source, so a release can be rebuilt after
  the published builds are gone.
- README, a project `CLAUDE.md` and the OpenSpec project context describe the Rust app and its gate.
- The Python gallery and its tests are untouched. They stay the reference for the clip rules and the
  look until later changes have carried those over.

## Capabilities

### New Capabilities
- `recording-playback`: opening a recording and watching it: play and pause, seeking and scrubbing
  on the timeline, stepping one frame, and the time shown.
- `app-start`: starting RoughCut as one program with nothing to install, including the first start
  that prepares its built-in tools and what the user is told when that fails.

### Modified Capabilities

None. `clip-marking` and `clip-export` stay the intended behaviour for the changes that bring
markers, clips and export to the Rust app; `component-gallery` describes the Python gallery, which
this change leaves alone.

## Out of Scope / Deferred

- Reading a recording's OBS markers, clip windows and auto-handles, the marker list and editor, the
  export dialog and writing clip files. Each is its own change; F11 (say why a recording has no
  markers) goes with the first of them and F5 (markers to Resolve) with export.
- Keyboard controls for playback (J/K/L, arrow keys), saving work between sessions, remembering the
  window's place.
- Hardware decoding. libmpv plays the recording and 1080p60 in software on this PC.
- Code signing, and publishing a release from a tag. F1 covers the release; its plan, written for
  PyApp, no longer fits and needs rewriting.
- Retiring the Python prototype. F7, F8 and F9 concern its gallery and stay as they are until then.
- A libmpv build of RoughCut's own (smaller, or without the Vulkan dependency).

Candidates for Kenny to approve as follow-ups:
- Rewrite F1 for the Rust exe: a workflow that builds `dist` from a tag and attaches the exe and its
  notices to a GitHub release.
- Retire the Python prototype once the Rust app covers the clip rules and the interface, and drop
  F7, F8 and F9 with it.
- Keyboard controls for playback.

## Resolves

- F2: FFmpeg and ffprobe are built into the exe, which replaces the plan to look for an installed
  copy and download one.
- F10: the libmpv player's open review findings, fixed in the app.
- F12: RoughCut keeps its own copy of the pinned libmpv build and its source.
- F13: RoughCut gets its own import check, which knows Windows' audio DLL, lists delay-loaded DLLs
  and looks at what the bundled DLL itself needs.

## Impact

- New at the repository root: a Cargo workspace (`Cargo.toml`, `crates/`, `xtask/`, toolchain,
  lint and licence-check configuration), and a GitHub Actions workflow.
- Removed: `spike/`, after its code has moved, and the crates `cpal` and `rtrb`.
- The `libmpv2` wrapper crate is dropped in favour of its raw binding crate; a file-dialog crate
  and the packing, hashing and download crates the developer commands need are added.
- The exe grows from 16 MB to about 90 MB, because it carries FFmpeg, ffprobe and libmpv; unpacked
  they take about 330 MB in the user's profile.
- Needs from Kenny: a commit before the move, a release in the GitHub repository holding the pinned
  libmpv archive and its source, and a push so the workflow can run.
- Licence: RoughCut stays GPLv3. It now distributes GPL builds of FFmpeg and mpv, so every release
  has to carry their licence texts and say where their sources are.
- `openspec/config.yaml`: the project context and the gate line change from Python and PySide6 to
  the Rust app, with the Python tests still run while the prototype remains.
