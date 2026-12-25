/**
 * Quick Search Utility Functions
 * Pure functions for Bible reference autocomplete logic
 */

export interface Book {
  id: number
  translation_id: number
  book_number: number
  name: string
  abbreviation: string
  testament: string
}

export interface AutocompleteResult {
  suggestion: string
  matchedBook?: Book
  chapter?: number
  verse?: number
  stage: "book" | "chapter" | "verse" | "complete" | "none"
}

const NUMBERED_BOOK =
  /^(?:([1-3])(?:st|nd|rd)?|(i{1,3})(?=\s)|(first|second|third)(?=\s))\s*(?=[a-z])/

/**
 * One spelling for every way a book name is written: "I Corinthians",
 * "1 Corinthians" and "1Cor." become "1corinthians" and "1cor". Bibles differ
 * in how they number books (KJV "I", NIV "1").
 */
function bookKey(name: string): string {
  return name
    .trim()
    .toLowerCase()
    .replace(NUMBERED_BOOK, (_, digit, roman, word) =>
      String(digit ?? roman?.length ?? ["first", "second", "third"].indexOf(word) + 1)
    )
    .replace(/[^a-z0-9]/g, "")
}

/** Short forms that aren't the start of the book's name, by book number. */
const SHORT_FORMS: Record<number, string> = {
  1: "gn",
  3: "lv",
  4: "nm nb",
  5: "dt",
  6: "jsh",
  7: "jdg jg",
  8: "rt rth",
  9: "1sm",
  10: "2sm",
  11: "1kgs",
  12: "2kgs",
  13: "1cr",
  14: "2cr",
  19: "pss psm pslm",
  20: "prv",
  21: "qoh",
  22: "sos ss songofsongs songs canticles",
  23: "is",
  24: "jr",
  25: "lm",
  26: "ezk",
  27: "dn",
  29: "jl",
  32: "jnh",
  34: "nh",
  36: "zp",
  37: "hg",
  38: "zc",
  39: "ml",
  40: "mt",
  41: "mk mr",
  42: "lk",
  43: "j jo jn jhn",
  45: "rm",
  47: "2cr",
  50: "ph php",
  52: "1ts",
  53: "2ts",
  54: "1tm",
  55: "2tm",
  57: "phm phmn",
  58: "hb",
  59: "jm jms",
  60: "1pt",
  61: "2pt",
  62: "1jn",
  63: "2jn",
  64: "3jn",
  66: "rv revelations",
}

/** Whether the letters of `short` appear in `long` in that order, first one first. */
function isShortened(short: string, long: string): boolean {
  // A numbered book needs its number and first letter to match.
  const fixed = /^\d/.test(short) ? 2 : 1
  if (short.length < fixed + 1 || short.slice(0, fixed) !== long.slice(0, fixed)) return false
  let at = fixed
  for (const letter of short.slice(fixed)) {
    at = long.indexOf(letter, at) + 1
    if (at === 0) return false
  }
  return true
}

/**
 * Find the book for a full name, the start of one, or a short form: "1 cor",
 * "I Corinthians", "jn", "phm". With `guess`, letters left out are fine too
 * ("mtthw").
 */
export function findMatchingBook(
  bookInput: string,
  books: Book[],
  { guess = true }: { guess?: boolean } = {}
): Book | undefined {
  const typed = bookKey(bookInput)
  if (!typed) return undefined
  const names = books.map((book) => ({ book, name: bookKey(book.name) }))
  const match =
    names.find(({ name }) => name === typed) ??
    names.find(({ book }) => SHORT_FORMS[book.book_number]?.split(" ").includes(typed)) ??
    names.find(
      ({ book, name }) =>
        name.startsWith(typed) || bookKey(book.abbreviation).startsWith(typed)
    ) ??
    (guess ? names.find(({ name }) => isShortened(typed, name)) : undefined)
  return match?.book
}

interface ReferenceParts {
  book: string
  chapter?: number
  /** Something that ends the chapter was typed: "John 3:", "John 3 ". */
  separator?: string
  verse?: number
}

/**
 * Split "1 cor 3 2", "1cor3:2", "john chapter 3 verse 16" or "ps 23.1" into its
 * parts. A range ("3:16-18") gives its first verse.
 */
function splitReference(input: string): ReferenceParts | null {
  const match = input
    .trimStart()
    .match(
      /^((?:[1-3]\s*(?:st|nd|rd)?\s*)?[a-z][a-z.\s]*?|[1-3])(?:[\s.]*(\d{1,3})(?:(\s*[:.,-]\s*|\s+(?:verse|vs?)\.?\s*|\s+)(?:(\d{1,3})(?:\s*-\s*\d*)?)?)?)?\s*$/i
    )
  if (!match) return null
  const [, book, chapter, separator, verse] = match
  return {
    book: book.replace(/([a-z][.\s]+)(?:chapter|chap|ch)\.?\s*$/i, "$1"),
    chapter: chapter === undefined ? undefined : parseInt(chapter),
    separator,
    verse: verse === undefined ? undefined : parseInt(verse),
  }
}

/**
 * Parse Bible reference input and return autocomplete suggestion
 */
export function getAutocompleteSuggestion(
  input: string,
  books: Book[]
): AutocompleteResult {
  const parts = splitReference(input)
  const matchedBook = parts ? findMatchingBook(parts.book, books) : undefined
  if (!parts || !matchedBook) return { suggestion: "", stage: "none" }

  const { chapter, separator, verse } = parts
  if (chapter === undefined) {
    return {
      suggestion: `${matchedBook.name} 1:1`,
      matchedBook,
      chapter: 1,
      verse: 1,
      stage: "book",
    }
  }
  if (verse !== undefined) {
    return { suggestion: "", matchedBook, chapter, verse, stage: "complete" }
  }
  if (separator?.trim()) {
    return { suggestion: "", matchedBook, chapter, stage: "verse" }
  }
  return {
    suggestion: separator ? `${input}1` : `${input.trim()}:1`,
    matchedBook,
    chapter,
    verse: 1,
    stage: "chapter",
  }
}

/** What to show in grey after the typed text: the rest of it, or what it stands for. */
export function suggestionTail(input: string, suggestion: string): string {
  if (!suggestion || suggestion === input) return ""
  return suggestion.toLowerCase().startsWith(input.toLowerCase())
    ? suggestion.slice(input.length)
    : ` → ${suggestion}`
}

export interface TypedReference {
  book: Book
  chapter: number
  verse: number
}

/**
 * Parse a fully-typed scripture reference like "John 3:16", "jn 3 16",
 * "1 cor 13:4", or "psalm 23.1".
 *
 * Only complete book+chapter+verse references parse — book-only or
 * book+chapter input returns null (too ambiguous to pin a search result).
 * Free text like "johnny walked" never parses: the trailing numbers are
 * required and the book part must prefix-match a real book.
 */
export function parseTypedReference(
  input: string,
  books: Book[]
): TypedReference | null {
  const { book: typed, chapter, verse } = splitReference(input) ?? {}
  if (!typed || !chapter || !verse) return null

  // This runs on free text too, so only names and known short forms count.
  const book = findMatchingBook(typed, books, { guess: false })
  if (!book) return null

  return { book, chapter, verse }
}

/**
 * Determine what should happen when Tab/Arrow-Right is pressed
 */
export function getTabNavigationResult(
  currentInput: string,
  currentSuggestion: string
): string {
  if (!currentSuggestion || currentSuggestion === currentInput) {
    return currentInput
  }

  const trimmed = currentInput.trim()
  const suggestionTrimmed = currentSuggestion.trim()

  // Extract the full book name from the suggestion
  const bookNameMatch = suggestionTrimmed.match(/^(((?:[IVX]+|[1-3])\s*)?[a-zA-Z\s]+)\s+\d+:\d+$/)

  if (bookNameMatch) {
    const fullBookName = bookNameMatch[1]

    // Check if current input matches the COMPLETE book name
    const currentIsCompleteBookName =
      trimmed === fullBookName + " " || trimmed === fullBookName

    // Check if current input has a chapter number
    const hasChapter =
      new RegExp(`^${fullBookName.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\s+\\d+`, 'i').test(trimmed) &&
      !trimmed.includes(':')

    // Stage 1: Still typing book name -> advance to complete book name
    if (!currentIsCompleteBookName && !hasChapter) {
      return fullBookName + " "
    }

    // Stage 2: Has chapter -> advance to chapter with colon
    if (hasChapter) {
      const chapterMatch = suggestionTrimmed.match(/^(((?:[IVX]+|[1-3])\s*)?[a-zA-Z\s]+\s+\d+):\d+$/)
      if (chapterMatch) {
        return chapterMatch[1] + ":"
      }
    }
  }

  // Default: accept full suggestion
  return currentSuggestion
}
