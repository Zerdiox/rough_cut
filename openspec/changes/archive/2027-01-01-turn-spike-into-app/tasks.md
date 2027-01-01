# Tasks

## 1. Workspace and move

- [x] 1.1 Kenny commits the repository as it stands (the spike, the agent file, the changes and follow-ups); verify `git status` shows a clean tree before anything moves
- [x] 1.2 Create the workspace at the repository root (manifest with shared versions and the strict lint set, pinned toolchain, static C runtime, lint and licence-check configuration) with the crates `rc-platform`, `rc-player`, `rc-tools` and `roughcut`, and move the spike's libmpv player, window, shared code and their tests into them as design.md assigns; verify `cargo test --workspace` passes with the same tests as before the move, and that only `rc-platform` contains `unsafe`
- [x] 1.3 Delete the FFmpeg-pipe player, its measuring mode, the single-frame fetch, the `--player` choice and the `cpal` and `rtrb` dependencies; move the made-up markers and clips into test support; delete `spike/`; verify the workspace builds, the remaining tests pass, no file of design.md's delete list is left, and a muted run through the driver on the second screen still seeks to 00:57:02.819, steps one frame each way, plays and closes with exit code 0
- [x] 1.4 Add `cargo xtask gate` and `cargo xtask check-deps`, copied from Combine & upload, with RoughCut's rule table and licence allow-list; write failing tests for the rule table first (a crate outside `rc-platform` with `unsafe` allowed, `rc-player` depending on the window toolkit, an unknown crate); verify the gate prints one summary line when green and only the failing step's errors otherwise

## 2. The player, hardened

- [x] 2.1 Replace the `libmpv2` wrapper with libmpv's own functions behind a safe surface in `rc-platform`: a player that is owned and destroyed, and a render context whose framebuffer struct has libmpv's shape and whose callback is unset before it is freed; refuse a libmpv whose version differs from the pinned one; verify the exact-frame, drag-and-release and race tests pass unchanged, the player is destroyed on every exit path, and note the number of `unsafe` blocks
- [x] 2.2 Fix F10's "should fix" findings, each behaviour with a failing test first: the proof of a current OpenGL context can only be made inside `rc-platform`; a picture dropped without teardown frees nothing unsafely; letting go over the timeline after pressing elsewhere does not seek; closing a recording without sound is not a failure and libmpv's errors keep their causes; one thread blocks on libmpv's events and positions sent to the window are merged; verify each new test fails before its fix and the gate is green
- [x] 2.3 Fix F10's smaller findings: a held step or seek is released when libmpv drops it or reports an overflow; no position from before a landing is shown after a step; stepping at the end uses libmpv's own end flag; the order of calls when drawing and tearing down has tests; leftovers are removed; verify with tests where behaviour changes and with a muted run through the driver that seeking, stepping, playing, pausing and closing behave as in task 1.3
- [x] 2.4 Run the review agent on `rc-platform` and `rc-player`; verify its findings are listed for Kenny, fix those he approves, and record the rest as follow-up candidates

## 3. Built-in tools

- [x] 3.1 Kenny publishes a release in the GitHub repository holding the pinned libmpv archive and the source it was built from; verify both download by URL and the archive's SHA-256 matches the pin
- [x] 3.2 Add `cargo xtask fetch-tools`, `pack-tools` and `notices`, copied from Combine & upload: FFmpeg from its pinned build, libmpv from RoughCut's release, all three tools into one zstd stream with a manifest, and the notices naming each build, its licence and where its source is; write failing tests first for the pins, the manifest and the notices' required entries; verify `fetch-tools` fills `target\tools\` and refuses a changed archive, and `pack-tools` output decodes to the same three files
- [x] 3.3 Add unpacking and the readiness check to `rc-tools`, copied from Combine & upload with its tests adapted first: unpack into `%LOCALAPPDATA%\RoughCut\tools\<bundle id>\` through a temporary folder with a completion marker, free-space check and removal of older bundles; check both programs report a version and libmpv loads; in development use `target\tools\` or `ROUGHCUT_TOOLS`; verify the tests cover a fresh unpack, an already complete folder, an interrupted unpack, too little space and tools that do not start
- [x] 3.4 Show the start in the window: a getting-ready state with progress, then the usable window, and a plain message for too little disk space, tools kept from running and a missing graphics component; write failing tests first for each message and for the window's states; verify they pass and no controls can be used before the tools are ready
- [x] 3.5 Add `cargo xtask dist` and `check-imports` with RoughCut's own list of Windows DLLs, the delay-load table and the bundled DLL's imports; write failing tests first for an exe with the audio DLL, a delay-loaded DLL missing from the bundle, and a bundled DLL needing `vulkan-1.dll`; verify `dist` produces one exe, and that the exe copied alone into an empty folder, with no environment variable set, gets ready, plays the recording and starts at once the second time; note the exe's size and how long the first start takes

## 4. Opening a recording and About

- [x] 4.1 Write failing tests for opening: nothing open yet, a recording chosen in the file chooser, one named at start, a second one replacing the first, and a file that cannot be played; then add the Open control and the empty state; verify the tests pass and the driver can open the recording without a command-line argument
- [x] 4.2 Write a failing test for About's content (RoughCut's version, each tool with version and licence, where the sources are), then add the About view showing the notices; verify the test passes and the text matches what `notices` wrote

## 5. Documentation, project settings and CI

- [x] 5.1 Rewrite the README's description and add the Rust app's use and developer commands; add a project `CLAUDE.md` with the layout, the commands, the rules the dependency check enforces and where RoughCut keeps its files; update the project context and gate in `openspec/config.yaml`; verify every command the three files name runs as written
- [x] 5.2 Add a GitHub Actions workflow that fetches the tools and runs the gate on a Windows runner for every push; Kenny pushes; verify the run is green, or note which tests the runner cannot run and that the workflow names them
- [x] 5.3 Run `cargo xtask gate` and verify it is green
- [x] 5.4 Run `python -m unittest discover -s tests` and verify it is green

## 6. Manual check with the dist exe

- [x] 6.1 Kenny copies the `dist` exe to a folder of its own and starts it by double-click, then ticks each:
  - [x] The first start shows it is getting ready, then the window; the second start shows the window at once
  - [x] Before a recording is open the window says how to open one
  - [x] Open shows the file chooser and the recording's first frame appears
  - [x] Play and Pause work, with sound in sync
  - [x] Dragging along the timeline follows the pointer, and letting go rests where it was let go
  - [x] Step forward and Step back move one frame each
  - [x] Playing to the end stops on the last frame, and Play starts again from the beginning
  - [x] Resizing the window scales the picture
  - [x] About shows the versions, licences and where the sources are
  - [x] Closing the window leaves nothing running
  - [x] Dropping a recording onto the exe opens it

## 7. Follow-up harvest

- [x] 7.1 List each out-of-scope issue discovered during implementation as a follow-up candidate in the completion summary; record them (see openspec/followup/README.md) on Kenny's go.

## Workflow follow-up

- On archive, resolve F2, F10, F12 and F13 as openspec/followup/README.md describes, with `resolved_by: turn-spike-into-app`.
