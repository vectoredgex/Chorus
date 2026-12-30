import { useEffect } from "react"
import { toast } from "sonner"
import { listen } from "@tauri-apps/api/event"
import { register, unregister } from "@tauri-apps/plugin-global-shortcut"
import { remoteActions } from "@/lib/remote-actions"
import { checkScreens, SCREEN_CHECK_MS } from "@/lib/auto-screen"
import { useBroadcastStore } from "@/stores"

/** These work while another program, such as Zoom, has the keyboard. */
export const HIDE_KEY = "F9"
export const READ_KEY = "F8"

const KEYS: [string, () => void][] = [
  [HIDE_KEY, remoteActions.toggleHidden],
  [READ_KEY, remoteActions.toggleReadAlong],
]

// One step at a time: React mounts twice in development, and the first mount's
// clean-up must not undo the second one's registration.
let keys: Promise<void> = Promise.resolve()

interface OutputReadyPayload {
  outputId?: string
}

/**
 * Re-sync an output window whenever it reports ready — on first load and after
 * any reload. Mounted app-wide rather than in the broadcast dialog, so a
 * projector that reloads while the dialog is closed still gets its content.
 */
export function useBroadcastOutputs(): void {
  useEffect(() => {
    const timeouts: Array<ReturnType<typeof setTimeout>> = []

    const unlistenPromise = listen<OutputReadyPayload>("broadcast:output-ready", (event) => {
      const store = useBroadcastStore.getState()
      const outputId = event.payload?.outputId
      const outputs = outputId
        ? store.outputs.filter((o) => o.id === outputId)
        : store.outputs

      for (const output of outputs) {
        store.syncBroadcastOutputFor(output.id)
        // Deliberately no ndi-config emit here: the output window queries
        // get_ndi_status itself on mount, which is authoritative. Echoing this
        // side's outputStatus would land later and could stop the frame pump of
        // a sender that is actually live.
        // The window reports ready before its first paint settles.
        timeouts.push(
          setTimeout(() => {
            useBroadcastStore.getState().syncBroadcastOutputFor(output.id)
          }, 150)
        )
      }
    })

    return () => {
      for (const id of timeouts) clearTimeout(id)
      void unlistenPromise.then((unlisten) => unlisten())
    }
  }, [])

  useEffect(() => {
    const unlistenPromise = listen("broadcast:screen-missing", () => {
      toast.warning("The TV isn't connected", {
        description: "Verses will show on it again once it is plugged in.",
        duration: 15_000,
        id: "screen-missing",
      })
    })
    return () => void unlistenPromise.then((unlisten) => unlisten())
  }, [])

  // A TV that is plugged in is used by itself.
  useEffect(() => {
    void checkScreens()
    const timer = setInterval(() => void checkScreens(), SCREEN_CHECK_MS)
    return () => clearInterval(timer)
  }, [])

  // A click on the verse itself hides it: with one screen, or a mirrored one,
  // the verse covers the Hide button too.
  useEffect(() => {
    const unlistenPromise = listen("broadcast:hide-verse", () => {
      useBroadcastStore.getState().hideVerse()
    })
    return () => void unlistenPromise.then((unlisten) => unlisten())
  }, [])

  // Switched by what is said: on for "verses 1 to 6", off at the end of them.
  useEffect(() => {
    const unlistenPromise = listen<boolean>("read_along", ({ payload }) => {
      useBroadcastStore.setState({ readAlong: payload })
    })
    return () => void unlistenPromise.then((unlisten) => unlisten())
  }, [])

  useEffect(() => {
    // Unregister first: a reload leaves the keys registered, and registering
    // them again would fail.
    for (const [key, action] of KEYS) {
      keys = keys
        .then(() => unregister(key).catch(() => {}))
        .then(() =>
          register(key, (event) => {
            if (event.state === "Pressed") action()
          })
        )
        .catch((e) => console.warn(`[broadcast] ${key} is taken by another program:`, e))
    }
    return () => {
      for (const [key] of KEYS) keys = keys.then(() => unregister(key)).catch(() => {})
    }
  }, [])
}
