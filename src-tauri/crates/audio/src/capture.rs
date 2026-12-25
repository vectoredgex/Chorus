use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, Host, SampleFormat, Stream, StreamConfig};
use crossbeam_channel::Sender;

use crate::device::{self, Source};
use crate::error::AudioError;
use crate::types::{AudioConfig, AudioFrame};

/// Holds a live audio capture stream.
/// Dropping this struct (or calling `stop`) will end the capture.
pub struct AudioCapture {
    stream: Stream,
    /// Silence played on the output being recorded, see [`play_silence`].
    keep_alive: Option<Stream>,
    /// Name of the output being recorded, when it is "whatever Windows plays on".
    follows_output: Option<String>,
}

impl std::fmt::Debug for AudioCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioCapture").finish_non_exhaustive()
    }
}

impl AudioCapture {
    /// Stop the audio capture, consuming the struct.
    pub fn stop(self) {
        drop(self.stream);
        drop(self.keep_alive);
    }

    /// True when the computer's sound now goes to another output than the one
    /// being recorded, e.g. after plugging in a TV. The caller should rebuild.
    pub fn output_moved(&self) -> bool {
        self.follows_output.as_ref().is_some_and(|recording| {
            device::default_output_name().is_some_and(|now| now != *recording)
        })
    }
}

/// Start capturing audio from the given device (or default) and send frames
/// through the provided crossbeam sender.
///
/// Audio is converted to mono 16-bit PCM at 16 kHz, with the specified gain
/// applied.
///
/// `device_lost` is an out-parameter the caller passes in: it is set to `true`
/// when cpal's stream-error callback fires (typically because the OS device
/// vanished). The caller's watchdog loop polls this to know when to drop the
/// `AudioCapture` and rebuild it once the device returns.
///
/// When `config.device_id` names a device that isn't currently enumerable,
/// this returns `AudioError::DeviceNotFound` rather than silently falling back
/// to the system default — the watchdog should retry instead of switching to
/// the laptop mic. With `device_id` unset (`None` or empty) the system default
/// is used as before. An id made by [`Source`] for an output records what the
/// computer is playing (Windows only).
#[expect(clippy::too_many_lines, reason = "audio setup is inherently sequential with many format branches")]
#[expect(clippy::needless_pass_by_value, reason = "config fields are read and sender is cloned into closures")]
pub fn start(
    config: AudioConfig,
    sender: Sender<AudioFrame>,
    device_lost: Arc<AtomicBool>,
) -> Result<AudioCapture, AudioError> {
    let host = cpal::default_host();

    // Select the device
    log::info!("[AUDIO] Requested device_id: {:?}", config.device_id);

    let source = Source::from_id(config.device_id.as_deref());
    let device = find_device(&host, &source)?;

    // An output has no input format of its own: it is recorded as it is played.
    let supported_config = if source.is_output() {
        device.default_output_config()
    } else {
        device.default_input_config()
    }
    .map_err(|e| AudioError::StreamError(format!("Failed to get default config: {e}")))?;

    let source_sample_rate = supported_config.sample_rate().0;
    let source_channels = supported_config.channels() as usize;
    // Speech is played on the first two channels (front left and right). On a
    // surround output, averaging in the empty ones would only make it quieter.
    let mixed_channels = if source.is_output() {
        source_channels.min(2)
    } else {
        source_channels
    };
    let sample_format = supported_config.sample_format();

    let target_sample_rate: u32 = 16_000;
    let gain = config.gain;

    let stream_config: StreamConfig = supported_config.into();

    // Build a fresh err callback per match arm. cpal takes the callback by
    // value, and our closure captures `Arc<AtomicBool>` so each arm needs
    // its own clone.
    let make_err_fn = || {
        let device_lost = device_lost.clone();
        move |err: cpal::StreamError| {
            log::error!("Audio stream error: {err}");
            device_lost.store(true, Ordering::SeqCst);
        }
    };

    let stream = match sample_format {
        SampleFormat::I16 => {
            let sender = sender.clone();
            device.build_input_stream(
                &stream_config,
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    process_and_send(
                        data,
                        source_channels,
                        mixed_channels,
                        source_sample_rate,
                        target_sample_rate,
                        gain,
                        &sender,
                    );
                },
                make_err_fn(),
                None,
            )
        }
        SampleFormat::F32 => {
            let sender = sender.clone();
            device.build_input_stream(
                &stream_config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    // Convert f32 -> i16
                    #[expect(clippy::cast_possible_truncation, reason = "clamped f32 to i16 range is intentional for audio conversion")]
                    let i16_data: Vec<i16> = data
                        .iter()
                        .map(|&s| {
                            let clamped = s.clamp(-1.0, 1.0);
                            (clamped * f32::from(i16::MAX)) as i16
                        })
                        .collect();
                    process_and_send(
                        &i16_data,
                        source_channels,
                        mixed_channels,
                        source_sample_rate,
                        target_sample_rate,
                        gain,
                        &sender,
                    );
                },
                make_err_fn(),
                None,
            )
        }
        SampleFormat::U16 => {
            let sender = sender.clone();
            device.build_input_stream(
                &stream_config,
                move |data: &[u16], _: &cpal::InputCallbackInfo| {
                    // Convert u16 -> i16 (u16 midpoint is 32768)
                    #[expect(clippy::cast_possible_truncation, reason = "u16-to-i16 offset conversion is intentional for audio")]
                    let i16_data: Vec<i16> = data
                        .iter()
                        .map(|&s| (i32::from(s) - 32768) as i16)
                        .collect();
                    process_and_send(
                        &i16_data,
                        source_channels,
                        mixed_channels,
                        source_sample_rate,
                        target_sample_rate,
                        gain,
                        &sender,
                    );
                },
                make_err_fn(),
                None,
            )
        }
        _ => {
            return Err(AudioError::StreamError(format!(
                "Unsupported sample format: {sample_format:?}"
            )));
        }
    }
    .map_err(|e| AudioError::StreamError(format!("Failed to build input stream: {e}")))?;

    let keep_alive = if source.is_output() {
        play_silence(&device, &stream_config, sample_format)
    } else {
        None
    };

    stream
        .play()
        .map_err(|e| AudioError::StreamError(format!("Failed to start stream: {e}")))?;

    let follows_output = match source {
        Source::DefaultOutput => device.name().ok(),
        _ => None,
    };

    Ok(AudioCapture {
        stream,
        keep_alive,
        follows_output,
    })
}

/// Find the microphone or output to record.
fn find_device(host: &Host, source: &Source<'_>) -> Result<Device, AudioError> {
    let (devices, wanted) = match source {
        Source::DefaultInput => {
            let d = host
                .default_input_device()
                .ok_or(AudioError::NoInputDevices)?;
            log::info!(
                "[AUDIO] Using default device: '{}'",
                d.name().unwrap_or_default()
            );
            return Ok(d);
        }
        Source::DefaultOutput => {
            let d = host
                .default_output_device()
                .ok_or_else(|| AudioError::DeviceNotFound("computer sound".into()))?;
            log::info!(
                "[AUDIO] Recording the computer's sound from: '{}'",
                d.name().unwrap_or_default()
            );
            return Ok(d);
        }
        Source::Input(name) => (host.input_devices(), *name),
        Source::Output(name) => (host.output_devices(), *name),
    };

    let devices =
        devices.map_err(|e| AudioError::StreamError(format!("Failed to enumerate devices: {e}")))?;
    for d in devices {
        if let Ok(name) = d.name() {
            log::info!("[AUDIO]   Available device: '{name}'");
            if name == wanted {
                log::info!("[AUDIO] Using requested device: '{name}'");
                return Ok(d);
            }
        }
    }
    log::warn!("[AUDIO] Device '{wanted}' not currently available — caller should wait or change selection.");
    Err(AudioError::DeviceNotFound(wanted.to_string()))
}

/// Play silence on the output being recorded.
///
/// Windows hands over no sound at all while nothing is playing. Without this,
/// every quiet moment would look like a lost device, and the end of a sentence
/// would never be noticed. Recording still works if it can't be started.
fn play_silence(device: &Device, config: &StreamConfig, format: SampleFormat) -> Option<Stream> {
    let on_error = |e: cpal::StreamError| log::warn!("[AUDIO] Silent output stopped: {e}");
    let stream = device
        .build_output_stream_raw(
            config,
            format,
            move |data: &mut cpal::Data, _: &cpal::OutputCallbackInfo| {
                // Silence is the middle of the range for unsigned samples.
                if let Some(samples) = data.as_slice_mut::<u16>() {
                    samples.fill(u16::MAX / 2 + 1);
                } else {
                    data.bytes_mut().fill(0);
                }
            },
            on_error,
            None,
        )
        .map_err(|e| e.to_string())
        .and_then(|s| s.play().map(|()| s).map_err(|e| e.to_string()));
    match stream {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!("[AUDIO] Could not play silence while recording: {e}");
            None
        }
    }
}

/// Downmix to mono, apply gain, resample to target rate, and send as `AudioFrame`.
#[expect(clippy::cast_possible_truncation, reason = "audio sample conversions are intentionally truncating")]
#[expect(clippy::cast_possible_wrap, reason = "channel count fits in i32")]
fn process_and_send(
    samples: &[i16],
    source_channels: usize,
    mixed_channels: usize,
    source_rate: u32,
    target_rate: u32,
    gain: f32,
    sender: &Sender<AudioFrame>,
) {
    if samples.is_empty() {
        return;
    }

    // Step 1: Downmix to mono by averaging the channels that carry sound
    let mono: Vec<i16> = samples
        .chunks(source_channels)
        .map(|frame| {
            let sum: i32 = frame
                .iter()
                .take(mixed_channels)
                .map(|&s| i32::from(s))
                .sum();
            (sum / mixed_channels as i32) as i16
        })
        .collect();

    // Step 2: Apply gain
    let gained: Vec<i16> = mono
        .iter()
        .map(|&s| {
            let amplified = (f32::from(s) * gain) as i32;
            amplified.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
        })
        .collect();

    // Step 3: Resample to target rate (simple linear interpolation)
    let resampled = if source_rate == target_rate {
        gained
    } else {
        resample(&gained, source_rate, target_rate)
    };

    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let frame = AudioFrame {
        samples: resampled,
        timestamp_ms,
    };

    // Best-effort send; if the receiver is gone, just drop the frame.
    let _ = sender.try_send(frame);
}

/// Simple linear-interpolation resampler.
#[expect(clippy::cast_possible_truncation, reason = "resampling math intentionally truncates to i16/usize")]
#[expect(clippy::cast_precision_loss, reason = "sample indices and rates fit comfortably in f64")]
#[expect(clippy::cast_sign_loss, reason = "output_len is always non-negative")]
fn resample(input: &[i16], from_rate: u32, to_rate: u32) -> Vec<i16> {
    if input.is_empty() {
        return Vec::new();
    }

    let ratio = f64::from(from_rate) / f64::from(to_rate);
    let output_len = ((input.len() as f64) / ratio).ceil() as usize;
    let mut output = Vec::with_capacity(output_len);

    for i in 0..output_len {
        let src_pos = i as f64 * ratio;
        let idx = src_pos as usize;
        let frac = src_pos - idx as f64;

        let sample = if idx + 1 < input.len() {
            let a = f64::from(input[idx]);
            let b = f64::from(input[idx + 1]);
            (a + (b - a) * frac) as i16
        } else {
            input[input.len() - 1]
        };

        output.push(sample);
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surround_output_keeps_the_front_channels_at_full_volume() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let surround = [1000, 3000, 0, 0, 0, 0];
        process_and_send(&surround, 6, 2, 16_000, 16_000, 1.0, &tx);
        assert_eq!(rx.recv().unwrap().samples, vec![2000]);
    }
}
