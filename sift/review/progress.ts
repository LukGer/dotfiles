// OpenCode plugin: records the tool calls of sift review sessions (and their
// subagent sessions) as live progress in <review>.progress, next to the review
// whose metadata names the session. sift/install.sh links it into
// ~/.config/opencode/plugins/. It is a plain {id, setup} object because
// OpenCode's Plugin.define is the identity and this keeps the file dependency-free.
// Reporting never fails the hook, so the review continues whatever happens here.
import { appendFileSync } from "node:fs"
import { savedReviews } from "./session.ts"

export type ToolEvent = {
  tool: string
  sessionID: string
  input: unknown
}

type Context = {
  tool: { hook: (name: "execute.before" | "execute.after", callback: (event: ToolEvent) => Promise<void>) => Promise<{ dispose: () => Promise<void> }> }
  session: { get: (input: { sessionID: string }) => Promise<{ parentID?: string }> }
}

/** Sift shows these while the review runs. */
type Progress = { kind: "agent_start" | "agent_end" | "tool"; label: string }

export function progress(phase: "before" | "after", { tool, input }: ToolEvent): Progress | null {
  if (tool === "subagent") return { kind: phase === "after" ? "agent_end" : "agent_start", label: (input as { description?: string } | undefined)?.description || tool }
  return phase === "after" ? { kind: "tool", label: tool } : null
}

export default {
  id: "sift.progress",
  async setup(ctx: Context) {
    const reviews = savedReviews(ctx.session)
    const registrations = await Promise.all((["before", "after"] as const).map((phase) =>
      ctx.tool.hook(`execute.${phase}`, async (event) => {
        try {
          const recorded = progress(phase, event)
          const review = recorded && await reviews.workedOnBy(event.sessionID)
          if (review) appendFileSync(`${review.out}.progress`, JSON.stringify({ session: review.meta.session, ...recorded }) + "\n")
        } catch { /* progress is never worth failing a review over */ }
      })))
    return async () => { await Promise.all(registrations.map((registration) => registration.dispose())) }
  },
}
