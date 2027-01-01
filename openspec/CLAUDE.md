# OpenSpec

- `config.yaml` holds the rules for writing each artifact; `followup/README.md` the rules for
  follow-ups.
- **OpenSpec is a pinned devDependency.** Run it as `pnpm exec openspec`, never a global install.
  After a fresh checkout, run `pnpm install` once. pnpm is only for OpenSpec here.
- **Write from the template.** `pnpm exec openspec instructions <artifact> --change <id>` gives
  each artifact's template and the rules `config.yaml` sets for it. Write from those; don't read
  archived changes in `changes/archive/` as a model, unless Kenny names one.
- **The skills are generated.** `.agents/skills/openspec*/` and `.claude/skills/openspec*/` are
  written by `openspec update`; never edit them, since the next update replaces them. Project
  rules go in `config.yaml`. To upgrade OpenSpec, bump the exact version in `package.json`, run
  `pnpm install`, `pnpm exec openspec update --dry-run`, then `pnpm exec openspec update`, and
  commit it all together.
- **Flag a change that is too big.** When proposing or writing tasks, and the change grows past
  about 8 task groups or 50 tasks, or bundles parts Azzey could use on their own, suggest a split
  before writing further. Name the cut: vertical slices that each work end to end in the app's
  window, never a split by layer (player now, window later). Kenny decides; keeping one change
  and applying it group by group is a fine answer.
- **Work stays on the branch it was done on.** A change is proposed on `main`, and its plan is
  committed to `main` once `pnpm exec openspec validate --all --strict` passes. A follow-up is
  committed on the branch where it was found (`followup/README.md`).
- **Kenny decides every git write.** Work stays uncommitted until it is done; then name the files,
  the commit message and the branch, and wait for his yes. One yes covers what it names. Only
  Kenny merges.

## Building a task group

A session asked to "build group N of change X" needs nothing more than this file, the root
`CLAUDE.md` and the change's artifacts.

- **One change, one branch.** A change is built on one branch named after the change. The first
  group starts the branch from `main`, which already holds the plan; the others commit to it.
- **One group, one fresh session.** `/openspec-apply-change` works through that numbered group of
  `tasks.md` only, with no commits along the way. With every task done and `cargo xtask gate`
  green, it runs the Rust review (below), then asks Kenny once to commit the group and the
  progress note to the change's branch. On his yes it commits the group, writes and commits the
  note, then stops and tells Kenny the group is done. The checkboxes in `tasks.md` say where the
  next session picks up; the change's progress note (`progress` skill) carries what they can't.
  The last group, the follow-up harvest, also archives the change: once Kenny has answered its
  follow-up candidates, close the progress note, run `/openspec-archive-change` on the same
  branch, choosing "Sync now", then ask Kenny to commit the archive (with the closed progress
  note) and tell him the branch is ready to merge.
- **Each group's Rust gets an independent read** when the group adds or changes Rust code: before
  asking Kenny to commit, the session runs the `rust-pitfall-reviewer` agent on the group's
  uncommitted work, giving it the paths and the change's design, never its own summary. It fixes
  the "must fix" findings, runs the agent once more on those fixes, and tells Kenny which other
  findings it left.
- **Parallel groups.** Groups that `tasks.md` marks as independent may run in parallel sessions on
  the change's branch when Kenny has planned them so no two touch the same file. While another
  session runs, no session switches branch, stashes or resets. Each commits only its own files
  (`git add <paths>`, never `git add -A` or `git commit -a`). `tasks.md` and the progress note are
  the shared files: edit only your own group's lines, and read the file again right before each
  edit. The last to finish needs a green gate and tells Kenny they are all done.
- **Spec first.** The change's delta specs win over `design.md` where they disagree. Where the
  spec is silent, make the call that fits it best, write it into the change's delta spec for that
  capability, and list it as a gap call in the completion summary, so Kenny can reverse it before
  the merge. One line per call: what the spec didn't say and what you chose.
- **Stay on the group.** Issues outside it are never built in this group. A quick fix (a few
  lines, no question for Kenny and no spec change) is not a follow-up: add it as an unticked task
  to the change's "Follow-up harvest" group in `tasks.md`. Anything bigger is a follow-up
  candidate (`followup/README.md`), listed in the summary and recorded on Kenny's go. If a message
  asks for work outside the group, say so and ask for it to go to a new session.
- **Ask Kenny, don't guess, when it changes what he gets.** Put the question to him with a
  recommendation and wait on that part, carrying on with what doesn't depend on it.
