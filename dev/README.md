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

# dev proof fixture

Run an existing visual-review plan against a trusted local app with synthetic
responses. Blood and WebKit capture the images. A Node adapter runs the app,
so browser requests and SSR calls back to the same origin see the same rules.
Use the project's Node version and installed dependencies.

From the frontend directory, audit the selected side without starting the app.
A candidate has supported steps and a readiness check. It can still need data.

```sh
dev proof fixture plan.json --audit
dev proof fixture plan.json --fixtures fixtures.json --output shots --only orders
```

The second command uses the project's Vite server and replaces its proxy routes.
For repeated runs on a TanStack Start app, build once into a new directory
under the app. This uses Vite's client and SSR environments, sirv and
@hono/node-server from the installed dependency tree. Rebuild after source
changes. An existing Node module exporting an HTTP request listener as
`listener` or the default export works too.

```sh
dev proof fixture build .proof-app
dev proof fixture plan.json --listener .proof-app/listener.mjs \
  --fixtures fixtures.json --output shots-built --only orders/empty
```

A small fixture file might look like this.

```json
{
  "prefixes": ["/api"],
  "localStorage": {"showDevTools": "false"},
  "waitUntilGone": ".skeleton",
  "states": {"orders/loading": {"waitUntilGone": ""}},
  "stubs": [
    {"url": "**/api/session", "method": "GET", "json": {"user": null}},
    {"url": "**/api/orders", "json": []}
  ]
}
```

- List **all** API prefixes. Missing responses under these paths return 501
  and fail the shot. Vite also supplies its literal proxy prefixes. Built
  listeners require explicit prefixes. Other paths go to the app.
- A shot's stubs override plan stubs, which override the fixture file. Later
  matches win. URLs match the full URL including the query. Use `**` across
  slashes or `*` within one segment. Rules support method, status, json,
  body, contentType, delayMs, times and abort. Counters reset per capture.
- WebKit blocks off-origin HTTP(S) by default. A trusted local fixture pack
  with `"arcgis": true` allows HTTPS to `basemapstyles-api.arcgis.com`,
  `basemaps-api.arcgis.com` and `cdn.arcgis.com` for the real app's maps.
  The provider receives map requests including the area on screen. Use
  synthetic locations and the app's local map configuration. MapLibre
  captures wait for vector tile workers. Target a visible pin or map control
  and check the streets and labels in the PNG. Other map providers need the
  live workflow.
- Map external image URLs to image data
  URLs in `images`. A visible image that fails to decode fails the shot.
  Server-side code can still contact other hosts. Use trusted code and local
  fixtures. The runner ignores plan origins, token files and output paths.
- Choose `--side before` or `--side after` (default) and supply the matching
  checkout or build. `--only` accepts a screen or screen/state. Each run
  needs a new output directory. It writes raw PNGs and a manifest with
  timings, matched paths, misses and failures. Any failed shot exits nonzero.
- Built apps use up to five workers automatically. Override with `--jobs 1`
  through `--jobs 8`. For `proof review` this overrides the worker count
  **per revision**. Both revisions can run at once. Each worker has a
  persistent WebKit view and its own loopback port. The head starts at
  `--port` (default 18755) and the base starts eight ports higher. Between
  shots the worker unloads the page and clears website data except resource
  caches. Vite uses one worker.
- Set `"settleMs":"auto"` on the plan or individual shot to wait for a quiet
  page after the target appears. Use `{"wait":"auto"}` between actions.
  WebKit waits for fetch response headers and XHR completion, then 90 ms
  without DOM changes or scrolling. After two seconds it continues to the
  usual visibility, image, font and animation checks even if activity persists.
  Always use a specific visible target for delayed tooltips or streamed content.
  Use `"settleMs":0` for intentionally pending states. Numeric waits keep
  their original duration.
- Each shot needs a visible `waitFor`. Supported steps are wait, waitFor,
  click, clickIfVisible, focus, fill, hover and scrollTo. Hover moves a native
  pointer inside the offscreen view and verifies CSS `:hover`. Wait for the
  resulting tooltip or menu explicitly. Use `{"scrollTo":{"selector":"footer"}}`
  to reveal an element or `{"scrollTo":{"selector":"main .scroll-fade","top":0}}`
  to scroll a container to a pixel offset. For a loading shot, delay its
  response with `delayMs`, set `waitUntilGone: false` on that shot and wait
  for the spinner or skeleton. Locators cover CSS, text, common roles, labels,
  placeholders and test IDs. DOM actions and accessible names are approximate.
  Mobile means viewport size. Clips stay inside the viewport. The default
  snapshot scale is 2. Use the existing runner for full-page shots,
  complex Playwright selectors and keyboard input beyond Enter. A trailing
  `:has-text("label")` on a CSS selector is supported.

- Treat plans as executable code. Only use trusted scripts. An `evaluate` step
  runs a JavaScript string in the fixture page and awaits its result before
  continuing. A thrown error or rejected promise fails the shot. Use an
  async IIFE for multi-statement async scripts. The page's content security
  policy applies. The 20-second native deadline covers the entire shot.
  `{"press":"Enter"}` sends DOM key events to the focused control.
  `goto` accepts the shot's own path to reload after changing browser state.

For example, prepare the currency before checking a localized chart.

```json
{
  "path": "/reports",
  "steps": [
    {"evaluate": "localStorage.setItem('currency', 'EUR')"},
    {"goto": "/reports"}
  ],
  "waitFor": {"text": "€"}
}
```

Run `node --test dev/fixture/fixture.test.mjs` from the dotfiles checkout
to smoke-test the CLI with a disposable app on macOS.

# Planning a visual review

Choose the screens and states based on the change. Pass this plan directly
to `dev proof review`. The usual `meta` with PR and revision details is
still required. The example uses an existing orders visit from the fixture
pack below.

```json
{
  "probe": "**/orders**",
  "screens": {
    "orders": [
      "default", "loading", "request-fails", "empty",
      { "state": "archived", "path": "/app/orders?archived=true", "waitFor": { "text": "Archived orders" } }
    ]
  }
}
```

Only listed states run. A screen can also be an object with `states`,
`visit`, `probe`, `targets` and `buttons` to supply or override pack defaults.
Custom state objects inherit the visit and default to after-only. Set
`sides` for a comparison. Existing full `shots` can accompany `screens`.
The saved plan contains the expanded shots.

After capture, inspect `checks` in `states.json`. The engine groups identical
after PNGs within one screen and viewport. It also flags a paired shot with
`expectChange: true` if both PNGs are identical. These checks point to rows
and images for review without changing the verdict. Verify each image against
the plan, including cases with no flags.

## Parallel screen preparation

The lead selects coverage and prepares both builds while workers write one visit
each. Use a fresh directory. For the plan above, write `$VISITS/orders.json` as
`{"path":"/app/orders","waitFor":{"text":"Order total"}}`. Keep the shared
fixture pack read-only. Visits can add declarative steps, stubs, scenarios,
`rejectIfVisible` and `waitUntilGone`. Put scripted steps in the lead plan.

```sh
dev proof assemble "$COVERAGE" "$VISITS" > "$PLAN" &&
  dev proof review "$PLAN" --fixtures "$PACK" --output "$OUT"
```

Assembly reads only screen IDs named in the coverage plan, in plan order.
Each ID requires a nonempty array of states and a matching visit file.
Blood checks the local path, locators, steps and sample settings during
assembly and again after expanding the plan for each revision. Use
`{"click":{"text":"View all"}}` for a click. An input value needs a selector
such as `input[value="Jordan"]`. A text locator matches visible text nodes.
Metadata, full shots and custom state overrides stay with the lead. Workers
never open ports. One review runs the whole batch, including both revisions.
Inspect the resulting screenshots and repair any failed visit centrally.

# dev proof scenarios

For optional coverage suggestions, draft a plan from the frontend package while the builds run.

```sh
dev proof scenarios "$MERGE_BASE" "$HEAD_SHA" --pr "$PR_URL" --fixtures "$PACK" > "$PLAN"
```

The command reads both commits from Git without running PR code. It follows
relative and `~/` TypeScript imports to TanStack file routes and widgets.
`discovery` lists candidate routes, GET clients, added test titles and gaps.
Without a pack, this is a discovery pass only. Check indirect matches, dynamic
routes and changes outside `src` against the diff.

Describe a visit once in a trusted pack. Use the frontend-relative source file
and the actual mounted path. For example, an orders screen might show a
heading while loading or showing an error.

```json
{
  "screens": {
    "orders": {
      "source": "src/routes/_signedIn/orders.tsx",
      "visit": { "path": "/app/orders", "waitFor": { "text": "Orders" } },
      "buttons": { "Open": { "text": "Open orders" } },
      "targets": {
        "loading": "[role=progressbar]",
        "request-fails": { "text": "Try again" },
        "empty": { "text": "No orders" }
      }
    }
  },
  "stubs": [{ "method": "GET", "url": "**/orders**", "json": [{ "id": 1 }] }]
}
```

A visit accepts the usual shot fields including steps and side-specific
locators. Optional `buttons` maps trusted button names to the locators that
confirm each selection. When a new browser test clicks a named button with
`userEvent.click` and `getByRole` or `findByRole`, the generator adds a shot
only for a name in this map. Use read-only controls. If the selected name
matches a query value in the probe, variants follow that selection.

Affected visits produce before and after comparisons on desktop
and mobile. The generator looks for a GET stub matching a generated client
used by the change, preferring a query value added in the diff. Set the
screen's `probe` to an exact stub pattern to disambiguate. It adds after-only
loading, failed request (HTTP 400) and, for nonempty arrays, empty cases.
The runner fails a case if its required stub never matched. Supply state
targets when the visit's locator alone cannot establish the result.

Resolve `discovery.unresolved` and `discovery.ambiguous` before reviewing.
Add missing visits to a temporary pack and regenerate. Read the new tests
and add feature-specific interactions and assertions. A generated plan is
a draft and the capture command does not decide which states matter.

# dev proof review

Replay a complete reviewer plan from a trusted monorepo frontend package.
The plan supplies the full Git commits in `meta.pr.headSha` and
`meta.mergeBase`. The app uses locally installed dependencies. Use the live
workflow if the PR changes dependencies, requires other workspace sources,
or depends on backend behavior that the fixtures cannot represent.

```sh
# Optional while planning the shots
dev proof review --prepare "$HEAD_SHA" "$MERGE_BASE"

dev proof review "$PLAN" --fixtures "$PACK" \
  --scripts "$SKILL_DIR/scripts" --output "$STAGE/pr-$NUMBER-visual"
```

Blood starts both revisions and any document renders in parallel. Each
revision gets one Node runtime for the app, its fixture routes and generated
TypeScript responses. Blood assigns each new capture to the next available
WebKit process. The manifest keeps plan order regardless of completion order.

A built app can render HTML on the server before WebKit hydrates it. The
local listener handles that work without starting a backend or database.
Each renderer has a separate loopback port. During server rendering,
`process.env.PORT` follows the current request so calls from the app and
browser use the same shot's stubs. Keep request data out of module globals
and read the port at request time. App modules are shared within a revision.

The runner exports each needed revision with Git and reuses builds
under `~/.cache/sift/proof-builds`. Use a fresh `--cache` directory after
changing build environment variables or linked dependencies. The cache
contains source code and built assets. Build and server code run locally
with the user's privileges.

Use a new output directory. The runner creates raw images, a combined
manifest, `states.json`, timings and the adjacent review-page data file.
It uses the skill's numbering and note merger. Sift reads the raw images
directly. The runner skips composite PNG boards and only infers unchanged
when both PNGs are byte-identical. Inspect every image before publishing
the review. A failed side prevents checklist generation.

In addition to the fixture settings above, `screens.<screen>.stubs` overrides
the base responses for that screen, for example to switch between signed-in
and signed-out sessions. Plan and shot stubs take precedence. Sift's visual
agent looks for a local pack at
`${XDG_CONFIG_HOME:-$HOME/.config}/sift/fixtures/<owner>_<repo>/pr-<number>.json`
with an `app` field naming the frontend package relative to the repo root.

## Email and PDF captures

Pass `--documents /absolute/path/to/pr-123.documents.mjs` to `dev proof review`
for a plan that includes documents. Sift looks for this optional module
beside the local fixture pack. It executes as local Node code. Only use
trusted adapters outside the PR checkout. The adapter exports a list of
screen IDs and renders each requested state once per revision.

```js
export const screens = ["confirmation", "invoice"];
export async function render({ root, commit, side, screen, state }) {
  const html = await renderTemplateAtCommit(root, commit, screen, state, side);
  return screen === "invoice"
    ? { html, pdf: true }
    : { html, widths: { desktop: 680, mobile: 390 }, height: 900 };
}
```

Implement `renderTemplateAtCommit` with the project's template engine and
synthetic data. Check link targets there. Inline images and fonts as data
URLs. WebKit disables page scripts and blocks external assets. Email height
grows to fit content up to 8192 CSS pixels. PDFs use a single US Letter
page and fail on vertical overflow. The runner saves each PDF beside its
2× PNG in `raw/` and includes the PDF path in the manifest. Verify delivery
and downloads separately when required. Document-only plans skip app builds.

## Synthetic visual scenarios

Set `samplePrefix` in the plan or fixture file to discover GET responses from
the revision's Kubb clients under `src/gen/clients`. Use the API mount path
without a trailing slash. The worker reads generated source as text and uses
the frontend's TypeScript compiler to resolve the imported response types.
The adapter passes a compact description of those types to Blood, which fills
missing fields and checks supplied values against the response type. Each
worker caches the descriptions and completed responses for its revision.
Use `fields` for partial overrides. A matching explicit stub takes precedence
and its JSON passes through unchanged. If a collection has ambiguous element
types, use `mode: "empty"` only when an empty collection fits the scenario.

For example, this plan generates a dozen recipients for a read-only search.
POST requires an explicit scenario. Reserve it for queries.

```json
{
  "samplePrefix": "/commutehub/api",
  "scenarios": {
    "POST /benefit-types/admin/:benefitTypeId/recipients": {"mode": "dense"},
    "GET /benefit-types/eligible": {
      "items": [{"name": "Transit subsidy", "requestLimit": 3, "usedRequestCount": 1}]
    }
  }
}
```

Use the method and client path with named parameters, or the exact method
and mounted pathname. Query strings are ignored. Shot scenarios override plan
and fixture scenarios by key. A shot can split its `scenarios` into `before`
and `after` maps when the response shape changes.

- The default generates one row. Use `count` for 0–50 rows, `dense` for 12,
  `empty` for zero or `long` for long names and titles.
- `items` supplies partial rows for the outer array or a list in a response
  envelope. Use `fields` for partial root objects. Missing required properties
  and common optional person fields get deterministic examples. Matching
  named route parameters populate string fields. Pin IDs and related records
  explicitly when a flow depends on them.
- `loading` delays the response by 20 seconds. `error` and `forbidden` return
  HTTP 500 and 403. Use explicit stubs for identity, role grants, mutations,
  query-dependent results and domain rules.

Explicit stubs always win. For other clients or ambiguous routes, map an
exact GET pathname to an exported type with
`"samples":{"/api/orders":"src/types.ts#OrdersResponse"}`. This mapping takes
precedence over discovery and works without `samplePrefix`. Unresolved paths
and unsupported types remain misses. Check `generated` in each manifest entry
and verify the intended state is visible. Synthetic records exercise the UI
without validating backend behavior.

Add `variants` to a shot to stress a particular layout. For example,

```json
{
  "stubs": [{"url":"**/api/orders","json":{"rows":[{"name":"Sam","total":45}]}}],
  "variants": [
    {"state":"long-name","changes":{"0.json.rows.*.name":"long"}},
    {"state":"large-total","changes":{"0.json.rows.0.total":"large"}},
    {"state":"empty","changes":{"0.json.rows":"empty"},"waitFor":{"text":"No orders"}}
  ]
}
```

Each variant starts with the original shot, inherits its sides and viewports,
and gets a separate checklist row per viewport. Only the named fields in the
shot's own JSON stubs change. String modes are `long` and `unbroken`, numeric
modes are `large` and `zero`, and `empty` clears an array. A stale path fails
the plan. Override `waitFor` or `clip` when needed. Use `rejectIfVisible` on
the pack or shot for an array of unexpected overlay locators.

Run `PROOF_TYPESCRIPT_ROOT=/path/to/frontend node --test dev/fixture/*.test.mjs`
with a frontend containing an installed TypeScript package to include type generation.
