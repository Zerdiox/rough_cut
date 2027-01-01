# Design

## Context

See proposal.md for why. What shapes the approach:

- `spike/slint-playback/` is one crate of about 6,900 lines outside tests, with 542 tests, built
  tests-first under the strict lint set and reviewed three times. About 2,600 lines are the libmpv
  player, 1,400 are shared (window wiring, arguments, FFmpeg tool handling, probing, frame timing,
  the clip clamp), 320 are the Slint window, and 2,600 are the FFmpeg-pipe player, which failed on
  scrubbing and on 60 frames a second.
- The libmpv player keeps its `unsafe` in one module tree (26 blocks in the exe) and uses the
  `libmpv2` crate's safe wrapper. That wrapper hands libmpv a struct of the wrong shape, frees a
  callback libmpv may still call, and borrows the player in a way that made the spike leak it. The
  spike guards against each; F10 lists these and 14 open review findings.
- libmpv is loaded by delayed loading from a folder of RoughCut's choosing, which the spike proved
  with the static C runtime. `libmpv-2.dll` is 118 MB, 37 MB compressed, ships no licence file, and
  itself needs `vulkan-1.dll`, which graphics drivers install. The published builds are kept for
  about a month.
- Combine & upload, Kenny's other tool, already ships one exe with FFmpeg inside: its developer
  commands fetch a pinned build by SHA-256, pack the tools into one zstd stream, compile that into
  the exe, and unpack it under the user's profile on first start into a folder named by the
  bundle's hash, with a completion marker and a free-space check. Its gate runs formatting, tests,
  clippy, dependency rules, licence and advisory checks and an unused-dependency check with one line
  of output. Its unpacking code knows nothing about FFmpeg: it unpacks whatever a manifest lists.
- That project's licence-check configuration allows no git dependencies, and its crates are named
  and shaped for its own domains.
- Nothing in RoughCut's repository is committed since the Python gallery; the spike, the new agent
  file and three changes are untracked.

## Goals / Non-Goals

**Goals:**
- One exe that Azzey can run on a clean PC to open and watch a recording.
- The libmpv player without the faults that were found, on a binding that can be trusted.
- A structure and a gate that the feature changes can be built into without rework.

**Non-Goals:**
- Any of the marking, clip or export features.
- Changing how playing, seeking or stepping behave; the specs write down what the spike already does.
- Touching the Python prototype.

## Decisions

### A workspace of four crates, drawn where the rules are
```
crates/
  rc-platform/   the only crate that may contain unsafe: libmpv's C functions behind a safe
                 surface, the OpenGL texture lent to the window, Windows calls
  rc-player/     the libmpv coordinator, its news, commands and options, frame timing; no unsafe,
                 no window toolkit
  rc-tools/      the built-in tools: unpacking, locating, running and probing; no unsafe
  roughcut/      the exe: the Slint window, its wiring, arguments, About
xtask/           developer commands
```
Two boundaries earned a crate each in the spikes: `unsafe` in one place, and player logic that can be
tested without a window. The tools are a third because they are a different concern with their own
tests and are needed again for export. More crates wait until marking and export exist; drawing them
now would be guessing. A dependency check with a default-deny table, taken from Combine & upload,
holds the lines: `rc-player` and `rc-tools` never depend on the window toolkit or on each other's
internals, every crate but `rc-platform` forbids `unsafe`, and only the exe depends on all of them.

### The code is moved, not rewritten
The earlier plan was to throw the spike away. Its code was written to the standard of the real
thing, so rewriting it would spend the same effort twice to arrive at the same tests. Files move to
the crate that fits them and keep their tests. Kenny commits the repository first, so the move and
the deletions can be compared and undone.

### The pipe player is deleted, with what only it used
Its frame reader, sound output, clock, frame scheduling, coordinator and measuring mode go, and with
them the single-frame fetch and the sound and ring-buffer crates. Keeping a second player that
failed would mean maintaining and testing it for nothing. The few parts it shares with what stays
(locating the tools, ending a child process with its owner, probing a recording, frame timing) move
to `rc-tools` and `rc-player`. The timeline's ability to draw markers and clips and to drag a clip
edge stays in the window with an empty model, because the next change fills it; the made-up data
that fed it moves into test support.

### libmpv's own functions, called directly
`rc-platform` calls the functions in libmpv's headers through the raw binding crate and offers the
rest of the program a small safe surface: a player that is created, given options, started, sent
commands and properties, observed, and destroyed; and a render context that is created, asked
whether a frame is ready, rendered and freed. This costs more `unsafe` blocks than the wrapper did,
each a single call in the one crate allowed to have them, and removes what the wrapper got wrong:
the framebuffer struct has libmpv's shape, the callback is unset before it is freed, and the player
is owned and destroyed instead of leaked. The wrapper crate could be patched instead, but the
surface RoughCut needs is about twenty functions, and a fork is one more thing to keep.

At start the player compares libmpv's version with the pinned one and refuses a different build,
since a different DLL is a different contract.

### The review findings are fixed as part of the move
F10's list is worked through in the crates the code lands in, each behaviour fix with a failing test
first. Two of them reshape code and are decided here:
- The coordinator stops polling. One thread blocks in libmpv's event wait and forwards what it hears
  into the same queue the window's commands arrive on, so there is one wait, no timer to tune, and
  "one thread waits for libmpv's events" is a fact of who owns what.
- The proof that the window's OpenGL context is current can only be made inside `rc-platform`,
  which installs the rendering notifier itself. Nothing outside can mint it.

The fix for a seek taken as landed too early stays as the spike has it: a rising number written to a
libmpv property after each seek or step and awaited before a restart counts as a landing. It rests
on the order of mpv's own loop, not on its documentation, and it held for 480 rounds with none
wrong. libmpv's documented seek event is the alternative if that order ever changes; the exact-frame
and race tests would show it.

### One bundle for all three tools, unpacked as Combine & upload does it
`ffmpeg.exe`, `ffprobe.exe` and `libmpv-2.dll` are packed into one zstd stream with a manifest and
compiled into release builds behind a feature, so development builds stay small. On start RoughCut
unpacks them, if the folder for this bundle is not already complete, into
`%LOCALAPPDATA%\RoughCut\tools\<bundle id>\`, then checks that the two programs report a version and
that libmpv loads. Combine & upload's unpacking, with its temporary folder, completion marker,
free-space check and removal of older bundles, is copied and adapted; it already takes any list of
files.

Development builds and tests use `target\tools\`, filled by a developer command, or a folder named
in `ROUGHCUT_TOOLS`. The two variables the spike used become this one.

### A missing Vulkan runtime is a message, not a crash
libmpv cannot load without `vulkan-1.dll`. Loading it by full path already turns that into an error
instead of a silent exit. The start-up maps it to its own message, telling the user that installing
or updating the graphics driver provides the missing component. A libmpv build without that
dependency is out of scope.

### Developer commands are copied from Combine & upload and changed where RoughCut differs
`cargo xtask` gets `gate`, `check-deps`, `fetch-tools`, `pack-tools`, `notices`, `dist` and
`check-imports`. They are copied, not shared: that project forbids git dependencies, the rule tables
and pins are per project, and two copies of about 2,500 lines that may drift are cheaper than a
third repository.

What changes in the copy:
- `fetch-tools` fetches FFmpeg from the same pinned build Combine & upload uses, and libmpv from a
  release in RoughCut's own GitHub repository that holds the pinned archive and the source it was
  built from. Upstream keeps its builds for a month; RoughCut's pin must outlive that.
- `check-imports` gets a list of Windows' DLLs that includes its audio ones; accepts a delay-loaded
  DLL when it is in the bundle, where the original rejects `libmpv-2.dll` along with everything else
  that is not Windows' own; and checks what each bundled DLL itself imports, reporting `vulkan-1.dll`
  as a known need that Windows does not provide.
- `notices` covers the crates' licences and both tools' licence texts, names the exact builds and
  says where their sources are. The About view shows the same text.

### Opening a recording
An Open control shows Windows' file chooser through a small dialog crate, the one Combine & upload
uses. A recording named when the program starts is opened the same way, which also makes dropping a
file on the exe work. Opening replaces what is open. Before anything is open the controls are off
and the window says how to open a recording.

### The gate, and where it runs
`cargo xtask gate` is the gate for the Rust app. The Python tests stay a second gate while the
prototype exists; both are named in the project's instructions. A GitHub Actions workflow runs the
gate on a Windows runner for every push. The tests that run the real libmpv need it to load there;
if the runner has no Vulkan runtime, those tests are left out of the workflow by name, the workflow
says so, and they remain part of the gate on a developer's PC.

## Risks / Trade-offs

- [Moving 4,300 lines across four crates breaks something that worked] → a commit before the move;
  the 542 tests move with the code and must pass after each step; a muted run through the driver on
  the second screen after the move and after the hardening.
- [Calling libmpv directly adds `unsafe` that the wrapper hid] → one call per block, in one crate,
  each behind a safe function whose arguments make the precondition true; the review agent reads
  that crate once it is written.
- [The exe grows to about 90 MB and unpacks 330 MB] → stated in the proposal; a smaller libmpv build
  is deferred.
- [An unsigned exe that unpacks executables is what antivirus tools flag] → the "tools kept from
  running" message; code signing stays with F1.
- [RoughCut now distributes GPL builds of FFmpeg and mpv, and the libmpv archive carries no licence
  text or source offer] → notices shipped in the exe and beside it; the archive and the source it
  was built from kept in RoughCut's own release. What exactly counts as the corresponding source of
  a third-party build that statically includes other libraries is recorded in the notices as far as
  the builder's repository states it, and is Kenny's to judge before a public release.
- [The runner may not load libmpv] → the fallback above, decided at the first push, not assumed.
- [Nothing can be compared or undone if the move starts from an uncommitted tree] → the first task
  is Kenny's commit; without it the change does not start.
- [Scope: this is five pieces of work in one change] → the task groups are ordered so that each
  leaves a program that runs, and the change can be stopped after any group with what is done
  intact.
