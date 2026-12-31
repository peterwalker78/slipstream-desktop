//! What a screen says about itself: its make, model and serial number, from the EDID its
//! connector reports, and whether it is a VR headset rather than a screen.
//!
//! Adapted from smithay-drm-extras' `display_info` (Copyright (c) 2024 Bartłomiej Maryńczak,
//! MIT licence), so that libdisplay-info's version is Slipstream's to choose: distributions ship
//! the library's 0.2 to 0.4, and its 0.4 bindings build with each of them.

use libdisplay_info::info::Info;
use smithay::reexports::drm::control::{Device as ControlDevice, connector, property};

/// The connector's EDID, parsed, or none when it reports none or it can't be read.
pub fn for_connector(device: &impl ControlDevice, connector: connector::Handle) -> Option<Info> {
    let (info, value) = property(device, connector, "EDID")?;
    let blob = info.value_type().convert_value(value).as_blob()?;
    let data = device.get_property_blob(blob).ok()?;
    Info::parse_edid(&data).ok()
}

/// Whether the kernel says this isn't a screen for a desktop: a VR headset, which plugs in as a
/// monitor does and is for VR software alone to light. The kernel keeps the list of them.
pub fn is_headset(device: &impl ControlDevice, connector: connector::Handle) -> bool {
    property(device, connector, "non-desktop")
        .and_then(|(info, value)| info.value_type().convert_value(value).as_boolean())
        .unwrap_or(false)
}

/// The connector's property of this name, and what it is set to.
fn property(
    device: &impl ControlDevice,
    connector: connector::Handle,
    name: &str,
) -> Option<(property::Info, property::RawValue)> {
    device
        .get_properties(connector)
        .ok()?
        .into_iter()
        .filter_map(|(handle, value)| Some((device.get_property(handle).ok()?, value)))
        .find(|(info, _)| info.name().to_str() == Ok(name))
}
