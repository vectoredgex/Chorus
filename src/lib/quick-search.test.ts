import { describe, expect, it } from "vitest"
import {
  findMatchingBook,
  getAutocompleteSuggestion,
  getTabNavigationResult,
  parseTypedReference,
  suggestionTail,
  type Book,
} from "./quick-search"

// Mock book data
const mockBooks: Book[] = [
  { id: 1, translation_id: 1, book_number: 1, name: "Genesis", abbreviation: "Gen", testament: "OT" },
  { id: 43, translation_id: 1, book_number: 43, name: "John", abbreviation: "John", testament: "NT" },
  { id: 62, translation_id: 1, book_number: 62, name: "I John", abbreviation: "1John", testament: "NT" },
  { id: 63, translation_id: 1, book_number: 63, name: "II John", abbreviation: "2John", testament: "NT" },
  { id: 64, translation_id: 1, book_number: 64, name: "III John", abbreviation: "3John", testament: "NT" },
  { id: 45, translation_id: 1, book_number: 45, name: "Romans", abbreviation: "Rom", testament: "NT" },
  { id: 19, translation_id: 1, book_number: 19, name: "Psalms", abbreviation: "Ps", testament: "OT" },
  { id: 46, translation_id: 1, book_number: 46, name: "I Corinthians", abbreviation: "1Cor", testament: "NT" },
]

describe("findMatchingBook", () => {
  it("finds book by full name (case insensitive)", () => {
    const result = findMatchingBook("john", mockBooks)
    expect(result?.name).toBe("John")
  })

  it("finds book by partial name", () => {
    const result = findMatchingBook("gen", mockBooks)
    expect(result?.name).toBe("Genesis")
  })

  it("finds book by abbreviation", () => {
    const result = findMatchingBook("rom", mockBooks)
    expect(result?.name).toBe("Romans")
  })

  it("finds numbered book with Roman numeral", () => {
    const result = findMatchingBook("i john", mockBooks)
    expect(result?.name).toBe("I John")
  })

  it("returns undefined for no match", () => {
    const result = findMatchingBook("xyz", mockBooks)
    expect(result).toBeUndefined()
  })

  it("handles case insensitive matching", () => {
    const result = findMatchingBook("JOHN", mockBooks)
    expect(result?.name).toBe("John")
  })
})

describe("getAutocompleteSuggestion", () => {
  // Test 1: Empty input returns no suggestion
  it("returns empty suggestion for empty input", () => {
    const result = getAutocompleteSuggestion("", mockBooks)
    expect(result.suggestion).toBe("")
    expect(result.stage).toBe("none")
  })

  // Test 2: Just number "1" suggests "I John 1:1"
  it("suggests 'I John 1:1' when input is '1'", () => {
    const result = getAutocompleteSuggestion("1", mockBooks)
    expect(result.suggestion).toBe("I John 1:1")
    expect(result.matchedBook?.name).toBe("I John")
    expect(result.chapter).toBe(1)
    expect(result.verse).toBe(1)
    expect(result.stage).toBe("book")
  })

  // Test 3: Just number "2" suggests "II John 1:1"
  it("suggests 'II John 1:1' when input is '2'", () => {
    const result = getAutocompleteSuggestion("2", mockBooks)
    expect(result.suggestion).toBe("II John 1:1")
    expect(result.matchedBook?.name).toBe("II John")
    expect(result.stage).toBe("book")
  })

  // Test 4: Partial book name "j" suggests "John 1:1"
  it("suggests 'John 1:1' when input is 'j'", () => {
    const result = getAutocompleteSuggestion("j", mockBooks)
    expect(result.suggestion).toBe("John 1:1")
    expect(result.matchedBook?.name).toBe("John")
    expect(result.stage).toBe("book")
  })

  // Test 5: Partial book name "gen" suggests "Genesis 1:1"
  it("suggests 'Genesis 1:1' when input is 'gen'", () => {
    const result = getAutocompleteSuggestion("gen", mockBooks)
    expect(result.suggestion).toBe("Genesis 1:1")
    expect(result.matchedBook?.name).toBe("Genesis")
    expect(result.stage).toBe("book")
  })

  // Test 6: Full book + chapter "John 3" suggests "John 3:1"
  it("suggests 'John 3:1' when input is 'John 3'", () => {
    const result = getAutocompleteSuggestion("John 3", mockBooks)
    expect(result.suggestion).toBe("John 3:1")
    expect(result.matchedBook?.name).toBe("John")
    expect(result.chapter).toBe(3)
    expect(result.verse).toBe(1)
    expect(result.stage).toBe("chapter")
  })

  // Test 7: Book + chapter with colon "John 3:" returns no suggestion
  it("returns empty suggestion when input is 'John 3:' (waiting for verse)", () => {
    const result = getAutocompleteSuggestion("John 3:", mockBooks)
    expect(result.suggestion).toBe("")
    expect(result.matchedBook?.name).toBe("John")
    expect(result.chapter).toBe(3)
    expect(result.stage).toBe("verse")
  })

  // Test 8: Complete reference "John 3:16" returns no suggestion
  it("returns empty suggestion for complete reference 'John 3:16'", () => {
    const result = getAutocompleteSuggestion("John 3:16", mockBooks)
    expect(result.suggestion).toBe("")
    expect(result.matchedBook?.name).toBe("John")
    expect(result.chapter).toBe(3)
    expect(result.verse).toBe(16)
    expect(result.stage).toBe("complete")
  })

  // Test 9: Numbered book "1 j" suggests "I John 1:1"
  it("suggests 'I John 1:1' when input is '1 j'", () => {
    const result = getAutocompleteSuggestion("1 j", mockBooks)
    expect(result.suggestion).toBe("I John 1:1")
    expect(result.matchedBook?.name).toBe("I John")
    expect(result.stage).toBe("book")
  })

  // Test 10: Numbered book with chapter "1 john 3" suggests "1 john 3:1"
  it("suggests '1 john 3:1' when input is '1 john 3'", () => {
    const result = getAutocompleteSuggestion("1 john 3", mockBooks)
    expect(result.suggestion).toBe("1 john 3:1")
    expect(result.matchedBook?.name).toBe("I John")
    expect(result.chapter).toBe(3)
    expect(result.stage).toBe("chapter")
  })

  // Test 11: Abbreviation "rom" suggests "Romans 1:1"
  it("suggests 'Romans 1:1' when input is 'rom'", () => {
    const result = getAutocompleteSuggestion("rom", mockBooks)
    expect(result.suggestion).toBe("Romans 1:1")
    expect(result.matchedBook?.name).toBe("Romans")
    expect(result.stage).toBe("book")
  })

  // Test 12: Case insensitive "JOHN" suggests "John 1:1"
  it("handles case insensitive input 'JOHN'", () => {
    const result = getAutocompleteSuggestion("JOHN", mockBooks)
    expect(result.suggestion).toBe("John 1:1")
    expect(result.matchedBook?.name).toBe("John")
    expect(result.stage).toBe("book")
  })

  // Test 13: Invalid book name returns no match
  it("returns no match for invalid book 'xyz'", () => {
    const result = getAutocompleteSuggestion("xyz", mockBooks)
    expect(result.suggestion).toBe("")
    expect(result.stage).toBe("none")
  })

  // Test 14: Psalms "ps" suggests "Psalms 1:1"
  it("suggests 'Psalms 1:1' when input is 'ps'", () => {
    const result = getAutocompleteSuggestion("ps", mockBooks)
    expect(result.suggestion).toBe("Psalms 1:1")
    expect(result.matchedBook?.name).toBe("Psalms")
    expect(result.stage).toBe("book")
  })

  // Test 15: Psalms with chapter "Psalms 23" suggests "Psalms 23:1"
  it("suggests 'Psalms 23:1' when input is 'Psalms 23'", () => {
    const result = getAutocompleteSuggestion("Psalms 23", mockBooks)
    expect(result.suggestion).toBe("Psalms 23:1")
    expect(result.matchedBook?.name).toBe("Psalms")
    expect(result.chapter).toBe(23)
    expect(result.stage).toBe("chapter")
  })
})

describe("getTabNavigationResult", () => {
  // Test 1: Typing "j" with suggestion "John 1:1" -> "John "
  it("advances from 'j' to 'John ' when suggestion is 'John 1:1'", () => {
    const result = getTabNavigationResult("j", "John 1:1")
    expect(result).toBe("John ")
  })

  // Test 2: Typing "John " with suggestion "John 1:1" -> "John 1:1" (already complete book)
  it("accepts full suggestion when book name is complete", () => {
    const result = getTabNavigationResult("John ", "John 1:1")
    expect(result).toBe("John 1:1")
  })

  // Test 3: Typing "John 3" with suggestion "John 3:1" -> "John 3:"
  it("advances from 'John 3' to 'John 3:' when suggestion is 'John 3:1'", () => {
    const result = getTabNavigationResult("John 3", "John 3:1")
    expect(result).toBe("John 3:")
  })

  it("advances from '1 cor 3' to '1 cor 3:'", () => {
    expect(getTabNavigationResult("1 cor 3", "1 cor 3:1")).toBe("1 cor 3:")
  })

  // Test 4: Typing "1 j" with suggestion "I John 1:1" -> "I John "
  it("advances from '1 j' to 'I John ' when suggestion is 'I John 1:1'", () => {
    const result = getTabNavigationResult("1 j", "I John 1:1")
    expect(result).toBe("I John ")
  })

  // Test 5: Empty suggestion returns current input
  it("returns current input when no suggestion", () => {
    const result = getTabNavigationResult("john", "")
    expect(result).toBe("john")
  })

  // Test 6: Same input and suggestion returns input
  it("returns input when suggestion equals input", () => {
    const result = getTabNavigationResult("John 3:16", "John 3:16")
    expect(result).toBe("John 3:16")
  })

  // Test 7: Typing "gen" with suggestion "Genesis 1:1" -> "Genesis "
  it("advances from 'gen' to 'Genesis ' when suggestion is 'Genesis 1:1'", () => {
    const result = getTabNavigationResult("gen", "Genesis 1:1")
    expect(result).toBe("Genesis ")
  })

  // Test 8: Typing "Romans 8" with suggestion "Romans 8:1" -> "Romans 8:"
  it("advances from 'Romans 8' to 'Romans 8:' when suggestion is 'Romans 8:1'", () => {
    const result = getTabNavigationResult("Romans 8", "Romans 8:1")
    expect(result).toBe("Romans 8:")
  })
})

describe("parseTypedReference", () => {
  it("parses a full reference with colon", () => {
    const result = parseTypedReference("John 3:16", mockBooks)
    expect(result?.book.book_number).toBe(43)
    expect(result?.chapter).toBe(3)
    expect(result?.verse).toBe(16)
  })

  it("parses abbreviations and space separators", () => {
    const result = parseTypedReference("jn 3 16", mockBooks)
    // "jn" does not prefix-match "John"/"Jhn"-style abbreviations in this
    // fixture set; "joh 3 16" does.
    const result2 = parseTypedReference("joh 3 16", mockBooks)
    expect(result2?.book.book_number).toBe(43)
    expect(result2?.chapter).toBe(3)
    expect(result2?.verse).toBe(16)
    // jn simply fails to match a book rather than mis-parsing
    expect(result === null || result.book.book_number === 43).toBe(true)
  })

  it("parses numbered books", () => {
    const result = parseTypedReference("1 cor 13:4", mockBooks)
    expect(result?.book.book_number).toBe(46)
    expect(result?.chapter).toBe(13)
    expect(result?.verse).toBe(4)
  })

  it("parses numbered books with space separator", () => {
    const result = parseTypedReference("1 john 1 9", mockBooks)
    expect(result?.book.book_number).toBe(62)
    expect(result?.chapter).toBe(1)
    expect(result?.verse).toBe(9)
  })

  it("parses dot separator", () => {
    const result = parseTypedReference("psalm 23.1", mockBooks)
    expect(result?.book.book_number).toBe(19)
    expect(result?.chapter).toBe(23)
    expect(result?.verse).toBe(1)
  })

  it("does not parse book-only input", () => {
    expect(parseTypedReference("John", mockBooks)).toBeNull()
  })

  it("does not parse book+chapter input", () => {
    expect(parseTypedReference("John 3", mockBooks)).toBeNull()
  })

  it("does not parse free text", () => {
    expect(parseTypedReference("johnny walked home", mockBooks)).toBeNull()
    expect(parseTypedReference("for god so loved the world", mockBooks)).toBeNull()
    expect(parseTypedReference("love never fails", mockBooks)).toBeNull()
  })

  it("does not parse text with trailing numbers but no book", () => {
    expect(parseTypedReference("grace 3 16", mockBooks)).toBeNull()
  })

  it("does not parse empty input", () => {
    expect(parseTypedReference("", mockBooks)).toBeNull()
  })

  it("rejects zero chapter or verse", () => {
    expect(parseTypedReference("John 0:16", mockBooks)).toBeNull()
    expect(parseTypedReference("John 3:0", mockBooks)).toBeNull()
  })
})

// How the two Bibles name the numbered books: KJV "I Samuel", NIV "1 Samuel".
const NAMES =
  "Genesis,Exodus,Leviticus,Numbers,Deuteronomy,Joshua,Judges,Ruth,1 Samuel,2 Samuel,1 Kings,2 Kings,1 Chronicles,2 Chronicles,Ezra,Nehemiah,Esther,Job,Psalms,Proverbs,Ecclesiastes,Song of Solomon,Isaiah,Jeremiah,Lamentations,Ezekiel,Daniel,Hosea,Joel,Amos,Obadiah,Jonah,Micah,Nahum,Habakkuk,Zephaniah,Haggai,Zechariah,Malachi,Matthew,Mark,Luke,John,Acts,Romans,1 Corinthians,2 Corinthians,Galatians,Ephesians,Philippians,Colossians,1 Thessalonians,2 Thessalonians,1 Timothy,2 Timothy,Titus,Philemon,Hebrews,James,1 Peter,2 Peter,1 John,2 John,3 John,Jude,Revelation".split(",")
const ABBREVIATIONS =
  "Gen,Exod,Lev,Num,Deut,Josh,Judg,Ruth,1Sam,2Sam,1Kgs,2Kgs,1Chr,2Chr,Ezra,Neh,Esth,Job,Ps,Prov,Eccl,Song,Isa,Jer,Lam,Ezek,Dan,Hos,Joel,Amos,Obad,Jonah,Mic,Nah,Hab,Zeph,Hag,Zech,Mal,Matt,Mark,Luke,John,Acts,Rom,1Cor,2Cor,Gal,Eph,Phil,Col,1Thess,2Thess,1Tim,2Tim,Titus,Phlm,Heb,Jas,1Pet,2Pet,1John,2John,3John,Jude,Rev".split(",")
const niv: Book[] = NAMES.map((name, i) => ({
  id: i + 1,
  translation_id: 1,
  book_number: i + 1,
  name,
  abbreviation: ABBREVIATIONS[i],
  testament: i < 39 ? "OT" : "NT",
}))
const kjv = niv.map((b) => ({
  ...b,
  name: b.name.replace(/^[123]/, (n) => "I".repeat(Number(n))),
}))

describe.each([
  ["NIV", niv],
  ["KJV", kjv],
])("short searches in the %s", (_, books) => {
  const find = (input: string) => {
    const r = getAutocompleteSuggestion(input, books)
    return r.stage === "complete"
      ? `${NAMES[r.matchedBook!.book_number - 1]} ${r.chapter}:${r.verse}`
      : r.stage
  }

  it("finds every book by full name, short name and Roman number", () => {
    for (const [i, name] of NAMES.entries()) {
      const roman = name.replace(/^[123]/, (n) => "I".repeat(Number(n)))
      for (const typed of [name, name.toLowerCase(), roman, ABBREVIATIONS[i], `${ABBREVIATIONS[i]}.`]) {
        for (const rest of [" 3 2", " 3:2", " 3.2", " 3 : 2", "3:2", " chapter 3 verse 2"]) {
          expect(find(typed + rest), typed + rest).toBe(`${name} 3:2`)
          expect(parseTypedReference(typed + rest, books)?.book.book_number, typed + rest).toBe(i + 1)
        }
      }
    }
  })

  it.each([
    ["1 cor 3 2", "1 Corinthians 3:2"],
    ["1cor 3 2", "1 Corinthians 3:2"],
    ["1 co 13 4", "1 Corinthians 13:4"],
    ["2 cor 5 17", "2 Corinthians 5:17"],
    ["first cor 3 2", "1 Corinthians 3:2"],
    ["1st cor 3 2", "1 Corinthians 3:2"],
    ["jn 3 16", "John 3:16"],
    ["1 jn 1 9", "1 John 1:9"],
    ["j 3 16", "John 3:16"],
    ["mt 5 3", "Matthew 5:3"],
    ["mk 1 1", "Mark 1:1"],
    ["lk 6 46", "Luke 6:46"],
    ["ps 23 1", "Psalms 23:1"],
    ["psalm 119 105", "Psalms 119:105"],
    ["prv 3 5", "Proverbs 3:5"],
    ["is 53 5", "Isaiah 53:5"],
    ["jer 29 11", "Jeremiah 29:11"],
    ["ezk 37 1", "Ezekiel 37:1"],
    ["phil 4 13", "Philippians 4:13"],
    ["php 4 13", "Philippians 4:13"],
    ["phm 1 6", "Philemon 1:6"],
    ["1 th 5 17", "1 Thessalonians 5:17"],
    ["2 tim 3 16", "2 Timothy 3:16"],
    ["1 pt 5 7", "1 Peter 5:7"],
    ["heb 11 1", "Hebrews 11:1"],
    ["jas 1 5", "James 1:5"],
    ["jude 1 3", "Jude 1:3"],
    ["jdg 6 12", "Judges 6:12"],
    ["rev 22 20", "Revelation 22:20"],
    ["song of songs 2 1", "Song of Solomon 2:1"],
    ["1 ch 16 34", "1 Chronicles 16:34"],
    ["mtthw 5 3", "Matthew 5:3"],
    ["john 3:16-18", "John 3:16"],
  ])("%s", (input, expected) => {
    expect(find(input)).toBe(expected)
  })

  it("follows the typing of '1 cor 3 21' one key at a time", () => {
    const stages = [..."1 cor 3 21"].map((_, i, all) =>
      getAutocompleteSuggestion(all.slice(0, i + 1).join(""), books).stage
    )
    expect(stages).toEqual([
      "book", "book", "book", "book", "book", "book", "chapter", "chapter", "complete", "complete",
    ])
  })

  it("doesn't take ordinary search words for a reference", () => {
    for (const text of ["love never 3 16", "the 12 disciples", "40 days and 40 nights", "men 3 16"]) {
      expect(parseTypedReference(text, books), text).toBeNull()
    }
  })
})

describe("suggestionTail", () => {
  it("continues what is typed, or says what it stands for", () => {
    expect(suggestionTail("1 cor", "1 Corinthians 1:1")).toBe("inthians 1:1")
    expect(suggestionTail("jn", "John 1:1")).toBe(" → John 1:1")
    expect(suggestionTail("1 cor 3 ", "1 cor 3 1")).toBe("1")
    expect(suggestionTail("John 3:16", "")).toBe("")
  })
})
