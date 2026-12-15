//! Place the laser's own camera picture on the bed from one framed outline.
//!
//! The factory camera calibration describes the lens and where the camera
//! sits over the flat surface at focus, in millimeters. It does not say where
//! the scanner's field lies on that surface. One outline framed with the
//! positioning light, found in the camera picture, gives that: a shift and a
//! turn.

use beambench_common::{AlignmentPoint, AlignmentPointSet, PinholeLens};
use image::RgbImage;

pub(crate) const NO_OUTLINE: &str = "The camera did not see the framed outline. Switch on the laser-power button on the front of the laser, put something flat and plain under the lens, then try again.";
const PARTIAL_OUTLINE: &str = "The camera saw only part of the framed outline. Put something flat and plain, at least 60 mm across, under the middle of the lens, then try again.";
const SCENE_CHANGED: &str = "The camera picture changed while the outline was framed. Keep the lid and the light as they are, then try again.";

/// The outline the positioning light draws, in field millimeters from the
/// field center. No turn or mirror image of it fits itself, so one picture
/// also tells left from right and front from back.
pub(crate) const OUTLINE_MM: [(f64, f64); 4] = [(-20., -20.), (20., -20.), (20., 0.), (-20., 20.)];

/// The lens, and the camera's place over the flat surface at focus.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CameraPose {
    pub(crate) lens: PinholeLens,
    /// Surface millimeters to lens-corrected pixels, and back.
    to_image: [f64; 9],
    to_surface: [f64; 9],
}

fn rotation_matrix(axis_angle: [f64; 3]) -> [f64; 9] {
    let angle = axis_angle.iter().map(|v| v * v).sum::<f64>().sqrt();
    if angle < 1e-12 {
        return [1., 0., 0., 0., 1., 0., 0., 0., 1.];
    }
    let [x, y, z] = axis_angle.map(|v| v / angle);
    let (s, c) = angle.sin_cos();
    let k = 1. - c;
    [
        c + x * x * k,
        x * y * k - z * s,
        x * z * k + y * s,
        y * x * k + z * s,
        c + y * y * k,
        y * z * k - x * s,
        z * x * k - y * s,
        z * y * k + x * s,
        c + z * z * k,
    ]
}

fn inverse(m: [f64; 9]) -> Option<[f64; 9]> {
    let [a, b, c, d, e, f, g, h, i] = m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    Some(
        [
            e * i - f * h,
            c * h - b * i,
            b * f - c * e,
            f * g - d * i,
            a * i - c * g,
            c * d - a * f,
            d * h - e * g,
            b * g - a * h,
            a * e - b * d,
        ]
        .map(|v| v / det),
    )
}

/// Apply a plane-to-plane map. `None` behind the camera or at infinity.
fn project(m: &[f64; 9], (x, y): (f64, f64)) -> Option<(f64, f64)> {
    let w = m[6] * x + m[7] * y + m[8];
    let point = (
        (m[0] * x + m[1] * y + m[2]) / w,
        (m[3] * x + m[4] * y + m[5]) / w,
    );
    (w.abs() > 1e-9 && point.0.is_finite() && point.1.is_finite()).then_some(point)
}

impl CameraPose {
    /// `rotation` is an axis-angle vector and `translation` is in
    /// millimeters, both from the surface to the camera.
    pub(crate) fn new(
        lens: PinholeLens,
        rotation: [f64; 3],
        translation: [f64; 3],
    ) -> Option<Self> {
        let r = rotation_matrix(rotation);
        let [fx, fy] = lens.focal_px;
        let [cx, cy] = lens.center_px;
        let column = |v: [f64; 3]| [fx * v[0] + cx * v[2], fy * v[1] + cy * v[2], v[2]];
        let (a, b, t) = (
            column([r[0], r[3], r[6]]),
            column([r[1], r[4], r[7]]),
            column(translation),
        );
        let to_image = [a[0], b[0], t[0], a[1], b[1], t[1], a[2], b[2], t[2]];
        Some(Self {
            lens,
            to_image,
            to_surface: inverse(to_image)?,
        })
    }

    /// Where a camera pixel looks on the surface, in millimeters.
    pub(crate) fn surface_point(&self, pixel: (f64, f64)) -> Option<(f64, f64)> {
        let point = project(&self.to_surface, self.lens.undistort_pixel(pixel)?)?;
        // A point behind the camera maps back with a negative depth.
        (self.to_image[6] * point.0 + self.to_image[7] * point.1 + self.to_image[8] > 0.)
            .then_some(point)
    }

    /// The camera pixel that shows a surface point.
    pub(crate) fn pixel(&self, surface: (f64, f64)) -> Option<(f64, f64)> {
        if self.to_image[6] * surface.0 + self.to_image[7] * surface.1 + self.to_image[8] <= 0. {
            return None;
        }
        let corrected = project(&self.to_image, surface)?;
        let [fx, fy] = self.lens.focal_px;
        let [cx, cy] = self.lens.center_px;
        let [k1, k2, p1, p2, k3] = self.lens.distortion;
        let (x, y) = ((corrected.0 - cx) / fx, (corrected.1 - cy) / fy);
        let r2 = x * x + y * y;
        let radial = 1. + r2 * (k1 + r2 * (k2 + r2 * k3));
        let pixel = (
            (x * radial + 2. * p1 * x * y + p2 * (r2 + 2. * x * x)) * fx + cx,
            (y * radial + p1 * (r2 + 2. * y * y) + 2. * p2 * x * y) * fy + cy,
        );
        // Far outside the picture the lens model folds back on itself.
        let back = self.lens.undistort_pixel(pixel)?;
        ((back.0 - corrected.0).abs() < 0.01 && (back.1 - corrected.1).abs() < 0.01)
            .then_some(pixel)
    }
}

/// Keep the brighter of two pictures in `into`, channel by channel. Several
/// pictures of a moving light then show all of its path.
pub(crate) fn keep_brightest(into: &mut RgbImage, other: &RgbImage) -> Result<(), String> {
    if into.dimensions() != other.dimensions() {
        return Err("The camera changed its picture size.".into());
    }
    for (a, b) in into.iter_mut().zip(other.iter()) {
        *a = (*a).max(*b);
    }
    Ok(())
}

/// Where the positioning light drew: the pixels that turned blue between the
/// picture without the outline and the picture with it. Each is x, y in
/// pixels and a weight.
pub(crate) fn outline_pixels(without: &RgbImage, with: &RgbImage) -> Result<Vec<[f64; 3]>, String> {
    // The light is the diode at low power, so it adds blue and little else.
    const FLOOR: usize = 25;
    const BRIGHTEST: usize = 500;
    const FEWEST: usize = 300;
    const MOST: usize = 200_000;
    if without.dimensions() != with.dimensions() {
        return Err("The camera changed its picture size.".into());
    }
    let blue = |before: &[u8; 3], after: &[u8; 3]| -> usize {
        let gain = |i: usize| i32::from(after[i]) - i32::from(before[i]);
        (gain(2) - gain(0).max(gain(1)) / 2).clamp(0, 255) as usize
    };
    let pairs = || {
        without
            .as_raw()
            .as_chunks::<3>()
            .0
            .iter()
            .zip(with.as_raw().as_chunks::<3>().0)
    };
    let mut histogram = [0usize; 256];
    for (before, after) in pairs() {
        histogram[blue(before, after)] += 1;
    }
    // The level of the outline's own brightness: its 500th brightest pixel.
    let mut seen = 0;
    let mut level = 0;
    for value in (0..256).rev() {
        seen += histogram[value];
        if seen >= BRIGHTEST {
            level = value;
            break;
        }
    }
    let threshold = FLOOR.max(level * 3 / 10);
    let count: usize = histogram[threshold..].iter().sum();
    if count < FEWEST {
        return Err(NO_OUTLINE.into());
    }
    if count > MOST {
        return Err(SCENE_CHANGED.into());
    }
    let width = without.width() as usize;
    Ok(pairs()
        .enumerate()
        .filter_map(|(index, (before, after))| {
            let value = blue(before, after);
            (value >= threshold).then(|| {
                [
                    (index % width) as f64 + 0.5,
                    (index / width) as f64 + 0.5,
                    value as f64,
                ]
            })
        })
        .collect())
}

/// Where the scanner's field lies on the surface the camera is calibrated
/// for: a turn, a shift, and whether the two are mirror images.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    cos: f64,
    sin: f64,
    mirrored: bool,
    shift: (f64, f64),
}

impl Placement {
    fn turned(angle: f64, mirrored: bool) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self {
            cos,
            sin,
            mirrored,
            shift: (0., 0.),
        }
    }

    /// Field millimeters from the field center, to surface millimeters.
    pub(crate) fn surface_point(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let y = if self.mirrored { -y } else { y };
        (
            self.shift.0 + self.cos * x - self.sin * y,
            self.shift.1 + self.sin * x + self.cos * y,
        )
    }

    fn field_point(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let (x, y) = (x - self.shift.0, y - self.shift.1);
        let turned = (self.cos * x + self.sin * y, -self.sin * x + self.cos * y);
        (turned.0, if self.mirrored { -turned.1 } else { turned.1 })
    }

    fn angle(&self) -> f64 {
        self.sin.atan2(self.cos)
    }
}

fn distance((ax, ay): (f64, f64), (bx, by): (f64, f64)) -> f64 {
    (ax - bx).hypot(ay - by)
}

/// The nearest point of the closed outline.
fn nearest_on_outline(outline: &[(f64, f64)], p: (f64, f64)) -> (f64, f64) {
    let mut best = (f64::INFINITY, p);
    for (i, &a) in outline.iter().enumerate() {
        let b = outline[(i + 1) % outline.len()];
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let along =
            (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-12)).clamp(0., 1.);
        let q = (a.0 + along * dx, a.1 + along * dy);
        let d = distance(p, q);
        if d < best.0 {
            best = (d, q);
        }
    }
    best.1
}

/// Points along each side of the closed outline, half a millimeter apart.
fn outline_samples(outline: &[(f64, f64)]) -> Vec<Vec<(f64, f64)>> {
    (0..outline.len())
        .map(|i| {
            let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
            let steps = (distance(a, b) / 0.5).ceil().max(1.) as usize;
            (0..steps)
                .map(|step| {
                    let t = step as f64 / steps as f64;
                    (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
                })
                .collect()
        })
        .collect()
}

/// An outline point, the surface point it should lie on, and a weight.
type Pair = ((f64, f64), (f64, f64), f64);

/// The turn and shift that best lay outline points on surface points.
fn best_rigid(pairs: &[Pair], mirrored: bool) -> Option<Placement> {
    let flip = |q: (f64, f64)| (q.0, if mirrored { -q.1 } else { q.1 });
    let total: f64 = pairs.iter().map(|pair| pair.2).sum();
    if total.is_nan() || total <= 0. {
        return None;
    }
    let mean = |pick: &dyn Fn(&Pair) -> (f64, f64)| {
        let sum = pairs.iter().fold((0., 0.), |sum, pair| {
            let point = pick(pair);
            (sum.0 + pair.2 * point.0, sum.1 + pair.2 * point.1)
        });
        (sum.0 / total, sum.1 / total)
    };
    let from = mean(&|pair| flip(pair.0));
    let to = mean(&|pair| pair.1);
    let (mut dot, mut cross) = (0., 0.);
    for &(q, p, weight) in pairs {
        let q = flip(q);
        let (qx, qy) = (q.0 - from.0, q.1 - from.1);
        let (px, py) = (p.0 - to.0, p.1 - to.1);
        dot += weight * (qx * px + qy * py);
        cross += weight * (qx * py - qy * px);
    }
    let mut placement = Placement::turned(cross.atan2(dot), mirrored);
    let turned = (
        placement.cos * from.0 - placement.sin * from.1,
        placement.sin * from.0 + placement.cos * from.1,
    );
    placement.shift = (to.0 - turned.0, to.1 - turned.1);
    Some(placement)
}

/// Pull a placement onto the points, trusting far points less each round.
fn settle(
    mut placement: Placement,
    points: &[[f64; 3]],
    outline: &[(f64, f64)],
    reaches_mm: &[f64],
) -> Option<Placement> {
    for &reach in reaches_mm {
        let pairs: Vec<_> = points
            .iter()
            .map(|&[x, y, weight]| {
                let field = placement.field_point((x, y));
                let nearest = nearest_on_outline(outline, field);
                let off = distance(field, nearest);
                let trust = if off <= reach {
                    1.
                } else {
                    (reach / off).powi(2)
                };
                (nearest, (x, y), weight * trust)
            })
            .collect();
        placement = best_rigid(&pairs, placement.mirrored)?;
    }
    Some(placement)
}

/// How far the points and the placed outline are from each other, in
/// millimeters, counting both the points off the outline and the outline
/// without points. Far misses count as `CAP_MM`.
fn mismatch(
    placement: &Placement,
    points: &[[f64; 3]],
    outline: &[(f64, f64)],
    samples: &[(f64, f64)],
) -> f64 {
    const CAP_MM: f64 = 3.;
    let fields: Vec<_> = points
        .iter()
        .map(|&[x, y, _]| placement.field_point((x, y)))
        .collect();
    let (mut off, mut total) = (0., 0.);
    for (field, point) in fields.iter().zip(points) {
        off += point[2] * distance(*field, nearest_on_outline(outline, *field)).min(CAP_MM);
        total += point[2];
    }
    let bare: f64 = samples
        .iter()
        .map(|&sample| nearest_distance(&fields, sample).min(CAP_MM))
        .sum();
    off / total.max(1e-12) + bare / samples.len() as f64
}

fn nearest_distance(points: &[(f64, f64)], to: (f64, f64)) -> f64 {
    points
        .iter()
        .map(|&p| (p.0 - to.0).powi(2) + (p.1 - to.1).powi(2))
        .fold(f64::INFINITY, f64::min)
        .sqrt()
}

fn weighted_median(values: &mut [(f64, f64)]) -> f64 {
    values.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = values.iter().map(|v| v.1).sum::<f64>() / 2.;
    let mut seen = 0.;
    for &(value, weight) in values.iter() {
        seen += weight;
        if seen >= half {
            return value;
        }
    }
    values.last().map_or(0., |v| v.0)
}

/// Find the framed outline among surface points (x, y in millimeters and a
/// weight) and say where the field lies. Refuses when the outline is not
/// clearly there, so a reflection is never taken for it.
pub(crate) fn place_outline(
    points: &[[f64; 3]],
    outline: &[(f64, f64)],
) -> Result<Placement, String> {
    const SEARCH_POINTS: usize = 2500;
    // Stray light elsewhere in the picture is not part of the outline: keep
    // what lies around the middle of the bright points.
    let reach = outline
        .iter()
        .flat_map(|&a| outline.iter().map(move |&b| distance(a, b)))
        .fold(0., f64::max);
    let mut near: Vec<[f64; 3]> = points.to_vec();
    for _ in 0..2 {
        let middle = (
            weighted_median(&mut near.iter().map(|p| (p[0], p[2])).collect::<Vec<_>>()),
            weighted_median(&mut near.iter().map(|p| (p[1], p[2])).collect::<Vec<_>>()),
        );
        near = points
            .iter()
            .copied()
            .filter(|p| distance((p[0], p[1]), middle) <= reach)
            .collect();
        if near.is_empty() {
            return Err(NO_OUTLINE.into());
        }
    }
    let step = near.len().div_ceil(SEARCH_POINTS).max(1);
    let few: Vec<[f64; 3]> = near.iter().copied().step_by(step).collect();
    let sides = outline_samples(outline);
    let samples = sides.concat();
    let total: f64 = few.iter().map(|p| p[2]).sum();
    let center = few.iter().fold((0., 0.), |sum, p| {
        (sum.0 + p[2] * p[0] / total, sum.1 + p[2] * p[1] / total)
    });
    let outline_center = samples.iter().fold((0., 0.), |sum, p| {
        (
            sum.0 + p.0 / samples.len() as f64,
            sum.1 + p.1 / samples.len() as f64,
        )
    });

    // Try every way round, then let each settle onto the points.
    let mut found: Vec<(f64, Placement)> = Vec::new();
    for mirrored in [false, true] {
        for turn in 0..24 {
            let mut start =
                Placement::turned(f64::from(turn) * std::f64::consts::TAU / 24., mirrored);
            let placed = start.surface_point(outline_center);
            start.shift = (center.0 - placed.0, center.1 - placed.1);
            if let Some(settled) = settle(
                start,
                &few,
                outline,
                &[
                    12., 12., 8., 8., 5., 5., 3., 3., 2., 2., 1.5, 1.5, 1., 1., 1., 1.,
                ],
            ) {
                found.push((mismatch(&settled, &few, outline, &samples), settled));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let &(best_mismatch, best) = found.first().ok_or(NO_OUTLINE)?;
    // The light draws a dotted line about a millimeter wide. A good fit is
    // around half a millimeter; the wrong way round is two or more.
    if best_mismatch > 1.2 {
        return Err(PARTIAL_OUTLINE.into());
    }
    let another_way_fits = found.iter().any(|(other_mismatch, other)| {
        let turn = (other.angle() - best.angle()).rem_euclid(std::f64::consts::TAU);
        (other.mirrored != best.mirrored || turn.min(std::f64::consts::TAU - turn) > 0.35)
            && *other_mismatch < best_mismatch + 0.5
    });
    if another_way_fits {
        return Err(PARTIAL_OUTLINE.into());
    }
    let placement = settle(best, &near, outline, &[1., 1., 1., 0.7, 0.7, 0.7]).ok_or(NO_OUTLINE)?;
    // A side that fell off the workpiece lets the outline slide or turn, so
    // every side must be seen, and most of the outline.
    let fields: Vec<_> = near
        .iter()
        .map(|&[x, y, _]| placement.field_point((x, y)))
        .collect();
    let seen = |side: &Vec<(f64, f64)>| {
        side.iter()
            .filter(|&&sample| nearest_distance(&fields, sample) <= 0.8)
            .count()
    };
    let seen: Vec<usize> = sides.iter().map(seen).collect();
    if sides
        .iter()
        .zip(&seen)
        .any(|(side, seen)| seen * 2 < side.len())
        || seen.iter().sum::<usize>() * 10 < samples.len() * 7
    {
        return Err(PARTIAL_OUTLINE.into());
    }
    Ok(placement)
}

/// Pairs of camera pixel and bed position across the bed, for the alignment
/// solver. `bed_to_field` turns a bed position into field millimeters from
/// the field center, the way a job does.
pub(crate) fn alignment_points(
    pose: &CameraPose,
    placement: &Placement,
    bed_mm: (f64, f64),
    image_px: (u32, u32),
    bed_to_field: impl Fn((f64, f64)) -> (f64, f64),
) -> Result<AlignmentPointSet, String> {
    const STEPS: u32 = 8;
    let mut points = Vec::new();
    for row in 0..=STEPS {
        for column in 0..=STEPS {
            let bed = (
                bed_mm.0 * f64::from(column) / f64::from(STEPS),
                bed_mm.1 * f64::from(row) / f64::from(STEPS),
            );
            let Some((x, y)) = pose.pixel(placement.surface_point(bed_to_field(bed))) else {
                continue;
            };
            if (1.0..f64::from(image_px.0) - 1.).contains(&x)
                && (1.0..f64::from(image_px.1) - 1.).contains(&y)
            {
                points.push(AlignmentPoint {
                    camera_x: x,
                    camera_y: y,
                    workspace_x_mm: bed.0,
                    workspace_y_mm: bed.1,
                });
            }
        }
    }
    // A camera that shows only a corner of the bed cannot be placed on it.
    if points.len() < 16 {
        return Err("The camera does not show enough of the bed to place its picture.".into());
    }
    Ok(AlignmentPointSet { points })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A made-up camera, tilted and off to one side like a real one.
    fn pose() -> CameraPose {
        CameraPose::new(
            PinholeLens {
                focal_px: [900., 880.],
                center_px: [640., 470.],
                distortion: [0.05, -0.08, 0.002, -0.001, 0.03],
            },
            [0.25, -0.2, 1.4],
            [60., -90., 240.],
        )
        .unwrap()
    }

    fn field() -> Placement {
        let mut placement = Placement::turned(0.9, true);
        placement.shift = (72., 55.);
        placement
    }

    /// A dark picture and one with `outline` drawn by a blue light.
    fn pictures(
        pose: &CameraPose,
        placement: &Placement,
        outline: &[(f64, f64)],
    ) -> (RgbImage, RgbImage) {
        let dark = RgbImage::from_pixel(1280, 960, Rgb([12, 14, 16]));
        let mut lit = dark.clone();
        for sample in outline_samples(outline).concat() {
            let (x, y) = pose.pixel(placement.surface_point(sample)).unwrap();
            for (dx, dy) in [(0i64, 0i64), (1, 0), (0, 1), (-1, 0), (0, -1)] {
                let (px, py) = (
                    (x.floor() as i64 + dx) as u32,
                    (y.floor() as i64 + dy) as u32,
                );
                lit.put_pixel(px, py, Rgb([60, 90, 230]));
            }
        }
        (dark, lit)
    }

    fn surface_points(pose: &CameraPose, dark: &RgbImage, lit: &RgbImage) -> Vec<[f64; 3]> {
        outline_pixels(dark, lit)
            .unwrap()
            .into_iter()
            .filter_map(|[x, y, weight]| {
                pose.surface_point((x, y)).map(|(sx, sy)| [sx, sy, weight])
            })
            .collect()
    }

    #[test]
    fn a_pixel_and_its_place_on_the_surface_agree_both_ways() {
        let pose = pose();
        for surface in [(0., 0.), (80., 40.), (-30., 120.), (150., -20.)] {
            let pixel = pose.pixel(surface).unwrap();
            let back = pose.surface_point(pixel).unwrap();
            assert!(
                distance(back, surface) < 1e-3,
                "{surface:?} {pixel:?} {back:?}"
            );
        }
        // Straight under a camera that looks straight down, one millimeter
        // is the focal length over the height, in pixels.
        let level = CameraPose::new(
            PinholeLens {
                focal_px: [1000., 1000.],
                center_px: [500., 400.],
                distortion: [0.; 5],
            },
            [0.; 3],
            [0., 0., 250.],
        )
        .unwrap();
        assert_eq!(level.pixel((0., 0.)), Some((500., 400.)));
        assert_eq!(level.pixel((10., -5.)), Some((540., 380.)));
        // A point behind the camera is not in any picture.
        let behind = CameraPose::new(level.lens, [0.; 3], [0., 0., -250.]).unwrap();
        assert_eq!(behind.pixel((0., 0.)), None);
    }

    #[test]
    fn finds_the_field_from_one_framed_outline_whichever_way_round_it_lies() {
        let pose = pose();
        for (angle, mirrored, shift) in [
            (0.9, true, (72., 55.)),
            (-2.4, false, (60., 70.)),
            (0.02, false, (85., 40.)),
            (3.1, true, (50., 62.)),
        ] {
            let mut truth = Placement::turned(angle, mirrored);
            truth.shift = shift;
            let (dark, lit) = pictures(&pose, &truth, &OUTLINE_MM);
            let found = place_outline(&surface_points(&pose, &dark, &lit), &OUTLINE_MM).unwrap();
            assert_eq!(found.mirrored, mirrored);
            // Across the whole bed the two agree to a fraction of a millimeter.
            for corner in [(-85., -85.), (85., -85.), (85., 85.), (-85., 85.)] {
                let off = distance(found.surface_point(corner), truth.surface_point(corner));
                assert!(off < 0.35, "{angle} {mirrored}: {off} mm at {corner:?}");
            }
        }
    }

    #[test]
    fn stray_light_elsewhere_in_the_picture_does_not_move_the_result() {
        let pose = pose();
        let truth = field();
        let (dark, mut lit) = pictures(&pose, &truth, &OUTLINE_MM);
        // A reflection far from the outline, and a bright white lamp.
        for x in 40..160 {
            for y in 30..36 {
                lit.put_pixel(x, y, Rgb([40, 60, 200]));
                lit.put_pixel(x + 900, y + 800, Rgb([250, 250, 250]));
            }
        }
        let found = place_outline(&surface_points(&pose, &dark, &lit), &OUTLINE_MM).unwrap();
        let off = distance(
            found.surface_point((85., 85.)),
            truth.surface_point((85., 85.)),
        );
        assert!(off < 0.35, "{off}");
    }

    #[test]
    fn refuses_when_the_outline_is_missing_partial_or_another_shape() {
        let pose = pose();
        let truth = field();
        let dark = RgbImage::from_pixel(1280, 960, Rgb([12, 14, 16]));
        // Nothing was framed, or only the resting spot is there.
        assert_eq!(outline_pixels(&dark, &dark).unwrap_err(), NO_OUTLINE);
        let mut spot = dark.clone();
        for x in 600..608 {
            for y in 400..408 {
                spot.put_pixel(x, y, Rgb([60, 90, 230]));
            }
        }
        assert_eq!(outline_pixels(&dark, &spot).unwrap_err(), NO_OUTLINE);
        // The lamp came on between the pictures.
        let bright = RgbImage::from_pixel(1280, 960, Rgb([40, 60, 200]));
        assert_eq!(outline_pixels(&dark, &bright).unwrap_err(), SCENE_CHANGED);
        // Half of the outline fell off the workpiece.
        let (_, half) = pictures(
            &pose,
            &truth,
            &[OUTLINE_MM[0], OUTLINE_MM[1], OUTLINE_MM[1], OUTLINE_MM[2]],
        );
        assert_eq!(
            place_outline(&surface_points(&pose, &dark, &half), &OUTLINE_MM).unwrap_err(),
            PARTIAL_OUTLINE
        );
        // One side fell off: the outline is traced there and back, so the
        // side from the last corner to the first is never drawn.
        let [a, b, c, d] = OUTLINE_MM;
        let (_, three_sides) = pictures(&pose, &truth, &[a, b, c, d, c, b]);
        assert_eq!(
            place_outline(&surface_points(&pose, &dark, &three_sides), &OUTLINE_MM).unwrap_err(),
            PARTIAL_OUTLINE
        );
        // A square has no way round of its own.
        let square = [(-20., -20.), (20., -20.), (20., 20.), (-20., 20.)];
        let (_, drawn) = pictures(&pose, &truth, &square);
        assert_eq!(
            place_outline(&surface_points(&pose, &dark, &drawn), &OUTLINE_MM).unwrap_err(),
            PARTIAL_OUTLINE
        );
    }

    #[test]
    fn spreads_alignment_points_over_the_part_of_the_bed_the_camera_shows() {
        let pose = pose();
        let truth = field();
        let to_field = |(x, y): (f64, f64)| (x - 85., 85. - y);
        let set = alignment_points(&pose, &truth, (170., 170.), (1280, 960), to_field).unwrap();
        assert!(set.points.len() >= 16);
        for point in &set.points {
            let surface =
                truth.surface_point(to_field((point.workspace_x_mm, point.workspace_y_mm)));
            let seen = pose
                .surface_point((point.camera_x, point.camera_y))
                .unwrap();
            assert!(distance(surface, seen) < 1e-3);
        }
        // A camera that looks away from the bed places nothing.
        let mut away = truth;
        away.shift = (5000., 5000.);
        assert!(alignment_points(&pose, &away, (170., 170.), (1280, 960), to_field).is_err());
    }
}
