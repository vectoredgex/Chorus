use cpal::traits::{DeviceTrait, HostTrait};

use crate::error::AudioError;
use crate::types::DeviceInfo;

/// Recording what the computer plays works through cpal on Windows only.
const CAN_RECORD_OUTPUT: bool = cfg!(windows);

/// Device id for "whatever output the computer is playing on now".
pub const COMPUTER_SOUND_ID: &str = "computer-sound";
/// Device ids of one particular output start with this, then its name.
const OUTPUT_PREFIX: &str = "computer-sound:";

/// What a saved device id stands for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Source<'a> {
    DefaultInput,
    Input(&'a str),
    DefaultOutput,
    Output(&'a str),
}

impl<'a> Source<'a> {
    pub(crate) fn from_id(id: Option<&'a str>) -> Self {
        match id {
            None | Some("") => Self::DefaultInput,
            Some(COMPUTER_SOUND_ID) => Self::DefaultOutput,
            Some(id) => id
                .strip_prefix(OUTPUT_PREFIX)
                .map_or(Self::Input(id), Self::Output),
        }
    }

    pub(crate) fn is_output(&self) -> bool {
        matches!(self, Self::DefaultOutput | Self::Output(_))
    }
}

/// Name of the output the computer is playing on now.
pub(crate) fn default_output_name() -> Option<String> {
    cpal::default_host()
        .default_output_device()
        .and_then(|d| d.name().ok())
}

/// The outputs whose sound can be recorded, "whatever is playing" first.
fn outputs() -> Vec<DeviceInfo> {
    let Some(default_name) = default_output_name() else {
        return Vec::new();
    };
    let Ok(found) = cpal::default_host().output_devices() else {
        return Vec::new();
    };

    let mut list = Vec::new();
    for device in found {
        // One broken output must not hide the others.
        let (Ok(name), Ok(config)) = (device.name(), device.default_output_config()) else {
            continue;
        };
        let info = DeviceInfo {
            id: format!("{OUTPUT_PREFIX}{name}"),
            sample_rate: config.sample_rate().0,
            channels: config.channels(),
            is_default: false,
            is_output: true,
            name,
        };
        if info.name == default_name {
            list.insert(
                0,
                DeviceInfo {
                    id: COMPUTER_SOUND_ID.to_string(),
                    is_default: true,
                    ..info.clone()
                },
            );
        }
        list.push(info);
    }
    list
}

/// Enumerate all available audio input devices, and on Windows the outputs
/// whose sound can be recorded (`is_output: true`).
/// The default input device is marked with `is_default: true`.
pub fn enumerate_devices() -> Result<Vec<DeviceInfo>, AudioError> {
    let host = cpal::default_host();

    let default_device_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());

    let input_devices = host
        .input_devices()
        .map_err(|e| AudioError::StreamError(format!("Failed to enumerate input devices: {e}")))?;

    let mut devices = Vec::new();

    for device in input_devices {
        let name = device
            .name()
            .unwrap_or_else(|_| "Unknown Device".to_string());

        // One broken microphone must not hide the others.
        let default_config = match device.default_input_config() {
            Ok(config) => config,
            Err(e) => {
                log::warn!("[AUDIO] Leaving out '{name}', it can't be used: {e}");
                continue;
            }
        };

        let is_default = default_device_name
            .as_ref()
            .is_some_and(|dn| dn == &name);

        devices.push(DeviceInfo {
            id: name.clone(),
            name: name.clone(),
            sample_rate: default_config.sample_rate().0,
            channels: default_config.channels(),
            is_default,
            is_output: false,
        });
    }

    if CAN_RECORD_OUTPUT {
        devices.extend(outputs());
    }

    if devices.is_empty() {
        return Err(AudioError::NoInputDevices);
    }

    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_ids_name_the_right_source() {
        assert_eq!(Source::from_id(None), Source::DefaultInput);
        assert_eq!(Source::from_id(Some("")), Source::DefaultInput);
        assert_eq!(Source::from_id(Some("USB Mic")), Source::Input("USB Mic"));
        assert_eq!(
            Source::from_id(Some(COMPUTER_SOUND_ID)),
            Source::DefaultOutput
        );
        let id = format!("{OUTPUT_PREFIX}Speakers: Realtek (R) Audio");
        assert_eq!(
            Source::from_id(Some(&id)),
            Source::Output("Speakers: Realtek (R) Audio")
        );
    }
}
