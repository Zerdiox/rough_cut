# RoughCut

A Windows desktop tool that lets Azzey, a non-technical user, make a rough cut of video recordings.
The app is a Rust workspace; a Python prototype of the interface (the gallery) lives beside it until
the app has taken over its look and its clip rules.

## Layout

```
crates/rc-platform/   the only crate that may contain unsafe: libmpv's C functions behind a safe
                      surface, OpenGL, the texture lent to the window, Windows calls
crates/rc-player/     the libmpv coordinator, its listener, news, commands and options, frame
                      timing, the loop that serves one recording after another, telling of the
                      close; no unsafe, no window toolkit
crates/rc-tools/      the built-in tools: unpacking, locating, checking and probing; no unsafe
crates/roughcut/      the exe: the Slint window (ui/main.slint), its wiring, arguments, About
xtask/                developer commands
docs/                 notes for whoever changes the code: libmpv.md says how the pinned libmpv
                      behaves and where to read it
roughcut/, tests/     the Python gallery and its tests
openspec/             specs (intended behaviour), changes and follow-ups (working notes)
```

## Commands

```
cargo xtask fetch-tools        first: the pinned FFmpeg and libmpv into target\tools
cargo xtask gate               before every commit; one line when green
cargo xtask check-deps         the dependency rules alone
cargo test --workspace         the tests alone
cargo run -p roughcut          the app, with nothing open
cargo run -p roughcut -- <recording> [--volume <0.0..1.0>]
cargo run -p roughcut -- --mpv-version
cargo xtask pack-tools         the bundle a release carries, in target\bundle
cargo xtask notices            target\bundle\NOTICES.txt
cargo xtask dist               dist\roughcut.exe with the tools inside
cargo xtask check-imports <exe>
python -m unittest discover -s tests    the gallery's tests, a second gate while it exists
pnpm install                   once after a fresh checkout: the pinned OpenSpec, pnpm's only job here
pnpm exec openspec <command>   OpenSpec; how it is used is in openspec\CLAUDE.md
```

The gate needs `cargo-deny` and `cargo-machete` installed. No test opens a window: the window is
tested with Slint's testing backend and the player with libmpv without a video output.

## Rules the dependency check enforces

- `rc-platform` depends on no other crate of the workspace.
- `rc-player` depends only on `rc-platform`; `rc-tools` only on `rc-player`; `roughcut` on all
  three; `xtask` on none, and nothing depends on `xtask`.
- Only `rc-platform` and `roughcut` may name the window toolkit (Slint) as a dependency.
- Every crate takes the workspace's lints. Outside `rc-platform` no source file may contain
  `unsafe` or lift the ban on it. A crate the table does not know fails.

## Where RoughCut keeps its files

- `target\tools\`: the fetched tools in development (`ffmpeg.exe`, `ffprobe.exe`, `libmpv-2.dll`,
  the import library, `pins.json`). `ROUGHCUT_TOOLS` names another folder.
- `target\tools-download\`: the downloaded archives, checked against their SHA-256.
- `target\bundle\`: `tools.zst`, `manifest.json`, `NOTICES.txt`.
- `target\test-samples\`: clips the tests generate with FFmpeg.
- `dist\`: the release exe and its notices.
- `tmp\`: scratch files and progress notes for work outside a change; git ignores it.
- `%LOCALAPPDATA%\RoughCut\tools\<bundle id>\`: where a released exe unpacks its tools.

## Pins that belong together

The libmpv build is pinned in `xtask/src/fetch_tools.rs` and its version in
`crates/rc-platform/src/mpv.rs`; the player refuses any other build, and a test holds the two
together. libmpv is fetched from a release in RoughCut's own GitHub repository, because the builder
keeps his builds for about a month.

Before changing code that talks to libmpv, read `docs/libmpv.md`. It is a map of that build, not
proof: check the source it points at. When the pin moves, the note is checked again.
