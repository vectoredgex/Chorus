export interface DeviceInfo {
  id: string
  name: string
  sample_rate: number
  channels: number
  is_default: boolean
  /** An output (speakers, TV) whose sound is recorded, not a microphone. */
  is_output: boolean
}

/** Ids of outputs start like this, see `Source` in crates/audio/src/device.rs. */
export function isComputerSound(deviceId: string | null): boolean {
  return deviceId?.startsWith("computer-sound") ?? false
}

export interface AudioLevel {
  rms: number
  peak: number
}

export interface AudioConfig {
  device_id: string | null
  sample_rate: number
  gain: number
}
