import { invoke } from "@tauri-apps/api/core"
import { toast } from "sonner"
import { disableOutput, enableOutput } from "@/lib/broadcast-output-control"
import { useBroadcastStore } from "@/stores/broadcast-store"
import { useSettingsStore } from "@/stores/settings-store"
import { MAIN_OUTPUT_ID } from "@/types"

/** A screen besides the main one and the one Chorus is on. */
interface OtherScreen {
  index: number
  name: string | null
}

export const SCREEN_CHECK_MS = 3_000
/** A TV that changes its input is gone for a moment. */
const MISSED_CHECKS = 2

/** A TV is plugged in, and what had to be done about it is done. */
let handled = false
let missed = 0
/** Whether this opened the output, so that it also closes it. */
let opened = false
/** "Go live" when the TV was unplugged: someone who switched it off wants it off. */
let liveBefore = true
let busy = false

function mainOutput() {
  return useBroadcastStore.getState().outputs.find((o) => o.id === MAIN_OUTPUT_ID)
}

/**
 * Uses a TV or projector by itself: opens the main output on it and goes live
 * when it is plugged in, and closes the output when it is unplugged. Only the
 * moment of plugging counts, so whatever is switched by hand afterwards stays.
 */
export async function checkScreens(): Promise<void> {
  if (busy) return
  busy = true
  try {
    const screens = await invoke<OtherScreen[] | null>("other_screens")
    if (!screens) return
    if (screens.length === 0) await unplugged()
    else await pluggedIn(screens)
  } catch (e) {
    console.warn("[broadcast] could not look for a TV:", e)
  } finally {
    busy = false
  }
}

async function pluggedIn(screens: OtherScreen[]): Promise<void> {
  missed = 0
  if (handled || !useSettingsStore.getState().autoScreen) return
  const output = mainOutput()
  if (output?.type !== "display") return
  handled = true
  // The one picked by hand, when it is there.
  const screen = screens.find((s) => s.index === output.monitorIndex) ?? screens[0]
  if (screen.index !== output.monitorIndex) {
    useBroadcastStore.getState().updateOutput(output.id, { monitorIndex: screen.index })
  }
  if (!(await enableOutput({ ...output, monitorIndex: screen.index }))) return
  opened = true
  if (!liveBefore) return
  useBroadcastStore.getState().setLive(true)
  toast.success("TV connected", {
    description: "Verses will show on it by themselves.",
    id: "screen-missing",
  })
}

async function unplugged(): Promise<void> {
  if (!handled) return
  missed += 1
  if (missed < MISSED_CHECKS) return
  handled = false
  if (!opened) return
  opened = false
  liveBefore = useBroadcastStore.getState().isLive
  const output = mainOutput()
  if (output) await disableOutput(output)
  toast.warning("The TV isn't connected", {
    description: "Verses will show on it again once it is plugged in.",
    duration: 15_000,
    id: "screen-missing",
  })
}

/** The switch was turned on: use a TV that is plugged in already. */
export function takeScreenNow(): void {
  handled = false
  liveBefore = true
  void checkScreens()
}
