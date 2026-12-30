import { findMatchingBook, type Book } from "@/lib/quick-search"

/** A passage the preacher is going to use. Chapter 0 stands for the whole book. */
export interface PlannedPassage {
  bookNumber: number
  bookName: string
  fromChapter: number
  toChapter: number
}

/** The backend listens for this many chapters at most (`MOST_PLANNED`). */
export const MOST_CHAPTERS = 12

/** How many chapters each book has, Genesis first. */
const CHAPTERS = [
  50, 40, 27, 36, 34, 24, 21, 4, 31, 24, 22, 25, 29, 36, 10, 13, 10, 42, 150, 31, 12, 8, 66, 52, 5,
  48, 12, 14, 3, 9, 1, 4, 7, 3, 3, 3, 2, 14, 4, 28, 16, 24, 21, 28, 16, 16, 13, 6, 6, 4, 4, 5, 3, 6,
  4, 3, 1, 13, 5, 5, 3, 5, 1, 1, 1, 22,
]

const PART =
  /^((?:[1-3]\s*(?:st|nd|rd)?\s*)?[a-z][a-z.\s]*?)?[\s.]*(?:(\d{1,3})(?:\s*([:.\s])\s*(\d{1,3}))?(?:\s*-\s*(\d{1,3})(?:\s*[:.]\s*(\d{1,3}))?)?)?$/i

/**
 * Reads what is typed before the service: "Gen 5-7, Heb 11:7, ps 23". A number
 * on its own is another chapter of the book before it, or another verse when
 * that one had a verse ("John 3:16, 18"). What can't be read comes back in
 * `unknown`, as typed.
 */
export function parsePassages(
  input: string,
  books: Book[]
): { passages: PlannedPassage[]; unknown: string[] } {
  const passages: PlannedPassage[] = []
  const unknown: string[] = []
  let book: Book | undefined
  let hadVerse = false

  for (const typed of input.split(/[,;\n]|\s(?:and|&)\s/i)) {
    const part = typed.trim()
    if (!part) continue
    const plain = part
      .replace(/\s*(?:–|—|\bto\b)\s*/gi, "-")
      .replace(/([a-z][.\s]+)(?:chapters?|chap|ch)\b\.?/gi, "$1")
      .replace(/(\d)\s*(?:verses?|vs?)\b\.?\s*(\d)/gi, "$1:$2")
    const match = plain.match(PART)
    const named = match?.[1] ? findMatchingBook(match[1], books) : undefined
    if (!match || (match[1] && !named) || (!match[1] && !book)) {
      unknown.push(part)
      continue
    }
    const [, , first, , verse, last, lastVerse] = match
    if (!named && hadVerse && verse === undefined) continue
    if (named) book = named
    const current = book as Book
    const most = CHAPTERS[current.book_number - 1]

    let from = first === undefined ? 0 : parseInt(first)
    // "John 3:16-18" ends in a verse, "Gen 5:1-6:8" in a chapter.
    let to = last !== undefined && (verse === undefined || lastVerse !== undefined) ? parseInt(last) : from
    if (most === 1 && first !== undefined) {
      // "Jude 6" is a verse.
      from = 1
      to = 1
    }
    if (first !== undefined && (from < 1 || to < from || to > most)) {
      unknown.push(part)
      continue
    }
    hadVerse = verse !== undefined || (most === 1 && first !== undefined)
    passages.push({
      bookNumber: current.book_number,
      bookName: current.name,
      fromChapter: from,
      toChapter: to,
    })
  }
  return { passages, unknown }
}

export function passageLabel({ bookName, fromChapter, toChapter }: PlannedPassage): string {
  if (fromChapter === 0) return bookName
  return `${bookName} ${fromChapter}${toChapter > fromChapter ? `–${toChapter}` : ""}`
}

/** Every chapter meant, as (book, chapter), each once. */
export function passageChapters(passages: PlannedPassage[]): [number, number][] {
  const seen = new Set<string>()
  const chapters: [number, number][] = []
  for (const { bookNumber, fromChapter, toChapter } of passages) {
    for (let chapter = fromChapter; chapter <= toChapter; chapter++) {
      const key = `${bookNumber}:${chapter}`
      if (seen.has(key)) continue
      seen.add(key)
      chapters.push([bookNumber, chapter])
    }
  }
  return chapters
}
