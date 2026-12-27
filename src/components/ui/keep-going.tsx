import { Component, type ErrorInfo, type ReactNode } from "react"
import { Button } from "@/components/ui/button"

/** Tries again by itself this often within a minute, then waits for a click. */
const TRIES = 3
const TRY_AGAIN_MS = 1_000

interface Props {
  /** What the operator calls this part of the window. */
  name: string
  children: ReactNode
}

/**
 * Keeps an error in one part of the window from blanking all of it. The part
 * comes back by itself: the transcript panel, for one, is what puts verses on
 * the screen, and nobody may be at the laptop to restart it.
 */
export class KeepGoing extends Component<Props, { failed: boolean }> {
  state = { failed: false }
  private failures: number[] = []
  private timer: ReturnType<typeof setTimeout> | undefined

  static getDerivedStateFromError() {
    return { failed: true }
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error(`[window] "${this.props.name}" had an error:`, error, info.componentStack)
    const now = Date.now()
    this.failures = [...this.failures.filter((t) => now - t < 60_000), now]
    if (this.failures.length <= TRIES) {
      this.timer = setTimeout(this.tryAgain, TRY_AGAIN_MS)
    }
  }

  componentWillUnmount() {
    clearTimeout(this.timer)
  }

  private tryAgain = () => {
    clearTimeout(this.timer)
    this.setState({ failed: false })
  }

  render() {
    if (!this.state.failed) return this.props.children
    return (
      <div className="flex flex-col items-center justify-center gap-2 rounded-lg border border-destructive/40 bg-card p-4 text-center">
        <p className="text-xs text-muted-foreground">
          {this.props.name} had a problem. The rest of Chorus still works.
        </p>
        <Button variant="outline" size="sm" onClick={this.tryAgain}>
          Try again
        </Button>
      </div>
    )
  }
}
