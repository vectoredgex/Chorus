import { invoke } from "@tauri-apps/api/core"
import type { SemanticSearchResult } from "@/types/detection"
import type { ContextSearchReply, ContextSearchRequest } from "./context-search.worker"

type VerseSearchRow = {
  book_number: number
  book_name: string
  chapter: number
  verse: number
  text: string
}

const DEFAULT_LIMIT = 15
// Misspelt words score low even in the right verse ("beleive in the lord jesus":
// Acts 16:31 is first, with 0.38).
const MIN_SIMILARITY = 0.25

let worker: Worker | null = null
let lastId = 0
const waiting = new Map<number, (hits: ContextSearchReply["hits"]) => void>()
const loaded = new Map<number, Promise<void>>()

function send(request: ContextSearchRequest) {
  if (!worker) {
    worker = new Worker(new URL("./context-search.worker.ts", import.meta.url), {
      type: "module",
    })
    worker.onmessage = ({ data }: MessageEvent<ContextSearchReply>) => {
      waiting.get(data.id)?.(data.hits)
      waiting.delete(data.id)
    }
    worker.onerror = (e) => {
      console.warn("[search] the word search stopped, starting it again next time:", e.message)
      worker?.terminate()
      worker = null
      loaded.clear()
      for (const done of waiting.values()) done([])
      waiting.clear()
    }
  }
  worker.postMessage(request)
}

function normalizeQuery(query: string) {
  return query
    .toLowerCase()
    .replace(/\s+/g, " ")
    .trim()
}

function rowToDoc(row: VerseSearchRow): SemanticSearchResult {
  return {
    verse_ref: `${row.book_name} ${row.chapter}:${row.verse}`,
    verse_text: row.text,
    book_name: row.book_name,
    book_number: row.book_number,
    chapter: row.chapter,
    verse: row.verse,
    similarity: 0,
  }
}

function loadTranslation(translationId: number): Promise<void> {
  const existing = loaded.get(translationId)
  if (existing) return existing
  const loading = invoke<VerseSearchRow[]>("get_translation_verses_for_search", {
    translationId,
  }).then((rows) => send({ type: "load", translationId, docs: rows.map(rowToDoc) }))
  loaded.set(translationId, loading)
  // Try again next time.
  loading.catch(() => loaded.delete(translationId))
  return loading
}

function fuseScoreToSimilarity(score: number | undefined) {
  // Fuse scores are 0 (best) -> 1 (worst), so invert for our UI confidence.
  const clamped = Math.min(1, Math.max(0, score ?? 1))
  return Number((1 - clamped).toFixed(4))
}

/** Verses with words like the ones typed, also when misspelt. */
export async function searchContextWithFuse(
  query: string,
  translationId: number,
  limit = DEFAULT_LIMIT
): Promise<SemanticSearchResult[]> {
  const normalized = normalizeQuery(query)
  if (normalized.length < 2) return []

  await loadTranslation(translationId)
  const id = ++lastId
  const hits = await new Promise<ContextSearchReply["hits"]>((resolve) => {
    waiting.set(id, resolve)
    send({ type: "search", id, translationId, query: normalized, limit })
  })

  return hits
    .map(({ item, score }) => ({ ...item, similarity: fuseScoreToSimilarity(score) }))
    .filter((result) => result.similarity >= MIN_SIMILARITY)
}
