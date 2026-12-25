// Leads from an OpenCode session to the Sift review it works on. One plugin
// instance serves every session of the background service, so a review is found
// from its session alone: the store entry whose metadata names it.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import type { Meta } from "./lib.ts";

const SIFT_SESSION = /^ses_sift/;

/** `out` is the path of the review's files without an extension. */
export type SavedReview = { out: string; meta: Meta & { session: string; cwd: string; merge_base?: string; packet_context_lines?: number; delta?: boolean } };
type Sessions = { get: (input: { sessionID: string }) => Promise<{ parentID?: string }> };

export function savedReviews(sessions: Sessions) {
  const store = process.env.SIFT_STORE || join(homedir(), ".local/share/sift/reviews");
  const found = new Map<string, string>();
  const parents = new Map<string, string | undefined>();

  // Read each time, because a run that continues a review writes new metadata.
  const read = (out: string): SavedReview["meta"] | null => {
    try { return JSON.parse(readFileSync(`${out}.json`, "utf8")); } catch { return null; }
  };

  const find = (sessionID: string): string | undefined => {
    const names = existsSync(store) ? readdirSync(store).filter((name) => name.endsWith(".json")) : [];
    return names.map((name) => join(store, name.slice(0, -".json".length))).find((out) => read(out)?.session === sessionID);
  };

  /** The review that this session itself writes. */
  const writtenBy = (sessionID: string): SavedReview | null => {
    if (!SIFT_SESSION.test(sessionID)) return null;
    const out = found.get(sessionID) ?? find(sessionID);
    const meta = out && read(out);
    if (!meta) return null;
    found.set(sessionID, out);
    return { out, meta };
  };

  /** The session that started it all. A lookup that fails is tried again at the next call. */
  const root = async (sessionID: string): Promise<string> => {
    if (!parents.has(sessionID)) {
      try { parents.set(sessionID, (await sessions.get({ sessionID })).parentID); } catch { return sessionID; }
    }
    const parent = parents.get(sessionID);
    return parent ? root(parent) : sessionID;
  };

  /** The review a session works on: its own, or its root's when it is a subagent. */
  const workedOnBy = async (sessionID: string) => {
    const id = SIFT_SESSION.test(sessionID) ? sessionID : await root(sessionID);
    return writtenBy(id.replace(/_worker_[a-z]+$/, ""));
  };

  /** Whether a session is a chat about a PR, or a subagent of one. Sift names them in chat.rs. */
  const isChat = async (sessionID: string) => /^ses_chat/.test(await root(sessionID));

  return { writtenBy, workedOnBy, isChat };
}
