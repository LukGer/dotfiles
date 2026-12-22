# ghd: PR inbox with agent reviews

An inbox of the PRs that need you, in your current terminal. From
any PR you can open the diff or full description in a tab, chat about its changes,
run a GPT-6.2 Sol or Opus (Claude Code) review, and turn the findings you tick into a
pending, commented or approved GitHub review.

The idea and most of the original scripts are Valentin's. This version uses
Ghostty tabs for diffs and descriptions, an isolated tmux session for review
popups, menus and pickers, [OpenCode V2](https://opencode.ai/v2/docs/) as the review harness around the
`pr-review` skill, and a Bubble Tea review screen to watch, read and post.

## Start

```sh
ghd
```

Each `ghd` launch opens the inbox in its own tmux server in the current terminal.
Live reviews stay in that terminal, and saved reviews are available from every
inbox. Detaching closes that inbox. Quitting closes its review windows too and
returns to your existing shell prompt, preserving your configuration and
working directory. Reviewing an interrupted review again resumes it.
Needs `jq` (ships with macOS), `gh`, `tmux` 3.3+, `glow`, `delta` and
`mise`, which `script/install` provides. Opening diffs and
descriptions in Ghostty tabs needs Ghostty 1.3+ (AppleScript); the first such
action asks whether your shell may control Ghostty. In other terminals these
viewers run in place.

## Inbox

The inbox lists the open PRs that need you to act again, most urgent first
(`ghd inbox --json` prints them):

1. your review is requested, including a re-request after you reviewed; requests
   colleagues already reviewed (`ada · reviewed`) rank below those nobody has,
   and requests the PR no longer needs, its approvals met (`ada · approved`),
   rank last. They still alert; `m` marks one read if you'd rather skip it
2. a colleague replied in a review thread you took part in, or you were mentioned
3. someone reviewed your PR (changes requested, approved, commented), with bot
   reviews ranked below every colleague's
4. your PR is ready to merge, its checks fail, or it conflicts

Pushes, other people's checks and bot comments never add a row; after you
review, a push stays quiet until the author requests your review again. A row is unread
when its newest signal is later than both the PR's GitHub notification
`last_read_at` and the time you read it in ghd. GitHub's API cannot mark a
notification unread, so ghd remembers that itself in
`$XDG_STATE_HOME/ghd/inbox-marks.json` until you read the PR again anywhere.

Ready reviews appear at the top, then running reviews, then the four sections
above. Within each section, unread rows appear first, bot reviews always last. Each row says who and,
where a heading holds several kinds, what they did; the pane spells it out.
Read rows stay, dimmed, until the PR is merged or closed. The pane beside the list shows what is new since you last read the
selected PR, then its description. The screen starts from the rows it last
saw (`$XDG_CACHE_HOME/ghd/inbox-rows.json`). Every minute it asks GitHub whether
your notifications changed, which costs no rate limit when they have not, and
refreshes when they did, or after five minutes for CI and merge state.

## Keys

| Key | Action |
| --- | --- |
| `↑` / `↓`, `j` / `k` | Choose a PR |
| `shift+↑` / `shift+↓` | Jump to the previous / next unread PR |
| `enter` | Act on the most urgent signal and mark the PR read: a running or finished review opens its window, a review asked of you opens the review menu, a reply opens its thread, anything else the PR on GitHub |
| `m` / `M` | Toggle read on this PR / mark every PR read |
| `h` | Hide / unhide this PR (sorts to `Hidden` at bottom and marks read; resurfaces on any newer signal) |
| `v` | Approve with a message |
| `f` | Menu: review models (then instructions, then the review starts in the background), past reviews of this PR, post, chat |
| `ctrl+g` / `ctrl+t` | Start an Opus (Claude Code) / GPT-6.2 Sol high review (both through OpenCode) in the background |
| `c` | Chat with the PR: choose a model, then ask questions about its diff |
| `E` | Past reviews of every PR: `enter` reads one here, `ctrl-y` copies it |
| `ctrl+o` | Post findings: pending review, review comments, or approval |
| `D` / `i` | Diff side by side / full PR description, each in a new tab |
| `O` | Open the PR's active deployment; choose an environment if several exist |
| `o` | Open the PR on GitHub |
| `pgup` / `pgdn` | Scroll the pane |
| `u` | Show unread rows only, or all again |
| `?` | List every key in the pane, or show the PR again |
| `r` | Refresh now |
| `q` / `esc` | Quit |

When a refresh finds a new review request, reply, mention or colleague review,
the inbox plays the same Done alert as a finished review (see below). The
shell commands behind `f`, `ctrl+g`, `ctrl+t`, `c`, `E`, `ctrl+o`, `D`, `i` and `O`
live in `reviewtui/keys.json`.

The review menu floats in the
centre of the inbox; choose with `1`–`5` or the arrow keys and enter.
Choosing a model then asks for instructions for this review, such as files to
focus on or skip and concerns to weigh: enter starts the review (leave it empty
for a full review), alt+enter or ctrl+j adds a line, and escape returns to the
models with the draft kept.

Reviews run in the background, so you can start several at once. Starting one
first asks whether to open the saved review instead when the PR's head was
already reviewed; then the dialog closes and the review runs in a hidden tmux
window of the inbox's session. The row's dot turns into a spinner while it
runs, `✓` once it is ready and `!` if it failed, and the pane says which model
is on it. Enter on the row switches to its window: the live review while it
runs, then the findings. `esc` returns to the inbox and leaves the review
running or open (while it runs, `q` does too); `q` on the findings closes the
window, so a finished review keeps its worktree (and `c`) until you have read
it. `ctrl+c` while it runs cancels it. The
window reports `@ghd_state` (working, done, error) through the same alerts as
the sound. `ghd review <owner/repo> <pr> --start opencode <model>` starts one
from a shell inside the session; outside tmux it runs in place. The menu is `ghd tui menu`, part of the review screen.
The `f` key launches it through a background tmux job so the inbox keeps
rendering behind the popup.
On tmux 3.8 and later, the review pane stays centred and resizes with the
inbox. Earlier versions open the review in a fixed-size popup.
History and posting pickers open in floating popups and close when you are done.
Escape or `q` cancels the chooser. It uses a modal popup because
[`tmux display-menu` returns immediately in tmux 3.8](https://github.com/tmux/tmux/blob/3.8/cmd-display-menu.c#L553),
allowing the inbox to repaint over an open native menu.
To open URLs while tmux captures the mouse, use Cmd+Shift+click in Ghostty.

## Deployments

Press `O` to open the latest active deployment's environment URL. With multiple
environments, choose one in the Bubble Tea picker; Escape returns to the inbox. The
command also works as `ghd deployment <owner/repo> <pr>`. It pages through
all PR commits and identifies deployments serving an earlier commit, including
when a newer deployment is still building. Missing URLs, inactive deployments
and API errors stay visible until Enter returns to the inbox.

## Chat with a PR

Press `c`, or choose **Chat with PR** from `f`, then choose GPT-6.2 Sol or
Opus (Claude Code). OpenCode opens its full-screen conversation with the PR description and full
diff loaded as context. Use the mouse wheel or Page Up/Page Down to read older
messages inside the popup. It starts with a brief overview; ask follow-up questions directly,
such as “Why did this change?” or “Walk me through the new error handling.”

```sh
ghd chat owner/repo 42
ghd chat owner/repo 42 --model 'openai/gpt-6.2-sol#high'
```

Chat fetches its context through `gh`, so it works without a local clone and
never creates a checkout. The review and chat pickers share the same models;
`--model` accepts OpenCode `provider/model#variant` references.
Opus uses the built-in Claude Agent provider and your Claude Code login.

The conversation starts with a snapshot of the description and diff. It can use
OpenCode's tools to look up current GitHub context, including inline review
comments and replies. Large PRs must fit the selected model's context window.
OpenCode stores the conversation. Each launch creates a new session with a fresh
snapshot. The snapshot is temporary context for that launch. Ctrl+X then Q exits
the interface.

## Reviews

Use OpenCode **2.2.5 or newer** and Claude Code **2.1.248 or newer** for
Claude subscription reviews. See [OpenCode setup and sources](opencode.md).

`ghd review <owner/repo> <pr> [opencode [provider/model#variant]] [--instructions <text>]`
also works from any shell. The review menu lists your favorite models, one
per line in `~/.config/ghd/favorite-models` (`openai/gpt-6.2-sol#high` and
`claude-agent/opus#high` until that file exists). **Other model…** filters
everything `opencode models` lists; `ctrl+s` there stars or unstars a model.
`f` switches a model to its `-fast` sibling when OpenCode lists one, and a fast
OpenAI review model makes the middle and weak tiers fast too. Claude and OpenAI
reviews use their provider's middle and weak tiers; any other model fills every
tier itself. Opus follows Claude Code's advertised alias; it is not pinned to a
guessed model identifier. Before fetching, a review checks that
`opencode models` lists every model it needs, and names the
`opencode auth login` to run when a provider has no models. Reviews run
only through OpenCode. Human instructions end the brief,
reach every specialist verbatim, and appear in the saved metadata and review.

1. When a saved review of this PR already covers its head commit, asks first:
   enter opens that review, `r` reviews again, `q` quits.
2. Fetches the PR into your clone at `~/dev/<repo>` (`GHD_CODE_DIR` overrides
   `~/dev`) and checks its head out into a detached worktree under
   `~/.cache/ghd/`, with git hooks off. No clone means a diff-only review.
3. Gathers the **review packet** once with `ghd packet` (`packet.py`): the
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
4. Starts OpenCode's `pr-review` agent on the background service with the
   exact `pr-review` skill path; the review plugin finds the review from its
   session. When the newest review of this PR at the same head and model never
   finished and nothing runs it, the review resumes that session instead of
   starting over; a running review holds a lock on its metadata. Native `subagent` calls run scoped passes through `ghd-reviewer`.
   Each pass reads the packet's context section and only its assigned
   paths' diff, never the whole packet diff. Repository `local-review`
   rosters, exclusions and Deep triggers take precedence within
   `specialists` mode; otherwise `ghd/specialists/` provides generic
   correctness, security, risk, quality, design, completeness and deep
   checklists. Code Mode combines independent reads and Jira lookups.

   Models come in three tiers per provider:

   | Tier | OpenAI | Claude | Used for |
   | --- | --- | --- | --- |
   | strong (selected) | `gpt-6.2-sol#high` | `opus#high` | orchestrator, single pass, correctness, deep, security, risk, escalation |
   | middle | `gpt-6.1-terra#high` | `sonnet#high` | quality, design, completeness |
   | weak | `gpt-6-luna` | `haiku` | verification |

   `GHD_MIDDLE_MODEL` and `GHD_VERIFY_MODEL` override the middle and weak
   tiers. Specialists may only use the strong or middle model.
   `ghd/opencode-plugin.ts` adds `save_finding` and `finish_review`: candidates
   are validated and deduplicated before saving, and only the parent session
   can write the final artifacts. Agent permissions deny edits, unlisted shell
   commands, interactive questions and Jira writes; a plugin hook also blocks
   file, git, GitHub and install writes for every session.
   Jira comes from the Atlassian MCP server. `install.sh` registers it if
   missing; authorise it once with `opencode mcp auth atlassian`. Missing access
   is recorded as a coverage gap. Points already discussed on GitHub are
   skipped.

   After discovery, the parent deduplicates candidates and sends one compact
   batch to a fresh cheaper verifier: Luna for OpenAI reviews, Haiku for Claude
   reviews. Set `GHD_VERIFY_MODEL` to override it using the chosen harness's
   model syntax, for example:

   ```sh
   GHD_VERIFY_MODEL=claude-agent/haiku ghd review owner/repo 42 opencode
   ```

   The verifier checks supplied claims with targeted reads, returning confirmed,
   refuted or uncertain with a short reason. The full packet and discovery
   transcripts stay out of its context. At most one escalation batch on the
   selected review model checks disputed P0/P1 findings; there are no debate
   loops. OpenCode enforces the two-stage dispatch limit. The six additional-read
   limit is an instruction to the verifier, not a hard token cap. Unavailable
   verification stays uncertain. Verdicts and model attribution remain in the
   saved findings and evidence pane; disputed or uncertain findings start
   unticked, and contradictory votes remain unticked even after escalation.
   Older reviews without verification retain their previous selection behavior.

5. The findings file at `~/.local/share/gh-dash-reviews/` (`GHD_STORE`
   overrides) holds the TLDR and findings, each with a category (`bug`,
   `security`, `risk`, `quality`, `design`, `completeness`) and a severity
   (`P0`–`P3`, where `P3` is a nitpick), plus the dropped candidates and
   coverage. `ghd check <findings> [--head <sha>]` validates it, including
   each anchor against the file at `head`; `ghd review` runs it again after
   the agent and keeps an invalid file aside as `.findings.invalid`. A failed
   run leaves no metadata behind.
6. On a terminal the review runs inside the **review screen** (`ghd tui`, a
   Bubble Tea program in `ghd/reviewtui/`, built once per source change and
   cached under `~/.cache/ghd/`). While the agent runs it shows elapsed time,
   cost, the phase, each specialist pass as it starts and finishes, findings
   as they are saved, and the streamed transcript with one line per tool
   call; scroll with the arrow keys, `G` follows again, Ctrl+C cancels. Typing
   never reaches the agent. An alert sounds when the review is saved.
   Off a terminal, `opencode.py` renders V2 JSON text and completed tool calls
   and preserves provider failures. The progress plugin reports live specialist
   activity while calls are running.
7. The review screen then shows the findings: a list with checkboxes
   (P0–P2 start ticked, nitpicks and completeness unticked) and, for the
   selected finding, the exact comment that will be posted, the diff hunk at
   head around its anchor, and the reviewer's evidence. Up/Down chooses a
   finding; the mouse wheel, Page Up/Page Down, or dragging the scrollbar
   scrolls the right pane. Long paths, comments, code, and evidence wrap to
   the pane width. `space` ticks, `a`
   and `n` tick all or none, `e` edits the comment in `$EDITOR` and saves it
   back into the findings file, `tab` switches to the full review markdown,
   `p` asks how to post the ticked findings: add them to your pending
   GitHub review, post them as review comments, or approve with a message.
   After GitHub accepts the review comments or approval, the review closes
   automatically. Pending reviews, dry runs, and incomplete submissions show
   a scrollable result. Enter returns to the findings. Posted findings are
   unticked after a partial failure so you can retry the remaining findings.
   `c` continues the
   conversation with the reviewer in its worktree (ask about a finding, have
   it explain a fix, or discuss its evidence), and `q` returns to
   the inbox. Closing the review starts worktree cleanup, so a review
   opened later from `E` can no longer be continued. Saved reviews from `E`
   open in the same screen.

In Rex, reviews report Working, Done, and Error through the
[Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status).
Enable Play sounds under Settings → Notifications → Program Activity and Sound
for Done and Error to hear the corresponding alerts.

Other terminals receive the standard terminal bell (BEL). Ghostty's
`bell-features = system` setting plays the macOS alert sound. Inside tmux, alerts
go directly to the attached terminal.

To save an additional review from a separate agent conversation, use
`ghd save <repo> <pr> <tool> <markdown file> <findings file>`.

## Posting

`ghd post <owner/repo> <pr> [--dry] [--pick 1,3]`, or `ctrl+o`:

1. Pick the review, then tick findings. Confirmed P0–P2 start ticked; nitpicks,
   completeness and disputed/uncertain findings start unticked. The preview shows the exact comment.
2. Each line is checked against the live PR diff and moved by its anchor text
   when the PR changed. A finding that cannot be placed becomes a whole-file
   comment, or a line in the review body when its file is not in the diff.
3. Press `p` and choose how to post. Before writing to GitHub, ghd checks your
   existing review threads for the same comment at the same location. The
   posting result links to any matching open or resolved thread, and the
   matching findings are skipped and unticked.
   Comments lead with severity, e.g. `[P1] 🐛 <comment>`, with `nit:` on P3s,
   and end with `(added by AI)`. Findings folded into the review body also
   lead with severity.
4. "Add to my pending review" puts the agent's TLDR in a new draft or keeps
   the existing draft body. You submit the review on GitHub. "Post as review
   comments" and "Approve with a message" submit it (`--event COMMENT|APPROVE
   [--message <text>]`). The submitted body contains only your optional message
   and any findings folded into a new review body. If any comment fails to post,
   the review stays pending.

`--review <findings file>` skips the review picker and uses that saved review,
checking that it belongs to the requested PR; `--pick` names the findings by
their position in that file and posts immediately without interaction. The
review screen supplies both. `--dry` shows the payload without posting.

Saved-review and deployment pickers, previews, filtering (`/`), clipboard
copying (`ctrl+y` in history), and message screens all run in Bubble Tea.
Python handles fetching and posting data. `--json` returns the message and
the 1-based finding positions that were posted or skipped as duplicates.

## Sift (native window)

`sift [owner/repo#number]` (or `ghd app [owner/repo#number]`) opens the inbox and saved
reviews in **Sift**, a native window built with [rune](https://github.com/anomalyco/rune),
sharing the same inbox and review store as the terminal version. Both read the same files,
and Sift calls `ghd post` and `ghd review`, so they can run side by side. The first start
compiles it, with the Rust version pinned in `desktop/mise.toml`.

The home screen is a 50/50 split: the inbox on the left as single-line tabular rows and
the selected PR's overview on the right. `↑`/`↓` (`j`/`k`) always navigate the inbox
there; overview actions are direct hotkeys (`enter`, `p`, `r`, `i`, `t`, `2`, `3`, `o`).
Entering review mode (or `Changes` / `Screens`) hides the inbox automatically for a
focused full-width view, and `esc` returns to the 50/50 split. `?` lists every active
key, all defined in `desktop/src/keys.rs`.

`enter` takes the action shown in the footer, including from search. A single click
previews a PR and a double click takes the same action as Enter. New commits
offer a fresh review with the previous model first. A current review resumes
at the first undecided finding or opens its summary. A newer reply opens on GitHub.

- **Inbox**: matches the terminal inbox's sections (`Reviews ready`, `Reviews running`,
  `Review requests`, `Conversations`, `Reviews on your PRs`, `Your PRs`, `Hidden`), with unread rows
  prominent (blue dot, unread first) and read rows dimmed. `shift+↑`/`shift+↓` jump to the
  previous/next unread PR, `h` (or the row's eye button) hides/unhides a PR to the bottom, `u` toggles unread-only, `/` finds a PR, and `J`/`K` scroll the
  overview.
- **Review** (`1`) opens findings in a focused walkthrough. `space`/`a` keeps a
  comment, `x` skips it, and `e` rewrites it. Keep and Skip stay on the
  current finding. Use `←`/`→` to navigate. `⌘ Enter` saves a rewrite, keeps it
  and advances to the next undecided finding or summary. Escape puts the
  draft aside until you reopen the same editor in this window. `u` undoes a
  decision, even from the summary. `v` toggles reasoning and `d` shows the change.
  `p` opens submission at any point. The summary includes coverage gaps and
  previous findings when the reviewer supplied them. After submission, Sift
  returns to the inbox. Failed submissions keep the dialog and message open.
- **Chat** (`t`) opens a conversation about the PR in Sift. Choose a model,
  then press `⌘ Enter` to send. Escape returns to where you were. Each PR keeps
  its own conversation while the window is open. OpenCode reads a fresh PR
  description and diff on each turn. The terminal command `ghd chat` still works.
- **Changes** (`2`): one file at a time. `j`/`k` move by line, `J`/`K` by change,
  `h`/`l` by file, `n`/`N` by finding. `f` flags a line the agent missed.
- **Screens** (`3`): the repository's `visual-review` captures, before and after.
  `f` flags one. Runs come from the clone's `.reviews/`, else the PR description.
  `r` starts one in a Ghostty window; press `cmd+R` when it is done.

Entering a PR marks it read, here, in the terminal and on GitHub. `m` switches that and
`M` marks everything read. The window runs `ghd inbox --watch`, so it refreshes and
alerts by the terminal inbox's rules. What newly needs you arrives as a macOS
notification with sound that opens the PR, or in the window's last line while you look
at it or when notifications are off. So does a review you started when it is ready.

A flag joins the findings, in the review's `.findings` file. `c` runs `ghd verify`,
where a read-only agent confirms or refutes each new flag and finds the line behind
a flagged screen. `ghd post` sends a flag in your own words, without the agent's
signature, and uploads its screenshots to GitHub just before posting.

On the overview, `r` lists review models and history, `R` finds any other model,
`i` adds instructions, `p` opens submission, and `2` or `d` shows the changes.

Sift offers `claude-agent/opus#medium` and `openai/gpt-6.3-astra#high` until
`~/.config/ghd/favorite-models` exists. **Another model…** (`R`, or `⌘ 0` while writing
instructions or a chat) searches everything `opencode models` lists. A model picked there
stays listed until the window closes.

Not there yet: deployments.

Debug builds render without a window, which is how to check a change:

```sh
cd ghd/desktop
mise exec -- cargo test
mise exec -- cargo run -- 'owner/repo#1' --realtime --snap out.png --at 3
```

`cargo run -- --data worst` shows made-up data that is hard to lay out, with a switch to
kind data, an empty inbox, one PR and 1,000. It lives in a temporary store and runs no
commands. `GHD_CODE_DIR=$PWD/fixtures/code` adds screenshots.

Set `GHD_BIN` to a stand-in script to try posting without reaching GitHub.

## Files

| File | Role |
| --- | --- |
| `bin/ghd` | dispatcher: `ghd <command>` runs `ghd/<command>` |
| `start`, `tmux.conf` | isolated inbox session in the current terminal |
| `deployment.py`, `test_deployment.py` | open active GitHub environments, with CLI tests for selection and failures |
| `open` | Ghostty tabs and windows via AppleScript; tmux popups |
| `review` | menu dispatch, instructions, worktree, packet, agent launch, cleanup |
| `notify` | Rex status or a bell for reviews and the inbox; `test_notify.py` covers it |
| `chat.py` | model picker and interactive OpenCode conversation over a PR description and diff, without a checkout |
| `packet.py`, `test_packet.py` | the review packet every reviewer reads |
| `review-lib.ts`, `review-lib.test.ts` | shared validation, verification budget and markdown helpers, tested with `node --test` |
| `specialists/`, `verification.md` | generic specialist checklists and the bounded verification contract |
| `opencode-plugin.ts`, `opencode.test.ts` | validated review persistence and read-only guards for OpenCode |
| `opencode.py`, `test_opencode.py` | render V2 events and verify the plugin |
| `tui`, `reviewtui/` | menus, pickers, message and review screens: cached Go build, Bubble Tea program with its own `go test` suite |
| `inbox`, `reviewtui/inbox/` | the PR inbox: which open PRs need you to act, how urgently, and whether you have read what changed; `ghd inbox` shows it, `--json` prints it, and `--watch` streams it to the native window and takes its `read`, `unread` and `reload` commands |
| `app`, `desktop/` | Sift native window (`sift` / `ghd app`): cached release build in `~/.cache/ghd/Sift.app`, rune program with its own `cargo test` suite |
| `noninteractive.py` | run OpenCode with stdin closed, suppress typing and restore terminal input |
| `progress.py`, `progress-plugin.ts` | progress events (`<review>.progress`) from the OpenCode plugin and the live progress pane; covered by `test_progress.py` |
| `view` | open a saved review in the review screen, or print it off a terminal |
| `check.py` | findings validator shared by the agents, `save_finding` and `review`; `test_check.py` covers it |
| `config/opencode/agents/pr-review.md` | the OpenCode agent `review` launches |
| `post.py` | saved-review dispatch, noninteractive posting, and pending-review GraphQL; `test_post.py` covers posting and placement |
| `verify.py`, `test_verify.py` | has an agent check the findings a reader flagged |
| `pictures.py` | hosts screenshots on GitHub for a comment |
| `history.py`, `save.py` | past reviews with their duration; ad-hoc saves |
| `diff`, `info` | diff and description viewers |
| `install.sh` | links the OpenCode agents and plugins and registers Atlassian MCP on `dot` runs |
| `test_ui.py` | keybindings, menu actions, popup routing and automatic review completion |
| `test_menu.py` | real tmux lifecycle: choose a reviewer, give instructions, read the result and return here |

Tests: `uv run --with pytest pytest ghd` (includes the `node --test` run of the
shared review helpers and OpenCode plugin) and `mise exec go@1.27.1 -- go test ./...` in `ghd/reviewtui`.
