import { invoke } from "@tauri-apps/api/core"
import { defaultEnglish, findMalayalamTranslation, isMalayalam } from "@/lib/bilingual"
import { transcriptionActions } from "@/hooks/use-transcription"
import { useBibleStore } from "@/stores/bible-store"
import { useSettingsStore, type SttProvider } from "@/stores/settings-store"
import { useTranscriptStore } from "@/stores/transcript-store"
import type { Translation } from "@/types"

export type Language = "english" | "malayalam"

/** The best engine for each language. */
export const ENGINES: Record<Language, SttProvider> = {
  english: "parakeet",
  malayalam: "malayalam-combo",
}

export function languageOf(provider: SttProvider): Language {
  return provider.startsWith("malayalam") ? "malayalam" : "english"
}

/** Shows verses from a Bible in the language that is listened to: English
 *  means NIV, or KJV without it. A Bible already in that language stays. */
async function matchBible(language: Language): Promise<void> {
  try {
    const [translations, active] = await Promise.all([
      invoke<Translation[]>("list_translations"),
      invoke<number>("get_active_translation"),
    ])
    const wantMalayalam = language === "malayalam"
    if (isMalayalam(translations.find((t) => t.id === active)) === wantMalayalam) return
    const target = wantMalayalam ? findMalayalamTranslation(translations) : defaultEnglish(translations)
    if (!target) return
    await invoke("set_active_translation", { translationId: target.id })
    useBibleStore.getState().setActiveTranslation(target.id)
  } catch (e) {
    console.error("Failed to match the Bible to the language:", e)
  }
}

/** Listen for another language: its engine, its Bible, and, when Chorus is
 *  listening, a new start so that the change counts at once. */
export async function switchLanguage(language: Language): Promise<void> {
  if (useSettingsStore.getState().sttProvider === ENGINES[language]) return
  useSettingsStore.getState().setSttProvider(ENGINES[language])
  await matchBible(language)
  if (useTranscriptStore.getState().isTranscribing) {
    await transcriptionActions.stop()
    await transcriptionActions.start()
  }
}
