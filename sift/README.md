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

A review has two halves: an agent reads the code, and you look at the screens. When a
PR changes the UI (`.tsx`, `.css` and the like) and its repository has a `visual-review`
skill, starting a review also captures its screens, unless the PR has current ones. The
review menu (`r`) can leave them out. The review is then one walk through the findings,
the screens and the summary, and every step says what is left. `p` suggests approving
only once all of it is done.

- **Inbox**: sections `Reviews ready`, `Reviews running`, `Review requests`,
  `Conversations`, `Reviews on your PRs`, `Approved`, `Your PRs` and `Hidden`, with unread rows
  prominent (blue dot, unread first) and read rows dimmed. A row you read keeps its place
  until the next refresh. `shift+↑`/`shift+↓` jump to the
  previous/next unread PR, `h` (or the row's eye button) hides/unhides a PR to the bottom, `u` toggles unread-only, `/` finds a PR, and `J`/`K` scroll the
  overview.
- **Findings** (`1`) opens findings in a focused walkthrough. `space`/`a` keeps a
  comment, `x` skips it, and `e` rewrites it, which `⌘ Enter` saves and keeps. Each
  goes on to the next undecided finding, then to the screens that are left, then to
  the summary. The same key again takes a decision back and stays. Use `←`/`→` to
  navigate. Escape puts the
  draft aside until you reopen the same editor in this window. `u` undoes a
  decision, even from the summary. `v` toggles reasoning and `d` shows the change.
  `p` opens submission from anywhere, also without an agent's review: comment, approve
  or request changes, with a message, findings or both. Your own PRs only take comments.
  Flags you add after submitting can follow with another `p`. The summary includes coverage gaps and
  previous findings when the reviewer supplied them. After submission, Sift
  returns to the inbox. Failed submissions keep the dialog and message open.
- **Chat** (`t`) opens a conversation about the PR in Sift. Choose a model,
  then press `⌘ Enter` to send. Escape returns to where you were. Each PR keeps
  its own conversation while the window is open. OpenCode reads a fresh PR
  description and diff on each turn.
- **Changes** (`2`): one file at a time. `j`/`k` move by line, `J`/`K` by change,
  `h`/`l` by file, `n`/`N` by finding. `f` flags a line the agent missed.
- **Screens** (`3`): the repository's `visual-review` captures, before and after.
  `b` flips between the two in place and `s` shows them side by side. `←`/`→` lead on.
  `space` marks one as right and goes on, and `f` flags one. Sift remembers both until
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

A flag joins the findings, in the review's `.findings` file. `c` has a read-only
agent, in a worktree at the PR head, confirm or refute each new flag and find the
line behind a flagged screen. Posting sends a flag in your own words, without the
agent's signature, and uploads its screenshots to GitHub just before posting.

On the overview, `r` lists review models and history, `R` finds any other model,
`i` adds instructions, `p` opens submission, and `2` or `d` shows the changes.

Sift offers `claude-agent/opus#medium` and `openai/gpt-6.3-astra#high` until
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
kind data, an empty inbox, one PR and 1,000. It lives in a temporary store and runs no
commands. `SIFT_CODE_DIR=$PWD/fixtures/code` adds screenshots.

Put a stand-in `gh` first on `PATH` to try posting without reaching GitHub.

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
notification unread, so Sift remembers that itself in
`$XDG_STATE_HOME/sift/inbox-marks.json` until you read the PR again anywhere.

Within each section, unread rows appear first, bot reviews always last.
Read rows stay, dimmed, until the PR is merged or closed. Sift keeps the last
rows in `$XDG_CACHE_HOME/sift/inbox-rows.json`, so it opens with content. Every
minute it asks GitHub whether your notifications changed, which costs no rate
limit when they have not, and refreshes when they did, or after five minutes
for CI and merge state. It reads GitHub through `gh`.

## Chat

Each question runs `opencode run --agent sift-chat` with the chosen model, and
the next one continues the same OpenCode session. Chat fetches the PR description
and diff through `gh` each turn, so it works without a local clone and never
creates a checkout. It can use OpenCode's tools to look up current GitHub
context, including inline review comments and replies. Large PRs must fit the
selected model's context window. Opus uses the built-in Claude Agent provider
and your Claude Code login.

## Reviews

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

Sift runs `sift review <owner/repo> <pr> opencode [provider/model#variant] [--instructions <text>]`,
which also works from any shell. Claude and OpenAI reviews use their
provider's middle and weak tiers, fast ones for a fast OpenAI model; any other
model fills every tier itself. Opus follows Claude Code's advertised alias; it
is not pinned to a guessed model identifier. Before fetching, a review checks
that `opencode models` lists every model it needs, and names the
`opencode auth login` to run when a provider has no models. Human instructions
end the brief, reach every specialist verbatim, and appear in the saved
metadata and review.

1. Fetches the PR into your clone at `~/dev/<repo>` (`SIFT_CODE_DIR` overrides
   `~/dev`) and checks its head out into a detached worktree under
   `~/.cache/sift/`, with git hooks off. No clone means a diff-only review.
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
3. Starts OpenCode's `pr-review` agent on the background service with the
   exact `pr-review` skill path; the review plugin finds the review from its
   session. When the newest review of this PR at the same head and model never
   finished and nothing runs it, the review resumes that session instead of
   starting over; a running review holds the lock file beside it. Native `subagent` calls run scoped passes through `sift-reviewer`.
   Each pass reads the packet's context section and only its assigned
   paths' diff, never the whole packet diff. Repository `local-review`
   rosters, exclusions and Deep triggers take precedence within
   `specialists` mode; otherwise `review/specialists/` provides generic
   correctness, security, risk, quality, design, completeness and deep
   checklists. Code Mode combines independent reads and Jira lookups.

   Models come in three tiers per provider:

   | Tier | OpenAI | Claude | Used for |
   | --- | --- | --- | --- |
   | strong (selected) | `gpt-6.2-sol#high` | `opus#high` | orchestrator, single pass, correctness, deep, security, risk, escalation |
   | middle | `gpt-6.1-terra#high` | `sonnet#high` | quality, design, completeness |
   | weak | `gpt-6-luna` | `haiku` | verification |

   `SIFT_MIDDLE_MODEL` and `SIFT_VERIFY_MODEL` override the middle and weak
   tiers. Specialists may only use the strong or middle model.
   `review/plugin.ts` adds `save_finding` and `finish_review`: candidates
   are validated and deduplicated before saving, and only the parent session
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
OpenCode's `sift-visual` agent in your clone, on the clone's own `visual-review`
skill, so pull the clone to get a newer one. It always runs in the skill's
reviewer mode, which leaves your checkout alone. It never writes to GitHub.

Runs take turns, because each starts the whole product. The run outlives the window. Its state is in `visual/` in the review store. An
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
   Sift offers to retry it.

## Files

| File | Role |
| --- | --- |
| `../bin/sift` | opens the installed Sift; `sift review`, `sift visual`, `sift check` and `sift save` run its binary without a window |
| `desktop/src/app/` | the window's state, a file per feature; `keys.rs` is the one table of what every key does |
| `desktop/src/ui/` | how the window looks, a file per page |
| `desktop/src/inbox/` | which open PRs need you, how urgently, and whether you have read what changed |
| `desktop/src/store.rs` | the saved reviews: their files, metadata, findings and flags |
| `desktop/src/review.rs`, `packet.rs` | runs a review (worktree, agent launch, cleanup) and gathers its packet |
| `desktop/src/visual_run.rs`, `visual.rs` | runs the `visual-review` skill, and reads the screens it or a PR description shows |
| `desktop/src/check.rs`, `verify.rs`, `save.rs`, `post.rs` | validates findings, has an agent check flags, saves ad-hoc reviews, and posts to GitHub |
| `desktop/src/opencode.rs`, `github.rs`, `git.rs`, `process.rs` | the programs Sift runs |
| `desktop/fixtures/` | made-up data for `cargo run -- --data demo` |
| `desktop/tests/review.rs` | runs whole reviews and visual reviews with stand-ins for `gh` and `opencode` |
| `review/lib.ts` | shared validation, verification budget and markdown helpers, tested with `node --test` |
| `review/specialists/`, `review/verification.md` | generic specialist checklists and the bounded verification contract |
| `review/session.ts` | finds the review an OpenCode session works on, for both plugins |
| `review/plugin.ts` | validated review persistence and read-only guards for OpenCode |
| `review/progress.ts` | the OpenCode plugin that records progress events in `<review>.progress` |
| `review/agents/` | the OpenCode agents: `pr-review`, which a review launches, its specialist and verifier, the visual review and the PR chat |
| `install.sh` | on `dot` runs, builds and installs the app, links the OpenCode agents and plugins, and registers Atlassian MCP |

Tests: `mise exec -- cargo test` in `desktop/`, then `node --test review/*.test.ts`
for the OpenCode plugins, which check findings with the build the first one leaves.
