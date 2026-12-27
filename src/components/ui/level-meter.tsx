import * as React from "react"

import { cn } from "@/lib/utils"
import { litBars } from "@/lib/lit-bars"
import { useAudioStore } from "@/stores/audio-store"

const BAR_COLORS = [
  "bg-confidence-high",
  "bg-confidence-high",
  "bg-confidence-high",
  "bg-confidence-high",
  "bg-confidence-mid",
  "bg-confidence-low",
] as const

function LevelMeter({
  level,
  bars = 4,
  ...props
}: React.ComponentProps<"div"> & {
  level: number
  bars?: number
}) {
  const litCount = litBars(level, bars)

  return <Bars litCount={litCount} bars={bars} {...props} />
}

/**
 * The live sound level. It reads the store itself and only redraws when a bar
 * goes on or off, so the many level updates per second never redraw the panel
 * around it. Don't read `level` from the store in a bigger component: doing
 * that in the top bar made verses show up more than a minute late.
 */
function LiveLevelMeter({ bars = 4 }: { bars?: number }) {
  const litCount = useAudioStore((s) => litBars(s.level.rms, bars))

  return <Bars litCount={litCount} bars={bars} />
}

function Bars({
  className,
  litCount,
  bars,
  ...props
}: React.ComponentProps<"div"> & {
  litCount: number
  bars: number
}) {

  return (
    <div
      data-slot="level-meter"
      className={cn("flex items-end gap-px", className)}
      role="meter"
      aria-valuenow={Math.round((litCount / bars) * 100)}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-label="Microphone level"
      {...props}
    >
      {Array.from({ length: bars }, (_, i) => {
        const active = i < litCount
        const color = BAR_COLORS[Math.min(i, BAR_COLORS.length - 1)]

        return (
          <span
            key={i}
            className={cn(
              "w-0.75 rounded-sm transition-[background-color] duration-75",
              active ? color : "bg-muted-foreground/15"
            )}
            style={{ height: `${6 + i * 2.5}px` }}
          />
        )
      })}
    </div>
  )
}

export { LevelMeter, LiveLevelMeter }
