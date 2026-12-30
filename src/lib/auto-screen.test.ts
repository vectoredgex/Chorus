import { beforeEach, describe, expect, it, vi } from "vitest"

let screens: { index: number; name: string }[] = []
const opened = vi.fn<(output: { monitorIndex: number }) => Promise<boolean>>(async () => true)
const closed = vi.fn<(output: unknown) => Promise<boolean>>(async () => true)

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (command: string) => (command === "other_screens" ? screens : null),
}))
vi.mock("@tauri-apps/api/event", () => ({ emitTo: async () => {}, listen: async () => () => {} }))
vi.mock("sonner", () => ({ toast: { success: vi.fn(), warning: vi.fn(), error: vi.fn() } }))
vi.mock("@/lib/broadcast-output-control", () => ({
  enableOutput: (output: { monitorIndex: number }) => opened(output),
  disableOutput: (output: unknown) => closed(output),
}))

const TV = { index: 1, name: "DISPLAY2" }

async function start() {
  vi.resetModules()
  const { checkScreens, takeScreenNow } = await import("./auto-screen")
  const { useBroadcastStore } = await import("@/stores/broadcast-store")
  const { useSettingsStore } = await import("@/stores/settings-store")
  return { checkScreens, takeScreenNow, live: useBroadcastStore, settings: useSettingsStore }
}

describe("a TV that is plugged in", () => {
  beforeEach(() => {
    screens = []
    opened.mockClear()
    closed.mockClear()
  })

  it("is opened and goes live once, and is closed when it is gone", async () => {
    const { checkScreens, live } = await start()
    await checkScreens()
    expect(opened).not.toHaveBeenCalled()

    screens = [TV]
    await checkScreens()
    await checkScreens()
    expect(opened).toHaveBeenCalledTimes(1)
    expect(opened.mock.calls[0][0].monitorIndex).toBe(1)
    expect(live.getState().isLive).toBe(true)

    screens = []
    await checkScreens()
    expect(closed, "it may only be changing its input").not.toHaveBeenCalled()
    await checkScreens()
    expect(closed).toHaveBeenCalledTimes(1)

    screens = [TV]
    await checkScreens()
    expect(opened).toHaveBeenCalledTimes(2)
    expect(live.getState().isLive).toBe(true)
  })

  it("leaves what was switched by hand", async () => {
    const { checkScreens, live } = await start()
    screens = [TV]
    await checkScreens()
    live.getState().setLive(false)
    await checkScreens()
    expect(live.getState().isLive).toBe(false)
    screens = []
    await checkScreens()
    await checkScreens()
    screens = [TV]
    await checkScreens()
    expect(live.getState().isLive).toBe(false)
  })

  it("is left alone when that is switched off", async () => {
    const { checkScreens, takeScreenNow, live, settings } = await start()
    settings.getState().setAutoScreen(false)
    screens = [TV]
    await checkScreens()
    expect(opened).not.toHaveBeenCalled()
    settings.getState().setAutoScreen(true)
    takeScreenNow()
    await vi.waitFor(() => expect(live.getState().isLive).toBe(true))
  })

  it("prefers the screen picked by hand", async () => {
    const { checkScreens, live } = await start()
    live.getState().updateOutput("main", { monitorIndex: 2 })
    screens = [TV, { index: 2, name: "DISPLAY3" }]
    await checkScreens()
    expect(opened.mock.calls[0][0].monitorIndex).toBe(2)
  })
})
