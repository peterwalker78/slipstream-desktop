//! What a screen says about itself: its make, model and serial number, from the EDID its
//! connector reports.
//!
//! Adapted from smithay-drm-extras' `display_info` (Copyright (c) 2017 Victor Berger and
//! Victoria Brekenfeld, MIT licence), so that libdisplay-info's version is Slipstream's to
//! choose: distributions ship the library's 0.1 to 0.4, and its 0.4 bindings build with any of
//! them.

use libdisplay_info::info::Info;
use smithay::reexports::drm::control::{Device as ControlDevice, connector};

/// The connector's EDID, parsed, or none when it reports none or it can't be read.
pub fn for_connector(device: &impl ControlDevice, connector: connector::Handle) -> Option<Info> {
    let props = device.get_properties(connector).ok()?;
    let (info, value) = props
        .into_iter()
        .filter_map(|(handle, value)| Some((device.get_property(handle).ok()?, value)))
        .find(|(info, _)| info.name().to_str() == Ok("EDID"))?;
    let blob = info.value_type().convert_value(value).as_blob()?;
    let data = device.get_property_blob(blob).ok()?;
    Info::parse_edid(&data).ok()
}
