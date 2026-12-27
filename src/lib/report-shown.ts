import { invoke } from "@tauri-apps/api/core"

/**
 * Tell the backend that this window has handled a sound-bar or live-text
 * update. It sends the next one only after this, so a busy window skips old
 * updates instead of piling them up in front of a verse.
 *
 * The timer lets the redraw caused by the update finish first.
 */
export function reportShown(kind: "level" | "partial"): void {
  setTimeout(() => {
    // Best effort: the backend carries on by itself if this never arrives.
    void Promise.resolve(invoke("update_shown", { kind })).catch(() => {})
  }, 0)
}
