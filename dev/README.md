# dev doctor

Run from any directory inside a Git worktree. The launcher builds the native
CLI on first use and after Blood source changes. Install [Blood](https://blood-lang.org/)
first if the dotfiles installer hasn't already installed it.

```sh
dev doctor
dev doctor before rebase
dev doctor after push --json
```

All three commands inspect branch tracking, worktree ownership, active Git
operations and the current stack. They read gh-stack schema v1 from the
shared Git directory. They leave the checkout, Git configuration and refs alone.

- The default command also checks Node and package manager versions, competing
  lockfiles, missing dependencies and optional project prerequisites. It reads
  simple Node version pins in mise.toml, .node-version or .nvmrc and the
  packageManager field in package.json. A newer lockfile is a hint to verify
  the install. Switching branches can also change the timestamp.
- Before a rebase, inspect each recorded base through the current branch tip,
  the intended parent and merge counts. The ranges describe local history.
  They don't predict conflict resolution or fetch newer parent commits.
  A standalone branch has no recorded stack base.
- After a push, compare each local stack tip with its configured upstream
  using git ls-remote. An untracked branch or unreachable remote leaves
  verification incomplete. A renamed upstream can match and still produce a
  warning about future pushes.

Add `--json` for an array of checks with name, status, observed, expected
and action fields. Exit 0 means all checks passed, 1 means warnings, and
2 means incomplete verification or invalid arguments. Incomplete checks
take precedence over warnings.

## Optional project checks

Put a file named `.dev-doctor.json` at the worktree root. All fields are optional.

```json
{
  "files": ["dist/index.html"],
  "docker": true,
  "services": [{"port": 3000, "path": "/health"}]
}
```

Use a read-only health endpoint without credentials or query parameters.
The service check uses lsof to find a single TCP listener and checks that
its working directory is inside this checkout. Only then does it use curl
to request the path on 127.0.0.1 and look for HTTP 2xx. A shared proxy or
container may prevent local ownership verification. Docker checks use the
current Docker context. The doctor never prints response bodies or command
stderr. Reports include local paths, branch names and process IDs.
