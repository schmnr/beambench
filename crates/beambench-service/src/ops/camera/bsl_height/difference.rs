//! G3 measurement from two native, stationary pilot frames. No motion authority.
use super::{components::Window, inspect_points, parse_points, read_table, spot::FocusSpot};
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
    fn from_track(points: &[[f64; 3]]) -> Result<Self, String> {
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
        Ok(Self {
            left: (left.floor() as u32).saturating_sub(left_margin),
            right: (right.ceil() as u32 + right_margin).min(3263),
            top: (lo.floor() as u32).saturating_sub((span / 4.).ceil().max(40.) as u32),
            bottom: (hi.ceil() as u32 + (span * 0.4).ceil().max(40.) as u32).min(2447),
        })
    }
}

const AMBIGUOUS: &str =
    "More than one possible blue focus spot. Check for reflections on the workpiece.";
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
    let window = Window::from_track(&points)?;
    let red = red_center(window, off)?;
    let [lo, hi] = inspect_points(&points, None)?.image_row_range_px;
    let bright = blue_center(window, off, on, &points, Mask::Bright)?;
    let (x, y) = if let Some((x, y)) = bright {
        // At the ends, don't let a bright reflection hide a second, dimmer
        // switched spot. The two masks may see different parts of one core.
        if (!(lo..=hi).contains(&red.1) || !(lo..=hi).contains(&y))
            && blue_center(window, off, on, &points, Mask::Blue(bright))?.is_some()
        {
            return Err(AMBIGUOUS.into());
        }
        (x, y)
    } else {
        // A diffuse spot can guide recovery, never supply a precision height.
        blue_center(window, off, on, &points, Mask::Blue(None))?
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

fn red_center(window: Window, off: &RgbImage) -> Result<(f64, f64), String> {
    let mut result = None;
    let mut red_pixels = 0;
    window.visit(
        |x, y| {
            let [r, g, b] = off.get_pixel(x, y).0;
            // A saturated white core can join two red lobes.
            (r > 80 && r.saturating_sub(g) > 45 && r >= b) || r.min(g).min(b) > 240
        },
        |group| {
            let mut colored = 0;
            let (mut bright, mut edge, mut core) = (0, 0, 0);
            for &(x, y) in group.pixels {
                let [r, g, b] = off.get_pixel(x, y).0;
                if r.min(g).min(b) > 240 {
                    continue;
                }
                red_pixels += 1;
                colored += 1;
                if r.saturating_sub(b) > 45 {
                    edge += 1;
                    if r > 160 {
                        bright += 1;
                    }
                }
                if r > 160 {
                    core += 1;
                }
            }
            // Some coatings clip the red center to magenta. In that case
            // require a single compact red fringe with a bright core.
            if bright < 12 && !(edge >= 12 && core >= 5 && group.span() <= 20) {
                return Ok(());
            }
            if result.is_some() || group.clipped || group.span() > 48 {
                return Err("The camera cannot isolate the red focus spot.".into());
            }
            result = Some((group.center(), bright >= 12, colored));
            Ok(())
        },
    )?;
    result
        .filter(|(_, bright, count)| *bright || *count == red_pixels)
        .map(|(center, ..)| center)
        .ok_or_else(|| {
            "The red focus spot is unclear. Check that it falls on the workpiece.".into()
        })
}

#[derive(Clone, Copy)]
enum Mask {
    Bright,
    /// Lower threshold. An existing bright core can have a broad blue halo.
    Blue(Option<(f64, f64)>),
}

fn blue_center(
    window: Window,
    off: &RgbImage,
    on: &RgbImage,
    points: &[[f64; 3]],
    mask: Mask,
) -> Result<Option<(f64, f64)>, String> {
    let dim = matches!(mask, Mask::Blue(_));
    let [lo, hi] = inspect_points(points, None)?.image_row_range_px;
    let mut result = None;
    window.visit(
        |x, y| {
            let [r, g, b] = on.get_pixel(x, y).0;
            if dim {
                // Short exposures can leave only a diffuse blue spot at
                // the ends. Never mix this mask into a bright centroid.
                b > 120 && b.saturating_sub(r.max(g)) > 55
            } else {
                b > 200 && b >= r
            }
        },
        |group| {
            let n = group.pixels.len();
            let mut switched = 0;
            let mut blue = 0;
            let (mut sx, mut sy, mut weight) = (0u64, 0u64, 0u64);
            for &(x, y) in group.pixels {
                let [r, g, b] = on.get_pixel(x, y).0;
                if b.saturating_sub(off.get_pixel(x, y).0[2]) > 80 {
                    switched += 1;
                    if b.saturating_sub(r.max(g)) > 30 {
                        blue += 1;
                    }
                }
                // Different exposures: only the combined frame supplies position.
                sx += u64::from(x) * u64::from(b);
                sy += u64::from(y) * u64::from(b);
                weight += u64::from(b);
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
            if let Mask::Blue(Some((cx, cy))) = mask
                && !group.clipped
                && group.span() <= 72
                && (cx - x).hypot(cy - y) <= 8.
            {
                return Ok(());
            }
            if result.is_some() {
                return Err(AMBIGUOUS.into());
            }
            let outside = !(lo..=hi).contains(&y);
            let broad = group.span() > 40 || n > 1200;
            if group.clipped || group.span() > 48 || !(24..=1800).contains(&n) {
                return Err(NO_BLUE.into());
            }
            if (dim || outside || broad || n < 150)
                && (switched * 5 < n * 4 || blue * 4 < n || !group.compact())
            {
                return Err(NO_BLUE.into());
            }
            result = Some((x, y));
            Ok(())
        },
    )?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_absolute_blue_coating_needs_red_edge_and_core() {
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
    fn focus_pair_small_spot_needs_localized_blue_and_a_strong_change() {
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
            (1300, 1460, 12, 12, [0, 0, 165]),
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
}
