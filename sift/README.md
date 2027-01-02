# Sift: a PR inbox with agent reviews

**Sift** is a native window that lists the PRs that need you. From any PR you
can read its changes, chat about them, run an OpenCode review, walk through the
findings and turn the ones you keep into a pending, commented or approved
GitHub review.

The idea and most of the original scripts are Valentin's.

## Start

```sh
sift [owner/repo#number]
```

`dot` builds the latest version, with the Rust version pinned in
`desktop/mise.toml`, and installs it as `~/Applications/Sift.app`. An open window
keeps the old version until you reopen it. Open Sift from Spotlight or with `sift`.
The window is built with [rune](https://github.com/anomalyco/rune). Needs `jq`
(ships with macOS), `gh`, `opencode` and `mise`, which `script/install` provides.

To install a checkout other than `~/.dotfiles`, run `DOTFILES=$PWD sift/install.sh` in it.
Run `dot` before you delete that checkout: the app and OpenCode use its files.

## Sift

The home screen is a 50/50 split: the inbox on the left as single-line tabular rows and
the selected PR's overview on the right. `↑`/`↓` (`j`/`k`) always navigate the inbox
there; overview actions are direct hotkeys (`enter`, `p`, `r`, `i`, `v`, `t`, `1`, `2`, `3`, `o`).
Entering review mode (or `Changes` / `Screens`) hides the inbox automatically for a
focused full-width view, and `esc` returns to the 50/50 split. `?` lists every active
key, all defined in `desktop/src/app/keys.rs`.

`enter` takes the action shown in the footer, including from search. A single click
previews a PR and a double click takes the same action as Enter. It starts a review
that was asked for, also of new commits and then with the previous model. A current
review resumes at what is left of it. On any other PR it shows the changes. It never
leaves Sift: `o` opens GitHub.

Open **Settings** in the inbox’s bottom bar or press `⌘ ,`. Both switches default to on.
Click **Optimized reviews** or press Space to change how code reviews run.
Click **Prefer WebKit** or press `w` to change how visual reviews run. Press Esc to return.
The app and CLI read `~/.config/sift/settings.json` (under `XDG_CONFIG_HOME` when set)
when a review starts. Running reviews and replies keep their original settings.
When notifications are disabled, `⌘ N` opens macOS notification settings.

For a comparison, switch modes and use the review menu (`r`) to run the same model
on the same commit again. Sift keeps both results. The menu shows which workflow ran
and the elapsed seconds from when the packet is ready through validation. A switch
on the same commit starts a fresh review. New commits still use the previous review
for comparison.

A review has two halves: an agent reads the code, and you look at the screens. When a
PR changes the UI (`.tsx`, `.css` and the like) and its repository has a `visual-review`
skill, starting a review also captures its screens, unless the PR has current ones. The
review menu (`r`) can leave them out. The review is then one walk through the findings,
the screens and the summary, and every step says what is left. `p` suggests approving
only once every finding is decided. Nothing you leave holds up posting: only the findings
you kept are posted, and a note counts the undecided ones.

- **Inbox**: sections `Reviews ready`, `Reviews running`, `Review requests`,
  `Conversations`, `Reviews on your PRs`, `Approved`, `Your PRs` and `Hidden`, with unread rows
  prominent (blue dot, unread first) and read rows dimmed. A row you read keeps its place
  until the next refresh. `shift+↑`/`shift+↓` jump to the
  previous/next unread PR, `h` (or the row's eye button) hides/unhides a PR to the bottom, `u` toggles unread-only, `/` finds a PR, and `J`/`K` scroll the
  overview.
- **Findings** (`1`) opens findings in a focused walkthrough. `space`/`a` keeps a
  comment, `x` skips it, and `e` rewrites it, which `⌘ Enter` saves and keeps. Each
  stays on the finding, and the same key again takes the decision back. `←`/`→` lead
  through the findings, then the screens, then the summary. Escape puts the
  draft aside until you reopen the same editor in this window. `u` undoes a
  decision, even from the summary. `v` toggles reasoning and `d` shows the change.
  `p` opens submission from anywhere, also without an agent's review: comment, approve
  or request changes, with a message, findings or both. Your own PRs only take comments.
  Flags you add after submitting can follow with another `p`. The summary includes coverage gaps and
  previous findings when the reviewer supplied them. After submission, Sift
  returns to the inbox. Failed submissions keep the dialog and message open.
- **Chat** (`t`) opens a conversation about the PR in Sift. Choose a model,
  then press `⌘ Enter` to send. Escape returns to where you were. Each PR keeps
  its own conversation, also after you close Sift. The answer shows as it is
  written: `⌘ .` stops it, and `⌘ N` starts over. OpenCode reads a fresh PR
  description and diff on each turn.
- **Changes** (`2`): one file at a time. `j`/`k` move by line, `J`/`K` by change,
  `h`/`l` by file, `n`/`N` by finding. `f` flags a line the agent missed.
- **Screens** (`3`): the repository's `visual-review` captures, before and after.
  `b` flips between the two in place and `s` shows them side by side. `←`/`→` lead on.
  `space` marks one as right, and `f` flags one. Sift remembers both until
  the screens are captured again. Runs come from the clone's `.reviews/`, else the PR description.
  `v` runs the skill here with the selected review model and shows its latest
  output. `x` cancels it. When the agent needs you, the inbox and the overview say so,
  its question appears here and `a` replies. The new screens load by themselves.

Entering a PR marks it read, here and on GitHub. `m` switches that and
`M` marks everything read, which `⌘ Z` takes back for a few seconds before GitHub hears
of it. The inbox refreshes and alerts by the rules
below. What newly needs you arrives as a macOS
notification with sound that opens the PR, or in the window's last line while you look
at it or when notifications are off. So does a review when it is ready, which stays under
`Reviews ready` until you open it, also when it finished while the window was closed.

A flag joins the findings, in the database. `c` has a read-only
agent, in a worktree at the PR head, confirm or refute each new flag and find the
line behind a flagged screen. Posting sends a flag in your own words, without the
agent's signature, and uploads its screenshots to GitHub just before posting.

On the overview, `x` cancels a running code review. A new one with the same model on
the same commit goes on from there. `r` lists review models and history, `R` finds any other model,
`i` adds instructions, `p` opens submission, and `2` or `d` shows the changes.

Sift defaults to `openai/gpt-6.2-sol#low` at Standard speed. The menu also offers
`claude-agent/opus#medium`, `openai/gpt-6.3-astra#high` and
`openai/gpt-6.2-sol-ultrafast#low` unless
`~/.config/sift/favorite-models` exists. **Another model…** (`R`, or `⌘ 0` while writing
instructions or a chat) searches everything `opencode models` lists. A model picked there
stays listed until the window closes.

Not there yet: deployments.

Debug builds render without a window, which is how to check a change:

```sh
cd sift/desktop
mise exec -- cargo test
mise exec -- cargo run -- 'owner/repo#1' --realtime --snap out.png --at 3
```

`cargo run -- --data worst` shows made-up data that is hard to lay out, with a switch to
kind data, an empty inbox, one PR and 1,000. It has no server
and runs no commands.

A debug build has a store and a server of its own, in `~/.local/share/sift-dev/`.
Put a stand-in `gh` first on `PATH` to try posting without reaching GitHub.

## Server

The window only shows things. `sift serve` does the work: it loads the inbox,
starts reviews and screen captures, talks to OpenCode, posts to GitHub and keeps
what you decided. The window starts it when there is none, and it goes on when the
window closes, so an answer or a submission is not cut off. A window that is newer
than the server replaces it. Any number of windows can be open at once. While none
is, the server leaves GitHub alone.

It listens on `127.0.0.1` only, at a port and with a token that are in
`server.address` in the review store, which only you can read:

- `GET /api/events` streams everything there is as server-sent events, then each
  change. After a lost connection a window gets everything again.
- `POST /api/command` takes what you do. `desktop/src/protocol.rs` lists the
  events and commands.

Reviews and captures are processes of their own and outlive the server too. While
they run, their state is in their files. The database only notes which reviews the
server started, so that one which fails is reported, also when no window was open or
the server was replaced meanwhile.

The database is `sift.db` in the review store. It has the finished reviews with your
decisions, the read marks, the screens you looked at and the chats. Only the server
writes it. Agents still write files: the server takes a review in once, when it is
finished, and leaves its files as they were, so your decisions are only in the
database. A version that changes the tables first saves a copy as
`sift.v<number>.db`.

## Inbox

The inbox lists the open PRs that need you to act again, most urgent first:

1. your review is requested, including a re-request after you reviewed; requests
   colleagues already reviewed (`ada · reviewed`) rank below those nobody has,
   and requests the PR no longer needs, its approvals met (`ada · approved`),
   rank last. They still alert; `m` marks one read if you'd rather skip it
2. a colleague replied in a review thread you took part in, or you were mentioned
3. someone reviewed your PR (changes requested, commented), with bot reviews
   ranked below every colleague's; once a colleague approved it and nobody asks
   for changes, it moves to `Approved`, where the row shows the latest signal
   (a new bot review, failing checks) instead of the approval
4. your PR, with no review yet, fails its checks or conflicts

Pushes, other people's checks and bot comments never add a row; after you
review, a push stays quiet until the author requests your review again. A row is unread
when its newest signal is later than both the PR's GitHub notification
`last_read_at` and the time you read it in Sift. GitHub's API cannot mark a
notification unread, so Sift remembers that itself until you read the PR again
anywhere.

Within each section, unread rows appear first, bot reviews always last.
Read rows stay, dimmed, until the PR is merged or closed. Sift keeps the last
rows, so it opens with content. Every
minute it asks GitHub whether your notifications changed, which costs no rate
limit when they have not, and refreshes when they did, or after five minutes
for CI and merge state. It reads GitHub through `gh`.

## Chat

Each question goes to OpenCode's `sift-chat` agent with the chosen model, and
the next one continues the same OpenCode session. Chat fetches the PR description
and diff through `gh` each turn, so it works without a local clone and never
creates a checkout. It can use OpenCode's tools to look up current GitHub
context, including inline review comments and replies. The review plugin blocks its
file, git, GitHub and install writes. Large PRs must fit the
selected model's context window, and 700 KB. Opus uses the built-in Claude Agent provider
and your Claude Code login.

## Reviews

**Classic** always uses the original agent and specialist prompts in
`review/agents/sift-classic.md` and `review/agents/sift-classic-reviewer.md`.
The agent reads the packet, assigns the work and saves findings one at a time.
**Optimized** can run paired passes, dispatch specialists directly or use the
optimized agent. History labels these paths Paired, Direct and Agent. Both
workflows share the pinned checkout, packet builder, verification rules and
final validation.

Use OpenCode **2.2.5 or newer** and Claude Code **2.1.248 or newer** for
Claude subscription reviews. Log in once:

```sh
opencode auth login openai
claude auth login
opencode auth login claude-agent --method claude-login
opencode mcp auth atlassian
```

Reviews and chat run on OpenCode's background service, which loads the plugins
when it starts; `dot` restarts it when they changed. Do not use `--standalone`:
a private server shares the session database, so two servers can end up driving
one review. The service has one port per machine, so a second macOS account needs
its own: `opencode service set port <port>`.

Logging out of macOS leaves this service and Sift's server running, but without
DNS, the keychain or a screen. When a Sift window connects, it restarts whichever
of the two is older than your login.

Sift runs `sift review <owner/repo> <pr> opencode [provider/model#variant] [--instructions <text>]`,
which also works from any shell. The default uses Standard Sol for review
and Luna Fast for independent verification. Pick the review model per PR.
Screen capture follows that selection. Sift never switches providers based
on the files changed or remaining allowance. Compare [Codex speed
multipliers](https://learn.chatgpt.com/docs/pricing) before picking Ultrafast.
Other Claude and OpenAI reviews use their
provider's middle and weak tiers, fast ones for a fast OpenAI model; any other
model fills every tier itself. Opus follows Claude Code's advertised alias; it
is not pinned to a guessed model identifier. Before fetching, a review checks
that `opencode models` lists every model it needs, and names the
`opencode auth login` to run when a provider has no models. Human instructions
end the brief, reach every specialist verbatim, and appear in the saved
metadata and review.

1. Loads the PR, review threads and model list in parallel. Sift pins both
   commit IDs from the PR and fetches only if it cannot find their merge
   base locally. It uses your clone at `~/dev/<repo>` (`SIFT_CODE_DIR` overrides
   `~/dev`). It reads the pinned objects directly, including attributes at the
   PR head, and creates a detached worktree with hooks off under
   `~/.cache/sift/` only for the full agent. No clone means a diff-only review.
2. Gathers the **review packet** once (`desktop/src/packet.rs`): the
   window, PR text, commits, files, Jira keys, existing review threads and
   the reviewable diff, saved as `<review>.packet.md`. Lockfiles, generated
   files (`gen/`, `generated/`, `__generated__/`, `*.gen.*`, snapshots,
   minified bundles, source maps and anything marked `linguist-generated` in
   `.gitattributes`) and single-file diffs over 100 KB are listed with their
   line counts instead of diffed: generated code is reviewed through its
   sources, such as the OpenAPI schemas. The packet flags changes to
   `AGENTS.md`, `CLAUDE.md`, `.agents/`, `.claude/` or `.codex/` so the human
   knows the review instructions moved.

   The packet also sets the review **mode**. Up to 200 reviewable changed
   lines is `single`: the orchestrator reviews the diff itself with no
   specialist passes, and the plugin enforces it. Larger changes use
   `specialists`. On a re-review the clone already holds the previous
   review's commit (fetched by SHA when it does not), so the packet lists the
   reviewable files changed since then, discovery covers only that delta,
   and the mode follows its size. The delta is stack-aware: the previous
   review's changes (its merge base to its head) are replayed onto the
   current merge base with `git merge-tree`, then compared with the new head,
   so a rebase onto a moved base branch or lower stack layer adds nothing.
   Files that conflict in the replay count as changed. Reviews saved before
   their merge base was recorded fall back to diffing the two heads. Previous findings are still classified as
   fixed, open or dropped. Without a clone, or when the previous commit is
   gone, the full window is reviewed.
3. On the first review with any selected model, Sift can send a small diff
   directly to tool-free OpenCode sessions. This requires Node 24.2 or newer,
   a clone, single mode, a packet of at most 48,000 bytes, no excluded files
   and no custom instructions. Jira keys require the full agent unless
   OpenCode explicitly reports that its only connector, Atlassian, needs
   authentication. In that case Sift records the missing tickets as a gap.

   Sift labels added lines so that references resolve to the original path,
   line number and source text. For code, two independent sessions run in
   parallel. Both must report a clean diff or agree on the affected lines
   and exact corrections. For Markdown, a fresh verifier checks the claims
   against the text and requirements. Long local-review skills are filtered
   for exclusions and reporting rules on this path. The verifier receives
   the repository's verification traps. A refutation without a quote that matches
   the diff or requirements becomes uncertain. Refuted and uncertain findings stay
   visible. Disputed blockers trigger the full workflow.

   These sessions inspect only the packet and supplied repository guidance.
   Add instructions to investigate beyond the diff. Sift supplies session
   titles so OpenCode does not spend another model call generating them.
   Sift checks each anchor against the pinned head before accepting results.

   For fresh specialist reviews with a complete pinned packet up to 48,000
   bytes, Sift can launch six read-only workers directly. It does this when
   the packet suggests a user-facing change through UI file extensions or
   words such as “customer” or “screen”. The selected model runs correctness,
   security, risk and an independent deep pass on the largest hunks. The
   middle tier runs quality and design. Each can inspect callers and tests.

   Sift merges matching corrections at the same added line and submits the
   evidence and relevant hunks to one independent verifier. Disputed P0/P1
   findings can escalate once to the selected model. Sift assembles the report
   and checks anchors against the pinned head. A clean review skips verification.
   Ambiguous overlaps or incomplete passes go to the orchestrator with
   completed reports when they fit in 48,000 bytes.

   The orchestrator handles other specialist reviews, including custom
   `local-review` rosters, Jira tickets, existing threads, explicit instructions,
   changed review rules, exclusions, re-reviews and interrupted runs. It
   also handles small reviews when the compact passes need more context,
   disagree or return invalid data.
   It starts OpenCode's `pr-review` agent on the background service with the
   exact `pr-review` skill path. The brief includes the skill, verification
   guidelines and packets up to 48,000 bytes to avoid separate reads.
   In this workflow the review plugin finds the review from its
   session. When the newest review of this PR at the same head and model never
   finished and nothing runs it, the review resumes that session instead of
   starting over; a running review holds the lock file beside it. Native `subagent` calls run scoped passes through `sift-reviewer`.
   The parent sends the assignment and any external requirements or gaps.
   Each specialist calls `specialist_context` to get the packet header,
   human instructions, generic checklist and up to 32 KB of complete
   diff blocks for its assigned paths. Specialists read missing changes
   and line ranges directly. Re-reviews use the pinned delta command
   instead of the full packet diff. The verifier has no access to this tool. Repository `local-review`
   rosters, exclusions and Deep triggers take precedence within
   `specialists` mode; otherwise `review/specialists/` provides generic
   correctness, security, risk, quality, design, completeness and deep
   checklists. Code Mode combines independent reads and Jira lookups.

   Models come in three tiers per provider:

   | Tier | OpenAI | Claude | Used for |
   | --- | --- | --- | --- |
   | strong (selected) | `gpt-6.2-sol#low` | `opus#medium` | orchestrator, single pass, correctness, deep, security, risk, escalation |
   | middle | `gpt-6.1-terra#high` | `sonnet#high` | quality, design, completeness |
   | weak | `gpt-6-luna-fast#low` | `haiku` | verification |

   `SIFT_MIDDLE_MODEL` and `SIFT_VERIFY_MODEL` override the middle and weak
   tiers. Specialists may only use the strong or middle model.
   `review/plugin.ts` adds `save_finding` and `finish_review`: candidates
   are validated and deduplicated in a single batch before saving, and only the parent session
   can write the final artifacts. The agents' own permissions allow everything: a
   plugin hook blocks file, git, GitHub and install writes in the sessions of a
   review and their subagents, and leaves every other session alone.
   Jira comes from the Atlassian MCP server. `install.sh` registers it if
   missing; authorise it once with `opencode mcp auth atlassian`. Missing access
   is recorded as a coverage gap. Points already discussed on GitHub are
   skipped.

   After discovery, the parent deduplicates candidates and sends one compact
   batch to a fresh cheaper verifier: Luna for OpenAI reviews, Haiku for Claude
   reviews. Set `SIFT_VERIFY_MODEL` to override it using the chosen harness's
   model syntax, for example:

   ```sh
   SIFT_VERIFY_MODEL=claude-agent/haiku sift review owner/repo 42 opencode
   ```

   The verifier checks supplied claims with targeted reads, returning confirmed,
   refuted or uncertain with a short reason. The full packet and discovery
   transcripts stay out of its context. At most one escalation batch on the
   selected review model checks disputed P0/P1 findings; there are no debate
   loops. OpenCode enforces the two-stage dispatch limit. The six additional-read
   limit is an instruction to the verifier, not a hard token cap. Unavailable
   verification stays uncertain. Verdicts and model attribution remain in the
   saved findings and evidence pane; a refuted
   vote marks a finding as disputed even when another one confirms it.

4. The findings file at `~/.local/share/sift/reviews/` (`SIFT_STORE`
   overrides) holds the TLDR and findings, each with a category (`bug`,
   `security`, `risk`, `quality`, `design`, `completeness`) and a severity
   (`P0`–`P3`, where `P3` is a nitpick), plus the dropped candidates and
   coverage. `sift check <findings> [--head <sha>]` validates it, including
   each anchor against the file at `head`; `sift review` runs it again after
   the agent and keeps an invalid file aside as `.findings.invalid`. A review
   that cannot start leaves nothing behind; one whose agent fails keeps its
   metadata, so that the next run resumes it.
5. Sift renders OpenCode's V2 JSON text and completed tool calls into
   the review's log and preserves provider failures. The progress plugin writes
   live specialist activity to `<review>.progress`, which Sift shows while the
   review runs.

To save an additional review from a separate agent conversation, use
`sift save <repo> <pr> <tool> <markdown file> <findings file>`.

## Visual reviews

Sift runs `sift visual <owner/repo> <pr> <provider/model#variant>`. It starts
OpenCode's `sift-visual` agent on the newest `visual-review` skill of the
repository's default branch. Before each turn Sift fetches that branch into a
checkout of its own, `~/.cache/sift/<owner>_<repo>-default-branch`, so it does not
matter what your clone has checked out or when you last pulled. The clone still
provides the installed packages and keeps the captures, in `.reviews/`. To try a
change to the skill, merge it first or run the skill without Sift. The agent
always runs in the skill's reviewer mode and never writes to GitHub.

By default, the agent tries `dev proof review` with WebKit and synthetic fixtures.
Sift lists the PR’s [local fixture pack](../dev/README.md#dev-proof-review) and
shared seeds under `~/.config/sift/fixtures/<owner>_<repo>/seeds/*.json` in the
agent’s brief. A seed is a normal fixture pack with an optional `description`
of the scenario, IDs and dates. Use it for stable data such as a guest session
or a signed-in commuter. The agent chooses the screens and states in a [capture plan](../dev/README.md#planning-a-visual-review). It can use [scenario generation](../dev/README.md#dev-proof-scenarios) to suggest coverage. When multiple screens need setup, the lead can assign independent visits to parallel
`sift-visual-prep` agents using the selected provider’s verification model.
[Blood assembles their visits](../dev/README.md#parallel-screen-preparation) into the lead’s plan.
Only the lead starts captures and repairs failed visits. It inspects identical states and missing expected changes before reviewing every image. It checks the seed against both revisions and
overrides individual responses in the plan. It can also use project mocks. If it cannot verify every state, it logs why
and uses the live Playwright workflow for the entire plan. Turn off **Prefer WebKit**
(`"webkit_visual_reviews": false`) to go directly to Playwright.

Visual reviews run one at a time because they share the skill checkout and may
need live services. The run outlives the window. Its state is in `visual/` in the review store. An
agent that needs you ends its turn with a question; `sift visual <owner/repo> <pr>
--reply <text>` continues the same session. A failed or cancelled run waits for a
reply too. It is done when the agent says so and `states.json` is new.

## Posting

Submission posts the picked findings of a saved review, which must belong to
the PR:

1. Each line is checked against the live PR diff and moved by its anchor text
   when the PR changed. A finding that cannot be placed becomes a whole-file
   comment, or a line in the review body when its file is not in the diff.
2. Before writing to GitHub, Sift checks your existing review threads for the
   same comment at the same location. The result links to any matching open
   or resolved thread, and the matching findings are skipped. Comments lead with severity, e.g. `[P1] 🐛 <comment>`, with `nit:` on P3s,
   and end with `(added by AI)`. Findings folded into the review body also
   lead with severity.
3. Left pending, the agent's TLDR goes into a new draft, or the existing draft
   body stays; you submit the review on GitHub. Comment or Approve submits it,
   with a body of only your optional message and any findings folded into a
   new review body. If any comment fails to post, the review stays pending and
   Sift offers to retry it. What it already folded into that body does not stand in the way.

## Files

| File | Role |
| --- | --- |
| `../bin/sift` | opens the installed Sift; `sift serve`, `sift review`, `sift visual`, `sift check` and `sift save` run its binary without a window |
| `desktop/src/server.rs`, `protocol.rs`, `client.rs` | the server, what it and the windows say to each other, and a window's line to it |
| `desktop/src/db.rs` | the database |
| `desktop/src/chat.rs` | asks OpenCode about a PR |
| `desktop/src/app/` | the window's state, a file per feature; `keys.rs` is the one table of what every key does, `link.rs` what it hears from the server |
| `desktop/src/ui/` | how the window looks, a file per page |
| `desktop/src/inbox/` | which open PRs need you, how urgently, and whether you have read what changed |
| `desktop/src/store.rs` | reviews, and the files `sift review` writes |
| `desktop/src/review.rs`, `packet.rs` | runs a review (worktree, agent launch, cleanup) and gathers its packet |
| `desktop/src/visual_run.rs`, `visual.rs` | runs the `visual-review` skill, and reads the screens it or a PR description shows |
| `desktop/src/check.rs`, `verify.rs`, `save.rs`, `post.rs` | validates findings, has an agent check flags, saves ad-hoc reviews, and posts to GitHub |
| `desktop/src/opencode.rs`, `github.rs`, `git.rs`, `process.rs` | the programs Sift runs |
| `desktop/fixtures/` | made-up data for `cargo run -- --data demo` |
| `desktop/tests/` | runs whole reviews, visual reviews and the server with stand-ins for `gh` and `opencode` |
| `review/paired.ts` | small-diff reviews, agreement checks and document verification |
| `review/lib.ts` | shared validation, verification budget and markdown helpers, tested with `node --test` |
| `review/specialists/`, `review/verification.md` | generic specialist checklists and the bounded verification contract |
| `review/session.ts` | finds the review an OpenCode session works on, for both plugins |
| `review/plugin.ts` | validated review persistence and read-only guards for OpenCode |
| `review/progress.ts` | the OpenCode plugin that records progress events in `<review>.progress` |
| `review/agents/` | the OpenCode agents: `pr-review`, which a review launches, its specialist and verifier, the visual review and the PR chat |
| `install.sh` | on `dot` runs, builds and installs the app, links the OpenCode agents and plugins, and registers Atlassian MCP |

Tests: `mise exec -- cargo test` in `desktop/`, then `node --test review/*.test.ts`
for the OpenCode plugins, which check findings with the build the first one leaves.
