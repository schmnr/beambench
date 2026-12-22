//! G3 measurement from two native, stationary pilot frames. No motion authority.
use super::{
    components::{Group, Window},
    inspect_points, parse_points, read_table,
    spot::FocusSpot,
};
use image::{ImageReader, RgbImage};
use std::path::Path;

pub fn inspect_difference(table: &Path, off: &Path, on: &Path) -> Result<FocusSpot, String> {
    fn load(p: &Path) -> Result<RgbImage, String> {
        let reader = ImageReader::open(p)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let decoder = reader.into_decoder().map_err(|e| e.to_string())?;
        if image::ImageDecoder::dimensions(&decoder) != (3264, 2448) {
            return Err("Expected a native 3264 x 2448 pilot image.".into());
        }
        Ok(image::DynamicImage::from_decoder(decoder)
            .map_err(|e| e.to_string())?
            .into_rgb8())
    }
    measure(&read_table(table)?, &load(off)?, &load(on)?)
}

impl Window {
    /// The table describes only the blue center. Pad by fractions of its
    /// native row span for the red pilot's diagonal travel and full spots
    /// at both ends. These margins never extend the valid height range.
    fn from_track(points: &[[f64; 3]]) -> Result<(Self, Self), String> {
        let [lo, hi] = inspect_points(points, None)?.image_row_range_px;
        if lo < 1. || hi >= 2447. || points.iter().any(|p| !(80.0..3184.0).contains(&p[0])) {
            return Err("Invalid camera track.".into());
        }
        let left = points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
        let right = points
            .iter()
            .map(|p| p[0])
            .fold(f64::NEG_INFINITY, f64::max);
        let span = hi - lo;
        // The observed red path extends farther left at the lower end.
        let left_margin = (span * 5. / 16.).ceil().max(80.) as u32;
        let right_margin = (span / 4.).ceil().max(80.) as u32;
        let search = Self {
            left: (left.floor() as u32).saturating_sub(left_margin),
            right: (right.ceil() as u32 + right_margin).min(3263),
            top: (lo.floor() as u32).saturating_sub((span / 4.).ceil().max(40.) as u32),
            bottom: (hi.ceil() as u32 + (span * 0.4).ceil().max(40.) as u32).min(2447),
        };
        let track = Self {
            left: left.floor() as u32 - 80,
            right: right.ceil() as u32 + 80,
            ..search
        };
        Ok((search, track))
    }
}

const AMBIGUOUS: &str =
    "More than one possible blue focus spot. Check for reflections on the workpiece.";
const NO_RED: &str = "The red focus spot is unclear. Check that it falls on the workpiece.";
const NO_BLUE: &str =
    "The camera could not isolate the blue focus spot. Check that both dots fall on the workpiece.";
const OUT_OF_RANGE: &str =
    "The blue spot is outside the calibrated focus range. Check the lift height.";

/// A spot beyond an endpoint has a direction, never a height.
#[derive(Debug)]
pub(crate) enum Reading {
    Measured(FocusSpot),
    Outside(Outside),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Outside {
    pub x: f64,
    pub row: f64,
    pub edge: f64,
    /// Sign of the height change towards the interior of the table.
    pub direction: f64,
    /// Local slope for checking motion feedback, not for extrapolating height.
    pub pixels_per_mm: f64,
}

impl Reading {
    pub(crate) fn measured(self) -> Result<FocusSpot, String> {
        match self {
            Self::Measured(spot) => Ok(spot),
            Self::Outside(_) => Err(OUT_OF_RANGE.into()),
        }
    }
}

pub(crate) fn measure(table: &str, off: &RgbImage, on: &RgbImage) -> Result<FocusSpot, String> {
    observe(table, off, on)?.measured()
}

pub(crate) fn observe(table: &str, off: &RgbImage, on: &RgbImage) -> Result<Reading, String> {
    if off.dimensions() != (3264, 2448) || on.dimensions() != off.dimensions() {
        return Err("Incompatible pilot frames.".into());
    }
    let points = parse_points(table)?;
    let (window, track) = Window::from_track(&points)?;
    let off = Frame::new(window, off);
    let on = Frame::new(window, on);
    let red_peak = contrast(window, 5, |x, y| off.strength(x, y)).ok_or(NO_RED)?;
    let pilot = red_spot(window, off, red_peak)?;
    let red = pilot.center;
    let [lo, hi] = inspect_points(&points, None)?.image_row_range_px;
    let (x, y) = switched_center(track, off, on, &pilot, lo..=hi)?;
    // Separation is useful for diagnosing overlap but has no height calibration.
    tracing::debug!(
        red_x = red.0,
        red_y = red.1,
        blue_x = x,
        blue_y = y,
        "G3 focus pilots"
    );
    let edge = y.clamp(lo, hi);
    let calibration = inspect_points(&points, Some(edge))?
        .row_lookup
        .ok_or(OUT_OF_RANGE)?;
    if (calibration.reference_x_px - x).abs() > 16. {
        return Err("Absolute blue spot is outside the calibration path.".into());
    }
    if y != edge {
        // Both spots must corroborate the same end of the track. Reject
        // distant glints even within the padded red search area.
        if (red.1 - y) * (y - edge).signum() < 5. || (y - edge).abs() > (hi - lo) / 8. {
            return Err(OUT_OF_RANGE.into());
        }
        let n = points.len();
        let k = (n - 1).min(3);
        let inner = if points[0][1] == edge {
            points[k]
        } else {
            points[n - 1 - k]
        };
        let dh = inner[2] - calibration.table_height_mm;
        return Ok(Reading::Outside(Outside {
            x,
            row: y,
            edge,
            direction: dh.signum(),
            pixels_per_mm: ((inner[1] - edge) / dh).abs(),
        }));
    }
    Ok(Reading::Measured(FocusSpot {
        image_x_px: x,
        image_row_px: y,
        calibration,
    }))
}

/// Value (brightest channel) preserves a saturated pilot of any hue, as
/// well as neutral white. Estimate each exposure's background separately.
#[derive(Clone, Copy)]
struct Frame<'a> {
    image: &'a RgbImage,
    background: u8,
}

fn value([r, g, b]: [u8; 3]) -> u8 {
    r.max(g).max(b)
}

impl<'a> Frame<'a> {
    fn new(window: Window, image: &'a RgbImage) -> Self {
        let mut levels = Vec::new();
        for y in (window.top..=window.bottom).step_by(8) {
            for x in (window.left..=window.right).step_by(8) {
                levels.push(value(image.get_pixel(x, y).0));
            }
        }
        let mid = levels.len() / 2;
        let background = *levels.select_nth_unstable(mid).1;
        Self { image, background }
    }

    fn strength(self, x: u32, y: u32) -> u8 {
        value(self.image.get_pixel(x, y).0).saturating_sub(self.background)
    }

    // Subtract *before* combining channels. Even where the first pilot
    // saturates one channel another can still record the added light.
    fn added(self, off: Self, x: u32, y: u32) -> u8 {
        let before = off.image.get_pixel(x, y).0;
        let after = self.image.get_pixel(x, y).0;
        let rise = after
            .into_iter()
            .zip(before)
            .map(|(a, b)| a.saturating_sub(b))
            .max()
            .unwrap();
        let rise = rise.saturating_sub(self.background.saturating_sub(off.background));
        if rise <= off.strength(x, y) / 3 || value(after) < value(before) - value(before) / 24 {
            0
        } else {
            rise
        }
    }
}

fn fraction(level: u8, numerator: u16, denominator: u16) -> u8 {
    (u16::from(level) * numerator / denominator) as u8
}

/// Use the Nth brightest pixel to ignore isolated hot pixels. Compare
/// against the upper tail of the background, allowing for quantization.
fn contrast(window: Window, support: u32, signal: impl Fn(u32, u32) -> u8) -> Option<u8> {
    let mut histogram = [0u32; 256];
    for y in window.top..=window.bottom {
        for x in window.left..=window.right {
            histogram[signal(x, y) as usize] += 1;
        }
    }
    let ranked = |rank| {
        let mut count = 0;
        (0..=255u8).rev().find(|&v| {
            count += histogram[v as usize];
            count >= rank
        })
    };
    let peak = ranked(support)?;
    let area = (window.right - window.left + 1) * (window.bottom - window.top + 1);
    let noise = ranked(area / 20)?.max(1);
    (u16::from(peak) >= 6 * u16::from(noise)).then_some(peak)
}

struct RedSpot<'a> {
    image: &'a RgbImage,
    center: (f64, f64),
    pixels: Vec<(u32, u32)>,
    span: u32,
}

impl RedSpot<'_> {
    // Check that the bright center stayed lit. Its dimmer fringe can
    // change substantially as the camera adjusts between exposures.
    fn steady(&self, on: Frame<'_>) -> bool {
        let peak = self
            .pixels
            .iter()
            .map(|&(x, y)| value(self.image.get_pixel(x, y).0))
            .max()
            .unwrap();
        let mut total = 0;
        let mut lit = 0;
        for &(x, y) in &self.pixels {
            let old = value(self.image.get_pixel(x, y).0);
            if old > fraction(peak, 3, 4) {
                total += 1;
                if value(on.image.get_pixel(x, y).0) >= fraction(old, 2, 3) {
                    lit += 1;
                }
            }
        }
        lit * 2 >= total
    }

    // Estimate the reference pilot's dominant channel from this capture.
    // Its fringe can expand when exposure changes, even with no new dot.
    fn dominant(&self) -> Option<usize> {
        let mut sum = [0u32; 3];
        for &(x, y) in &self.pixels {
            for (s, v) in sum.iter_mut().zip(self.image.get_pixel(x, y).0) {
                *s += u32::from(v);
            }
        }
        (0..3).find(|&i| sum[i] * 3 > sum[(i + 1) % 3].max(sum[(i + 2) % 3]) * 4)
    }
}

fn red_spot(window: Window, off: Frame<'_>, peak: u8) -> Result<RedSpot<'_>, String> {
    let mut result = None;
    let mut lit = 0;
    window.visit(
        |x, y| off.strength(x, y) > peak / 3,
        |group| {
            let n = group.pixels.len();
            lit += n;
            let core = group
                .pixels
                .iter()
                .filter(|&&(x, y)| off.strength(x, y) > fraction(peak, 3, 4))
                .count();
            if n < 12 || (n < 24 && core == n) || core < 5 || (core < 12 && group.span() > 20) {
                return Ok(());
            }
            if result.is_some() || group.clipped || group.span() > 48 || !group.compact() {
                return Err("The camera cannot isolate the red focus spot.".into());
            }
            result = Some((
                RedSpot {
                    image: off.image,
                    span: group.span(),
                    center: group.center(),
                    pixels: group.pixels.to_vec(),
                },
                core,
                n,
            ));
            Ok(())
        },
    )?;
    result
        .filter(|(_, core, count)| *core >= 12 || *count == lit)
        .map(|(spot, ..)| spot)
        .ok_or_else(|| NO_RED.into())
}

// Minimum connected support for the bright core and its wider footprint.
const SUPPORT: usize = 12;
const BROAD: usize = 150;
const MIN_AREA: usize = 24;

fn weighted_center(pixels: &[(u32, u32)], signal: impl Fn(u32, u32) -> u8) -> (f64, f64) {
    let (mut sx, mut sy, mut sum) = (0u64, 0u64, 0u64);
    for &(x, y) in pixels {
        let w = u64::from(signal(x, y));
        sx += u64::from(x) * w;
        sy += u64::from(y) * w;
        sum += w;
    }
    (sx as f64 / sum as f64, sy as f64 / sum as f64)
}

// Find a single switched spot. Work in the difference image throughout so
// the first pilot cannot pull the center toward it when the dots touch.
fn switched_center(
    track: Window,
    off: Frame<'_>,
    on: Frame<'_>,
    pilot: &RedSpot<'_>,
    range: std::ops::RangeInclusive<f64>,
) -> Result<(f64, f64), String> {
    let dominant = pilot.dominant();
    let fringe = pilot.span as f64;

    // Suppress expansion of the first pilot only where its own channel
    // grew. Other channels at the same pixels can still carry the new dot.
    let added = |x: u32, y: u32| {
        let v = on.added(off, x, y);
        if v > 0
            && let Some(i) = dominant
            && (x as f64 - pilot.center.0).abs() <= fringe
            && (y as f64 - pilot.center.1).abs() <= fringe
        {
            let a = on.image.get_pixel(x, y).0;
            if a[i].saturating_sub(off.image.get_pixel(x, y).0[i]) >= v
                && a[i].saturating_sub(a[(i + 1) % 3].max(a[(i + 2) % 3])) > a[i] / 8
            {
                return 0;
            }
        }
        v
    };
    let peak = contrast(track, SUPPORT as u32, added).ok_or(NO_BLUE)?;
    let bright = fraction(peak, 3, 4);
    // A clipped channel can hide part of the rise in overall brightness.
    // Use that lower contrast only to check the shape in the lit image.
    let gain = |x, y| on.strength(x, y).saturating_sub(off.strength(x, y));
    let combined_bright = fraction(
        contrast(track, SUPPORT as u32, gain)
            .unwrap_or(peak)
            .min(peak),
        3,
        4,
    );
    let dim = fraction(peak, 3, 8);
    // A stronger disappearing spot can indicate a reversed pair or a
    // shifted exposure. Do not interpret its residual fringe as a pilot.
    let loss = |x, y| off.strength(x, y).saturating_sub(on.strength(x, y));
    if !pilot.steady(on) || contrast(track, SUPPORT as u32, loss).is_some_and(|v| v > peak) {
        return Err(NO_BLUE.into());
    }
    // Fully saturated pixels cannot get brighter. When an otherwise
    // supported spot surrounds them, fill these holes before flood fill.
    let signal = |x, y| {
        let v = added(x, y);
        if v <= dim
            && off.strength(x, y) > bright
            && on.strength(x, y) > bright
            && off.image.get_pixel(x, y).0.iter().all(|&c| c >= 250)
            && pilot.pixels.contains(&(x, y))
        {
            return on.strength(x, y);
        }
        v
    };
    let mut result = None;
    let mut isolated = false;
    track.visit(
        |x, y| signal(x, y) > dim,
        |spot| {
            let n = spot.pixels.len();
            if n == 1 && !spot.clipped {
                isolated = true;
                return Ok(());
            }
            if n < SUPPORT || !spot.pixels.iter().any(|&(x, y)| added(x, y) > dim) {
                return Ok(());
            }
            if result.is_some() {
                return Err(AMBIGUOUS.into());
            }
            if spot.clipped || spot.span() > 72 {
                return Err(NO_BLUE.into());
            }
            // Count cores independently, even when two spots share a halo.
            let local = neighborhood(&spot, track);
            let mut core = None;
            local.visit(
                |x, y| signal(x, y) >= bright,
                |g| {
                    if g.pixels.len() >= SUPPORT && spot.pixels.contains(&g.pixels[0]) {
                        if core.is_some() {
                            return Err(AMBIGUOUS.into());
                        }
                        core = Some((g.pixels.to_vec(), g.bounds, g.clipped));
                    }
                    Ok(())
                },
            )?;
            let Some((pixels, bounds, clipped)) = core else {
                if n >= MIN_AREA {
                    return Err(AMBIGUOUS.into());
                }
                return Ok(());
            };
            let g = Group {
                pixels: &pixels,
                bounds,
                clipped,
            };
            if g.clipped || g.span() > 48 || g.pixels.len() > 1800 || n < MIN_AREA {
                return Err(NO_BLUE.into());
            }
            if g.pixels.iter().filter(|&&(x, y)| added(x, y) > dim).count() < SUPPORT {
                return Err(NO_BLUE.into());
            }
            let center = weighted_center(g.pixels, signal);
            let outside = !range.contains(&center.1);
            let flat = g.pixels.len() == n;
            if outside && g.pixels.len() < MIN_AREA || glare(g.pixels, on, flat || outside) {
                return Err(NO_BLUE.into());
            }
            let combined = check_lit_patch(local, &g, flat, pilot, on, combined_bright, |x, y| {
                (added(x, y) > dim, on.added(off, x, y) > dim)
            })?;
            let point = if let Some(point) = combined {
                point
            } else if !g.compact() {
                return Err(NO_BLUE.into());
            } else if outside || g.pixels.len() >= BROAD {
                center
            } else {
                let refined = with_halo(&spot, &g, center, signal)?;
                if range.contains(&refined.1) {
                    refined
                } else {
                    center
                }
            };
            if range.contains(&point.1) != range.contains(&center.1) {
                return Err(NO_BLUE.into());
            }
            result = Some(point);
            Ok(())
        },
    )?;
    let point = result.ok_or(NO_BLUE)?;
    if isolated
        && (!range.contains(&point.1)
            || pilot
                .pixels
                .iter()
                .any(|&(x, y)| off.image.get_pixel(x, y).0 == [255; 3]))
    {
        return Err(NO_BLUE.into());
    }
    Ok(point)
}

// Small, flat, neutral reflections have neither falloff nor a distinct
// channel. Also reject a narrow neutral streak joined to a tiny colored core.
fn glare(core: &[(u32, u32)], on: Frame<'_>, require_detail: bool) -> bool {
    if core.len() >= 80 {
        return false;
    }
    let (mut low, mut high) = (255, 0);
    let mut colored = 0;
    for &(x, y) in core {
        let c = on.image.get_pixel(x, y).0;
        let v = value(c);
        low = low.min(v);
        high = high.max(v);
        if v - *c.iter().min().unwrap() > v / 8 {
            colored += 1;
        }
    }
    let streak = core.len() < MIN_AREA && colored >= SUPPORT && core.len() - colored >= SUPPORT / 3;
    streak || (require_detail && high - low <= high / 20 && colored * 4 < core.len())
}

// Check for static glare on the lit patch. Broad saturated spots and
// flat partial overlaps can have holes in the difference image. Preserve
// the complete calibrated outline only when enough of it switched on.
fn check_lit_patch(
    local: Window,
    core: &Group<'_>,
    flat: bool,
    pilot: &RedSpot<'_>,
    on: Frame<'_>,
    threshold: u8,
    change: impl Fn(u32, u32) -> (bool, bool),
) -> Result<Option<(f64, f64)>, String> {
    let mut combined = None;
    local.visit(
        |x, y| on.strength(x, y) > threshold,
        |patch| {
            if !core.pixels.iter().any(|p| patch.pixels.contains(p)) {
                return Ok(());
            }
            let size = patch.pixels.len();
            let mut count = 0;
            let mut unchanged = 0;
            for &(x, y) in patch.pixels {
                let (switched, changed) = change(x, y);
                count += usize::from(switched);
                unchanged += usize::from(!changed && !pilot.pixels.contains(&(x, y)));
            }
            let mostly_new = count * 5 >= size * 4;
            if unchanged * 5 > size || (unchanged > 0 && !mostly_new && flat) {
                return Err(NO_BLUE.into());
            }
            let mut use_outline = if size >= BROAD {
                count * 2 >= size
            } else {
                unchanged > 0 && mostly_new
            };
            if !mostly_new && size < BROAD {
                let shared = core
                    .pixels
                    .iter()
                    .filter(|p| pilot.pixels.contains(p))
                    .count();
                if flat && shared < SUPPORT / 3
                    || shared > 0 && core.pixels.len() - shared < SUPPORT
                {
                    return Err(NO_BLUE.into());
                }
                use_outline = flat;
            }
            if use_outline
                && patch.compact()
                && !patch.clipped
                && patch.span() <= 48
                && size <= 1800
            {
                if combined.is_some() {
                    return Err(AMBIGUOUS.into());
                }
                combined = Some(weighted_center(patch.pixels, |x, y| on.strength(x, y)));
            }
            Ok(())
        },
    )?;
    Ok(combined)
}

// The dimmer footprint gives small spots more samples. Do not let
// a lopsided or clipped halo drag the center away from the core.
fn with_halo(
    spot: &Group<'_>,
    core: &Group<'_>,
    center: (f64, f64),
    signal: impl Fn(u32, u32) -> u8,
) -> Result<(f64, f64), String> {
    let halo = weighted_center(spot.pixels, signal);
    let tiny = core.pixels.len() < MIN_AREA;
    if !spot.compact() || (halo.0 - center.0).hypot(halo.1 - center.1) > 1. {
        return if tiny {
            Err(NO_BLUE.into())
        } else {
            Ok(center)
        };
    }

    if !tiny {
        return Ok(halo);
    }
    // With few core pixels, a bright plateau can be skewed even
    // though the surrounding light is symmetric. Use the shape of the
    // whole spot only if the core has a complete skirt.
    let surrounded = core.pixels.iter().all(|&(x, y)| {
        [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
            .iter()
            .all(|p| spot.pixels.contains(p))
    });
    if surrounded {
        let shape = spot.center();
        if (shape.0 - halo.0).hypot(shape.1 - halo.1) < 0.25 {
            return Ok(((shape.0 + halo.0) * 0.5, (shape.1 + halo.1) * 0.5));
        }
    }
    Ok(((center.0 + halo.0) * 0.5, (center.1 + halo.1) * 0.5))
}

fn neighborhood(core: &Group<'_>, window: Window) -> Window {
    let b = core.bounds;
    let pad = core.span() + 1;
    Window {
        left: b.left.saturating_sub(pad).max(window.left),
        right: (b.right + pad).min(window.right),
        top: b.top.saturating_sub(pad).max(window.top),
        bottom: (b.bottom + pad).min(window.bottom),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weak_first_pilot_needs_a_bright_core_and_no_other_spots() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";
        let mut a = RgbImage::new(3264, 2448);
        let mut b = a.clone();
        for y in 890..910 {
            for x in 990..1010 {
                b.put_pixel(x, y, image::Rgb([0, 120, 250]));
            }
        }
        for y in 900..904 {
            for x in 1000..1005 {
                a.put_pixel(x, y, image::Rgb([110, 10, 10]));
            }
        }
        assert!(measure(table, &a, &b).is_err());
        for y in 898..900 {
            for x in 1000..1005 {
                a.put_pixel(x, y, image::Rgb([255, 170, 244]));
            }
        }
        assert_eq!(measure(table, &a, &b).unwrap().image_row_px, 899.5);
        a.put_pixel(1000, 950, image::Rgb([110, 10, 10]));
        assert!(measure(table, &a, &b).is_err());
    }
    #[test]
    fn focus_pair_absolute_row_at_saturated_overlap() {
        let mut a = RgbImage::new(3264, 2448);
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";
        for y in 890..910 {
            for x in 995..1005 {
                a.put_pixel(
                    x,
                    y,
                    image::Rgb(if (998..1002).contains(&x) {
                        [255; 3]
                    } else {
                        [255, 0, 0]
                    }),
                );
            }
        }
        let mut b = a.clone();
        for y in 895..905 {
            for x in [996, 1003] {
                b.put_pixel(
                    x,
                    y,
                    image::Rgb([255, if (898..902).contains(&y) { 120 } else { 60 }, 255]),
                );
            }
        }
        assert!(measure(table, &a, &b).is_err());
        for y in 890..910 {
            for x in 990..1010 {
                b.get_pixel_mut(x, y).0[2] = 255;
            }
        }
        assert_eq!(measure(table, &a, &b).unwrap().image_row_px, 899.5);
        // A change to the red-only image must not bias the blue centroid.
        for y in 890..893 {
            for x in 990..1010 {
                a.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(measure(table, &a, &b).unwrap().image_row_px, 899.5);
        b.put_pixel(1000, 950, image::Rgb([0, 0, 255]));
        assert!(measure(table, &a, &b).is_err());
    }
    #[test]
    fn focus_pair_rejects_unchanged_or_unrelated_frames() {
        let mut a = RgbImage::new(3264, 2448);
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,0\nPoint1=1000,1000,200";
        for y in 895..905 {
            for x in 990..1010 {
                a.put_pixel(x, y, image::Rgb([240, 0, 50]));
            }
        }
        assert!(measure(table, &a, &a).is_err());
        let mut b = a.clone();
        for y in 895..905 {
            for x in 990..1010 {
                b.put_pixel(x, y, image::Rgb([240, 240, 250]));
            }
        }
        assert_eq!(measure(table, &a, &b).unwrap().image_row_px, 899.5);
        assert!(measure(table, &b, &a).is_err());
        for y in 955..965 {
            for x in 990..1010 {
                b.put_pixel(x, y, image::Rgb([240, 240, 250]));
            }
        }
        assert!(measure(table, &a, &b).is_err());
    }
    const OFFSET: &str = "[HCALIB]\nPointCount=2\nPoint0=1300,1500,0\nPoint1=1320,900,200";
    fn paint(img: &mut RgbImage, x: u32, y: u32, w: u32, h: u32, color: [u8; 3]) {
        for j in y..y + h {
            for i in x..x + w {
                img.put_pixel(i, j, image::Rgb(color));
            }
        }
    }

    #[test]
    fn red_halo_can_expand_beside_a_distinct_switched_blue_core() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1300, 1197, 6, 6, [220, 20, 20]);
        let mut on = off.clone();
        paint(&mut on, 1307, 1197, 6, 6, [10, 20, 85]);
        paint(&mut on, 1308, 1198, 4, 4, [20, 30, 200]);
        // The first pilot grows two pixels into the dim part of the second.
        paint(&mut on, 1306, 1197, 2, 6, [180, 20, 30]);
        let p = measure(OFFSET, &off, &on).unwrap();
        assert_eq!(p.image_row_px, 1199.5);
        assert!((p.image_x_px - 1309.5).abs() < 0.5);
        assert!(measure(OFFSET, &on, &off).is_err());
        let mut changed = on.clone();
        paint(&mut changed, 1300, 1197, 6, 6, [0; 3]);
        assert!(measure(OFFSET, &off, &changed).is_err());
        let mut glint = on.clone();
        paint(&mut glint, 1307, 1197, 1, 6, [190; 3]);
        assert!(measure(OFFSET, &off, &glint).is_err());
        let mut reflection = on.clone();
        paint(&mut reflection, 1318, 1198, 4, 4, [20, 30, 200]);
        assert!(measure(OFFSET, &off, &reflection).is_err());
        // A static blue skirt does not count towards the minimum support.
        let mut before = off.clone();
        paint(&mut before, 1307, 1197, 6, 6, [10, 20, 85]);
        paint(&mut before, 1308, 1198, 4, 4, [0; 3]);
        assert!(measure(OFFSET, &before, &on).is_err());
    }

    #[test]
    fn bright_blue_plateau_uses_detail_from_the_same_spot() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1319, 1180, 6, 6, [220, 20, 20]);
        let capture = |bright: bool| {
            let mut on = off.clone();
            paint(&mut on, 1307, 1197, 7, 7, [5, 10, 75]);
            if bright {
                // A saturated top row pulls the intensity center upward.
                // Its lower green spill still locates the real center.
                paint(&mut on, 1308, 1198, 5, 5, [5, 30, 245]);
                paint(&mut on, 1308, 1198, 5, 1, [5, 20, 245]);
                paint(&mut on, 1308, 1202, 5, 1, [5, 40, 245]);
            } else {
                paint(&mut on, 1308, 1199, 5, 3, [5, 25, 180]);
                paint(&mut on, 1308, 1202, 5, 1, [5, 20, 175]);
            }
            measure(OFFSET, &off, &on).unwrap().image_row_px
        };
        let dim = capture(false);
        let bright = capture(true);
        assert!((dim - bright).abs() < 0.1, "{dim}, {bright}");
    }

    #[test]
    fn switched_dot_does_not_require_a_specific_color_or_a_stable_fringe() {
        for (first, second) in [(0, 2), (2, 1), (1, 0)] {
            let mut off = RgbImage::new(3264, 2448);
            let color = |channel: usize, level| {
                let mut c = [0; 3];
                c[channel] = level;
                c
            };
            paint(&mut off, 1305, 1204, 11, 11, color(first, 125));
            paint(&mut off, 1308, 1207, 5, 5, color(first, 245));
            let mut on = RgbImage::new(3264, 2448);
            paint(&mut on, 1308, 1207, 5, 5, color(first, 245));
            paint(&mut on, 1305, 1195, 11, 11, color(second, 135));
            paint(&mut on, 1307, 1197, 7, 7, color(second, 250));
            let spot = measure(OFFSET, &off, &on).unwrap();
            assert_eq!((spot.image_x_px, spot.image_row_px), (1310., 1200.));
            assert!(observe(OFFSET, &on, &off).is_err());
        }
    }

    #[test]
    fn disappearing_spot_cannot_be_replaced_by_a_weaker_glint() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1305, 1195, 12, 12, [220, 0, 0]);
        let mut on = off.clone();
        paint(&mut on, 1305, 1195, 3, 12, [0; 3]);
        paint(&mut on, 1305, 1220, 9, 9, [0, 50, 110]);
        assert!(observe(OFFSET, &off, &on).is_err());
    }

    #[test]
    fn two_switched_cores_in_one_halo_are_still_ambiguous() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1306, 1204, 8, 6, [220, 0, 0]);
        let mut on = off.clone();
        paint(&mut on, 1304, 1192, 12, 12, [0, 0, 110]);
        paint(&mut on, 1306, 1194, 8, 8, [0, 0, 210]);
        assert_eq!(measure(OFFSET, &off, &on).unwrap().image_row_px, 1197.5);
        for x in [1302, 1315] {
            let mut other = on.clone();
            paint(&mut other, x, 1194, 3, 4, [0, 0, 210]);
            assert_eq!(measure(OFFSET, &off, &other).unwrap_err(), AMBIGUOUS);
        }
    }

    #[test]
    fn wide_pilot_keeps_its_center_when_a_red_fringe_overlaps_it() {
        // Red is unchanged in both frames. Its bright edge overlaps the
        // lower rows of a wider, blue-only halo in the first capture.
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1306, 1204, 8, 6, [210, 20, 10]);
        for top in [1194, 1191] {
            let mut on = off.clone();
            for y in top..top + 12 {
                for x in 1304..1316 {
                    let core = (1306..1314).contains(&x) && (top + 2..top + 10).contains(&y);
                    on.get_pixel_mut(x, y).0[2] += if core { 210 } else { 110 };
                }
            }
            let spot = measure(OFFSET, &off, &on).unwrap();
            assert!(
                (spot.image_row_px - (f64::from(top) + 5.5)).abs() < 0.02,
                "{}",
                spot.image_row_px
            );
            let mut second = on.clone();
            paint(&mut second, 1320, 1196, 8, 8, [5, 10, 210]);
            assert!(measure(OFFSET, &off, &second).is_err());
        }
    }

    #[test]
    fn touching_pilots_use_the_added_light_even_when_red_is_brighter() {
        for (width, gap, color) in [(5, 0, [0, 40, 200]), (4, 0, [170; 3]), (4, 1, [0, 40, 200])] {
            let mut off = RgbImage::new(3264, 2448);
            let rx = 1306 + width + gap;
            paint(&mut off, rx, 1194, 6, 6, [240, 40, 40]);
            let mut on = off.clone();
            // The first pilot touches either the bright core or just the skirt.
            // At low exposure the first pilot dominates the combined patch.
            paint(&mut on, 1305, 1197, width + 2, width + 2, [85; 3]);
            paint(&mut on, rx, 1194, 6, 6, [240, 40, 40]);
            paint(&mut on, 1306, 1198, width, width, color);
            let spot = measure(OFFSET, &off, &on).unwrap();
            let half = f64::from(width - 1) / 2.;
            assert!((spot.image_x_px - (1306. + half)).abs() < 0.2);
            assert!((spot.image_row_px - (1198. + half)).abs() < 0.2);
            assert!(measure(OFFSET, &on, &off).is_err());
            // A second switched core elsewhere along the track must still veto it.
            for y in [1206, 1260] {
                let mut reflection = on.clone();
                paint(&mut reflection, 1308, y, 6, 6, [0, 40, 180]);
                assert!(
                    measure(OFFSET, &off, &reflection).is_err(),
                    "width {width}, gap {gap}, y {y}"
                );
            }
        }
    }

    #[test]
    fn touching_pilots_keep_the_same_center_as_exposure_changes() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1315, 1193, 5, 5, [220, 40, 40]);
        // Exactly four fifths of the patch switch on. A brighter second
        // exposure must not pull the center toward the first pilot.
        for brightness in [180, 230] {
            let mut on = off.clone();
            paint(&mut on, 1304, 1194, 12, 12, [100; 3]);
            paint(&mut on, 1315, 1193, 5, 5, [brightness, 40, 40]);
            paint(&mut on, 1305, 1195, 10, 10, [0, 40, 200]);
            let spot = measure(OFFSET, &off, &on).unwrap();
            assert!((spot.image_x_px - 1309.5).abs() < 0.15);
            assert!((spot.image_row_px - 1199.5).abs() < 0.15);
        }
    }

    #[test]
    fn touching_pilots_reject_a_moved_first_spot_and_a_static_skirt() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1310, 1194, 6, 6, [240, 40, 40]);
        let mut on = RgbImage::new(3264, 2448);
        paint(&mut on, 1305, 1197, 6, 6, [100; 3]);
        paint(&mut on, 1306, 1198, 4, 4, [200; 3]);
        // Only a sliver of the first spot remains in the second exposure.
        paint(&mut on, 1310, 1194, 1, 6, [240, 40, 40]);
        assert!(observe(OFFSET, &off, &on).is_err());
        paint(&mut on, 1310, 1194, 6, 6, [240, 40, 40]);
        assert!(measure(OFFSET, &off, &on).is_ok());
        paint(&mut off, 1305, 1197, 5, 6, [100; 3]);
        paint(&mut off, 1306, 1198, 4, 4, [0; 3]);
        assert!(measure(OFFSET, &off, &on).is_err());
    }

    #[test]
    fn small_partial_overlap_keeps_the_combined_core_center() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1309, 1198, 5, 5, [200, 40, 60]);
        let mut on = off.clone();
        // The red-only footprint accounts for all 15 unchanged pixels.
        // Of the 25 that brighten, 15 extend beyond the first pilot.
        paint(&mut on, 1306, 1198, 5, 5, [140, 100, 240]);
        let spot = measure(OFFSET, &off, &on).unwrap();
        assert_eq!(spot.image_row_px, 1200.);
        assert_eq!(spot.calibration.table_height_mm, 100.);
        assert!((spot.image_x_px - 1309.333).abs() < 0.01);

        // Even a single bright pixel outside the first pilot that did
        // not switch on must not be counted as overlap.
        let mut glint = off.clone();
        glint.put_pixel(1306, 1198, image::Rgb([140, 100, 240]));
        assert_eq!(measure(OFFSET, &glint, &on).unwrap_err(), NO_BLUE);

        // A separate switched spot must still compete with this one.
        paint(&mut on, 1307, 1230, 6, 6, [30, 50, 240]);
        assert_eq!(measure(OFFSET, &off, &on).unwrap_err(), AMBIGUOUS);
    }

    #[test]
    fn small_overlap_needs_new_light_beyond_the_first_pilot() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1309, 1198, 5, 5, [200, 40, 60]);
        for color in [[240, 40, 60], [240; 3]] {
            let mut on = off.clone();
            paint(&mut on, 1306, 1198, 5, 5, color);
            assert!(measure(OFFSET, &off, &on).is_err());
        }
        // A blue-tinted first pilot expanding in the second exposure
        // must not be mistaken for two pilots.
        let mut tinted = off.clone();
        paint(&mut tinted, 1309, 1198, 5, 5, [40, 60, 190]);
        let mut brighter = tinted.clone();
        paint(&mut brighter, 1306, 1198, 5, 5, [140, 100, 240]);
        assert!(measure(OFFSET, &tinted, &brighter).is_err());

        // A few new pixels at the edge are insufficient even with a color change.
        let mut on = off.clone();
        paint(&mut on, 1308, 1198, 4, 5, [140, 100, 240]);
        assert!(measure(OFFSET, &off, &on).is_err());
        // A changed cluster beside the red dot alone cannot explain the overlap.
        let mut on = off.clone();
        paint(&mut on, 1303, 1198, 6, 5, [140, 100, 240]);
        assert!(measure(OFFSET, &off, &on).is_err());
    }

    #[test]
    fn focus_pair_tracks_small_switched_core_and_ignores_side_reflections() {
        let mut off = RgbImage::new(3264, 2448);
        // The red spot can be well outside the blue track at the ends.
        paint(&mut off, 1170, 1610, 5, 5, [235, 0, 0]);
        paint(&mut off, 400, 1150, 14, 14, [255, 0, 0]);
        let mut on = off.clone();
        paint(&mut on, 2300, 1190, 20, 20, [0, 0, 255]);
        paint(&mut on, 1306, 1198, 8, 5, [0, 40, 250]);
        off.put_pixel(1306, 1198, image::Rgb([0, 40, 220]));
        let spot = measure(OFFSET, &off, &on).unwrap();
        assert_eq!((spot.image_x_px, spot.image_row_px), (1309.5, 1200.));
        assert_eq!(spot.calibration.table_height_mm, 100.);
        // A second bright cluster must not pull the result between peaks.
        paint(&mut on, 1308, 1213, 5, 5, [0, 0, 255]);
        assert_eq!(measure(OFFSET, &off, &on).unwrap_err(), AMBIGUOUS);
    }

    #[test]
    fn focus_pair_sees_whole_dots_at_both_ends_without_extending_the_table() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1410, 810, 5, 5, [235, 0, 0]);
        for (x, y) in [(1320, 900), (1300, 1500)] {
            for step in [-1, 0, 1] {
                let row = (y + step) as u32;
                let mut on = off.clone();
                paint(&mut on, x - 7, row - 7, 15, 15, [0, 80, 240]);
                let result = measure(OFFSET, &off, &on);
                if (900..=1500).contains(&row) {
                    assert_eq!(result.unwrap().image_row_px, f64::from(row));
                } else {
                    assert_eq!(result.unwrap_err(), OUT_OF_RANGE);
                }
            }
        }
    }

    #[test]
    fn red_pilot_flicker_does_not_compete_with_the_blue_spot() {
        for row in [1180, 1220] {
            let mut off = RgbImage::new(3264, 2448);
            paint(&mut off, 1300, row, 7, 7, [120, 90, 100]);
            let mut on = off.clone();
            paint(&mut on, 1302, row + 2, 3, 1, [220, 50, 130]);
            assert!(measure(OFFSET, &off, &on).is_err());
            paint(&mut on, 1305, 1195, 11, 11, [20, 30, 250]);
            let spot = measure(OFFSET, &off, &on).unwrap();
            assert_eq!((spot.image_x_px, spot.image_row_px), (1310., 1200.));
            // A second viable core remains ambiguous even on the red pilot.
            paint(&mut on, 1301, row + 1, 5, 5, [240, 50, 130]);
            assert!(measure(OFFSET, &off, &on).is_err());
        }
    }

    #[test]
    fn tiny_bright_core_needs_a_switched_halo_at_the_same_center() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1318, 1187, 6, 6, [220, 30, 20]);
        for color in [[0, 40, 240], [240; 3]] {
            let mut on = off.clone();
            // A 4 by 4 center is too small by itself, even with a peak.
            paint(&mut on, 1308, 1198, 4, 4, [190; 3]);
            paint(&mut on, 1309, 1199, 2, 2, color);
            assert_eq!(measure(OFFSET, &off, &on).unwrap_err(), NO_BLUE);
            // Add a lower intensity skirt that switches with the core.
            let mut supported = off.clone();
            paint(&mut supported, 1307, 1197, 6, 6, [100; 3]);
            paint(&mut supported, 1308, 1198, 4, 4, [190; 3]);
            paint(&mut supported, 1309, 1199, 2, 2, color);
            let spot = measure(OFFSET, &off, &supported).unwrap();
            assert_eq!((spot.image_x_px, spot.image_row_px), (1309.5, 1199.5));
            // An unchanged surrounding reflection cannot supply support.
            let mut glare = off.clone();
            paint(&mut glare, 1307, 1197, 6, 6, [100; 3]);
            paint(&mut glare, 1308, 1198, 4, 4, [0; 3]);
            assert!(measure(OFFSET, &glare, &supported).is_err());
            paint(&mut supported, 1307, 1220, 7, 7, color);
            assert!(measure(OFFSET, &off, &supported).is_err());
        }
    }

    #[test]
    fn small_cores_reject_streaks_offset_halos_and_out_of_range_motion() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1250, 1600, 6, 6, [230, 20, 0]);
        for (row, x, width, height) in
            [(1198, 1308, 11, 6), (1198, 1290, 40, 6), (1520, 1307, 6, 6)]
        {
            let mut on = off.clone();
            paint(&mut on, x, row - 1, width, height, [100; 3]);
            paint(&mut on, 1308, row, 4, 4, [190; 3]);
            paint(&mut on, 1309, row + 1, 2, 2, [240; 3]);
            assert!(observe(OFFSET, &off, &on).is_err());
        }
    }

    #[test]
    fn focus_pair_small_spot_rejects_flat_glints_and_weak_changes() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1310, 1170, 6, 6, [220, 0, 0]);
        for (x, w, h, rgb) in [
            (1307, 8, 5, [250; 3]),
            (1300, 20, 2, [0, 0, 255]),
            (1308, 4, 4, [0, 0, 255]),
            (1340, 8, 5, [0, 0, 255]),
        ] {
            let mut on = off.clone();
            paint(&mut on, x, 1198, w, h, rgb);
            assert!(measure(OFFSET, &off, &on).is_err());
        }
        let mut on = off.clone();
        paint(&mut on, 1306, 1198, 8, 5, [0, 0, 255]);
        paint(&mut off, 1306, 1198, 3, 5, [0, 0, 255]);
        assert!(measure(OFFSET, &off, &on).is_err());
    }
    #[test]
    fn outside_dots_report_direction_from_either_table_order_without_a_height() {
        let reverse = "[HCALIB]\nPointCount=2\nPoint0=1320,900,200\nPoint1=1300,1500,0";
        let inverted = "[HCALIB]\nPointCount=2\nPoint0=1320,900,0\nPoint1=1300,1500,200";
        for (x, y, red_y, sign) in [(1320, 896, 820, -1.), (1300, 1530, 1600, 1.)] {
            let mut off = RgbImage::new(3264, 2448);
            paint(&mut off, 1250, red_y, 8, 8, [235, 0, 0]);
            for (size, b) in [(12, 250), (40, 245), (12, 165)] {
                let mut on = off.clone();
                paint(&mut on, x - size / 2, y - size / 2, size, size, [0, 30, b]);
                for (table, expected) in [(OFFSET, sign), (reverse, sign), (inverted, -sign)] {
                    let Reading::Outside(p) = observe(table, &off, &on).unwrap() else {
                        panic!("unmeasured row was assigned a height")
                    };
                    assert_eq!(p.direction, expected);
                    assert_eq!(p.pixels_per_mm, 3.);
                }
                assert_eq!(measure(OFFSET, &off, &on).unwrap_err(), OUT_OF_RANGE);
            }
        }
    }

    #[test]
    fn dim_pilots_use_local_contrast_and_keep_the_same_height() {
        for blue in [18, 34, 165, 250] {
            let mut off = RgbImage::from_pixel(3264, 2448, image::Rgb([5; 3]));
            paint(&mut off, 1170, 1600, 7, 7, [60; 3]);
            paint(&mut off, 1171, 1601, 5, 5, [140; 3]);
            let mut on = off.clone();
            // A much brighter reflection off the track cannot set the scale.
            paint(&mut on, 1160, 1450, 10, 10, [255; 3]);
            paint(&mut on, 1300, 1460, 12, 12, [blue; 3]);
            let spot = measure(OFFSET, &off, &on).unwrap();
            assert_eq!((spot.image_x_px, spot.image_row_px), (1305.5, 1465.5));
            assert!((spot.calibration.table_height_mm - 11.5).abs() < 1e-6);
            paint(&mut on, 1300, 1400, 12, 12, [5 + (blue - 5) / 2; 3]);
            assert_eq!(observe(OFFSET, &off, &on).unwrap_err(), AMBIGUOUS);
        }
    }

    #[test]
    fn isolated_hot_pixel_before_or_after_a_pilot_is_not_a_second_spot() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1230, 1210, 12, 12, [230, 10, 0]);
        for y in [1180, 1220] {
            let mut on = off.clone();
            paint(&mut on, 1310, y, 1, 1, [0, 10, 245]);
            assert!(measure(OFFSET, &off, &on).is_err());
            paint(&mut on, 1305, 1195, 11, 11, [0, 10, 235]);
            assert_eq!(measure(OFFSET, &off, &on).unwrap().image_row_px, 1200.);
            // Keep a weaker second spot even when only its peak clears
            // the bright threshold.
            paint(&mut on, 1306, y - 4, 9, 9, [0, 10, 125]);
            paint(&mut on, 1310, y, 1, 1, [0, 10, 245]);
            assert!(measure(OFFSET, &off, &on).is_err());
        }
    }

    #[test]
    fn exposure_drift_noise_and_hot_pixels_are_not_a_second_pilot() {
        let mut off = RgbImage::new(3264, 2448);
        assert!(observe(OFFSET, &off, &off).is_err());
        paint(&mut off, 1300, 1200, 16, 16, [100; 3]);
        let mut on = off.clone();
        paint(&mut on, 1300, 1200, 16, 16, [120; 3]);
        assert_eq!(observe(OFFSET, &off, &on).unwrap_err(), NO_BLUE);
        paint(&mut on, 1300, 1250, 3, 3, [255; 3]);
        assert_eq!(observe(OFFSET, &off, &on).unwrap_err(), NO_BLUE);
        for y in (900..1500).step_by(4) {
            paint(&mut on, 1220, y, 180, 1, [4; 3]);
        }
        paint(&mut on, 1300, 1250, 14, 14, [16; 3]);
        assert_eq!(observe(OFFSET, &off, &on).unwrap_err(), NO_BLUE);
    }

    #[test]
    fn outside_motion_needs_unique_compact_switched_blue_and_matching_red() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1170, 1600, 8, 8, [235, 0, 0]);
        for (x, y, w, h, rgb) in [
            (1300, 1530, 20, 3, [0, 0, 255]),
            (1300, 1530, 8, 8, [250; 3]),
            (1300, 1530, 60, 60, [0, 0, 255]),
            (1340, 1530, 12, 12, [0, 0, 255]),
            (1300, 1580, 12, 12, [0, 0, 255]),
            (1320, 875, 12, 12, [0, 0, 255]),
        ] {
            let mut on = off.clone();
            paint(&mut on, x, y, w, h, rgb);
            assert!(observe(OFFSET, &off, &on).is_err());
        }
        let mut on = off.clone();
        paint(&mut on, 1300, 1530, 8, 8, [0, 0, 255]);
        assert!(observe(OFFSET, &on, &on).is_err());
        paint(&mut on, 1300, 1510, 8, 8, [0, 0, 150]);
        assert_eq!(observe(OFFSET, &off, &on).unwrap_err(), AMBIGUOUS);
        paint(&mut on, 1300, 1510, 8, 8, [0, 0, 255]);
        assert_eq!(observe(OFFSET, &off, &on).unwrap_err(), AMBIGUOUS);
    }

    #[test]
    fn broad_halo_around_a_bright_core_is_not_another_candidate() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1170, 1600, 8, 8, [235, 0, 0]);
        let mut on = off.clone();
        paint(&mut on, 1273, 1503, 54, 54, [0, 10, 155]);
        paint(&mut on, 1280, 1510, 40, 40, [0, 10, 255]);
        assert!(matches!(
            observe(OFFSET, &off, &on),
            Ok(Reading::Outside(_))
        ));
        paint(&mut on, 1300, 1480, 9, 9, [0, 10, 155]);
        assert_eq!(observe(OFFSET, &off, &on).unwrap_err(), AMBIGUOUS);
    }
    #[test]
    fn neutral_pilots_and_saturated_cores_work_across_background_changes() {
        for rgb in [[255; 3], [238, 110, 255], [0, 255, 0]] {
            let mut off = RgbImage::from_pixel(3264, 2448, image::Rgb([38; 3]));
            paint(&mut off, 1230, 1210, 12, 12, rgb);
            let mut on = RgbImage::from_pixel(3264, 2448, image::Rgb([5; 3]));
            paint(&mut on, 1230, 1210, 12, 12, [225; 3]);
            paint(&mut on, 1305, 1195, 11, 11, [255; 3]);
            let spot = measure(OFFSET, &off, &on).unwrap();
            assert_eq!((spot.image_x_px, spot.image_row_px), (1310., 1200.));
            assert_eq!(spot.calibration.table_height_mm, 100.);
            paint(&mut on, 1305, 1250, 11, 11, [255; 3]);
            assert_eq!(measure(OFFSET, &off, &on).unwrap_err(), AMBIGUOUS);
        }
    }

    #[test]
    fn small_grayscale_core_with_falloff_and_neutral_coarse_spot() {
        let mut off = RgbImage::new(3264, 2448);
        paint(&mut off, 1170, 1600, 12, 12, [255; 3]);
        let mut on = off.clone();
        paint(&mut on, 1307, 1197, 7, 7, [211; 3]);
        paint(&mut on, 1308, 1198, 5, 5, [255; 3]);
        assert_eq!(measure(OFFSET, &off, &on).unwrap().image_row_px, 1200.);
        let mut on = off.clone();
        paint(&mut on, 1290, 1520, 20, 20, [180; 3]);
        let Reading::Outside(p) = observe(OFFSET, &off, &on).unwrap() else {
            panic!()
        };
        assert_eq!(p.direction, 1.);
    }

    #[test]
    fn rejects_multiple_red_candidates_and_constant_glare_when_background_darkens() {
        let mut off = RgbImage::from_pixel(3264, 2448, image::Rgb([90; 3]));
        paint(&mut off, 1300, 1200, 12, 12, [255; 3]);
        let mut on = RgbImage::new(3264, 2448);
        paint(&mut on, 1300, 1200, 12, 12, [255; 3]);
        assert!(observe(OFFSET, &off, &on).is_err());
        paint(&mut off, 1220, 1240, 12, 12, [255; 3]);
        assert!(
            observe(OFFSET, &off, &on)
                .unwrap_err()
                .contains("isolate the red")
        );
    }
}
