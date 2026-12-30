import { useState } from "react"
import { LiveLevelMeter } from "@/components/ui/level-meter"
import { LiveIndicator } from "@/components/ui/live-indicator"
import { MicIcon, PaletteIcon, CastIcon, SunIcon, MoonIcon } from "lucide-react"
import { Button } from "@/components/ui/button"
import { SettingsDialog } from "@/components/settings-dialog"
import { LanguageSwitch } from "@/components/controls/language-switch"
import { TodaysPassages } from "@/components/controls/todays-passages"
import { ThemeDesigner } from "@/components/broadcast/theme-designer"
import { BroadcastOutputsDialog } from "@/components/broadcast/broadcast-outputs-dialog"
import { useTranscriptStore, useBroadcastStore, useSettingsStore } from "@/stores"
import { languageOf } from "@/lib/language"
import { useTheme } from "@/components/theme-provider"

export function TransportBar() {
  const { theme, setTheme } = useTheme()
  const isTranscribing = useTranscriptStore((s) => s.isTranscribing)
  // Only the Malayalam engine makes use of the passages.
  const malayalam = useSettingsStore((s) => languageOf(s.sttProvider) === "malayalam")
  const [broadcastOpen, setBroadcastOpen] = useState(false)

  return (
    <div
      data-slot="transport-bar"
      className="col-span-4 flex h-14 items-center gap-4 border-b border-border bg-card px-3"
    >
      {/* Left: Logo */}
      <div className="flex shrink-0 items-center gap-3">
        <span className="text-sm font-semibold tracking-tight text-foreground">
          Chorus
        </span>
        <LanguageSwitch />
      </div>

      {/* Middle: what the pastor is going to use today */}
      {malayalam && <TodaysPassages />}

      {/* Right: Audio + Status + Settings */}
      <div className="ml-auto flex shrink-0 items-center gap-3">
        <div className="flex items-center gap-2">
          <MicIcon className="size-3.5 text-muted-foreground" />
          <LiveLevelMeter bars={4} />
        </div>
        <LiveIndicator active={isTranscribing} />
        <Button
          variant="ghost"
          size="icon-sm"
          title="Toggle theme"
          onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
        >
          {theme === "dark" ? (
            <SunIcon className="size-3.5" />
          ) : (
            <MoonIcon className="size-3.5" />
          )}
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          title="Broadcast Settings"
          data-tour="broadcast"
          onClick={() => setBroadcastOpen(true)}
        >
          <CastIcon className="size-3.5" />
        </Button>
        <BroadcastOutputsDialog open={broadcastOpen} onOpenChange={setBroadcastOpen} />
        <Button
          variant="ghost"
          size="icon-sm"
          title="Theme Designer"
          data-tour="theme"
          onClick={() => useBroadcastStore.getState().setDesignerOpen(true)}
        >
          <PaletteIcon className="size-3.5" />
        </Button>
        <ThemeDesigner />
        <SettingsDialog />
      </div>
    </div>
  )
}
