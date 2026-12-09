//! Colour spaces whose numbers can be read as device colours.
//!
//! Colour decides which layer a shape lands on, not what is cut, so a
//! calibrated or profiled space is read as the device space with the same
//! channels. Spaces whose numbers mean something else (Lab, palettes, spot
//! inks, patterns) are refused, because guessing would recolour the artwork.

use super::*;
use lopdf::Dictionary;

const REFUSED: &str = "PDF color space cannot be preserved; convert the artwork to RGB first";

/// A colour space read as a device space.
#[derive(Clone, Copy)]
pub(super) struct Space {
    pub device: PdfDeviceColorSpace,
    /// The colour in effect until one is set.
    pub initial: PdfRgbColor,
}

impl Space {
    pub(super) fn channels(self) -> usize {
        channels(self.device)
    }
}

fn channels(device: PdfDeviceColorSpace) -> usize {
    match device {
        PdfDeviceColorSpace::Gray => 1,
        PdfDeviceColorSpace::Rgb => 3,
        PdfDeviceColorSpace::Cmyk => 4,
    }
}

fn device(name: &[u8]) -> Option<Space> {
    let device = match name {
        b"DeviceGray" => PdfDeviceColorSpace::Gray,
        b"DeviceRGB" => PdfDeviceColorSpace::Rgb,
        b"DeviceCMYK" => PdfDeviceColorSpace::Cmyk,
        _ => return None,
    };
    Some(Space {
        device,
        initial: default_color_for_space(device),
    })
}

/// The colour space a `cs` or `CS` operator names: a device space, or an
/// entry in the resources.
pub(super) fn named(
    doc: &Document,
    resources: Option<&Object>,
    name: &[u8],
) -> Result<Space, String> {
    if let Some(space) = device(name) {
        return Ok(space);
    }
    let value = resources
        .and_then(|resources| resources.as_dict().ok())
        .and_then(|resources| doc.get_dict_in_dict(resources, b"ColorSpace").ok())
        .and_then(|spaces| spaces.get(name).ok())
        .ok_or(REFUSED)?;
    described(doc, value)
}

/// A colour space written out as a name or an array.
pub(super) fn described(doc: &Document, value: &Object) -> Result<Space, String> {
    let resolve = |value| doc.dereference(value).map(|(_, value)| value).ok();
    let items = match resolve(value).ok_or(REFUSED)? {
        Object::Name(name) => return device(name).ok_or_else(|| REFUSED.into()),
        Object::Array(items) => items,
        _ => return Err(REFUSED.into()),
    };
    let family = items
        .first()
        .and_then(resolve)
        .and_then(|family| family.as_name().ok())
        .ok_or(REFUSED)?;
    let parameters = items.get(1).and_then(resolve);
    let space = match (family, parameters, items.len()) {
        (name, None, 1) => device(name),
        (b"CalGray", Some(Object::Dictionary(_)), 2) => device(b"DeviceGray"),
        (b"CalRGB", Some(Object::Dictionary(_)), 2) => device(b"DeviceRGB"),
        (b"ICCBased", Some(Object::Stream(profile)), 2) => profiled(doc, &profile.dict),
        _ => None,
    };
    space.ok_or_else(|| REFUSED.into())
}

/// A colour profile, read as the device space with its channel count. The
/// PDF format names that as the fallback for a reader that does not apply
/// the profile.
fn profiled(doc: &Document, profile: &Dictionary) -> Option<Space> {
    let entry = |key: &[u8]| {
        let value = doc.dereference(profile.get(key).ok()?).ok()?.1;
        (!matches!(value, Object::Null)).then_some(value)
    };
    let device = match entry(b"N")?.as_i64().ok()? {
        1 => PdfDeviceColorSpace::Gray,
        3 => PdfDeviceColorSpace::Rgb,
        4 => PdfDeviceColorSpace::Cmyk,
        _ => return None,
    };
    // A profile can hold another kind of colour under the same channel
    // count, such as Lab. Where it declares a fallback space or a value
    // range, they must agree with the device reading.
    if let Some(alternate) = entry(b"Alternate") {
        let agrees = match alternate {
            Object::Array(items) if items.len() == 2 => {
                let family = doc.dereference(&items[0]).ok()?.1.as_name().ok()?;
                matches!(
                    (family, device),
                    (b"CalGray", PdfDeviceColorSpace::Gray) | (b"CalRGB", PdfDeviceColorSpace::Rgb)
                )
            }
            Object::Array(items) if items.len() == 1 => {
                let family = doc.dereference(&items[0]).ok()?.1.as_name().ok()?;
                self::device(family).is_some_and(|space| space.device == device)
            }
            Object::Name(name) => self::device(name).is_some_and(|space| space.device == device),
            _ => false,
        };
        if !agrees {
            return None;
        }
    }
    if let Some(range) = entry(b"Range") {
        let range = range.as_array().ok()?;
        let unit = range.len() == channels(device) * 2
            && range.as_chunks::<2>().0.iter().all(|pair| {
                let limit = |value: &Object| {
                    doc.dereference(value)
                        .ok()
                        .and_then(|v| v.1.as_float().ok())
                };
                limit(&pair[0]) == Some(0.0) && limit(&pair[1]) == Some(1.0)
            });
        if !unit {
            return None;
        }
    }
    Some(Space {
        device,
        // Zero in every channel, which for four inks is bare paper.
        initial: match device {
            PdfDeviceColorSpace::Cmyk => device_cmyk_to_rgb(0.0, 0.0, 0.0, 0.0),
            _ => default_color_for_space(device),
        },
    })
}
