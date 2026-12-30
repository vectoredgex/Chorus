import { beforeEach, describe, expect, it, vi } from "vitest"

const calls: string[] = []
const BIBLES = [
  { id: 1, abbreviation: "KJV", language: "en" },
  { id: 2, abbreviation: "ML1910", language: "ml" },
  { id: 3, abbreviation: "NIV", language: "en" },
]
let active = 3

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (command: string, args?: { provider?: string; translationId?: number }) => {
    calls.push([command, args?.provider ?? args?.translationId].filter(Boolean).join(" "))
    if (command === "list_translations") return BIBLES
    if (command === "get_active_translation") return active
    if (command === "set_active_translation") active = args?.translationId ?? active
    return undefined
  },
}))
vi.mock("sonner", () => ({ toast: { error: vi.fn() } }))

async function start() {
  vi.resetModules()
  const { switchLanguage } = await import("./language")
  const { useSettingsStore } = await import("@/stores/settings-store")
  const { useTranscriptStore } = await import("@/stores/transcript-store")
  return { switchLanguage, settings: useSettingsStore, transcript: useTranscriptStore }
}

describe("switchLanguage", () => {
  beforeEach(() => {
    calls.length = 0
    active = 3
  })

  it("changes the engine and the Bible, and back", async () => {
    const { switchLanguage, settings } = await start()
    await switchLanguage("malayalam")
    expect(settings.getState().sttProvider).toBe("malayalam-combo")
    expect(active).toBe(2)
    await switchLanguage("english")
    expect(settings.getState().sttProvider).toBe("parakeet")
    expect(active).toBe(3)
    expect(calls.join()).not.toContain("transcription")
  })

  it("starts listening again when Chorus was listening", async () => {
    const { switchLanguage, transcript } = await start()
    transcript.getState().setTranscribing(true)
    await switchLanguage("malayalam")
    expect(calls.filter((c) => c.includes("transcription"))).toEqual([
      "stop_transcription",
      "start_transcription malayalam-combo",
    ])
    expect(transcript.getState().isTranscribing).toBe(true)
  })

  it("does nothing for the language already picked", async () => {
    const { switchLanguage } = await start()
    await switchLanguage("english")
    expect(calls).toEqual([])
  })
})
