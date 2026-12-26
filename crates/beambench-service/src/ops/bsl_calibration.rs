use crate::error::{ServiceError, ServiceResult};
use beambench_core::galvo::GalvoSourceKind;
use beambench_galvo::bsl::calibration::{AreaProfile, GridCorrection};
use serde::Deserialize;
use std::path::Path;

/// The lens settings of each source. A Gweike G3 has both `red` (fiber) and
/// `blue` (diode). Single-source BSL machines have the slot that matches their
/// laser kind: `red` for fiber, `blue` for diode, `co2` for CO2, or `uv` for UV.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profiles {
    #[serde(default)]
    red: Option<AreaProfile>,
    #[serde(default)]
    blue: Option<AreaProfile>,
    #[serde(default)]
    co2: Option<AreaProfile>,
    #[serde(default)]
    uv: Option<AreaProfile>,
}

fn profiles(path: &Path) -> ServiceResult<Profiles> {
    let file = std::fs::File::open(path).map_err(|e| {
        ServiceError::invalid_input(format!("Reading BSL Area profile {}: {e}", path.display()))
    })?;
    let profiles: Profiles = serde_json::from_reader(file)
        .map_err(|e| ServiceError::invalid_input(format!("Invalid BSL Area profile: {e}")))?;
    if profiles.red.is_none()
        && profiles.blue.is_none()
        && profiles.co2.is_none()
        && profiles.uv.is_none()
    {
        return Err(ServiceError::invalid_input(
            "Invalid BSL Area profile: it has no source.",
        ));
    }
    Ok(profiles)
}

/// The lens settings of every source the machine has. There is at least one.
pub(crate) struct SourceGrids {
    pub red: Option<GridCorrection>,
    pub blue: Option<GridCorrection>,
    pub co2: Option<GridCorrection>,
    pub uv: Option<GridCorrection>,
}

impl SourceGrids {
    /// The lens settings of a source of this kind, when the machine has one.
    pub(crate) fn of_kind(&self, kind: GalvoSourceKind) -> Option<&GridCorrection> {
        match kind {
            GalvoSourceKind::Fiber => self.red.as_ref(),
            GalvoSourceKind::Diode => self.blue.as_ref(),
            GalvoSourceKind::Co2 => self.co2.as_ref(),
            GalvoSourceKind::Uv => self.uv.as_ref(),
        }
    }

    pub(crate) fn into_kind(self, kind: GalvoSourceKind) -> Option<GridCorrection> {
        match kind {
            GalvoSourceKind::Fiber => self.red,
            GalvoSourceKind::Diode => self.blue,
            GalvoSourceKind::Co2 => self.co2,
            GalvoSourceKind::Uv => self.uv,
        }
    }

    fn all(&self) -> impl Iterator<Item = &GridCorrection> {
        self.red
            .iter()
            .chain(&self.blue)
            .chain(&self.co2)
            .chain(&self.uv)
    }

    /// The lens settings an outline is traced with: the diode's on a Gweike G3, and
    /// the only source's on a laser that has one.
    pub(crate) fn framing(&self) -> ServiceResult<&GridCorrection> {
        self.blue
            .as_ref()
            .or(self.red.as_ref())
            .or(self.co2.as_ref())
            .or(self.uv.as_ref())
            .ok_or_else(|| ServiceError::invalid_state("This laser has no lens settings."))
    }

    /// The field every source reaches.
    pub(crate) fn work_area_mm(&self) -> f64 {
        self.all()
            .map(GridCorrection::work_area_mm)
            .fold(f64::INFINITY, f64::min)
    }
}

pub(crate) fn read_source_grids(path: &Path) -> ServiceResult<SourceGrids> {
    let profiles = profiles(path)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let load = |profile: Option<AreaProfile>, name: &str| {
        profile
            .map(|profile| profile.load(dir))
            .transpose()
            .map_err(|e| ServiceError::invalid_input(format!("{name} source: {e}")))
    };
    Ok(SourceGrids {
        red: load(profiles.red, "Red")?,
        blue: load(profiles.blue, "Blue")?,
        co2: load(profiles.co2, "CO2")?,
        uv: load(profiles.uv, "UV")?,
    })
}

/// Plain lens settings for a laser whose own were never read, or `None` when
/// this laser needs its own.
pub(crate) fn standard_grids(
    profile: &beambench_core::MachineProfile,
) -> Option<ServiceResult<SourceGrids>> {
    let galvo = profile
        .galvo
        .as_ref()
        .filter(|galvo| galvo.uses_standard_bsl_values())?;
    let (mirrors, swapped) =
        crate::ops::profiles::standard_mirrors(profile.preset_id.as_deref().unwrap_or_default());
    let field_mm = galvo.field_width_mm.max(galvo.field_height_mm);
    let grid = beambench_galvo::bsl::standard_lens::standard_lens(field_mm, mirrors, swapped)
        .map_err(ServiceError::invalid_input);
    let kind = galvo.sources[0].kind;
    Some(grid.map(|grid| {
        let mut grid = Some(grid);
        let mut only = |wanted| if kind == wanted { grid.take() } else { None };
        SourceGrids {
            red: only(GalvoSourceKind::Fiber),
            blue: only(GalvoSourceKind::Diode),
            co2: only(GalvoSourceKind::Co2),
            uv: only(GalvoSourceKind::Uv),
        }
    }))
}

/// Whether every source of this area file comes with a lens map, which every
/// job needs.
pub(crate) fn has_lens_maps(path: &Path) -> bool {
    read_source_grids(path).is_ok_and(|grids| grids.all().all(|grid| grid.lens_map().is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_galvo::bsl::lens_map::{FORMAT, LensMap};
    use serde_json::json;
    use sha2::{Digest, Sha256};

    /// A made-up area folder: one grid file with only its header, and a
    /// made-up lens map for the sources named.
    fn area(folder: &Path, with_map: &[&str]) -> std::path::PathBuf {
        let mut grid = [0u8; 256];
        grid[..7].copy_from_slice(b"BSLCLDT");
        grid[10..18].copy_from_slice(&185f64.to_le_bytes());
        grid[18..26].copy_from_slice(&170f64.to_le_bytes());
        std::fs::write(folder.join("test.cor"), grid).unwrap();
        let digest = format!("{:x}", Sha256::digest(grid));
        let source = |name: &str| {
            let mut scanner = json!({"galvo_size_mm":185., "swap_xy":false, "reverse_x":false,
                "reverse_y":true, "rotation_deg":0., "offset_x_mm":0., "offset_y_mm":0.});
            if with_map.contains(&name) {
                let map = LensMap {
                    format: FORMAT.into(),
                    version: 1,
                    grid_sha256: digest.clone(),
                    scanner: serde_json::from_value(scanner.clone()).unwrap(),
                    origin_mm: -85.,
                    step_mm: 85.,
                    points_per_axis: 3,
                    x: [2000, 32768, 63000].repeat(3),
                    y: [63000, 32768, 2000].iter().flat_map(|y| [*y; 3]).collect(),
                };
                let file = format!("{name}.lens.json");
                std::fs::write(folder.join(&file), serde_json::to_vec(&map).unwrap()).unwrap();
                scanner["lens_map_file"] = file.into();
            }
            scanner["work_area_mm"] = 170.0.into();
            scanner["grid_file"] = "test.cor".into();
            scanner["grid_sha256"] = digest.clone().into();
            scanner
        };
        let path = folder.join("area.json");
        let both = json!({"red": source("red"), "blue": source("blue")});
        std::fs::write(&path, both.to_string()).unwrap();
        path
    }

    /// The same folder with one of its two sources taken out of the area file.
    fn area_of_one(folder: &Path, with_map: &[&str], only: &str) -> std::path::PathBuf {
        let path = area(folder, with_map);
        let mut both: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let kept = both[only].take();
        std::fs::write(&path, json!({ only: kept }).to_string()).unwrap();
        path
    }

    #[test]
    fn a_laser_with_one_source_has_one_set_of_lens_settings() {
        let folder = tempfile::tempdir().unwrap();
        // Without its lens map it cannot run a job from this computer.
        assert!(!has_lens_maps(&area_of_one(folder.path(), &[], "red")));
        let path = area_of_one(folder.path(), &["red"], "red");
        assert!(has_lens_maps(&path));
        let grids = read_source_grids(&path).unwrap();
        assert!(grids.of_kind(GalvoSourceKind::Fiber).is_some());
        assert!(grids.of_kind(GalvoSourceKind::Diode).is_none());
        assert!(grids.of_kind(GalvoSourceKind::Co2).is_none());
        assert_eq!(grids.work_area_mm(), 170.0);
        // The outline is traced with the only source there is.
        assert!(std::ptr::eq(
            grids.framing().unwrap(),
            grids.red.as_ref().unwrap()
        ));
        // On a Gweike G3 the outline is traced with the diode's settings.
        let both = read_source_grids(&area(folder.path(), &["red", "blue"])).unwrap();
        assert!(std::ptr::eq(
            both.framing().unwrap(),
            both.blue.as_ref().unwrap()
        ));
        assert!(both.into_kind(GalvoSourceKind::Fiber).is_some());
    }

    #[test]
    fn an_area_without_a_source_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("area.json");
        std::fs::write(&path, "{}").unwrap();
        let Err(error) = read_source_grids(&path) else {
            panic!("an empty area was accepted");
        };
        assert_eq!(error.message, "Invalid BSL Area profile: it has no source.");
        assert!(!has_lens_maps(&path));
    }

    #[test]
    fn an_area_has_lens_maps_only_when_both_sources_name_one() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!has_lens_maps(&area(folder.path(), &[])));
        assert!(!has_lens_maps(&area(folder.path(), &["red"])));
        let path = area(folder.path(), &["red", "blue"]);
        assert!(has_lens_maps(&path));
        let grids = read_source_grids(&path).unwrap();
        assert_eq!(
            grids.blue.as_ref().unwrap().lens_map().unwrap().at(0., 0.),
            Some((32768, 32768))
        );
        // A map that was damaged is an error for the whole area, not a missing map.
        std::fs::write(folder.path().join("blue.lens.json"), "{}").unwrap();
        assert!(!has_lens_maps(&path));
        let Err(error) = read_source_grids(&path) else {
            panic!("a damaged lens map was accepted");
        };
        assert!(error.message.contains("Blue source: Invalid lens map"));
        assert!(!has_lens_maps(&folder.path().join("missing.json")));
    }

    #[test]
    fn co2_and_uv_sources_resolve_cleanly_in_source_grids() {
        for (slot, kind, label) in [
            ("co2", GalvoSourceKind::Co2, "CO2"),
            ("uv", GalvoSourceKind::Uv, "UV"),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let base = area(folder.path(), &["red"]);
            let mut doc: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&base).unwrap()).unwrap();
            let entry = doc["red"].take();
            let path = folder.path().join("area.json");
            std::fs::write(&path, json!({ slot: entry }).to_string()).unwrap();

            assert!(has_lens_maps(&path));
            let grids = read_source_grids(&path).unwrap();
            assert!(grids.of_kind(kind).is_some(), "{label} should resolve");
            assert!(grids.of_kind(GalvoSourceKind::Fiber).is_none());
            assert!(grids.of_kind(GalvoSourceKind::Diode).is_none());
            assert_eq!(grids.work_area_mm(), 170.0);
            assert!(std::ptr::eq(
                grids.framing().unwrap(),
                grids.of_kind(kind).unwrap()
            ));
            assert!(grids.into_kind(kind).is_some());
        }
    }
}
