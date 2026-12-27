import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { Verse } from "@/types"
import { HIDDEN_VERSE_HOLD_MS, presentVerse } from "./use-broadcast"
import { useBibleStore } from "@/stores/bible-store"
import { shownVerse, useBroadcastStore } from "@/stores/broadcast-store"
import { remoteActions } from "@/lib/remote-actions"

const mockInvoke = vi.fn()

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}))

vi.mock("@tauri-apps/api/event", () => ({
  emitTo: vi.fn().mockResolvedValue(undefined),
}))

const sampleVerse: Verse = {
  id: 1,
  translation_id: 1,
  book_number: 1,
  book_name: "Genesis",
  book_abbreviation: "Gen",
  chapter: 1,
  verse: 2,
  text: "The earth was without form and void.",
}

describe("presentVerse", () => {
  const staleVerse: Verse = {
    id: 0,
    translation_id: 1,
    book_number: 43,
    book_name: "John",
    book_abbreviation: "",
    chapter: 3,
    verse: 16,
    text: "",
  }

  beforeEach(() => {
    mockInvoke.mockReset()
    useBibleStore.setState({
      selectedVerse: null,
      activeTranslationId: 2,
      translations: [
        {
          id: 2,
          abbreviation: "NKJV",
          title: "New King James Version",
          language: "en",
          is_copyrighted: true,
          is_downloaded: true,
        },
      ],
    })
    useBroadcastStore.setState({ liveVerse: null, liveSourceVerse: null })
  })

  it("presents the refetched verse text, not the stale queue text", async () => {
    const fullVerse: Verse = {
      ...staleVerse,
      id: 26137,
      translation_id: 2,
      book_abbreviation: "Jn",
      text: "For God so loved the world",
    }
    mockInvoke.mockResolvedValue(fullVerse)

    await presentVerse(staleVerse)

    expect(useBibleStore.getState().selectedVerse?.text).toBe(
      "For God so loved the world",
    )
    const liveVerse = useBroadcastStore.getState().liveVerse
    expect(liveVerse?.reference).toBe("John 3:16 (NKJV)")
    expect(liveVerse?.segments[0].text).toBe("For God so loved the world")
  })

  it("looks up by book/chapter/verse against the active translation", async () => {
    mockInvoke.mockResolvedValue(null)

    await presentVerse(staleVerse)

    expect(mockInvoke).toHaveBeenCalledWith("get_verse", {
      translationId: 2, // active translation, not staleVerse.translation_id
      bookNumber: 43,
      chapter: 3,
      verse: 16,
    })
  })

  it("falls back to the passed verse when the lookup returns null", async () => {
    mockInvoke.mockResolvedValue(null)

    await presentVerse(sampleVerse)

    expect(useBibleStore.getState().selectedVerse).toEqual(sampleVerse)
    expect(useBroadcastStore.getState().liveVerse?.segments[0].text).toBe(
      sampleVerse.text,
    )
  })

  it("falls back to the passed verse when the lookup rejects", async () => {
    mockInvoke.mockRejectedValue(new Error("db unavailable"))

    await expect(presentVerse(sampleVerse)).resolves.toBeUndefined()

    expect(useBibleStore.getState().selectedVerse).toEqual(sampleVerse)
    expect(useBroadcastStore.getState().liveVerse?.segments[0].text).toBe(
      sampleVerse.text,
    )
  })

  it("records the presented verse as the live source verse", async () => {
    const fullVerse: Verse = { ...staleVerse, id: 26137, translation_id: 2, text: "For God so loved the world" }
    mockInvoke.mockResolvedValue(fullVerse)

    await presentVerse(staleVerse)

    expect(useBroadcastStore.getState().liveSourceVerse).toEqual(fullVerse)
  })

  it("shows the KJV text of a verse the NIV leaves out", async () => {
    const bible = (id: number, abbreviation: string) => ({
      id, abbreviation, title: abbreviation, language: "en", is_copyrighted: false, is_downloaded: true,
    })
    useBibleStore.setState({ activeTranslationId: 4, translations: [bible(1, "KJV"), bible(4, "NIV")] })
    const missing: Verse = { ...staleVerse, book_number: 44, book_name: "Acts", chapter: 8, verse: 37 }
    mockInvoke.mockImplementation((_cmd: string, args: { translationId: number }) =>
      Promise.resolve({
        ...missing,
        translation_id: args.translationId,
        text: args.translationId === 1 ? "And Philip said" : "",
      }),
    )

    await presentVerse(missing)

    const live = useBroadcastStore.getState().liveVerse
    expect(live?.reference).toBe("Acts 8:37 (KJV)")
    expect(live?.segments[0].text).toBe("And Philip said")
  })

  it("remembers the passage of a verse picked by hand, not of one heard", async () => {
    mockInvoke.mockResolvedValue(null)
    const notes = () => mockInvoke.mock.calls.filter(([cmd]) => cmd === "note_picked_verse")

    await presentVerse(sampleVerse, { heard: true })
    expect(notes()).toHaveLength(0)

    await presentVerse(sampleVerse)
    expect(notes()).toEqual([
      ["note_picked_verse", {
        bookNumber: sampleVerse.book_number, chapter: sampleVerse.chapter, verse: sampleVerse.verse,
      }],
    ])
  })

  it("names the KJV when the NIV has no such verse at all", async () => {
    const bible = (id: number, abbreviation: string) => ({
      id, abbreviation, title: abbreviation, language: "en", is_copyrighted: false, is_downloaded: true,
    })
    useBibleStore.setState({ activeTranslationId: 4, translations: [bible(1, "KJV"), bible(4, "NIV")] })
    // Found by listening, with the words of the KJV.
    const heard: Verse = {
      ...staleVerse, book_number: 44, book_name: "Acts", chapter: 8, verse: 37, text: "And Philip said",
    }
    mockInvoke.mockImplementation((_cmd: string, args: { translationId: number }) =>
      Promise.resolve(args.translationId === 1 ? { ...heard, translation_id: 1 } : null),
    )

    await presentVerse(heard)

    const live = useBroadcastStore.getState().liveVerse
    expect(live?.reference).toBe("Acts 8:37 (KJV)")
    expect(live?.segments[0].text).toBe("And Philip said")
  })

  it("refuses to present a verse with empty text (issue #141)", async () => {
    // Refetch finds nothing and the cached verse has no text (e.g. a cited
    // verse that doesn't exist) — the live output must not change.
    mockInvoke.mockResolvedValue(null)

    await presentVerse(staleVerse)

    expect(useBroadcastStore.getState().liveVerse).toBeNull()
    expect(useBroadcastStore.getState().liveSourceVerse).toBeNull()
  })

  it("refuses to replace the live verse with an empty one", async () => {
    const fullVerse: Verse = { ...staleVerse, id: 26137, translation_id: 2, text: "For God so loved the world" }
    // Route by command — mark() also calls invoke ("ui_mark"), so Once
    // queues would be consumed by instrumentation.
    let lookups = 0
    mockInvoke.mockImplementation((cmd: unknown) => {
      if (cmd !== "get_verse") return Promise.resolve(undefined)
      lookups += 1
      return Promise.resolve(lookups === 1 ? fullVerse : null)
    })

    await presentVerse(staleVerse)
    await presentVerse({ ...sampleVerse, text: "" })

    expect(useBroadcastStore.getState().liveVerse?.reference).toBe(
      "John 3:16 (NKJV)",
    )
  })

  it("ignores a stale refetch that resolves after a newer present call", async () => {
    const older: Verse = { ...sampleVerse, verse: 1, text: "In the beginning" }
    let resolveOlder: (v: Verse) => void = () => {}
    mockInvoke
      .mockImplementationOnce(
        () => new Promise<Verse>((resolve) => (resolveOlder = resolve)),
      )
      .mockResolvedValueOnce(sampleVerse)

    const first = presentVerse(older)
    await presentVerse(sampleVerse)
    resolveOlder(older)
    await first

    expect(useBroadcastStore.getState().liveVerse?.reference).toBe(
      "Genesis 1:2 (NKJV)",
    )
  })
})

describe("hiding the verse on the big screen", () => {
  const verse = (n: number): Verse => ({
    id: n,
    translation_id: 1,
    book_number: 43,
    book_name: "John",
    book_abbreviation: "Jn",
    chapter: 3,
    verse: n,
    text: `Text of verse ${n}`,
  })
  const shown = () => shownVerse(useBroadcastStore.getState())?.reference ?? null

  beforeEach(async () => {
    vi.useFakeTimers()
    mockInvoke.mockReset()
    mockInvoke.mockImplementation((_cmd: string, args: { verse: number }) =>
      Promise.resolve(verse(args.verse)),
    )
    useBroadcastStore.setState({
      isLive: true,
      liveVerse: null,
      liveSourceVerse: null,
      hiddenAt: null,
    })
    await presentVerse(verse(16), { heard: true })
    expect(shown()).toContain("John 3:16")
    useBroadcastStore.getState().hideVerse()
    expect(shown()).toBeNull()
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it("shows the next verse by itself", async () => {
    await presentVerse(verse(17), { heard: true })
    expect(shown()).toContain("John 3:17")
  })

  it("keeps a hidden verse away while the same words are still being heard", async () => {
    vi.advanceTimersByTime(HIDDEN_VERSE_HOLD_MS - 1)
    await presentVerse(verse(16), { heard: true })
    expect(shown()).toBeNull()
  })

  it("shows the same verse when it is said again later", async () => {
    vi.advanceTimersByTime(HIDDEN_VERSE_HOLD_MS)
    await presentVerse(verse(16), { heard: true })
    expect(shown()).toContain("John 3:16")
  })

  it("shows the same verse at once when the operator picks it", async () => {
    await presentVerse(verse(16))
    expect(shown()).toContain("John 3:16")
  })

  it("stays hidden when hide is pressed while the verse is being fetched again", async () => {
    vi.advanceTimersByTime(HIDDEN_VERSE_HOLD_MS)
    const pending = presentVerse(verse(16), { heard: true })
    useBroadcastStore.setState({ hiddenAt: Date.now() })
    await pending
    expect(shown()).toBeNull()
  })

  it("stays hidden when only the translation changes", () => {
    useBroadcastStore
      .getState()
      .setLiveVerse({ reference: "John 3:16 (KJV)", segments: [] }, verse(16))
    expect(shown()).toBeNull()
  })

  it("brings the verse back with a second press", () => {
    remoteActions.toggleHidden()
    expect(shown()).toContain("John 3:16")
    remoteActions.toggleHidden()
    expect(shown()).toBeNull()
  })
})
