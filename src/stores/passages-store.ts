import { create } from "zustand"
import { invoke } from "@tauri-apps/api/core"
import { load } from "@tauri-apps/plugin-store"
import { MOST_CHAPTERS, passageChapters, passageLabel, type PlannedPassage } from "@/lib/passages"

interface PassagesState {
  /** What the preacher is going to use today, typed in before the service. */
  passages: PlannedPassage[]
  /** Adds what is new. False when that would be too many chapters. */
  add: (passages: PlannedPassage[]) => boolean
  remove: (passage: PlannedPassage) => void
}

function tellBackend(passages: PlannedPassage[]): void {
  void invoke("set_planned_passages", { passages: passageChapters(passages) })?.catch((e) =>
    console.warn("[passages] set_planned_passages failed:", e)
  )
}

export const usePassagesStore = create<PassagesState>((set, get) => {
  const change = (passages: PlannedPassage[]) => {
    set({ passages })
    tellBackend(passages)
    void save(passages)
  }
  return {
    passages: [],
    add: (added) => {
      const passages = [...get().passages]
      for (const passage of added) {
        if (!passages.some((p) => passageLabel(p) === passageLabel(passage))) passages.push(passage)
      }
      if (passageChapters(passages).length > MOST_CHAPTERS) return false
      change(passages)
      return true
    },
    remove: (passage) => change(get().passages.filter((p) => p !== passage)),
  }
})

const FILE = "passages.json"

/** The day on this computer's clock: last Sunday's passages must not count today. */
function today(): string {
  return new Date().toDateString()
}

async function save(passages: PlannedPassage[]): Promise<void> {
  try {
    const store = await load(FILE, { autoSave: false, defaults: {} })
    await store.set("passages", passages)
    await store.set("day", today())
    await store.save()
  } catch {
    console.warn("[passages] Failed to save")
  }
}

/** Brings back today's passages after Chorus was closed and opened again. */
export async function hydratePassages(): Promise<void> {
  try {
    const store = await load(FILE, { autoSave: false, defaults: {} })
    const passages = await store.get<PlannedPassage[]>("passages")
    if (!Array.isArray(passages) || (await store.get<string>("day")) !== today()) return
    usePassagesStore.setState({ passages })
    tellBackend(passages)
  } catch {
    console.warn("[passages] Failed to load")
  }
}
