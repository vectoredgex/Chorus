import { useRef, useState } from "react"
import { XIcon } from "lucide-react"
import { toast } from "sonner"
import { Input } from "@/components/ui/input"
import { bibleActions } from "@/hooks/use-bible"
import { MOST_CHAPTERS, parsePassages, passageLabel } from "@/lib/passages"
import { useBibleStore } from "@/stores"
import { usePassagesStore } from "@/stores/passages-store"

/**
 * The passages the pastor is going to use, typed in before the service. Chorus
 * then finds them when the book isn't said or was misheard.
 */
export function TodaysPassages() {
  const passages = usePassagesStore((s) => s.passages)
  const [typed, setTyped] = useState("")
  /** What was left in the box because it isn't a passage: said only once. */
  const left = useRef("")

  const add = () => {
    if (!typed.trim() || typed === left.current) return
    const { passages: found, unknown } = parsePassages(typed, useBibleStore.getState().books)
    if (found.length > 0 && !usePassagesStore.getState().add(found)) {
      toast.warning(`At most ${MOST_CHAPTERS} chapters`, {
        description: "Take out a passage first, or type fewer chapters.",
        id: "passages",
      })
      left.current = typed
      return
    }
    left.current = unknown.join(", ")
    setTyped(left.current)
    if (unknown.length > 0) {
      toast.warning(`Not found: ${unknown.join(", ")}`, {
        description: "Type a book and a chapter, for example Gen 6 or 1 cor 13.",
        id: "passages",
      })
    }
  }

  return (
    <div className="flex min-w-0 flex-1 items-center gap-2" data-slot="todays-passages">
      <Input
        value={typed}
        onChange={(e) => setTyped(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") add()
        }}
        onBlur={add}
        aria-label="Today's passages"
        placeholder="Today's passages: Gen 5-7, Heb 11"
        title="Type what the pastor is going to use, then press Enter. Chorus then finds these verses even when the book isn't said or was misheard."
        className="h-7 w-60 shrink-0 text-xs"
      />
      <div className="flex min-w-0 flex-1 gap-1.5 overflow-x-auto">
        {passages.map((passage) => {
          const label = passageLabel(passage)
          return (
            <span
              key={label}
              className="flex shrink-0 items-center rounded-md border border-border bg-muted/40 text-xs"
            >
              <button
                type="button"
                className="py-1 pl-2 hover:text-primary"
                title={`Open ${label} in the Bible list`}
                onClick={() =>
                  bibleActions.navigateToVerse(passage.bookNumber, passage.fromChapter || 1, 1)
                }
              >
                {label}
              </button>
              <button
                type="button"
                className="p-1.5 text-muted-foreground hover:text-foreground"
                aria-label={`Take out ${label}`}
                onClick={() => usePassagesStore.getState().remove(passage)}
              >
                <XIcon className="size-3" />
              </button>
            </span>
          )
        })}
      </div>
    </div>
  )
}
