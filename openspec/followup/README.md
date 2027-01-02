# Follow-ups

Next ID: F29

Out-of-scope issues noticed during planning, implementation or conversation,
and new changes to explore later, one per file. Open follow-ups live in this
folder; resolved or dropped ones live in `resolved/`. Both are tracked in git.

A follow-up is recorded only on Kenny's go: list the candidate (title and one
line why) and wait.

Like the rest of this folder they are working notes: code, config, the README
and skills never cite a follow-up file. Code has no comments: a reason that
must live near the code goes into names, types or a test, otherwise into the
commit message.

A quick fix found while building a change (a few lines, no open question and no
spec change) is not a follow-up: it goes to that change's "Follow-up harvest"
group and is fixed there (`openspec/CLAUDE.md`).

## Creating a follow-up

1. Check the open follow-ups in this folder for the same issue. If one
   exists, update it instead of creating a new one.
2. Take the ID from "Next ID" above, then increment "Next ID" by one in the
   same edit. Never reuse a number.
3. Create `F<N>-short-kebab-title.md` in this folder using the template
   below. The number is not zero-padded (F7, F42).
4. Refer to follow-ups by ID (e.g. F42) in proposals, commits and chat.
5. Commit the follow-up, on Kenny's yes, on the branch where it was found.
   Parallel sessions share this README: read it again right before taking
   an ID.
6. Say what you recorded (ID, title, Next ID) in your reply or completion
   summary.

## Resolving a follow-up

Add `resolved: YYYY-MM-DD` and `resolved_by` to the frontmatter, then `git mv`
the file to `resolved/` so its history follows it. Never delete follow-up
files; old IDs must stay resolvable.

- **Fixed by a change:** `resolved_by: <change-name>`; the proposal lists the
  ID under "Resolves".
- **Fixed without a change** (no spec change: tooling, tests or rule files):
  `resolved_by: <kebab-case name of the work>`, such as
  `tooling-follow-ups`, never the branch. The commit message names the ID.
- **Dropped** (not worth doing, e.g. after exploring it):
  `resolved_by: wontfix` and a one-line reason under "Notes", so the idea is
  not filed again.

## Starting work on a follow-up

Point explore at the file explicitly:

    /openspec-explore F42 — read openspec/followup/F42-*.md and start from that

Related follow-ups can be explored together (e.g. several with the same
`capability`). When scope is agreed, `/openspec-propose` creates the change and
its proposal lists the resolved IDs under "Resolves".

## Merge conflicts on "Next ID"

If two branches both created follow-ups, this README will conflict on the
"Next ID" line. Keep the higher number plus the extra IDs used, and renumber
the newer duplicate follow-up (file name and `id` field).

## Template

    ---
    id: F<N>
    title:
    found: YYYY-MM-DD
    source:          # change name, or "conversation"
    capability:      # matches a folder in openspec/specs/, if any
    location:        # path:line
    type:            # bug | tech-debt | test-gap | idea
    size:            # S | M | L
    # added on resolution:
    # resolved: YYYY-MM-DD
    # resolved_by: <change-name> | <kebab-case name of the work> | wontfix
    ---

    ## What
    One or two sentences describing the problem.

    ## Why it matters
    Impact or risk if left alone.

    ## Notes
    Anything the finder knew that a future reader won't.
