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
    // Estimate the second pilot from added light near its own track.
    // A bright first pilot or a distant reflection must not set its scale.
    let gain = |x, y| on.gain(off, x, y, red_peak);
    let blue_peak = contrast(track, BLUE_SUPPORT, gain).ok_or(NO_BLUE)?;
    let find = |mask| blue_center(window, on, &points, mask, blue_peak, gain, &pilot);
    let [lo, hi] = inspect_points(&points, None)?.image_row_range_px;
    let bright = find(Mask::Bright)?;
    let (x, y) = if let Some((x, y)) = bright {
        // Check for a second, dimmer switched spot at every height.
        if find(Mask::Diffuse(bright))?.is_some() {
            return Err(AMBIGUOUS.into());
        }
        (x, y)
    } else {
        // A diffuse spot can guide recovery, never supply a precision height.
        find(Mask::Diffuse(None))?
            .filter(|(_, y)| !(lo..=hi).contains(y))
            .ok_or(NO_BLUE)?
    };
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

    fn gain(self, off: Self, x: u32, y: u32, red_peak: u8) -> u8 {
        let a = self.image.get_pixel(x, y).0;
        let b = off.image.get_pixel(x, y).0;
        let before = value(b).saturating_sub(off.background);
        let after = value(a).saturating_sub(self.background);
        // A darker background alone cannot make an unchanged glint switch on.
        let mut gain = after
            .saturating_sub(before)
            .min(value(a).saturating_sub(value(b)));
        if before > fraction(red_peak, 3, 4)
            && after >= before - before / 24
            && value(a) >= value(b) - value(b) / 24
        {
            // At overlap a channel may already be saturated. Require added
            // light overall as well as a rise in an individual channel.
            let sum = |rgb: [u8; 3]| rgb.into_iter().map(i16::from).sum::<i16>();
            let extra = (sum(a) - sum(b)).clamp(0, 255) as u8;
            let channel = a
                .into_iter()
                .zip(b)
                .map(|(u, v)| u.saturating_sub(v))
                .max()
                .unwrap();
            gain = gain.max(channel.min(extra));
        }
        // Exposure drift at the first pilot alone can be much stronger
        // than background noise. Require meaningful change there too.
        if gain <= before / 3 { 0 } else { gain }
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
}

impl RedSpot<'_> {
    fn steady(&self, on: Frame<'_>) -> bool {
        // The original pilot must still be lit. A shifted frame can otherwise
        // produce a compact positive difference right beside the original dot.
        let steady = self
            .pixels
            .iter()
            .filter(|&&(x, y)| {
                let old = value(self.image.get_pixel(x, y).0);
                value(on.image.get_pixel(x, y).0) >= fraction(old, 2, 3)
            })
            .count();
        steady * 5 >= self.pixels.len() * 4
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

#[derive(Clone, Copy)]
enum Mask {
    Bright,
    /// Lower threshold. An existing bright core can have a broad halo.
    Diffuse(Option<(f64, f64)>),
}

const BLUE_SUPPORT: u32 = 12;

/// When the dots touch, some of the combined core was already bright.
/// Only discount unchanged pixels inside the detected red footprint.
/// A real overlap must add blue light both across that boundary and on
/// the first pilot itself. Brightening the red dot alone is not enough.
fn partial_overlap(
    pixels: &[(u32, u32)],
    red: &RedSpot<'_>,
    on: Frame<'_>,
    peak: u8,
    gain: impl Fn(u32, u32) -> u8,
) -> bool {
    let mut edge = 0;
    let mut shared = 0;
    for &(x, y) in pixels {
        let inside = red.pixels.contains(&(x, y));
        if gain(x, y) <= peak / 3 {
            if !inside {
                return false;
            }
            continue;
        }
        let [r, g, b] = on.image.get_pixel(x, y).0;
        let [old_r, _, old_b] = red.image.get_pixel(x, y).0;
        if b.saturating_sub(r.max(g)) <= b / 8 || b.saturating_sub(old_b) <= peak / 3 {
            continue;
        }
        if !inside {
            edge += 1;
        } else if old_r > old_b {
            shared += 1;
        }
    }
    edge >= BLUE_SUPPORT && shared >= BLUE_SUPPORT / 3
}

const MIN_BLUE_PIXELS: usize = 24;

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

/// For a resolved blue pilot, use the same connected footprint either side
/// of the small-core cutoff. The first pilot's red halo can change exposure
/// between frames, so require actual added blue away from the first pilot.
fn resolved_blue(
    patch: &Group<'_>,
    window: Window,
    on: Frame<'_>,
    peak: u8,
    gain: impl Fn(u32, u32) -> u8,
    red: &RedSpot<'_>,
) -> Result<Option<(f64, f64)>, String> {
    let bright = fraction(peak, 3, 4);
    let signal = |x, y| {
        let [r, g, b] = on.image.get_pixel(x, y).0;
        if b.saturating_sub(r.max(g)) <= b / 8 || red.pixels.contains(&(x, y)) {
            return 0;
        }
        gain(x, y).min(b.saturating_sub(red.image.get_pixel(x, y).0[2]))
    };
    let Some(&seed) = patch.pixels.iter().find(|&&(x, y)| signal(x, y) > bright) else {
        return Ok(None);
    };
    let local = neighborhood(patch, window);
    let mut core = None;
    local.visit(
        |x, y| signal(x, y) > bright,
        |g| {
            if g.pixels.len() < BLUE_SUPPORT as usize {
                return Ok(());
            }
            if core.is_some() || !g.pixels.contains(&seed) {
                return Err(AMBIGUOUS.into());
            }
            if !g.clipped && g.compact() && g.pixels.iter().all(|p| patch.pixels.contains(p)) {
                core = Some((g.center(), g.span(), g.pixels.len()));
            }
            Ok(())
        },
    )?;
    let Some(((cx, cy), span, count)) = core else {
        return Ok(None);
    };
    let mut center = None;
    local.visit(
        |x, y| signal(x, y) > peak / 4,
        |g| {
            if !g.pixels.contains(&seed) {
                return if g.pixels.len() >= BLUE_SUPPORT as usize {
                    Err(AMBIGUOUS.into())
                } else {
                    Ok(())
                };
            }
            if g.clipped
                || !g.compact()
                || g.span() > 2 * span
                || g.pixels.len() < count + BLUE_SUPPORT as usize
            {
                return Ok(());
            }
            // Only the immediate fringe of the stationary red pilot may
            // account for the rest of this connected bright patch.
            for &(x, y) in patch.pixels {
                if g.pixels.contains(&(x, y)) || red.pixels.contains(&(x, y)) {
                    continue;
                }
                let [r, green, b] = on.image.get_pixel(x, y).0;
                if r <= green
                    || b.saturating_sub(r) > b / 8
                    || !red
                        .pixels
                        .iter()
                        .any(|&(rx, ry)| x.abs_diff(rx) <= 2 && y.abs_diff(ry) <= 2)
                {
                    return Ok(());
                }
            }
            let mut blue = (0., 0., 0.);
            let mut green = (0., 0., 0.);
            let mut plateau = 0;
            let mut secondary = 0;
            for &(x, y) in g.pixels {
                let [_, g, b] = on.image.get_pixel(x, y).0;
                let [_, g0, b0] = red.image.get_pixel(x, y).0;
                let db = f64::from(b.saturating_sub(b0));
                let dg = f64::from(g.saturating_sub(g0));
                plateau += u32::from(b >= fraction(u8::MAX, 9, 10));
                secondary += u32::from(dg > db / 16. && g < fraction(u8::MAX, 9, 10));
                for (acc, w) in [(&mut blue, db), (&mut green, dg)] {
                    acc.0 += f64::from(x) * w;
                    acc.1 += f64::from(y) * w;
                    acc.2 += w;
                }
            }
            let (x, y) = (blue.0 / blue.2, blue.1 / blue.2);
            if (x - cx).hypot(y - cy) > 1. {
                return Ok(());
            }
            // Near clipping, the blue plateau loses its intensity gradient.
            // Use unsaturated green spill at the same pixels only when it
            // independently corroborates this center.
            if plateau >= BLUE_SUPPORT && secondary >= BLUE_SUPPORT {
                let (gx, gy) = (green.0 / green.2, green.1 / green.2);
                if (gx - x).hypot(gy - y) <= 0.5 && (gx - cx).hypot(gy - cy) <= 1. {
                    center = Some((gx, gy));
                    return Ok(());
                }
            }
            center = Some((x, y));
            Ok(())
        },
    )?;
    Ok(center)
}

/// Limit refinement of an isolated spot to a quarter pixel. Fade the
/// correction out as the two estimates disagree, so small exposure changes
/// at the limit cannot switch the entire correction on or off.
fn refine_center(center: (f64, f64), refined: (f64, f64)) -> (f64, f64) {
    const LIMIT: f64 = 0.25;
    let dx = refined.0 - center.0;
    let dy = refined.1 - center.1;
    let distance = dx.hypot(dy);
    if distance <= LIMIT {
        return refined;
    }
    let shift = (3. * LIMIT - distance).clamp(0., LIMIT);
    let weight = shift / distance;
    (center.0 + weight * dx, center.1 + weight * dy)
}

/// Two distinct cores can form one connected patch in the combined frame.
/// Only use the difference when the new core is clear of the first pilot
/// and its larger, dimmer footprint touches that pilot. A centroid of the
/// combined patch would move the reading toward the first dot.
fn touching_center(
    patch: &Group<'_>,
    window: Window,
    peak: u8,
    gain: impl Fn(u32, u32) -> u8,
    red: &RedSpot<'_>,
) -> Result<Option<(f64, f64)>, String> {
    let local = neighborhood(patch, window);
    let touches_red = |x: u32, y: u32| {
        red.pixels
            .iter()
            .any(|&(rx, ry)| x.abs_diff(rx) <= 1 && y.abs_diff(ry) <= 1)
    };
    let bright = fraction(peak, 3, 4);
    let dim = fraction(peak, 3, 8);
    if patch
        .pixels
        .iter()
        .any(|&(x, y)| gain(x, y) <= dim && !touches_red(x, y))
    {
        return Ok(None);
    }
    let mut core = None;
    local.visit(
        |x, y| gain(x, y) > bright && patch.pixels.contains(&(x, y)),
        |g| {
            if g.clipped
                || !g.compact()
                || g.pixels.len() < BLUE_SUPPORT as usize
                || g.pixels.iter().any(|p| red.pixels.contains(p))
            {
                return Ok(());
            }
            if core.is_some() {
                return Err(AMBIGUOUS.into());
            }
            core = Some((g.center(), g.span(), g.pixels.len(), g.pixels[0]));
            Ok(())
        },
    )?;
    let Some(((cx, cy), span, count, seed)) = core else {
        return Ok(None);
    };
    let mut center = None;
    local.visit(
        |x, y| gain(x, y) > dim,
        |g| {
            if !g.pixels.contains(&seed) {
                return if g.pixels.len() >= BLUE_SUPPORT as usize {
                    Err(AMBIGUOUS.into())
                } else {
                    Ok(())
                };
            }
            if g.pixels
                .iter()
                .any(|&(x, y)| gain(x, y) > bright && !patch.pixels.contains(&(x, y)))
            {
                return Err(AMBIGUOUS.into());
            }
            // Light on the first pilot cannot supply the surrounding
            // support for a flat glint or a change in exposure.
            let separate = g.pixels.iter().filter(|p| !red.pixels.contains(p)).count();
            if g.clipped
                || !g.compact()
                || g.span() > 2 * span
                || separate < MIN_BLUE_PIXELS
                || separate < count + BLUE_SUPPORT as usize
                || !g.pixels.iter().any(|&(x, y)| touches_red(x, y))
            {
                return Ok(());
            }
            let (mut sx, mut sy, mut weight) = (0., 0., 0.);
            // Gain on the first pilot can include exposure drift. Keep it
            // out of the centroid as well as the support count.
            for &(x, y) in g.pixels {
                if red.pixels.contains(&(x, y)) {
                    continue;
                }
                let w = f64::from(gain(x, y));
                sx += f64::from(x) * w;
                sy += f64::from(y) * w;
                weight += w;
            }
            let (x, y) = (sx / weight, sy / weight);
            if (cx - x).hypot(cy - y) > 1. {
                return Ok(());
            }
            center = Some((x, y));
            Ok(())
        },
    )?;
    Ok(center)
}

/// A faint dot can have a small bright core surrounded by a larger,
/// still well-defined spot. Check the connected light at half the core
/// threshold and use its less quantized center only if the two agree.
fn small_spot_center(
    core: &Group<'_>,
    window: Window,
    on: Frame<'_>,
    peak: u8,
    gain: impl Fn(u32, u32) -> u8,
    red: &RedSpot<'_>,
) -> Result<(f64, f64), String> {
    let local = neighborhood(core, window);
    let mut center = None;
    local.visit(
        |x, y| on.strength(x, y) > fraction(peak, 3, 8),
        |spot| {
            if !spot.pixels.contains(&core.pixels[0]) {
                return Ok(());
            }
            if spot.clipped || !spot.compact() || spot.span() > 2 * core.span() {
                return Err(NO_BLUE.into());
            }
            let (mut sx, mut sy, mut weight) = (0u64, 0u64, 0u64);
            let mut switched = 0;
            for &(x, y) in spot.pixels {
                let strength = on.strength(x, y);
                if red.pixels.contains(&(x, y))
                    || (strength > fraction(peak, 3, 4) && !core.pixels.contains(&(x, y)))
                {
                    return Err(NO_BLUE.into());
                }
                if gain(x, y) > peak / 3 {
                    switched += 1;
                }
                sx += u64::from(x) * u64::from(strength);
                sy += u64::from(y) * u64::from(strength);
                weight += u64::from(strength);
            }
            let x = sx as f64 / weight as f64;
            let y = sy as f64 / weight as f64;
            let (cx, cy) = core.center();
            if switched < MIN_BLUE_PIXELS
                || switched * 5 < spot.pixels.len() * 4
                || (x - cx).hypot(y - cy) > 1.
            {
                return Err(NO_BLUE.into());
            }
            center = Some((x, y));
            Ok(())
        },
    )?;
    center.ok_or_else(|| NO_BLUE.into())
}

/// A wide pilot can overlap the red fringe at one height and clear it at
/// the next. Subtract the red-only frame in the blue channel *before*
/// locating the center, so the overlap does not cut a wedge out of the dot.
/// This only refines an already validated spot, never finds a new one.
fn wide_blue_center(
    patch: &Group<'_>,
    window: Window,
    on: Frame<'_>,
    red: &RedSpot<'_>,
    peak: u8,
    center: (f64, f64),
) -> Result<(f64, f64), String> {
    let added = |x, y| on.image.get_pixel(x, y).0[2].saturating_sub(red.image.get_pixel(x, y).0[2]);
    let bright = fraction(peak, 3, 4);
    let is_core = |x, y| {
        let [r, g, b] = on.image.get_pixel(x, y).0;
        added(x, y) > bright && b.saturating_sub(r.max(g)) > b / 8
    };
    // Keep the small-spot estimator for narrow cores. Blend in the
    // wider footprint over a full support interval as exposure changes.
    let count = patch.pixels.iter().filter(|&&(x, y)| is_core(x, y)).count();
    let support = BLUE_SUPPORT as usize;
    if count <= 3 * support {
        return Ok(center);
    }
    // Far apart, there is no red fringe to compensate for. Fade the
    // correction out as the gap grows to the width of the bright core.
    let gap = red
        .pixels
        .iter()
        .map(|&(x, y)| (f64::from(x) - center.0).hypot(f64::from(y) - center.1))
        .fold(f64::INFINITY, f64::min);
    let width = f64::from(patch.span() + 1);
    let proximity = (2. * (1. - gap / width)).clamp(0., 1.);
    if proximity == 0. {
        return Ok(center);
    }
    // Count bright cores independently of the dimmer footprint. Two
    // reflections can share a halo, while one pilot can have two different
    // centroid estimates when the red mask cuts into its edge.
    let local = neighborhood(patch, window);
    let mut core = None;
    local.visit(is_core, |g| {
        if g.pixels.len() < support {
            return Ok(());
        }
        if core.is_some() {
            return Err(AMBIGUOUS.into());
        }
        // Anchor the footprint in this connected core. A stray bright
        // pixel may have appeared first in the patch.
        let shared = g.pixels.iter().filter(|p| patch.pixels.contains(p)).count();
        let point = (!g.clipped && g.compact() && shared == count).then(|| g.center());
        core = Some((g.pixels[0], shared, point));
        Ok(())
    })?;
    let (seed, shared, blue_core) = core.ok_or(NO_BLUE)?;
    if shared < support {
        return Err(NO_BLUE.into());
    }
    let mut result = center;
    local.visit(
        |x, y| added(x, y) > fraction(peak, 3, 8),
        |g| {
            if !g.pixels.contains(&seed) {
                if g.pixels
                    .iter()
                    .filter(|&&(x, y)| added(x, y) > bright)
                    .count()
                    >= support
                {
                    return Err(AMBIGUOUS.into());
                }
                return Ok(());
            }
            if g.clipped
                || !g.compact()
                || g.span() > 2 * patch.span()
                || g.pixels.len() < count + support
            {
                return Ok(());
            }
            let (mut sx, mut sy, mut sum) = (0., 0., 0.);
            for &(x, y) in g.pixels {
                let w = f64::from(added(x, y));
                sx += w * f64::from(x);
                sy += w * f64::from(y);
                sum += w;
            }
            let dx = sx / sum - center.0;
            let dy = sy / sum - center.1;
            // Only a stationary red overlap can explain a larger shift.
            // Both centers must agree within one pixel of the same compact
            // blue core, and restoring the masked edge must move toward red.
            if dx.hypot(dy) > 1. {
                let (cx, cy) = blue_core.ok_or(NO_BLUE)?;
                let toward_red = dx * (red.center.0 - center.0) + dy * (red.center.1 - center.1);
                if toward_red <= 0.
                    || (cx - center.0).hypot(cy - center.1) > 1.
                    || (cx - sx / sum).hypot(cy - sy / sum) > 1.
                    || !g.pixels.iter().any(|p| red.pixels.contains(p))
                    || !red.steady(on)
                {
                    return Err(NO_BLUE.into());
                }
            }
            let weight = proximity * ((count - 3 * support) as f64 / support as f64).min(1.);
            result = (center.0 + weight * dx, center.1 + weight * dy);
            Ok(())
        },
    )?;
    Ok(result)
}

fn blue_center(
    window: Window,
    on: Frame<'_>,
    points: &[[f64; 3]],
    mask: Mask,
    peak: u8,
    gain: impl Fn(u32, u32) -> u8,
    red: &RedSpot<'_>,
) -> Result<Option<(f64, f64)>, String> {
    let dim = matches!(mask, Mask::Diffuse(_));
    let [lo, hi] = inspect_points(points, None)?.image_row_range_px;
    let mut result = None;
    let mut isolated_pixel = false;
    let mut distinct_blue = false;
    let threshold = if dim {
        fraction(peak, 3, 8)
    } else {
        fraction(peak, 3, 4)
    };
    window.visit(
        |x, y| on.strength(x, y) > threshold,
        |group| {
            let n = group.pixels.len();
            // Exposure changes can light a few pixels of the existing red
            // pilot. Suppress only a sub-minimum fragment wholly inside its
            // measured footprint, regardless of which component comes first.
            if n < MIN_BLUE_PIXELS && group.pixels.iter().all(|p| red.pixels.contains(p)) {
                return Ok(());
            }
            let mut switched = 0;
            let mut distinct = 0;
            let mut red_growth = false;
            let mut blue_core = 0;
            let mut min = u8::MAX;
            let mut max = 0;
            let (mut sx, mut sy, mut weight) = (0u64, 0u64, 0u64);
            for &(x, y) in group.pixels {
                let strength = on.strength(x, y);
                min = min.min(strength);
                max = max.max(strength);
                let added = gain(x, y);
                if added > peak / 3 {
                    switched += 1;
                    let [r, g, b] = on.image.get_pixel(x, y).0;
                    if !dim && n < 150 && added > threshold && !red.pixels.contains(&(x, y)) {
                        red_growth |= r.saturating_sub(g.max(b)) > r / 8;
                        blue_core += u32::from(b.saturating_sub(r.max(g)) > b / 8);
                    }
                    if r.max(g).max(b) - r.min(g).min(b) > r.max(g).max(b) / 8 {
                        distinct += 1;
                    }
                }
                // Locate the complete core in the combined frame only.
                sx += u64::from(x) * u64::from(strength);
                sy += u64::from(y) * u64::from(strength);
                weight += u64::from(strength);
            }
            let candidate = !dim
                && !group.clipped
                && n < 150
                && group.span() <= 40
                && switched >= BLUE_SUPPORT as usize;
            let refine = |center: (f64, f64)| -> Result<_, String> {
                if !candidate || !(lo..=hi).contains(&center.1) {
                    return Ok(center);
                }
                let point = wide_blue_center(&group, window, on, red, peak, center)?;
                Ok(if (lo..=hi).contains(&point.1) {
                    point
                } else {
                    center
                })
            };
            let overlaps = candidate && group.pixels.iter().any(|p| red.pixels.contains(p));
            let mixed = candidate && red_growth && blue_core >= BLUE_SUPPORT;
            let check_touch = candidate && (n < MIN_BLUE_PIXELS || overlaps);
            let steady = (mixed || check_touch) && red.steady(on);
            if mixed && !steady {
                return Err(NO_BLUE.into());
            }
            if check_touch && steady {
                let mut center = touching_center(&group, window, peak, &gain, red)?;
                // A red halo can join the switched region and make its
                // outline too broad. Only recover a distinct blue core
                // when the first pilot is still present at the same spot.
                if overlaps
                    && switched * 5 < n * 4
                    && !partial_overlap(group.pixels, red, on, peak, &gain)
                    && (lo..=hi).contains(&(sy as f64 / weight as f64))
                    && (center.is_none() || mixed)
                {
                    center = resolved_blue(&group, window, on, peak, &gain, red)?;
                }
                if let Some(center) = center
                    && (lo..=hi).contains(&center.1)
                {
                    if result.is_some() {
                        return Err(AMBIGUOUS.into());
                    }
                    distinct_blue = blue_core >= BLUE_SUPPORT;
                    result = Some(refine(center)?);
                    return Ok(());
                }
            }
            if switched * 2 < n || (dim && n < 64) {
                return Ok(());
            }
            let x = sx as f64 / weight as f64;
            let y = sy as f64 / weight as f64;
            // The endpoint X is only a lateral filter for out-of-range dots.
            // Never clamp the row used for the actual height lookup.
            let reference = inspect_points(points, Some(y.clamp(lo, hi)))?
                .row_lookup
                .ok_or(NO_BLUE)?;
            if (reference.reference_x_px - x).abs() > 80. {
                return Ok(());
            }
            if let Mask::Diffuse(Some((cx, cy))) = mask
                && !group.clipped
                && group.span() <= 72
                && (cx - x).hypot(cy - y) <= 8.
            {
                return Ok(());
            }
            // Defer an isolated pixel until the whole frame is checked.
            // Keep even a one-pixel peak if it has a dimmer halo.
            if n == 1 && !group.clipped {
                let (x, y) = group.pixels[0];
                let halo = fraction(peak, 3, 8);
                if !(y - 1..=y + 1)
                    .any(|j| (x - 1..=x + 1).any(|i| (i, j) != (x, y) && on.strength(i, j) > halo))
                {
                    isolated_pixel = true;
                    return Ok(());
                }
            }
            if result.is_some() {
                return Err(AMBIGUOUS.into());
            }
            let outside = !(lo..=hi).contains(&y);
            let broad = group.span() > 40 || n > 1200;
            if group.clipped || group.span() > 48 || n > 1800 {
                return Err(NO_BLUE.into());
            }
            // Reject thin streaks, flat pinprick glints and weak changes.
            // A small core with little intensity variation can also be
            // corroborated by chroma, regardless of the dominant channel.
            if !group.compact() || (n < 80 && max - min <= max / 20 && distinct * 4 < n) {
                return Err(NO_BLUE.into());
            }
            if switched * 5 < n * 4
                && (dim
                    || outside
                    || broad
                    || (n < 150 && !partial_overlap(group.pixels, red, on, peak, &gain)))
            {
                return Err(NO_BLUE.into());
            }
            let center = if n < MIN_BLUE_PIXELS {
                if dim || outside || n < BLUE_SUPPORT as usize || switched != n {
                    return Err(NO_BLUE.into());
                }
                let center = small_spot_center(&group, window, on, peak, &gain, red)?;
                if !(lo..=hi).contains(&center.1) {
                    return Err(NO_BLUE.into());
                }
                center
            } else {
                (x, y)
            };
            // Refine only a verified, in-range spot. A different feature
            // must never displace a calibrated reading or change an endpoint.
            let center = if candidate
                && !overlaps
                && !outside
                && let Some((bx, by)) = resolved_blue(&group, window, on, peak, &gain, red)?
                && (lo..=hi).contains(&by)
            {
                refine_center(center, (bx, by))
            } else {
                center
            };
            distinct_blue = blue_core >= BLUE_SUPPORT;
            result = Some(refine(center)?);
            Ok(())
        },
    )?;
    // With fully saturated overlap or out-of-range feedback we cannot
    // independently identify the blue core. Keep rejecting extra light.
    if isolated_pixel && (!distinct_blue || result.is_none_or(|(_, y)| !(lo..=hi).contains(&y))) {
        return Err(NO_BLUE.into());
    }
    Ok(result)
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
    fn subpixel_refinement_is_continuous_and_bounded() {
        let center = (12., 20.);
        let at = |dy| refine_center(center, (12., 20. + dy)).1;
        assert_eq!(at(0.), 20.);
        assert_eq!(at(0.249), 20.249);
        assert_eq!(at(0.251), 20.25);
        assert_eq!(at(-0.375), 19.75);
        assert_eq!(at(0.625), 20.125);
        assert_eq!(at(0.75), 20.);
        assert_eq!(refine_center(center, (12.6, 20.6)), center);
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
    fn wide_refinement_only_compensates_for_nearby_red_light() {
        let mut off = RgbImage::new(64, 64);
        let mut on = off.clone();
        paint(&mut off, 28, 36, 8, 6, [220, 0, 0]);
        paint(&mut on, 26, 26, 12, 12, [0, 0, 120]);
        paint(&mut on, 28, 28, 8, 8, [0, 0, 210]);
        let window = Window {
            left: 0,
            right: 63,
            top: 0,
            bottom: 63,
        };
        let mut red = red_spot(window, Frame::new(window, &off), 220).unwrap();
        let blue = Frame::new(window, &on);
        let mut visited = false;
        window
            .visit(
                |x, y| on.get_pixel(x, y).0[2] > 180,
                |group| {
                    visited = true;
                    let core = (31.5, 31.);
                    let point = wide_blue_center(&group, window, blue, &red, 210, core)?;
                    assert!(point.1 > core.1 && point.1 <= 31.5);
                    // A distant pilot cannot mask part of this spot.
                    for p in &mut red.pixels {
                        p.1 += 16;
                    }
                    assert_eq!(
                        wide_blue_center(&group, window, blue, &red, 210, core)?,
                        core
                    );
                    Ok(())
                },
            )
            .unwrap();
        assert!(visited);
    }

    #[test]
    fn wide_pilot_distinguishes_a_masked_edge_from_two_cores_in_one_halo() {
        let window = Window {
            left: 0,
            right: 63,
            top: 0,
            bottom: 63,
        };
        let mut off = RgbImage::new(64, 64);
        paint(&mut off, 28, 36, 8, 6, [220, 0, 0]);
        let red = red_spot(window, Frame::new(window, &off), 220).unwrap();
        let mut on = off.clone();
        // The blue halo extends onto the red spot, leaving one compact
        // core at (31.5, 31.5) between the two estimates.
        for y in 27..39 {
            for x in 26..38 {
                on.get_pixel_mut(x, y).0[2] = 110;
            }
        }
        paint(&mut on, 28, 28, 8, 8, [0, 0, 210]);
        let pixels: Vec<_> = (28..36)
            .flat_map(|x| (28..36).map(move |y| (x, y)))
            .collect();
        let patch = Group {
            pixels: &pixels,
            bounds: Window {
                left: 28,
                right: 35,
                top: 28,
                bottom: 35,
            },
            clipped: false,
        };
        let refine = |frame: &RgbImage, y| {
            wide_blue_center(
                &patch,
                window,
                Frame::new(window, frame),
                &red,
                210,
                (31.5, y),
            )
        };
        let (_, y) = refine(&on, 30.75).unwrap();
        // The proximity blend should restore the lower edge.
        assert!((31.5..32.5).contains(&y), "{y}");
        // Without corroboration, report a weak measurement, not a duplicate.
        assert_eq!(refine(&on, 30.0).unwrap_err(), NO_BLUE);
        let mut lost_red = on.clone();
        paint(&mut lost_red, 28, 36, 8, 6, [0, 0, 110]);
        assert_eq!(refine(&lost_red, 30.75).unwrap_err(), NO_BLUE);
        // A second bright core connected by the same dim pixels is ambiguous.
        for x in [24, 37] {
            let mut reflection = on.clone();
            paint(&mut reflection, x, 28, 3, 4, [0, 0, 210]);
            assert_eq!(refine(&reflection, 31.5).unwrap_err(), AMBIGUOUS);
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
