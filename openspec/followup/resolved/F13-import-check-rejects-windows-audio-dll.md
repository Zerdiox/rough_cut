---
id: F13
title: The borrowed import check rejects Windows' own audio DLL
found: 2026-12-31
source: spike-slint-playback
capability:
location: D:\Projects\Combine & upload\xtask\src\dist.rs
type: tech-debt
size: S
resolved: 2027-01-01
resolved_by: turn-spike-into-app
---

## What
Combine & upload's `cargo xtask check-imports`, which the conversion means to reuse, fails an exe
that plays sound: it reports `mmdevapi.dll` as a DLL that doesn't ship with Windows. It does ship
with Windows; it is missing from the check's hand-written list of Windows 10 DLLs.

## Why it matters
The check exists to catch a lost static C runtime before a release reaches a clean PC. A check that
fails on a correct exe gets switched off or ignored, and RoughCut's exe will import this DLL as soon
as it has sound.

## Notes
- The list is `WINDOWS_10_DLLS` in Combine & upload's `xtask/src/dist.rs`. It is deliberately an
  explicit list, so a DLL new in Windows 11 can't slip through from the build PC; a new import is
  meant to fail until it has been checked against Windows 10 and added. `mmdevapi.dll` is the
  MMDevice API, part of Windows since Vista.
- Seen on the spike's final exe: 23 imports, all Windows' own, and the check's message "the exe
  needs DLLs that don't ship with Windows: [\"mmdevapi.dll\"]".
- The fix belongs in the copy of the check RoughCut takes over; whether to change Combine & upload's
  own list is that project's call, since it has no sound.
- Not to be built on the spike: the spike only borrowed Combine & upload's check by running it. The
  change `turn-spike-into-app` gives RoughCut its own copy, and the fix goes there.
- Two gaps worth closing at the same time. The check lists a delay-loaded DLL such as
  `libmpv-2.dll` with the others and rejects it, where it should accept a delay-loaded DLL that is in
  the bundle (seen on 2027-01-01: the spike's exe was rejected for `libmpv-2.dll` and
  `mmdevapi.dll`). And it does not look at what a bundled DLL itself imports (`libmpv-2.dll` needs
  `vulkan-1.dll`, which is not part of Windows).
