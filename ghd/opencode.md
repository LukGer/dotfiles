# OpenCode V2 for ghd

Verified on 2026-11-03 with OpenCode 2.2.5, including authenticated synthetic
reviews through both subscription providers. The implementation uses built-in
Code Mode, subagents and MCP, plus two local plugins for review persistence and
progress. No third-party authentication or orchestration package is required.

## Install and connect

The [V2 installation guide](https://opencode.ai/v2/docs/) specifies
`anomalyco/tap/opencode-v2` for Homebrew and `@opencode/cli` for npm. V1 also
installs an `opencode` command, so check `opencode --version`. `Brewfile` installs
the V2 formula; `ghd/install.sh` links the agents and plugins on `dot` runs.

```sh
opencode upgrade 2.2.5
opencode service restart
opencode auth login openai
claude auth login
opencode auth login claude-agent --method claude-login
opencode mcp auth atlassian
opencode models
```

OpenAI's built-in connection supports ChatGPT Plus/Pro. Select “Sign in with
ChatGPT” when connecting OpenAI; no API key is required for that method.
[V2 providers](https://opencode.ai/v2/docs/providers/)

Claude subscription access uses provider **`claude-agent`**, introduced in
OpenCode 2.2.3, rather than the API-key `anthropic` provider. It runs the local
Claude binary through Anthropic's Agent SDK and uses its existing login without
extracting OAuth tokens. Claude Code >=2.1.248 is required. This is a first-party
OpenCode integration; the implementation does not establish a separate
Anthropic endorsement of OpenCode. [Provider source](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/core/src/plugin/provider/claude-agent/index.ts),
[login source](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/core/src/plugin/provider/claude-agent/integration.ts),
[provider spec](https://github.com/anomalyco/opencode/blob/v2.2.5/specs/v2/claude-agent-provider.md)

The picker's default favorites are `openai/gpt-6.2-sol#high` and
`claude-agent/opus#high`; **Other model…** offers the rest. Claude's
catalog comes from the installed Claude Code; `opus` selects its advertised
Opus alias. Check `opencode models` before pinning a different identifier.
[Model discovery source](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/core/src/plugin/provider/claude-agent/provider.ts)

`Model unavailable` means the provider is not logged in: its models are missing
from `opencode models`, and an upgrade can drop stored logins. The background
service listens on one port per machine, not per macOS user, so a second
account's service makes `opencode service restart` fail with "port … already
in use"; give one account another port with `opencode service set port <port>`.

After upgrading, restart an idle background service so interactive clients and
authentication commands use the current binary. Reviews, the review screen's
conversation and PR chat all run on the background service. Do not use
`--standalone` for them: a private server still shares the session database,
and a service that starts while it runs resumes the private server's busy
sessions as its own, so two servers drive one review (seen with 2.4.4). A
restarted service resumes its interrupted sessions itself. Plugin edits take
effect after `opencode service restart`. [CLI commands](https://opencode.ai/v2/docs/cli/commands/)

## Review configuration

Global agent files live in `~/.config/opencode/agents/`; plugins are discovered
under `~/.config/opencode/plugins/`. `pr-review` is the primary agent,
`ghd-reviewer` is the scoped specialist, `ghd-verifier` checks candidate findings
on a cheaper model, and `ghd-chat` discusses the supplied snapshot and uses
OpenCode's configured tools and permissions. Existing skills under
`~/.agents/skills` and repository `.agents/skills` are discovered automatically.
[Agents](https://opencode.ai/v2/docs/agents/), [plugins](https://opencode.ai/v2/docs/plugins/),
[skills](https://opencode.ai/v2/docs/skills/)

V2 uses ordered `permissions` rules with `action`, `resource` and `effect`.
Specialists have their own rules, so each review agent explicitly allows all
tools; the review instructions and plugin enforce the review contract. The native `subagent` tool
inherits the review model when neither its call nor agent specifies a model.
Quality, design and completeness passes set the brief's `middle_model`
(`gpt-6.1-terra#high` or `claude-agent/sonnet#high` by default, overridden with
`GHD_MIDDLE_MODEL`); the plugin rejects any other specialist model, and every
specialist pass when the packet's mode is `single`.
Verification calls explicitly select the brief's `verification_model` (Luna or
Haiku by default, overridden with `GHD_VERIFY_MODEL`). The review plugin permits
one fresh foreground verification batch and one escalation on the review model;
follow-ups and additional batches are rejected. Discovery still inherits the
selected review model. Independent foreground calls can run together; in 2.2.5 this tool is direct
and is not in Code Mode's catalog. [Permissions](https://opencode.ai/v2/docs/permissions/),
[tagged subagent source](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/core/src/tool/plugin/subagent.ts)

The review plugin registers direct `save_finding` and `finish_review` tools
through `ctx.tool.transform`. One plugin instance serves every session on the
service, so it reads no environment: it finds a review from its session, the
store entry whose metadata names it (`GHD_STORE` only overrides the store for
tests), and a subagent from its root session. The tools exist in every session
but restrict writes to the root review session and `pr-review` agent; the
read-only guard and model checks apply only to review sessions and their
subagents. The `experimental.idle` hook keeps a headless review going: when the
root session would go idle before `finish_review` wrote the review, with none
of its own work still running, the plugin tells it twice at most that no human
is watching and to finish. Under `claude-agent`, an interrupted tool call
reaches Claude as Claude Code's "the user … STOP and wait" message, which
otherwise ends the review waiting for input. The existing progress plugin follows child session
ownership. The V2 CLI JSON stream emits text and completed tool calls; the
plugin side channel supplies progress while specialists run.
[Plugin API](https://opencode.ai/v2/docs/build/plugins/server/),
[tagged JSON renderer](https://github.com/anomalyco/opencode/blob/v2.2.5/packages/cli/src/run/noninteractive.ts)

For headless reviews, the review plugin supplies `random` as the web search
provider when configuration leaves it unset, avoiding the first-use “Web Search”
form that `opencode run` cannot answer. An explicit `websearch` provider or
`websearch: false` in configuration takes precedence. The web search editor is
shared by every session on the service, so this default also applies to PR chat
and other sessions; it is not saved as a preference.
[Web search tool](https://github.com/anomalyco/opencode/blob/v2.2.6/packages/core/src/tool/plugin/websearch.ts),
[web search plugin API](https://github.com/anomalyco/opencode/blob/v2.2.6/packages/plugin/src/promise/websearch.ts).

Atlassian uses `mcp.servers.atlassian`, a remote server at
`https://mcp.atlassian.com/v2/mcp`. The installer preserves existing MCP
configuration and adds the server only when missing. Review permissions allow
Jira reads; unavailable access becomes a coverage gap.
[MCP configuration](https://opencode.ai/v2/docs/mcp-servers/)

Implementation choices above are based on the released 2.2.5 APIs. The live docs
can describe later behavior; for example, `run --archived` was documented but
absent from this release, so ghd does not use it.
