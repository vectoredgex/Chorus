import { expect, it } from "vitest"
import { useTranscriptStore } from "./transcript-store"

it("keeps the newest 200 sentences of a long service", () => {
  for (let i = 1; i <= 250; i++) {
    useTranscriptStore.getState().addSegment({
      id: String(i),
      text: `sentence ${i}`,
      is_final: true,
      confidence: 1,
      words: [],
      timestamp: i,
    })
  }
  const { segments } = useTranscriptStore.getState()
  expect(segments).toHaveLength(200)
  expect(segments[0].id).toBe("51")
  expect(segments[199].id).toBe("250")
})
