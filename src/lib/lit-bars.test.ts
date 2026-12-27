import { describe, expect, it } from "vitest"
import { litBars } from "./lit-bars"

describe("litBars", () => {
  it("goes from no bars in silence to all bars when loud", () => {
    expect(litBars(0, 6)).toBe(0)
    expect(litBars(0.02, 6)).toBe(2)
    expect(litBars(0.25, 6)).toBe(6)
    expect(litBars(1, 6)).toBe(6)
  })
})
