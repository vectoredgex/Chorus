use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, Host, SampleFormat, Stream, StreamConfig};
use crossbeam_channel::Sender;

use crate::device::{self, Source};
use crate::error::AudioError;
use crate::resample::Resampler;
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

    let mut converter = Converter::new(
        source_channels,
        mixed_channels,
        source_sample_rate,
        target_sample_rate,
        gain,
    );
    let mut send = move |samples: &mut dyn Iterator<Item = f32>| {
        let samples = converter.convert(samples);
        if samples.is_empty() {
            return;
        }
        #[expect(clippy::cast_possible_truncation, reason = "milliseconds since 1970 fit in u64")]
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        // Never wait here: this is the sound card's own thread.
        let _ = sender.try_send(AudioFrame { samples, timestamp_ms });
    };

    let stream = match sample_format {
        SampleFormat::I16 => device.build_input_stream(
            &stream_config,
            move |data: &[i16], _: &cpal::InputCallbackInfo| {
                send(&mut data.iter().map(|&s| f32::from(s) / 32_768.0));
            },
            make_err_fn(),
            None,
        ),
        SampleFormat::F32 => device.build_input_stream(
            &stream_config,
            move |data: &[f32], _: &cpal::InputCallbackInfo| send(&mut data.iter().copied()),
            make_err_fn(),
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            &stream_config,
            move |data: &[u16], _: &cpal::InputCallbackInfo| {
                send(&mut data.iter().map(|&s| (f32::from(s) - 32_768.0) / 32_768.0));
            },
            make_err_fn(),
            None,
        ),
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

/// Turns a device's sound into mono 16-bit sound at the rate the engines take.
struct Converter {
    channels: usize,
    /// How many of the channels carry sound.
    mixed: usize,
    gain: f32,
    /// `None` when the device already has the right rate.
    resampler: Option<Resampler>,
    /// Samples of a frame whose other channels have not arrived yet.
    partial_frame: Vec<f32>,
}

impl Converter {
    fn new(channels: usize, mixed: usize, from_rate: u32, to_rate: u32, gain: f32) -> Self {
        Self {
            channels: channels.max(1),
            mixed: mixed.max(1),
            gain,
            resampler: (from_rate != to_rate).then(|| Resampler::new(from_rate, to_rate)),
            partial_frame: Vec::new(),
        }
    }

    #[expect(clippy::cast_precision_loss, reason = "a handful of channels")]
    #[expect(clippy::cast_possible_truncation, reason = "clamped to the 16-bit range")]
    fn convert(&mut self, samples: &mut dyn Iterator<Item = f32>) -> Vec<i16> {
        let mut mono = Vec::new();
        for sample in samples {
            self.partial_frame.push(sample);
            if self.partial_frame.len() == self.channels {
                let sum: f32 = self.partial_frame.iter().take(self.mixed).sum();
                mono.push(sum / self.mixed as f32 * self.gain);
                self.partial_frame.clear();
            }
        }
        let sound = match &mut self.resampler {
            Some(r) => r.process(&mono),
            None => mono,
        };
        sound
            .into_iter()
            .map(|s| (s * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surround_output_keeps_the_front_channels_at_full_volume() {
        let mut c = Converter::new(6, 2, 16_000, 16_000, 1.0);
        let surround = [1000.0, 3000.0, 0.0, 0.0, 0.0, 0.0].map(|s| s / 32_768.0);
        assert_eq!(c.convert(&mut surround.into_iter()), vec![2000]);
    }

    #[test]
    fn too_much_gain_clips_instead_of_wrapping() {
        let mut c = Converter::new(1, 1, 16_000, 16_000, 2.0);
        assert_eq!(c.convert(&mut [0.9, -0.9, 0.25].into_iter()), vec![32_767, -32_768, 16_384]);
    }

    #[test]
    fn ten_milliseconds_in_give_ten_milliseconds_out() {
        let mut c = Converter::new(2, 2, 48_000, 16_000, 1.0);
        let piece = [0.5_f32; 960];
        let _ = c.convert(&mut piece.into_iter());
        let out = c.convert(&mut piece.into_iter());
        assert_eq!(out.len(), 160);
        assert!(out.iter().all(|&s| (16_350..=16_420).contains(&s)), "{out:?}");
    }
}
