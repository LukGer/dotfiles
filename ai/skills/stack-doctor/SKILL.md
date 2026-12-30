---
name: stack-doctor
description: Check gh stack history before a stack rebase or sync and verify live remote commits after a Git push, gh stack push or submit. Use automatically as part of these operations, including publishing a PR.
---

Run from the target worktree. If PATH lacks `dev`, try `~/.dotfiles/bin/dev`. Read the JSON even on exit 1 (warnings) or 2 (incomplete checks). Evaluate each relevant branch individually. Use Git and `gh stack view` directly if diagnostics are unavailable.

## Before replaying a stack

Run `dev doctor before rebase --json`. Compare the current branch, parent and recorded replay range with the intended change. Investigate missing refs, divergent bases, merge commits or an unexpectedly large replay before proceeding. Check which worktree owns any blocking operation. Leave other worktrees and shared state intact.

The ranges use local history. Verify the intended base independently when freshness matters. A standalone branch has no recorded stack base.

## After publishing

Remember the intended branches and destinations. Check `git branch --show-current` after stack navigation and run `dev doctor after push --json`. Match each intended branch to a `push <branch>` result. The command checks configured upstreams, which can differ from explicit push destinations.

For a missing result, different destination or uncertain match, compare the intended local commit with `git ls-remote --refs <remote> refs/heads/<destination>`. Distinguish an unavailable remote from a confirmed mismatch. Report any unverified branches. A warning alone never justifies a force push or a repeated submission.
