import { beforeEach, describe, expect, it, vi } from "vitest"
import type { PlannedPassage } from "@/lib/passages"

const saved = new Map<string, unknown>()
const mockInvoke = vi.fn<(...args: unknown[]) => Promise<void>>(async () => {})

vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }))
vi.mock("@tauri-apps/plugin-store", () => ({
  load: async () => ({
    get: async (key: string) => saved.get(key),
    set: async (key: string, value: unknown) => void saved.set(key, value),
    save: async () => {},
  }),
}))

const genesis = (fromChapter: number, toChapter = fromChapter): PlannedPassage => ({
  bookNumber: 1,
  bookName: "Genesis",
  fromChapter,
  toChapter,
})

describe("passages store", () => {
  beforeEach(() => {
    saved.clear()
    mockInvoke.mockClear()
    vi.resetModules()
  })

  it("tells the backend at every change", async () => {
    const { usePassagesStore } = await import("./passages-store")
    expect(usePassagesStore.getState().add([genesis(5, 6), genesis(5, 6)])).toBe(true)
    expect(mockInvoke).toHaveBeenLastCalledWith("set_planned_passages", { passages: [[1, 5], [1, 6]] })
    usePassagesStore.getState().remove(usePassagesStore.getState().passages[0])
    expect(mockInvoke).toHaveBeenLastCalledWith("set_planned_passages", { passages: [] })
  })

  it("takes 12 chapters at most", async () => {
    const { usePassagesStore } = await import("./passages-store")
    expect(usePassagesStore.getState().add([genesis(1, 12)])).toBe(true)
    expect(usePassagesStore.getState().add([genesis(13)])).toBe(false)
    expect(usePassagesStore.getState().passages).toHaveLength(1)
  })

  it("comes back the same day, never on another one", async () => {
    saved.set("passages", [genesis(6)])
    saved.set("day", new Date().toDateString())
    const today = await import("./passages-store")
    await today.hydratePassages()
    expect(today.usePassagesStore.getState().passages).toHaveLength(1)
    expect(mockInvoke).toHaveBeenCalledWith("set_planned_passages", { passages: [[1, 6]] })

    vi.resetModules()
    mockInvoke.mockClear()
    saved.set("day", "Sun Dec 20 2020")
    const later = await import("./passages-store")
    await later.hydratePassages()
    expect(later.usePassagesStore.getState().passages).toEqual([])
    expect(mockInvoke).not.toHaveBeenCalled()
  })
})
