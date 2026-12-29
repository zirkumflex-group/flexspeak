//! The computer's microphones and speakers: listed, found again by name, and why one can't open.

use std::fmt;

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{Device, SupportedStreamConfig};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeviceChoice {
    pub id: String,
    pub name: String,
}

impl fmt::Display for DeviceChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Devices {
    pub inputs: Vec<DeviceChoice>,
    pub outputs: Vec<DeviceChoice>,
    pub input: Option<DeviceChoice>,
    pub output: Option<DeviceChoice>,
}

fn choice(device: &Device) -> Result<DeviceChoice> {
    Ok(DeviceChoice {
        id: device.id()?.to_string(),
        name: device.description()?.name().to_owned(),
    })
}

pub fn devices() -> Result<Devices> {
    let host = cpal::default_host();
    Ok(Devices {
        inputs: host
            .input_devices()?
            .filter_map(|d| choice(&d).ok())
            .collect(),
        outputs: host
            .output_devices()?
            .filter_map(|d| choice(&d).ok())
            .collect(),
        input: host.default_input_device().and_then(|d| choice(&d).ok()),
        output: host.default_output_device().and_then(|d| choice(&d).ok()),
    })
}

/// The chosen device in a list: the one with its id, else the first with its name. Windows can
/// give a device a new id and keep its name (a driver update, another USB port).
pub fn find_choice<'a>(
    devices: &'a [DeviceChoice],
    id: &str,
    name: Option<&str>,
) -> Option<&'a DeviceChoice> {
    devices.iter().find(|device| device.id == id).or_else(|| {
        let name = name.filter(|name| !name.is_empty())?;
        devices.iter().find(|device| device.name == name)
    })
}

/// A saved choice among the devices there now: by id, else by name. One that isn't plugged in
/// stays chosen, so a session can start while the audio hub stands in for it until it's back;
/// `unnamed` names it when it was saved without a name. With nothing saved, `default`.
pub fn restore_choice(
    devices: &[DeviceChoice],
    id: Option<&str>,
    name: Option<&str>,
    default: Option<&DeviceChoice>,
    unnamed: &str,
) -> Option<DeviceChoice> {
    let Some(id) = id else {
        return default.cloned();
    };
    Some(find_choice(devices, id, name).cloned().unwrap_or_else(|| {
        DeviceChoice {
            id: id.to_owned(),
            name: name
                .filter(|name| !name.is_empty())
                .unwrap_or(unnamed)
                .to_owned(),
        }
    }))
}

/// The system's device for a choice, found by id, else by name (`find_choice`).
fn locate(selected: &DeviceChoice, input: bool) -> Result<Option<Device>> {
    let host = cpal::default_host();
    let devices: Vec<Device> = if input {
        host.input_devices()?.collect()
    } else {
        host.output_devices()?.collect()
    };
    let by_id = devices
        .iter()
        .position(|d| d.id().is_ok_and(|id| id.to_string() == selected.id));
    // Names are read only when the id is gone: each one asks the driver.
    let found = by_id.or_else(|| {
        if selected.name.is_empty() {
            return None;
        }
        devices.iter().position(|d| {
            d.description()
                .is_ok_and(|description| description.name() == selected.name)
        })
    });
    Ok(found.map(|index| devices.into_iter().nth(index).expect("found in the list")))
}

/// The device a choice means now: the chosen one while it's plugged in, else the system's
/// default, which is also what choosing none means. `None` with nothing connected.
pub(crate) fn stand_in(selected: Option<&DeviceChoice>, input: bool) -> Option<DeviceChoice> {
    if let Some(selected) = selected
        && locate(selected, input).ok()?.is_some()
    {
        return Some(selected.clone());
    }
    let host = cpal::default_host();
    let default = if input {
        host.default_input_device()
    } else {
        host.default_output_device()
    };
    default.and_then(|d| choice(&d).ok())
}

/// An error in plain words that say what to do about it, for the window. The system's own words
/// are for the log.
#[derive(Debug)]
pub struct Advice(pub &'static str);

impl fmt::Display for Advice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Advice {}

/// What to do about an error, where it says so.
pub fn advice(error: &anyhow::Error) -> Option<&'static str> {
    error.downcast_ref::<Advice>().map(|advice| advice.0)
}

/// Whether the system keeps the device from Flexspeak, as Windows' privacy settings can.
pub fn denied(error: &anyhow::Error) -> bool {
    /// `E_ACCESSDENIED`, which CPAL has no kind for.
    const ACCESS_DENIED: &str = "(os error -2147024891)";
    error.downcast_ref::<cpal::Error>().is_some_and(|error| {
        error.kind() == cpal::ErrorKind::PermissionDenied
            || cfg!(windows) && error.to_string().contains(ACCESS_DENIED)
    })
}

pub(crate) fn find_device(selected: &DeviceChoice, input: bool) -> Result<Device> {
    locate(selected, input)?
        .with_context(|| format!("Device '{}' is no longer available", selected.name))
}

pub(super) fn config(device: &Device, input: bool) -> Result<SupportedStreamConfig> {
    // Preserve the hardware's current rate; changing a shared CoreAudio clock
    // can invalidate another stream. Conversion to/from Opus stays in software.
    if input {
        device.default_input_config()
    } else {
        device.default_output_config()
    }
    .map_err(Into::into)
}
