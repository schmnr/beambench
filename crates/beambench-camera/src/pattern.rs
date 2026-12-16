//! Layout of the ring pattern the laser burns for the camera line-up.

/// Smallest area, in mm, that can hold a pattern.
const MIN_AREA_MM: f64 = 60.0;

/// The first three double rings form the original L for manual picking.
/// Any three of the six identify exactly one turn, reflection and offset
/// on the square grid, even without its borders.
const KEYS: [(i32, i32); 6] = [(0, 0), (1, 0), (0, 2), (-3, -2), (2, -3), (3, 3)];

/// Ring and key inner ring diameters as fractions of the pitch.
const RING_FRACTION: f64 = 0.4;
const KEY_INNER_FRACTION: f64 = 0.2;
/// Fewest pixels across a key's inner ring for the camera to tell it apart.
const MIN_KEY_INNER_PX: f64 = 10.0;
/// Most rings along one side of a rebuilt layout; far more than any bed holds.
const MAX_RINGS_PER_SIDE: u32 = 999;

#[derive(Debug, Clone, PartialEq)]
pub struct PatternLayout {
    pub pitch_mm: f64,
    pub ring_diameter_mm: f64,
    pub key_inner_diameter_mm: f64,
    pub cols: u32,
    pub rows: u32,
    area_mm: (f64, f64),
    key_count: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PatternRing {
    /// Counts from the middle ring (0, 0); +i is right, +j is down.
    pub index: (i32, i32),
    /// Relative to the pattern's top-left corner.
    pub center_mm: (f64, f64),
    pub key: bool,
}

/// Largest odd count of pitches (each with a half-pitch margin) fitting in `len`.
fn odd_count(len: f64, pitch: f64) -> u32 {
    let n = (len / pitch).floor() as u32;
    if n.is_multiple_of(2) {
        n.saturating_sub(1)
    } else {
        n
    }
}

impl PatternLayout {
    pub fn for_area(width_mm: f64, height_mm: f64) -> Option<Self> {
        if !(width_mm >= MIN_AREA_MM && height_mm >= MIN_AREA_MM) {
            return None;
        }
        let raw = (width_mm.min(height_mm) / 24.0).clamp(8.0, 20.0);
        let pitch_mm = (raw * 2.0).round() / 2.0;
        Some(Self::with_pitch(width_mm, height_mm, pitch_mm))
    }

    /// Like [`Self::for_area`], for a camera that sees `mm_per_px` of the
    /// board in one pixel: the pitch grows, past the usual 20 mm cap when
    /// needed, until a key's inner ring spans at least `MIN_KEY_INNER_PX`
    /// pixels. Pitches are whole half millimetres. The caller checks that
    /// the area is finite and on the bed.
    pub fn for_area_and_scale(width_mm: f64, height_mm: f64, mm_per_px: f64) -> Option<Self> {
        if !(mm_per_px.is_finite() && mm_per_px > 0.0) {
            return None;
        }
        let layout = Self::for_area(width_mm, height_mm)?;
        let least = MIN_KEY_INNER_PX / KEY_INNER_FRACTION * mm_per_px;
        // A hair below the step so an exact multiple is not pushed up by float noise.
        let least = (least * 2.0 - 1e-9).ceil() / 2.0;
        Some(if least > layout.pitch_mm {
            Self::with_pitch(width_mm, height_mm, least)
        } else {
            layout
        })
    }

    /// The layout of a placed pattern, from what its layer keeps: the pitch
    /// and the odd ring counts. The area is the grid with a half-pitch margin.
    pub fn from_grid(pitch_mm: f64, cols: u32, rows: u32) -> Option<Self> {
        let usable = |n: u32| n % 2 == 1 && n <= MAX_RINGS_PER_SIDE;
        if !(pitch_mm.is_finite() && pitch_mm > 0.0 && usable(cols) && usable(rows)) {
            return None;
        }
        let area_mm = (f64::from(cols) * pitch_mm, f64::from(rows) * pitch_mm);
        Some(Self {
            area_mm,
            cols,
            rows,
            ..Self::with_pitch(area_mm.0, area_mm.1, pitch_mm)
        })
    }

    fn with_pitch(width_mm: f64, height_mm: f64, pitch_mm: f64) -> Self {
        Self {
            pitch_mm,
            ring_diameter_mm: RING_FRACTION * pitch_mm,
            key_inner_diameter_mm: KEY_INNER_FRACTION * pitch_mm,
            cols: odd_count(width_mm, pitch_mm),
            rows: odd_count(height_mm, pitch_mm),
            area_mm: (width_mm, height_mm),
            key_count: KEYS.len() as u8,
        }
    }

    /// Restore the references of a saved layer without upgrading its artwork.
    pub fn with_key_count(mut self, count: u8) -> Option<Self> {
        match count {
            3 => self.key_count = 3,
            6 if self.cols >= 7 && self.rows >= 7 => self.key_count = 6,
            _ => return None,
        }
        Some(self)
    }

    pub fn keys(&self) -> &'static [(i32, i32)] {
        &KEYS[..usize::from(self.key_count)]
    }

    pub fn rings(&self) -> Vec<PatternRing> {
        if self.cols == 0 || self.rows == 0 {
            return Vec::new();
        }
        let (cx, cy) = (self.area_mm.0 / 2.0, self.area_mm.1 / 2.0);
        let (hc, hr) = ((self.cols / 2) as i32, (self.rows / 2) as i32);
        let mut rings = Vec::with_capacity((self.cols * self.rows) as usize);
        for j in -hr..=hr {
            for i in -hc..=hc {
                rings.push(PatternRing {
                    index: (i, j),
                    center_mm: (cx + i as f64 * self.pitch_mm, cy + j as f64 * self.pitch_mm),
                    key: self.keys().contains(&(i, j)),
                });
            }
        }
        rings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_400_bed_uses_16_5_mm_pitch_and_odd_counts() {
        let p = PatternLayout::for_area(400.0, 400.0).unwrap();
        assert_eq!(p.pitch_mm, 16.5);
        assert_eq!((p.cols, p.rows), (23, 23));
        assert!((p.ring_diameter_mm - 6.6).abs() < 1e-9);
        assert!((p.key_inner_diameter_mm - 3.3).abs() < 1e-9);
    }

    #[test]
    fn small_board_keeps_the_8_mm_minimum_pitch() {
        let p = PatternLayout::for_area(120.0, 90.0).unwrap();
        assert_eq!(p.pitch_mm, 8.0);
        assert_eq!((p.cols % 2, p.rows % 2), (1, 1));
    }

    #[test]
    fn too_small_area_has_no_pattern() {
        assert_eq!(PatternLayout::for_area(50.0, 80.0), None);
    }

    #[test]
    fn key_rings_are_unique_under_rotation_and_mirroring() {
        type Symmetry = fn((i32, i32)) -> (i32, i32);
        let keys = |f: Symmetry| {
            let mut v: Vec<_> = KEYS.iter().map(|&k| f(k)).collect();
            v.sort();
            v
        };
        let original = keys(|k| k);
        let symmetries: [Symmetry; 7] = [
            |(i, j)| (-j, i),
            |(i, j)| (-i, -j),
            |(i, j)| (j, -i),
            |(i, j)| (-i, j),
            |(i, j)| (i, -j),
            |(i, j)| (j, i),
            |(i, j)| (-j, -i),
        ];
        for f in symmetries {
            assert_ne!(keys(f), original);
        }
        let p = PatternLayout::for_area(400.0, 400.0).unwrap();
        let flagged: Vec<_> = p
            .rings()
            .iter()
            .filter(|r| r.key)
            .map(|r| r.index)
            .collect();
        assert_eq!(flagged.len(), 6);
        let smallest = PatternLayout::for_area(60., 60.).unwrap();
        assert_eq!(smallest.rings().iter().filter(|r| r.key).count(), 6);
        let old = smallest.clone().with_key_count(3).unwrap();
        assert_eq!(old.keys(), &[(0, 0), (1, 0), (0, 2)]);
        assert_eq!(old.rings().iter().filter(|r| r.key).count(), 3);
        assert!(smallest.with_key_count(4).is_none());
    }

    #[test]
    fn a_coarse_camera_raises_the_pitch_so_key_rings_span_ten_pixels() {
        // A sharp camera keeps the area's own pitch.
        let fine = PatternLayout::for_area_and_scale(400.0, 400.0, 0.1).unwrap();
        assert_eq!(fine, PatternLayout::for_area(400.0, 400.0).unwrap());
        // 0.5 mm per pixel needs a 25 mm pitch, above the 20 mm cap.
        let coarse = PatternLayout::for_area_and_scale(400.0, 400.0, 0.5).unwrap();
        assert_eq!(coarse.pitch_mm, 25.0);
        assert!((coarse.key_inner_diameter_mm - 5.0).abs() < 1e-9);
        assert!((coarse.ring_diameter_mm - 10.0).abs() < 1e-9);
        assert_eq!((coarse.cols, coarse.rows), (15, 15));
        // Rounded up to the next half millimetre.
        let rounded = PatternLayout::for_area_and_scale(400.0, 400.0, 0.401).unwrap();
        assert_eq!(rounded.pitch_mm, 20.5);
        // Exact multiples are not pushed up by float noise.
        let exact = PatternLayout::for_area_and_scale(400.0, 400.0, 0.3).unwrap();
        assert_eq!(exact.pitch_mm, 16.5);
        let exact = PatternLayout::for_area_and_scale(400.0, 400.0, 0.42).unwrap();
        assert_eq!(exact.pitch_mm, 21.0);
        for step in 1..200 {
            let mm_per_px = f64::from(step) * 0.005;
            let p = PatternLayout::for_area_and_scale(600.0, 450.0, mm_per_px).unwrap();
            assert!(
                p.key_inner_diameter_mm / mm_per_px >= 10.0 - 1e-9,
                "{mm_per_px}"
            );
            assert_eq!((p.cols % 2, p.rows % 2), (1, 1));
        }
    }

    #[test]
    fn an_unusable_scale_or_area_has_no_pattern() {
        for mm_per_px in [0.0, -0.2, f64::NAN, f64::INFINITY] {
            assert_eq!(
                PatternLayout::for_area_and_scale(400.0, 400.0, mm_per_px),
                None
            );
        }
        assert_eq!(PatternLayout::for_area_and_scale(50.0, 80.0, 0.1), None);
        // A pitch wider than the area leaves no rings rather than overflowing.
        let huge = PatternLayout::for_area_and_scale(100.0, 100.0, 10.0).unwrap();
        assert_eq!((huge.cols, huge.rows), (0, 0));
        assert!(huge.rings().is_empty());
    }

    #[test]
    fn a_grid_rebuilt_from_its_pitch_and_counts_has_the_same_rings() {
        let placed = PatternLayout::for_area(333.0, 211.0).unwrap();
        let rebuilt = PatternLayout::from_grid(placed.pitch_mm, placed.cols, placed.rows).unwrap();
        assert_eq!(rebuilt.pitch_mm, placed.pitch_mm);
        assert_eq!(rebuilt.ring_diameter_mm, placed.ring_diameter_mm);
        assert_eq!(rebuilt.key_inner_diameter_mm, placed.key_inner_diameter_mm);
        let (a, b) = (placed.rings(), rebuilt.rings());
        assert_eq!(a.len(), b.len());
        // Same indices and keys, and the same spacing around the middle ring.
        let middle =
            |rings: &[PatternRing]| rings.iter().find(|r| r.index == (0, 0)).unwrap().center_mm;
        let (ma, mb) = (middle(&a), middle(&b));
        for (x, y) in a.iter().zip(&b) {
            assert_eq!((x.index, x.key), (y.index, y.key));
            assert!((x.center_mm.0 - ma.0 - (y.center_mm.0 - mb.0)).abs() < 1e-9);
            assert!((x.center_mm.1 - ma.1 - (y.center_mm.1 - mb.1)).abs() < 1e-9);
        }
        for (pitch, cols, rows) in [
            (0.0, 9, 9),
            (f64::NAN, 9, 9),
            (-8.0, 9, 9),
            (8.0, 8, 9),
            (8.0, 9, 0),
            (8.0, 100_001, 9),
        ] {
            assert_eq!(PatternLayout::from_grid(pitch, cols, rows), None);
        }
    }

    #[test]
    fn rings_stay_inside_the_area() {
        for (w, h) in [(400.0, 400.0), (120.0, 90.0), (60.0, 60.0), (333.0, 211.0)] {
            let p = PatternLayout::for_area(w, h).unwrap();
            let r = p.ring_diameter_mm / 2.0;
            for ring in p.rings() {
                let (x, y) = ring.center_mm;
                assert!(x - r >= 0.0 && x + r <= w && y - r >= 0.0 && y + r <= h);
            }
        }
    }
}
