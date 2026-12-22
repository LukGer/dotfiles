// OpenCode plugin: records the tool calls of sift review sessions (and their
// subagent sessions) as live progress in <review>.progress, next to the review
// whose metadata names the session. sift/install.sh links it into
// ~/.config/opencode/plugins/. It is a plain {id, setup} object because
// OpenCode's Plugin.define is the identity and this keeps the file dependency-free.
// Reporting never fails the hook, so the review continues whatever happens here.
import { appendFileSync, existsSync, readdirSync, readFileSync } from "node:fs"
import { homedir } from "node:os"
import { join } from "node:path"

const SIFT_SESSION = /^ses_sift/
const CHECK = "sift check"

export type ToolEvent = {
  tool: string
  sessionID: string
  input: unknown
  status?: "completed" | "error"
  result?: { output?: string }
}

type Context = {
  tool: { hook: (name: "execute.before" | "execute.after", callback: (event: ToolEvent) => Promise<void>) => Promise<{ dispose: () => Promise<void> }> }
  session: { get: (input: { sessionID: string }) => Promise<{ parentID?: string }> }
}

export type Progress = { kind: string; label?: string; ok?: boolean }

export function progress(phase: "before" | "after", event: ToolEvent): Progress | null {
  const args = (event.input ?? {}) as Record<string, unknown>
  const label = (key: string) => typeof args[key] === "string" && args[key] ? args[key] as string : undefined
  if (event.tool === "subagent") return { kind: phase === "after" ? "agent_end" : "agent_start", label: label("description") ?? event.tool }
  if (phase === "before") return null
  if (event.tool === "edit" || event.tool === "write") return { kind: "file", label: label("path") }
  if (event.tool === "shell" && (label("command") ?? "").startsWith(CHECK)) {
    const output = event.status === "completed" ? event.result?.output ?? "" : ""
    return { kind: "check", ok: output.trimStart().startsWith("ok") }
  }
  return { kind: "tool", label: event.tool }
}

function progressFile(store: string, session: string): string | null {
  for (const name of existsSync(store) ? readdirSync(store) : []) {
    if (!name.endsWith(".json")) continue
    try {
      if (JSON.parse(readFileSync(join(store, name), "utf8")).session === session) return join(store, `${name.slice(0, -".json".length)}.progress`)
    } catch { continue }
  }
  return null
}

export default {
  id: "sift.progress",
  async setup(ctx: Context) {
    const store = process.env.SIFT_STORE || join(homedir(), ".local/share/sift/reviews")
    // The sift review session that owns a session: itself, or the root of its parent chain.
    const owners = new Map<string, Promise<string | null>>()
    const owner = (sessionID: string): Promise<string | null> => {
      if (!owners.has(sessionID)) {
        owners.set(sessionID, SIFT_SESSION.test(sessionID)
          ? Promise.resolve(sessionID)
          : ctx.session.get({ sessionID }).then((session) => (session.parentID ? owner(session.parentID) : null), () => null))
      }
      return owners.get(sessionID)!
    }

    const registrations = await Promise.all((["before", "after"] as const).map((phase) =>
      ctx.tool.hook(`execute.${phase}`, async (event) => {
        try {
          const session = await owner(event.sessionID)
          const recorded = session && progress(phase, event)
          const file = recorded && progressFile(store, session)
          if (file) appendFileSync(file, JSON.stringify({ session, ...recorded }) + "\n")
        } catch { /* progress is never worth failing a review over */ }
      })))
    return async () => { await Promise.all(registrations.map((registration) => registration.dispose())) }
  },
}
