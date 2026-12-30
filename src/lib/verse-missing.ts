import { toast } from "sonner"
import { bibleActions } from "@/hooks/use-bible"

/** A verse that was clearly named although no Bible has it. */
export interface VerseMissing {
  book_number: number
  book_name: string
  chapter: number
  verse: number
  /** Null when the book has no such chapter. */
  last_verse: number | null
  last_chapter: number
}

const ID = "verse-missing"

function count(n: number, what: string): string {
  return `${n} ${what}${n === 1 ? "" : "s"}`
}

export function verseMissingText(m: VerseMissing): { title: string; description: string } {
  const chapter = `${m.book_name} ${m.chapter}`
  return m.last_verse === null
    ? {
        title: `${chapter} doesn't exist`,
        description: `${m.book_name} has ${count(m.last_chapter, "chapter")}.`,
      }
    : {
        title: `${chapter}:${m.verse} doesn't exist`,
        description: `${chapter} has ${count(m.last_verse, "verse")}.`,
      }
}

/** A small note for the operator only: the big screen stays as it is. */
export function showVerseMissing(m: VerseMissing): void {
  const { title, description } = verseMissingText(m)
  const chapter = m.last_verse === null ? m.last_chapter : m.chapter
  toast.warning(title, {
    description,
    id: ID,
    duration: 10_000,
    richColors: true,
    action: {
      label: `Open ${m.book_name} ${chapter}`,
      onClick: () => bibleActions.navigateToVerse(m.book_number, chapter, 1),
    },
  })
}

export function hideVerseMissing(): void {
  toast.dismiss(ID)
}
