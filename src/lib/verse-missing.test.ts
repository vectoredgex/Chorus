import { describe, expect, it } from "vitest"
import { verseMissingText } from "./verse-missing"

describe("verseMissingText", () => {
  const john = { book_number: 43, book_name: "John", chapter: 3, verse: 50, last_verse: 36, last_chapter: 21 }

  it("tells how many verses the chapter has", () => {
    expect(verseMissingText(john)).toEqual({
      title: "John 3:50 doesn't exist",
      description: "John 3 has 36 verses.",
    })
  })

  it("tells how many chapters the book has", () => {
    expect(verseMissingText({ ...john, chapter: 30, last_verse: null })).toEqual({
      title: "John 30 doesn't exist",
      description: "John has 21 chapters.",
    })
    const jude = { ...john, book_name: "Jude", chapter: 2, last_verse: null, last_chapter: 1 }
    expect(verseMissingText(jude).description).toBe("Jude has 1 chapter.")
  })
})
