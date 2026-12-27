import Fuse from "fuse.js"
import type { SemanticSearchResult } from "@/types/detection"

// Looking through the whole Bible for a misspelt word takes a second or more.
// Here it does not hold up the window, which has verses to show.

export type ContextSearchRequest =
  | { type: "load"; translationId: number; docs: SemanticSearchResult[] }
  | { type: "search"; id: number; translationId: number; query: string; limit: number }

export interface ContextSearchReply {
  id: number
  hits: { item: SemanticSearchResult; score?: number }[]
}

const indexes = new Map<number, Fuse<SemanticSearchResult>>()

self.onmessage = ({ data }: MessageEvent<ContextSearchRequest>) => {
  if (data.type === "load") {
    indexes.set(
      data.translationId,
      new Fuse(data.docs, {
        includeScore: true,
        shouldSort: true,
        threshold: 0.35,
        ignoreLocation: true,
        minMatchCharLength: 2,
        keys: [
          { name: "verse_text", weight: 0.92 },
          { name: "book_name", weight: 0.08 },
        ],
      })
    )
    return
  }
  const hits = indexes.get(data.translationId)?.search(data.query, { limit: data.limit }) ?? []
  const reply: ContextSearchReply = {
    id: data.id,
    hits: hits.map(({ item, score }) => ({ item, score })),
  }
  self.postMessage(reply)
}
