/** How many of `bars` light up for a sound level (RMS, 0 to 1). */
export function litBars(level: number, bars: number): number {
  const scaled = Math.min(level / 0.25, 1)
  return Math.round(Math.pow(scaled, 0.4) * bars)
}
