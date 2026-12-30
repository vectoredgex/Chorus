import { describe, expect, it } from "vitest"
import { parsePassages, passageChapters, passageLabel } from "./passages"
import type { Book } from "./quick-search"

const NAMES = `Genesis,Exodus,Leviticus,Numbers,Deuteronomy,Joshua,Judges,Ruth,1 Samuel,2 Samuel,1 Kings,2 Kings,1 Chronicles,2 Chronicles,Ezra,Nehemiah,Esther,Job,Psalms,Proverbs,Ecclesiastes,Song of Solomon,Isaiah,Jeremiah,Lamentations,Ezekiel,Daniel,Hosea,Joel,Amos,Obadiah,Jonah,Micah,Nahum,Habakkuk,Zephaniah,Haggai,Zechariah,Malachi,Matthew,Mark,Luke,John,Acts,Romans,1 Corinthians,2 Corinthians,Galatians,Ephesians,Philippians,Colossians,1 Thessalonians,2 Thessalonians,1 Timothy,2 Timothy,Titus,Philemon,Hebrews,James,1 Peter,2 Peter,1 John,2 John,3 John,Jude,Revelation`.split(
  ","
)
const books: Book[] = NAMES.map((name, i) => ({
  id: i + 1,
  translation_id: 1,
  book_number: i + 1,
  name,
  abbreviation: name.slice(0, 3),
  testament: "",
}))

const labels = (input: string) => parsePassages(input, books).passages.map(passageLabel)

describe("parsePassages", () => {
  it.each([
    ["Gen 5-7, Heb 11:7", ["Genesis 5–7", "Hebrews 11"]],
    ["gen 5 to 7; 1 cor 13", ["Genesis 5–7", "1 Corinthians 13"]],
    ["Gen 5, 6, 9", ["Genesis 5", "Genesis 6", "Genesis 9"]],
    ["John 3:16, 18, 4:1", ["John 3", "John 4"]],
    ["John 3:16-18", ["John 3"]],
    ["Gen 5:1-6:8", ["Genesis 5–6"]],
    ["psalm chapter 23 verse 1", ["Psalms 23"]],
    ["ps 23 and rom 8", ["Psalms 23", "Romans 8"]],
    ["1cor3 2", ["1 Corinthians 3"]],
    ["Ruth", ["Ruth"]],
    ["2 tim 3:16\nJude 6, 7", ["2 Timothy 3", "Jude 1"]],
    ["", []],
  ])("reads %j", (input, expected) => {
    const { unknown } = parsePassages(input, books)
    expect(unknown).toEqual([])
    expect(labels(input)).toEqual(expected)
  })

  it("gives back what it can't read", () => {
    expect(parsePassages("Gen 60, xyz 3, 5, Heb 11", books)).toMatchObject({
      unknown: ["Gen 60", "xyz 3"],
      passages: [{ bookName: "Genesis", fromChapter: 5 }, { bookName: "Hebrews", fromChapter: 11 }],
    })
    expect(parsePassages("7, 8", books).unknown).toEqual(["7", "8"])
    expect(parsePassages("Gen 7-5", books).unknown).toEqual(["Gen 7-5"])
  })

  it("lists every chapter once for the backend", () => {
    const { passages } = parsePassages("Gen 5-7, Gen 6, Ruth", books)
    expect(passageChapters(passages)).toEqual([[1, 5], [1, 6], [1, 7], [8, 0]])
  })
})
