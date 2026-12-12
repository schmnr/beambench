use super::{TableRow, inspect_text};
use image::RgbImage;
use serde::{Deserialize, Serialize};

/// Native-camera measurements of the overlapping pilots at the focus position
/// of one marking source. This calibration belongs to one camera and lens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct CompactReference {
    pub row_px: f64,
    pub blue_from_red_px: [f64; 2],
}

/// The overlapping pilots as one image shows them.
struct Pilots {
    row: TableRow,
    blue_from_red_px: [f64; 2],
}

/// A visual cross-check only. Never use the distance between dots to drive the lift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PilotCheck {
    Together,
    Separated,
    Unconfirmed,
}

const MAX_PAIR_SPAN_PX: f64 = 24.;

/// Check the same native frame that supplied the final height reading.
/// A matching blue spot alone cannot confirm the red pilot's position.
pub(crate) fn check_pilots(table: &str, img: &RgbImage, row_px: f64) -> PilotCheck {
    let Some(row) = inspect_text(table, Some(row_px))
        .ok()
        .and_then(|t| t.row_lookup)
    else {
        return PilotCheck::Unconfirmed;
    };
    let x = row.reference_x_px.round() as i32;
    let y = row_px.round() as i32;
    if img.dimensions() != (3264, 2448) || !(100..3164).contains(&x) || !(100..2348).contains(&y) {
        return PilotCheck::Unconfirmed;
    }
    if let Ok(blue) = super::spot::locate_spot(table, img)
        && (blue.image_row_px - row_px).abs() <= 8.
        && separate_red_core(img, blue.image_x_px, blue.image_row_px)
    {
        return PilotCheck::Separated;
    }
    match pilots_near(table, img, x, y) {
        Ok(Some(pair)) if (pair.row.image_row_px - row_px).abs() <= 8. => PilotCheck::Together,
        _ => PilotCheck::Unconfirmed,
    }
}

/// Look for a second bright core with a red fringe outside the compact pair.
/// A bare patch of red or blue material is insufficient.
fn separate_red_core(img: &RgbImage, x: f64, y: f64) -> bool {
    let mut hits = 0;
    let (cx, cy) = (x.round() as i32, y.round() as i32);
    for j in cy.saturating_sub(96).max(5)..=cy.saturating_add(96).min(img.height() as i32 - 6) {
        for i in cx.saturating_sub(96).max(5)..=cx.saturating_add(96).min(img.width() as i32 - 6) {
            let [r, g, b] = img.get_pixel(i as u32, j as u32).0;
            if r < 190
                || g < 150
                || b < 150
                || (i as f64 - x).hypot(j as f64 - y) <= MAX_PAIR_SPAN_PX
            {
                continue;
            }
            let red = |dx: i32, dy: i32| {
                let [r, g, b] = img
                    .get_pixel((i + dx) as u32, (j + dy) as u32)
                    .0
                    .map(i16::from);
                r > 165 && r - g > 60 && r - b > 35
            };
            if red(5, 0) || red(-5, 0) || red(0, 5) || red(0, -5) {
                hits += 1;
                if hits >= 8 {
                    return true;
                }
            }
        }
    }
    false
}

/// A compact reflection can contain two touching white cores. Measure their
/// combined center near (`x`, `y`) only if both colored lobes are visible on a
/// dark surround.
fn pilots_near(table: &str, img: &RgbImage, x: i32, y: i32) -> Result<Option<Pilots>, String> {
    if img.dimensions() != (3264, 2448) || !(64..3200).contains(&x) || !(96..2352).contains(&y) {
        return Err("Compact-pilot reference is outside the native G3 frame.".into());
    }
    let mut count = 0;
    let (mut sum_x, mut sum_y) = (0, 0);
    let (mut left, mut right, mut top, mut bottom) = (x + 24, x - 24, y + 48, y - 48);
    for j in y - 48..=y + 48 {
        for i in x - 24..=x + 24 {
            let [r, g, b] = img.get_pixel(i as u32, j as u32).0;
            if r >= 110 && g >= 190 && b >= 200 {
                count += 1;
                sum_x += i;
                sum_y += j;
                left = left.min(i);
                right = right.max(i);
                top = top.min(j);
                bottom = bottom.max(j);
            }
        }
    }
    if !(24..=400).contains(&count)
        || right - left > 32
        || bottom - top > 32
        || left == x - 24
        || right == x + 24
        || top == y - 48
        || bottom == y + 48
    {
        return Ok(None);
    }
    let cx = f64::from(sum_x) / f64::from(count);
    let cy = f64::from(sum_y) / f64::from(count);
    // A center off either end of the table is not a pilot on the track.
    let Some(row) = inspect_text(table, Some(cy))
        .ok()
        .and_then(|found| found.row_lookup)
    else {
        return Ok(None);
    };
    if (cx - row.reference_x_px).abs() > 16.0 {
        return Ok(None);
    }
    let mut red = [0.; 3];
    let mut blue = [0.; 3];
    let (mut dark, mut surround) = (0, 0);
    for j in -32i32..=32 {
        for i in -32i32..=32 {
            let radius_sq = i * i + j * j;
            if radius_sq > 32 * 32 {
                continue;
            }
            let [r, g, b] = img
                .get_pixel(
                    (cx.round() as i32 + i) as u32,
                    (cy.round() as i32 + j) as u32,
                )
                .0;
            if radius_sq > 26 * 26 {
                surround += 1;
                if g < 80 {
                    dark += 1;
                }
                continue;
            }
            for (channel, moment) in [(r, &mut red), (b, &mut blue)] {
                let weight = f64::from((i16::from(channel) - i16::from(g) - 38).max(0));
                moment[0] += weight;
                moment[1] += weight * f64::from(i);
                moment[2] += weight * f64::from(j);
            }
        }
    }
    if dark * 4 < surround * 3
        || red[0] < 2000.0
        || blue[0] < 2000.0
        || !(0.20..=3.0).contains(&(blue[0] / red[0]))
    {
        return Ok(None);
    }
    let sx = blue[1] / blue[0] - red[1] / red[0];
    let sy = blue[2] / blue[0] - red[2] / red[0];
    if !(3.0..=MAX_PAIR_SPAN_PX).contains(&sx.hypot(sy)) {
        return Ok(None);
    }
    Ok(Some(Pilots {
        row,
        blue_from_red_px: [sx, sy],
    }))
}

impl CompactReference {
    /// How far the pilots are from this reference, in table height. Restricted
    /// to the neighborhood of the reference's focal plane.
    pub(crate) fn height_error(&self, table: &str, img: &RgbImage) -> Result<Option<f64>, String> {
        let reference = inspect_text(table, Some(self.row_px))?
            .row_lookup
            .ok_or("Invalid compact-pilot focus reference.")?;
        let [dx, dy] = self.blue_from_red_px;
        let span = dx.hypot(dy);
        if !self.row_px.is_finite() || !(3.0..=30.0).contains(&span) {
            return Err("Invalid compact-pilot color separation.".into());
        }
        let x = reference.reference_x_px.round() as i32;
        let y = self.row_px.round() as i32;
        let Some(found) = pilots_near(table, img, x, y)? else {
            return Ok(None);
        };
        let [sx, sy] = found.blue_from_red_px;
        // A stationary red dot can have a purple fringe. Its channel centroids
        // coincide. Check both separation and direction against the reference.
        if sx * dx + sy * dy < 0.8 * sx.hypot(sy) * span {
            return Ok(None);
        }
        Ok(Some(reference.table_height_mm - found.row.table_height_mm))
    }

    /// The reference an image taken at focus shows, when it shows exactly one
    /// pair of overlapping pilots on the calibrated track.
    pub(crate) fn measure(table: &str, img: &RgbImage) -> Result<Option<Self>, String> {
        if img.dimensions() != (3264, 2448) {
            return Err("Wrong native G3 focus frame dimensions.".into());
        }
        let [lo, hi] = inspect_text(table, None)?.image_row_range_px;
        let mut found: Option<Self> = None;
        // Each look covers 48 rows either way, so steps of 32 rows miss no pair.
        let mut y = lo.ceil().max(96.) as i32;
        while f64::from(y) <= hi.min(2351.) {
            let x = inspect_text(table, Some(f64::from(y)))?
                .row_lookup
                .map(|row| row.reference_x_px.round() as i32);
            if let Some(pilots) = match x {
                Some(x) if (64..3200).contains(&x) => pilots_near(table, img, x, y)?,
                _ => None,
            } {
                let row_px = pilots.row.image_row_px;
                match found {
                    Some(first) if (first.row_px - row_px).abs() > 8. => {
                        return Err(
                            "More than one pair of focus spots on the calibrated track.".into()
                        );
                    }
                    Some(_) => {}
                    None => {
                        found = Some(Self {
                            row_px,
                            blue_from_red_px: pilots.blue_from_red_px,
                        });
                    }
                }
            }
            y += 32;
        }
        // Keep it only if autofocus would read this same image as in focus.
        Ok(found.filter(|reference| {
            matches!(reference.height_error(table, img), Ok(Some(error)) if error.abs() < 0.1)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A red pilot, optionally with the blue one overlapping it, around a
    /// white core at row `y`.
    fn pair(img: &mut RgbImage, y: i32, blue: bool) {
        for j in -15i32..=15 {
            for i in -15i32..=15 {
                let red = (i + 3).pow(2) + (j - 3).pow(2) < 81;
                let pilot = blue && (i - 3).pow(2) + (j + 3).pow(2) < 81;
                let core = i * i + j * j < 20;
                let pixel = if core {
                    [255; 3]
                } else {
                    [
                        if red { 220 } else { 0 },
                        15,
                        if pilot {
                            220
                        } else if red {
                            60
                        } else {
                            0
                        },
                    ]
                };
                img.put_pixel((1000 + i) as u32, (y + j) as u32, Rgb(pixel));
            }
        }
    }

    #[test]
    fn a_saved_blue_row_does_not_prove_the_pilots_overlap() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0";
        let mut img = RgbImage::from_pixel(3264, 2448, Rgb([30, 40, 140]));
        for j in -10i32..=10 {
            for i in -10i32..=10 {
                let color = if i * i + j * j < 25 {
                    [255; 3]
                } else {
                    [30, 65, 240]
                };
                img.put_pixel((1000 + i) as u32, (900 + j) as u32, Rgb(color));
            }
        }
        assert_eq!(check_pilots(table, &img, 900.), PilotCheck::Unconfirmed);
        for j in -8i32..=8 {
            for i in -8i32..=8 {
                let color = if i * i + j * j < 16 {
                    [255; 3]
                } else {
                    [235, 35, 60]
                };
                img.put_pixel((1022 + i) as u32, (879 + j) as u32, Rgb(color));
            }
        }
        assert_eq!(check_pilots(table, &img, 900.), PilotCheck::Separated);
        assert_eq!(check_pilots(table, &img, 700.), PilotCheck::Unconfirmed);
    }

    #[test]
    fn compact_pair_tracks_height_and_rejects_single_pilot_or_duplicate() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0";
        let reference = CompactReference {
            row_px: 900.,
            blue_from_red_px: [6., -6.],
        };
        let mut img = RgbImage::new(3264, 2448);
        pair(&mut img, 908, false);
        assert!(reference.height_error(table, &img).unwrap().is_none());
        pair(&mut img, 908, true);
        assert_eq!(check_pilots(table, &img, 908.), PilotCheck::Together);
        assert_eq!(reference.height_error(table, &img).unwrap(), Some(8.));
        pair(&mut img, 870, true);
        assert!(reference.height_error(table, &img).unwrap().is_none());
    }

    #[test]
    fn a_reference_is_measured_from_one_pair_and_reads_that_image_as_in_focus() {
        let table = "[HCALIB]\nPointCount=2\nPoint0=1000,800,200\nPoint1=1000,1000,0";
        let mut img = RgbImage::new(3264, 2448);
        assert_eq!(CompactReference::measure(table, &img).unwrap(), None);
        pair(&mut img, 913, true);
        let reference = CompactReference::measure(table, &img).unwrap().unwrap();
        assert!((reference.row_px - 913.).abs() < 0.5, "{reference:?}");
        let [dx, dy] = reference.blue_from_red_px;
        assert!(dx > 3. && dy < -3., "{reference:?}");
        assert!(reference.height_error(table, &img).unwrap().unwrap().abs() < 0.1);
        // A lone red pilot is not a pair, and a second pair is ambiguous.
        let mut single = RgbImage::new(3264, 2448);
        pair(&mut single, 913, false);
        assert_eq!(CompactReference::measure(table, &single).unwrap(), None);
        pair(&mut img, 840, true);
        assert!(CompactReference::measure(table, &img).is_err());
    }
}
