---
name: progress
description: Write, pick up or close the progress note that carries RoughCut work from one session to the next. Use when Kenny says he is stopping, shutting down, ending for today or continuing in a new session; when a session building a group of an OpenSpec change is about to stop, finished or not; when a session starts on a branch with a progress note, or Kenny says "pick up where we left off" or "continue"; and before archiving a change.
---

# Progress notes

A progress note carries work from one session to the next. It holds only what git and
`tasks.md` don't: they stay the record of what was built, and the note never retells them.

## Where the note lives

- **An OpenSpec change:** `openspec/changes/<change>/progress.md`, on the change's branch. Every
  session that works on the change updates it before it stops, finished or not, and commits it
  on Kenny's yes (`openspec/CLAUDE.md`). At the archive it moves with the change and stays as its
  record.
- **Other work, only when it stops unfinished:** `tmp/progress-<branch>.md`, with each `/` in the
  branch name written as `-`. Git ignores `tmp/`; delete the note when the work is done.

## What goes in it

- Commits by hash; never what they already say.
- Every result marked as checked or not ("passed 2 of 3 runs", "cause not looked at"). A guess
  is never written as a fact.
- Decisions about the change go where the rules put them, never only in the note: a gap call into
  the delta spec, a quick fix into the "Follow-up harvest" group, a follow-up candidate as
  `openspec/followup/README.md` says. The note may point at them. A candidate Kenny hasn't
  answered yet is listed under "Not checked" in the session's Log entry, and each later
  entry repeats it until he answers. Old entries are never edited.
- Paths relative to the repo. No machine, user folder or account names.

## Template

    # Progress: <change, or the work>

    ## State

    Written: YYYY-MM-DD after <short hash of the last commit before this note>
    Goal: <what Kenny asked for, one line>
    Uncommitted: <paths and why, or none>
    In progress: <what, what was tried, what came of it, or none>
    Next:
    1. <first step>

    ## Log

    ### YYYY-MM-DD, <group N, or the work>
    - Kenny's go: <what it covered>
    - Decided: <decision and why>
    - Dropped: <what was tried and why it went>
    - Not checked: <what is still open>

State is rewritten each time the note is written. The Log only grows: one entry per session,
leaving out the lines that have nothing to say. Parallel groups share one note: each has
its own State block under "## State", headed "### Group N", rewrites only that block, adds its own
Log entry, and reads the note again right before each edit.

## Writing a note

1. If the session's own work is still uncommitted, ask Kenny to commit it (`openspec/CLAUDE.md`) or
   list it under `Uncommitted:`; then read the note if it exists.
2. Rewrite State, with the hash of the last commit before this note in "Written", and add this
   session's Log entry.
3. On a change, on Kenny's yes, commit the note on its own (`git add <the note>`). If
   Kenny hasn't said yes, leave the note uncommitted and say so when you tell him where it is
   (step 4).
4. Tell Kenny where the note is and its first Next step.

## Picking a note up

1. Read the note before anything else.
2. Run `git log --oneline <hash in Written>..HEAD -- . ':!<path of the note>'`. If it lists
   commits, someone moved on since: trust git, and check each State line against it before
   acting on it. With several State blocks, run it for each block's own hash.
3. A go in the Log is history, not permission: each session asks Kenny for its own go.

## Closing a note

- **A change:** before `/openspec-archive-change`, replace everything under "## State" with one
  line, `Closed: YYYY-MM-DD`, and add the last Log entry; it is committed with the archive, on
  Kenny's yes. The Log is archived with the change.
- **Other work:** delete the note once the work is done.
