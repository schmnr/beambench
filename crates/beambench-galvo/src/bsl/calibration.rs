//! A machine's local factory Area settings and fingerprinted grid correction.
//! Beam Bench checks the file identity and field dimensions. The laser's
//! BSLCLDT calibration data and the LCS2 type-2 BSLGRID table are distinct
//! formats. The pinned SDK opens BSLCLDT through its type-1 static reader.
use crate::bsl::{lens_map::LensMap, mirror::MirrorList};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AreaProfile {
    pub work_area_mm: f64,
    pub galvo_size_mm: f64,
    pub swap_xy: bool,
    pub reverse_x: bool,
    pub reverse_y: bool,
    pub rotation_deg: f64,
    pub offset_x_mm: f64,
    pub offset_y_mm: f64,
    pub grid_file: PathBuf,
    pub grid_sha256: String,
    /// The lens map sampled from this grid with these scanner settings, for
    /// computers without the controller library. See [super::lens_map].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_map_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScannerSettings {
    pub galvo_size_mm: f64,
    pub swap_xy: bool,
    pub reverse_x: bool,
    pub reverse_y: bool,
    pub rotation_deg: f64,
    pub offset_x_mm: f64,
    pub offset_y_mm: f64,
}

/// Own the verified bytes so a later change to the supplied file cannot
/// substitute a different table between preparation and SDK setup.
pub struct GridCorrection {
    bytes: Vec<u8>,
    pub(crate) scanner: ScannerSettings,
    work_area_mm: f64,
    table_galvo_size_mm: f64,
    table_work_area_mm: f64,
    digest: String,
    lens_map: Option<LensMap>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct CorrectionSetup {
    pub scanner: ScannerSettings,
    pub grid_sha256: String,
    pub grid_bytes: usize,
    pub work_area_mm: f64,
    pub table_galvo_size_mm: f64,
    pub table_work_area_mm: f64,
}

impl AreaProfile {
    pub fn load(&self, directory: &Path) -> Result<GridCorrection, String> {
        if !self.work_area_mm.is_finite()
            || self.work_area_mm <= 0.0
            || !self.galvo_size_mm.is_finite()
            || self.galvo_size_mm < self.work_area_mm
            || ![self.rotation_deg, self.offset_x_mm, self.offset_y_mm]
                .iter()
                .all(|v| v.is_finite())
        {
            return Err("Invalid dimensions, offsets or rotation in the BSL Area profile.".into());
        }
        let path = directory.join(&self.grid_file);
        let mut bytes = Vec::new();
        const MAX_BYTES: u64 = 16 * 1024 * 1024;
        std::fs::File::open(&path)
            .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|e| format!("Reading BSL grid correction {}: {e}", path.display()))?;
        if bytes.len() as u64 > MAX_BYTES || bytes.len() < 256 || !bytes.starts_with(b"BSLCLDT") {
            return Err("Unrecognized BSL grid correction file.".into());
        }
        let digest = format!("{:x}", Sha256::digest(&bytes));
        if !self.grid_sha256.eq_ignore_ascii_case(&digest) {
            return Err("The BSL grid correction file differs from its recorded SHA-256.".into());
        }
        // Packed little-endian doubles in the BSLCLDT header. Both values
        // were cross-checked against the SDK's file-only base parameter reader.
        let table_galvo_size_mm = f64::from_le_bytes(bytes[10..18].try_into().unwrap());
        let table_work_area_mm = f64::from_le_bytes(bytes[18..26].try_into().unwrap());
        if !table_galvo_size_mm.is_finite()
            || !table_work_area_mm.is_finite()
            || table_galvo_size_mm < table_work_area_mm
            || self.work_area_mm > table_work_area_mm
        {
            return Err("The BSL grid file does not cover the configured work area.".into());
        }
        let scanner = ScannerSettings {
            galvo_size_mm: self.galvo_size_mm,
            swap_xy: self.swap_xy,
            reverse_x: self.reverse_x,
            reverse_y: self.reverse_y,
            rotation_deg: self.rotation_deg,
            offset_x_mm: self.offset_x_mm,
            offset_y_mm: self.offset_y_mm,
        };
        let lens_map = self
            .lens_map_file
            .as_ref()
            .map(|file| {
                let path = directory.join(file);
                let mut json = Vec::new();
                std::fs::File::open(&path)
                    .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut json))
                    .map_err(|e| format!("Reading lens map {}: {e}", path.display()))?;
                if json.len() as u64 > MAX_BYTES {
                    return Err("The lens map is too large.".to_owned());
                }
                let map = LensMap::parse(&json)?;
                // A map sampled with another grid or other scanner settings
                // would steer the mirrors to the wrong place.
                if !map.grid_sha256.eq_ignore_ascii_case(&digest) || map.scanner != scanner {
                    return Err(
                        "The lens map was made for another grid or other scanner settings.".into(),
                    );
                }
                // The affected native sampler always used 64 cells per axis.
                if map.version == 1 && map.points_per_axis == 65 && self.work_area_mm < table_work_area_mm {
                    return Err("This lens map predates the correction for cropped work areas. Run galvo setup again to rebuild the map.".into());
                }
                if !map.covers(self.work_area_mm) {
                    return Err("The lens map does not cover the configured work area.".into());
                }
                Ok(map)
            })
            .transpose()?;
        Ok(GridCorrection {
            bytes,
            table_galvo_size_mm,
            table_work_area_mm,
            scanner,
            digest,
            work_area_mm: self.work_area_mm,
            lens_map,
        })
    }
}

impl GridCorrection {
    pub fn sha256(&self) -> &str {
        &self.digest
    }

    pub fn work_area_mm(&self) -> f64 {
        self.work_area_mm
    }

    /// The lens map that came with this grid, when the profile has one.
    pub fn lens_map(&self) -> Option<&LensMap> {
        self.lens_map.as_ref()
    }

    /// The settings of a laser that runs without its own correction table.
    pub(super) fn standard(lens_map: LensMap, work_area_mm: f64, digest: String) -> Self {
        Self {
            bytes: Vec::new(),
            scanner: lens_map.scanner,
            work_area_mm,
            table_galvo_size_mm: lens_map.scanner.galvo_size_mm,
            table_work_area_mm: work_area_mm,
            digest,
            lens_map: Some(lens_map),
        }
    }

    /// A grid that holds nothing but a lens map.
    #[cfg(test)]
    pub(crate) fn for_test(lens_map: Option<LensMap>, work_area_mm: f64) -> Self {
        Self {
            bytes: Vec::new(),
            scanner: super::lens_map::tests::scanner(),
            work_area_mm,
            table_galvo_size_mm: 200.0,
            table_work_area_mm: work_area_mm,
            digest: "0".repeat(64),
            lens_map,
        }
    }

    pub fn for_list(&self, list: &MirrorList) -> Result<CorrectionSetup, String> {
        if !list.fits_work_area(self.work_area_mm) {
            return Err("The mirror path extends beyond the calibrated work area.".into());
        }
        Ok(self.setup())
    }

    pub fn setup(&self) -> CorrectionSetup {
        CorrectionSetup {
            scanner: self.scanner,
            table_galvo_size_mm: self.table_galvo_size_mm,
            table_work_area_mm: self.table_work_area_mm,
            grid_sha256: self.digest.clone(),
            grid_bytes: self.bytes.len(),
            work_area_mm: self.work_area_mm,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::lens_map::tests::{made_up, scanner};

    /// A made-up grid file: the header fields Beam Bench reads and nothing else.
    fn grid_file() -> Vec<u8> {
        let mut bytes = b"BSLCLDT\0\0\0".to_vec();
        bytes.extend(200.0_f64.to_le_bytes());
        bytes.extend(40.0_f64.to_le_bytes());
        bytes.resize(300, 0);
        bytes
    }

    fn profile(directory: &Path, map: Option<&LensMap>) -> AreaProfile {
        let grid = grid_file();
        std::fs::write(directory.join("made-up.cor"), &grid).unwrap();
        if let Some(map) = map {
            std::fs::write(
                directory.join("lens.json"),
                serde_json::to_vec(map).unwrap(),
            )
            .unwrap();
        }
        let scanner = scanner();
        AreaProfile {
            work_area_mm: 40.0,
            galvo_size_mm: scanner.galvo_size_mm,
            swap_xy: scanner.swap_xy,
            reverse_x: scanner.reverse_x,
            reverse_y: scanner.reverse_y,
            rotation_deg: scanner.rotation_deg,
            offset_x_mm: scanner.offset_x_mm,
            offset_y_mm: scanner.offset_y_mm,
            grid_file: "made-up.cor".into(),
            grid_sha256: format!("{:x}", Sha256::digest(&grid)),
            lens_map_file: map.map(|_| "lens.json".into()),
        }
    }

    fn map_for_grid() -> LensMap {
        LensMap {
            grid_sha256: format!("{:x}", Sha256::digest(grid_file())),
            ..made_up(9, 5.0)
        }
    }

    #[test]
    fn an_old_map_for_a_cropped_work_area_requires_regeneration() {
        let folder = tempfile::tempdir().unwrap();
        let mut map = LensMap {
            grid_sha256: map_for_grid().grid_sha256,
            ..made_up(65, 0.625)
        };
        let mut area = profile(folder.path(), Some(&map));
        area.work_area_mm = 30.;
        assert!(matches!(area.load(folder.path()),Err(error) if error.contains("cropped")));
        map.version = 2;
        let mut area = profile(folder.path(), Some(&map));
        area.work_area_mm = 30.;
        assert!(area.load(folder.path()).is_ok());
    }

    #[test]
    fn a_lens_map_is_loaded_with_the_grid_it_was_made_for() {
        let folder = tempfile::tempdir().unwrap();
        let map = map_for_grid();
        let grid = profile(folder.path(), Some(&map))
            .load(folder.path())
            .unwrap();
        assert_eq!(grid.lens_map(), Some(&map));
        // A profile without one still loads: Windows does not need it.
        let plain = profile(folder.path(), None).load(folder.path()).unwrap();
        assert_eq!(plain.lens_map(), None);
        // An older area file has no such field at all.
        let mut json = serde_json::to_value(profile(folder.path(), None)).unwrap();
        assert!(json.get("lens_map_file").is_none());
        json["lens_map_file"] = "lens.json".into();
        let named: AreaProfile = serde_json::from_value(json).unwrap();
        assert!(named.load(folder.path()).unwrap().lens_map().is_some());
    }

    #[test]
    fn a_lens_map_for_another_grid_or_other_settings_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let load = |map: &LensMap, change: &dyn Fn(&mut AreaProfile)| {
            let mut area = profile(folder.path(), Some(map));
            change(&mut area);
            area.load(folder.path()).map(drop).unwrap_err()
        };
        const OTHER: &str = "The lens map was made for another grid or other scanner settings.";
        assert_eq!(load(&made_up(9, 5.0), &|_| {}), OTHER);
        assert_eq!(load(&map_for_grid(), &|area| area.offset_y_mm = 0.1), OTHER);
        assert_eq!(load(&map_for_grid(), &|area| area.reverse_y = false), OTHER);
        // 9 points 4 mm apart reach 16 mm from the centre, the field 20 mm.
        let small = LensMap {
            grid_sha256: map_for_grid().grid_sha256,
            ..made_up(9, 4.0)
        };
        assert_eq!(
            load(&small, &|_| {}),
            "The lens map does not cover the configured work area."
        );
        let error = load(&map_for_grid(), &|area| {
            area.lens_map_file = Some("missing.json".into())
        });
        assert!(error.starts_with("Reading lens map"), "{error}");
    }
}
