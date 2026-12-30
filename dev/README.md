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

# dev proof capture

On macOS, Blood uses an Objective-C bridge to render up to four offscreen
WebKit views at once. No Chrome installation, Node runtime or Playwright
is required. Run in a logged-in macOS session with access to AppKit.

```sh
dev proof capture http://localhost:3000/settings \
  --viewport 375x800,1024x800 --wait-for "Save" --output .context/evidence
```

The default sizes are 390x844 and 1440x900 with one output pixel per CSS
pixel. These are desktop browser layouts at different widths. Use
`--engine chrome` to verify Chromium behavior through the DevTools pipe.
Set CHROME_BIN for a nonstandard Chrome executable. Chrome visits each
size sequentially. Both engines use temporary browser data for each run.

## Scenes and comparison

Save a JSON array as `scenes.json`. Use a unique filename-safe name, a path
relative to the supplied origin and optional case-sensitive body text that
indicates readiness. A scene's wait text takes priority over `--wait-for`.

```json
[
  {"name":"home","path":"/","wait":"Welcome"},
  {"name":"empty","path":"/orders?fixture=empty","wait":"No orders"}
]
```

```sh
dev proof capture http://localhost:3000 --scenes scenes.json --output before
dev proof capture http://localhost:3001 --scenes scenes.json --output after
dev proof compare before after --output changes
```

Use a fresh directory per run. Capture verifies PNG dimensions before writing
manifest.json. A failed run can leave partial images. Comparison requires
matching names, dimensions and engines, and a new output directory. It
prints exact RGBA pixel counts, writes diff.json and marks changed pixels
in pink over transparency. Differences are a successful comparison.
Freeze dynamic content in the fixture to avoid noise.

The renderer waits for navigation, requested text and fonts. Hidden views
advance running finite animations to their end state because WebKit may
suspend their clocks. Infinite animations and late application updates can
still vary. Allow eight seconds for readiness, twenty seconds per WebKit
batch and sixty seconds per Chrome run. Failed resources can appear in
timeout diagnostics. Use the existing browser workflow for authentication,
interaction sequences and element crops.

## Repeated captures

Start `dev proof serve` once and keep its stdin and stdout open. Each line
is a JSON array containing the arguments after `dev proof capture`. Read
one response line before sending the next job. Close stdin to exit.
The worker uses pipes and opens no network listener.

```sh
dev proof serve <<'REQUESTS'
["http://localhost:3000/settings","--wait-for","Save","--output","before"]
["http://localhost:3001/settings","--wait-for","Save","--output","after"]
REQUESTS
```

A successful response is the manifest array. An error object indicates a
failed request. Check stderr for details. Later requests can still succeed.
Keep each input line under 1 MiB. Relative paths use the worker's directory.

By default, each request gets fresh WebKit views and a new ephemeral data
store. For repeated captures of one trusted app, `dev proof serve --shared-session`
also reuses up to four views. This retains cookies, browser storage, per-tab
state and potentially cached resources. Each top-level navigation requests
a reload. Use separate workers for different accounts or independent
baselines. Restart the worker for a guaranteed reset after a failed capture.
Chrome captures still launch a fresh browser for each request.
