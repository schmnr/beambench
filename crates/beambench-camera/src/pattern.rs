//! Layout of the ring pattern the laser burns for the camera line-up.

/// Smallest area, in mm, that can hold a pattern.
const MIN_AREA_MM: f64 = 60.0;

/// Ring indices that carry a second, inner ring. The set has no rotation or
/// mirror symmetry, so the pattern's orientation is unambiguous.
const KEY_INDICES: [(i32, i32); 3] = [(0, 0), (1, 0), (0, 2)];

#[derive(Debug, Clone, PartialEq)]
pub struct PatternLayout {
    pub pitch_mm: f64,
    pub ring_diameter_mm: f64,
    pub key_inner_diameter_mm: f64,
    pub cols: u32,
    pub rows: u32,
    area_mm: (f64, f64),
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
        Some(Self {
            pitch_mm,
            ring_diameter_mm: 0.4 * pitch_mm,
            key_inner_diameter_mm: 0.2 * pitch_mm,
            cols: odd_count(width_mm, pitch_mm),
            rows: odd_count(height_mm, pitch_mm),
            area_mm: (width_mm, height_mm),
        })
    }

    pub fn rings(&self) -> Vec<PatternRing> {
        let (cx, cy) = (self.area_mm.0 / 2.0, self.area_mm.1 / 2.0);
        let (hc, hr) = ((self.cols / 2) as i32, (self.rows / 2) as i32);
        let mut rings = Vec::with_capacity((self.cols * self.rows) as usize);
        for j in -hr..=hr {
            for i in -hc..=hc {
                rings.push(PatternRing {
                    index: (i, j),
                    center_mm: (cx + i as f64 * self.pitch_mm, cy + j as f64 * self.pitch_mm),
                    key: KEY_INDICES.contains(&(i, j)),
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
        let keys = |f: fn((i32, i32)) -> (i32, i32)| {
            let mut v: Vec<_> = KEY_INDICES.iter().map(|&k| f(k)).collect();
            v.sort();
            v
        };
        let original = keys(|k| k);
        let symmetries: [fn((i32, i32)) -> (i32, i32); 7] = [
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
        assert_eq!(flagged.len(), 3);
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
