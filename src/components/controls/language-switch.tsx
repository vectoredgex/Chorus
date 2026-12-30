import { useState } from "react"
import { toast } from "sonner"
import { Button } from "@/components/ui/button"
import { languageOf, switchLanguage, type Language } from "@/lib/language"
import { useSettingsStore, useTranscriptStore } from "@/stores"

const LANGUAGES: { id: Language; label: string }[] = [
  { id: "english", label: "English" },
  { id: "malayalam", label: "Malayalam" },
]

/** The language the preacher speaks: one press changes everything it needs. */
export function LanguageSwitch() {
  const current = useSettingsStore((s) => languageOf(s.sttProvider))
  const [busy, setBusy] = useState(false)

  const pick = async (language: Language, label: string) => {
    if (language === current) return
    setBusy(true)
    const listening = useTranscriptStore.getState().isTranscribing
    try {
      await switchLanguage(language)
      if (listening && useTranscriptStore.getState().isTranscribing) {
        toast.success(`Chorus now listens for ${label}`, {
          description: "It takes a few seconds to get ready.",
          id: "language",
        })
      }
    } finally {
      setBusy(false)
    }
  }

  return (
    <div
      role="group"
      aria-label="Language of the sermon"
      className="flex shrink-0 rounded-md border border-border p-0.5"
    >
      {LANGUAGES.map(({ id, label }) => (
        <Button
          key={id}
          size="xs"
          variant={id === current ? "default" : "ghost"}
          aria-pressed={id === current}
          disabled={busy}
          title={`The pastor speaks ${label}`}
          onClick={() => void pick(id, label)}
        >
          {label}
        </Button>
      ))}
    </div>
  )
}
