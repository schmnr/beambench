//! Inspect the factory image-coordinate table independently of camera or machine control.
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct TableRow {
    pub image_row_px: f64,
    pub reference_x_px: f64,
    pub table_height_mm: f64,
}

#[derive(Debug, Serialize)]
pub struct HeightTableInspection {
    pub point_count: usize,
    pub image_row_range_px: [f64; 2],
    pub table_height_range_mm: [f64; 2],
    pub row_lookup: Option<TableRow>,
}

pub fn inspect(path: &Path, row_px: Option<f64>) -> Result<HeightTableInspection, String> {
    inspect_text(&read_table(path)?, row_px)
}

fn read_table(path: &Path) -> Result<String, String> {
    const MAX_BYTES: u64 = 1024 * 1024;
    let file_error = |e: std::io::Error| format!("Cannot read {}: {e}", path.display());
    let mut text = String::new();
    File::open(path)
        .map_err(file_error)?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(file_error)?;
    if text.len() as u64 > MAX_BYTES {
        return Err("Height table exceeds 1 MiB.".into());
    }
    Ok(text)
}

pub(crate) mod compact;
mod components;
pub(crate) mod difference;
pub(crate) mod spot;
pub use difference::inspect_difference;
pub use spot::inspect_spot;

pub(crate) fn lookup_height(table: &str, row: f64) -> Result<f64, String> {
    inspect_text(table, Some(row))?
        .row_lookup
        .map(|r| r.table_height_mm)
        .ok_or_else(|| "Missing focus row.".into())
}

/// Whether `table` reads as a height table.
pub(crate) fn check_table(table: &str) -> Result<(), String> {
    inspect_text(table, None).map(|_| ())
}

pub fn measure_spot(table: &Path, camera_id: &str) -> Result<spot::FocusSpot, String> {
    let table = read_table(table)?;
    spot::locate_spot(
        &table,
        &beambench_camera::capture_bsl_focus_image(camera_id)?,
    )
}

pub(crate) fn parse_points(text: &str) -> Result<Vec<[f64; 3]>, String> {
    let mut in_table = false;
    let mut count = None;
    let mut points = BTreeMap::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with('[') {
            in_table = line == "[HCALIB]";
            continue;
        }
        if !in_table || line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        let (key, value) = line.split_once('=').ok_or("Invalid height table entry.")?;
        let key = key.trim();
        if key == "PointCount" {
            let n = value
                .trim()
                .parse::<usize>()
                .map_err(|_| "Invalid PointCount.")?;
            if count.replace(n).is_some() {
                return Err("Duplicate PointCount.".into());
            }
        } else if let Some(index) = key.strip_prefix("Point") {
            let i = index.parse::<usize>().map_err(|_| "Invalid point index.")?;
            let mut fields = value.split(',').map(|v| v.trim().parse::<f64>());
            let mut point = [0.0; 3];
            for v in &mut point {
                *v = fields
                    .next()
                    .and_then(Result::ok)
                    .filter(|x| x.is_finite())
                    .ok_or_else(|| format!("Invalid coordinates at {key}."))?;
            }
            if fields.next().is_some() || point[0] < 0.0 || point[1] < 0.0 {
                return Err(format!("Invalid coordinates at {key}."));
            }
            if points.insert(i, point).is_some() {
                return Err(format!("Duplicate point at index {i}."));
            }
        }
    }
    let n = count.ok_or("Missing height table PointCount.")?;
    if n < 2 || points.len() != n || points.keys().copied().ne(0..n) {
        return Err("Height table needs consecutive points matching PointCount.".into());
    }
    Ok(points.into_values().collect())
}

pub(crate) fn inspect_text(
    text: &str,
    row_px: Option<f64>,
) -> Result<HeightTableInspection, String> {
    let points = parse_points(text)?;
    inspect_points(&points, row_px)
}

fn inspect_points(
    points: &[[f64; 3]],
    row_px: Option<f64>,
) -> Result<HeightTableInspection, String> {
    let n = points.len();
    let first = points[0];
    let last = points[n - 1];
    let increasing_y = first[1] < last[1];
    let increasing_height = first[2] < last[2];
    for pair in points.windows(2) {
        for (axis, increasing) in [(1, increasing_y), (2, increasing_height)] {
            let a = pair[0][axis];
            let b = pair[1][axis];
            if a == b || (a < b) != increasing {
                return Err("Image rows and heights must each be strictly monotonic.".into());
            }
        }
    }
    let range = |i: usize| [first[i].min(last[i]), first[i].max(last[i])];
    let row_lookup = if let Some(y) = row_px {
        let [lo, hi] = range(1);
        if !(lo..=hi).contains(&y) {
            return Err(format!(
                "Pixel row is outside the calibration range {lo} to {hi}."
            ));
        }
        // Always bracket the lookup with measured points, including at either endpoint.
        let i = points.partition_point(|p| if increasing_y { p[1] < y } else { p[1] > y });
        let right = i.max(1);
        let [a, b] = [points[right - 1], points[right]];
        let t = (y - a[1]) / (b[1] - a[1]);
        let lerp = |j: usize| (1.0 - t) * a[j] + t * b[j];
        Some(TableRow {
            image_row_px: y,
            reference_x_px: lerp(0),
            table_height_mm: lerp(2),
        })
    } else {
        None
    };
    Ok(HeightTableInspection {
        point_count: n,
        image_row_range_px: range(1),
        table_height_range_mm: range(2),
        row_lookup,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_sections_indices_and_both_directions_are_respected() {
        let table = "\u{feff}[OTHER]\r\nPoint0=9,9,9\r\n[HCALIB]\r\nPointCount=2\r\nPoint1=17,100,0\r\nPoint0=12,80,6\r\n";
        let row = inspect_text(table, Some(90.0)).unwrap().row_lookup.unwrap();
        assert_eq!((row.reference_x_px, row.table_height_mm), (14.5, 3.0));
        assert!(inspect_text(table, Some(f64::NAN)).is_err());
    }

    #[test]
    fn rejects_incomplete_ambiguous_or_nonfinite_tables_before_lookup() {
        let rows = "Point0=1,20,0\nPoint1=2,15,2\nPoint2=3,10,4";
        for bad in [
            rows.replace("Point2", "Point1"),
            rows.replace("Point1", "Point5"),
            rows.replace("2,15,2", "2,20,2"),
            rows.replace("2,15,2", "2,8,2"),
            rows.replace("2,15,2", "2,15,5"),
            rows.replace("2,15,2", "2,15,0"),
            rows.replace("2,15,2", "NaN,15,2"),
            rows.replace("2,15,2", "2,inf,2"),
            rows.replace("2,15,2", "2,15"),
            rows.replace("2,15,2", "2,15,2,5"),
            format!("{rows}\nPointCount=3"),
        ] {
            assert!(
                inspect_text(&format!("[HCALIB]\nPointCount=3\n{bad}"), None).is_err(),
                "{bad}"
            );
        }
        assert!(inspect_text(&format!("[OTHER]\nPointCount=3\n{rows}"), None).is_err());
    }
}
