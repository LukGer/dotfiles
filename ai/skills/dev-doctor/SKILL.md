---
name: dev-doctor
description: Run dev doctor automatically when setting up a fresh Git worktree or investigating local build, test or startup failures that suggest missing dependencies, runtime drift, unavailable services or port collisions.
---

Run `dev doctor --json` inside the affected checkout, from the same shell environment as the failing command. If PATH lacks `dev`, try `~/.dotfiles/bin/dev`. Capture stdout even on nonzero exit. Exit 1 means warnings and 2 means incomplete checks. If the tool cannot run, use direct checks and keep working.

Use the findings to narrow the investigation.

- Compare the observed executable and version with the project's pins. Verify the package manager before installing anything.
- A newer lockfile is a clue. Confirm the missing dependency or stale link before reinstalling.
- File, Docker and HTTP checks depend on the repository's `.dev-doctor.json`. Check unconfigured prerequisites directly when relevant. If another worktree owns a listener, identify the intended service before changing ports or stopping processes.
- Leave unrelated worktrees alone. An operation elsewhere only matters if it affects the current task.

After addressing a cause within scope, rerun the original failing command. Report remaining blockers and omit unrelated diagnostics.
