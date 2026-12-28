import { useEffect } from "react"
import { PanelHeader } from "@/components/ui/panel-header"
import { CanvasVerse } from "@/components/ui/canvas-verse"
import { Switch } from "@/components/ui/switch"
import { cn } from "@/lib/utils"
import { useBroadcastStore, useBibleStore, useSettingsStore } from "@/stores"
import { Button } from "@/components/ui/button"
import { HIDE_KEY, READ_KEY } from "@/hooks/use-broadcast-outputs"
import { remoteActions } from "@/lib/remote-actions"
import { shownVerse } from "@/stores/broadcast-store"
import { resolveBilingual } from "@/lib/bilingual"

export function LiveOutputPanel() {
  const isLive = useBroadcastStore((s) => s.isLive)
  const autoLive = useBroadcastStore((s) => s.autoLive)
  const hidden = useBroadcastStore((s) => s.hiddenAt !== null)
  const readAlong = useBroadcastStore((s) => s.readAlong)
  const malayalam = useSettingsStore((s) => s.sttProvider.startsWith("malayalam"))
  const verseData = useBroadcastStore(shownVerse)
  const themes = useBroadcastStore((s) => s.themes)
  const activeThemeId = useBroadcastStore((s) => s.activeThemeId)
  const activeTranslationId = useBibleStore((s) => s.activeTranslationId)
  const showMalayalam = useSettingsStore((s) => s.showMalayalam)

  const activeTheme = themes.find((t) => t.id === activeThemeId) ?? themes[0]

  // Refetch the live verse when the translation changes so the live output
  // text follows the new translation. Updates the live output only — the
  // preview keeps whatever the operator is browsing.
  useEffect(() => {
    const source = useBroadcastStore.getState().liveSourceVerse
    if (!source) return
    const bible = useBibleStore.getState()
    resolveBilingual(source, bible.translations, bible.activeTranslationId, showMalayalam)
      .then(({ top, render }) => {
        if (useBroadcastStore.getState().liveSourceVerse !== source) return
        useBroadcastStore.getState().setLiveVerse(render, top)
      })
      .catch(() => {})
  }, [activeTranslationId, showMalayalam])

  return (
    <div
      data-slot="live-output-panel"
      className={cn(
        "flex min-h-0 flex-col overflow-hidden rounded-lg border border-border bg-card",
        isLive && "shadow-[inset_0_2px_0_0_rgba(16,185,129,0.3)]"
      )}
    >
      <PanelHeader title="Live display">
        <label
          className="flex items-center gap-2"
          title="When on, detected verses are presented to the live display automatically. Turn off for manual control."
        >
          <span
            className={cn(
              "text-[0.625rem] font-medium uppercase tracking-wider transition-colors",
              autoLive ? "text-foreground" : "text-muted-foreground"
            )}
          >
            Auto
          </span>
          <Switch
            checked={autoLive}
            onCheckedChange={(checked) =>
              useBroadcastStore.getState().setAutoLive(checked)
            }
          />
        </label>
        <label className="ml-2 flex items-center gap-2">
          <span
            className={cn(
              "text-[0.625rem] font-medium uppercase tracking-wider transition-colors",
              isLive ? "text-emerald-400" : "text-muted-foreground"
            )}
          >
            {isLive ? "Live" : "Go live"}
          </span>
          <Switch
            checked={isLive}
            onCheckedChange={(checked) => useBroadcastStore.getState().setLive(checked)}
            className="data-[state=checked]:bg-emerald-500"
          />
        </label>
      </PanelHeader>

      <div
        className={cn(
          "flex min-h-0 flex-1 items-center justify-center p-3 transition-opacity",
          !isLive && "opacity-40"
        )}
      >
        <CanvasVerse theme={activeTheme} verse={verseData} fit />
      </div>

      <div className="flex shrink-0 gap-2 px-3 pb-3">
        {malayalam && (
          <Button
            size="sm"
            variant={readAlong ? "default" : "outline"}
            className="flex-1"
            aria-pressed={readAlong}
            title="Turn on when the pastor reads verse after verse: the next verse shows as he finishes the current one. Turns off by itself at the end of the chapter."
            onClick={remoteActions.toggleReadAlong}
          >
            {readAlong ? "Reading: on" : "Reading"} ({READ_KEY})
          </Button>
        )}
        <Button
          size="sm"
          variant={hidden ? "outline" : "destructive"}
          className="flex-1"
          disabled={!isLive || (!verseData && !hidden)}
          title="Takes the verse off the big screen. Chorus keeps listening, and the next verse shows by itself."
          onClick={remoteActions.toggleHidden}
        >
          {hidden ? "Show again" : "Hide verse"} ({HIDE_KEY})
        </Button>
      </div>
    </div>
  )
}
