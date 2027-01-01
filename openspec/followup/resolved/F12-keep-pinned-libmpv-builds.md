---
id: F12
title: Keep RoughCut's own copy of the pinned libmpv build and its source
found: 2026-12-31
source: spike-libmpv-playback
capability:
location:
type: tech-debt
size: S
resolved: 2027-01-01
resolved_by: turn-spike-into-app
---

## What
RoughCut ships libmpv: Kenny chose it as the player on 2027-01-01. The exact Windows build it pins,
the source that build was made from and the licence texts have to be kept somewhere RoughCut
controls, and the release has to point to them.

**Not to be built on the spike.** The spike downloaded its build by hand into its build folder.
The pinned, checked download belongs to the app's own developer commands, which the change
`turn-spike-into-app` brings in.

## Why it matters
The published Windows builds disappear. A release pipeline that downloads a pinned build by URL and
checks its SHA-256, the way Combine & upload does for FFmpeg, stops working about a month after the
pin is set. mpv is licensed under the GPL version 2 or later, so a release that includes the DLL
also has to offer the source of that exact build, and the archive ships neither a licence text nor
a readme to pass along.

## Notes
- mpv's site points to two Windows builders. zhongfly's README says "The last 30 days of builds will
  be retained". shinchiro's release page showed about a month of releases; its SourceForge mirror
  keeps about a year but runs a month behind.
- The spike pinned shinchiro's release 20261210, `mpv-dev-x86_64-20261210-git-afd386480c.7z`,
  SHA-256 `9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5`, mpv commit `afd386480c`.
  The archive holds `libmpv-2.dll`, a MinGW import library and four headers, and nothing else.
- zhongfly also publishes an LGPL build (`mpv-dev-lgpl-*`), with the author's caveat that he cannot
  guarantee every incompatible package is disabled. RoughCut is GPLv3, so the GPL build is usable.
- The DLL is 118 MB, 37 MB compressed with zstd, and imports `vulkan-1.dll`, which is not part of
  Windows. A build of our own could be smaller and drop what RoughCut never uses; that is a larger
  piece of work than keeping a copy.
- Related: F1 (single-binary release), F2 (FFmpeg availability).
