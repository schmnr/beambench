use crate::error::{ServiceError, ServiceResult};
use beambench_galvo::bsl::{
    calibration::{AreaProfile, GridCorrection},
    sdk::{GridLoadResult, load_grid_only},
};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profiles {
    red: AreaProfile,
    blue: AreaProfile,
}

fn profiles(path: &Path) -> ServiceResult<Profiles> {
    let file = std::fs::File::open(path).map_err(|e| {
        ServiceError::invalid_input(format!("Reading BSL Area profile {}: {e}", path.display()))
    })?;
    serde_json::from_reader(file)
        .map_err(|e| ServiceError::invalid_input(format!("Invalid BSL Area profile: {e}")))
}

pub(crate) struct SourceGrids {
    pub red: GridCorrection,
    pub blue: GridCorrection,
}

impl SourceGrids {
    pub(crate) fn select(&self, source: &str) -> ServiceResult<&GridCorrection> {
        match source {
            "red" => Ok(&self.red),
            "blue" => Ok(&self.blue),
            _ => Err(ServiceError::invalid_input(
                "Choose the red or blue G3 Area profile.",
            )),
        }
    }
}

pub(crate) fn read_source_grids(path: &Path) -> ServiceResult<SourceGrids> {
    let profiles = profiles(path)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    Ok(SourceGrids {
        red: profiles
            .red
            .load(dir)
            .map_err(|e| ServiceError::invalid_input(format!("Red source: {e}")))?,
        blue: profiles
            .blue
            .load(dir)
            .map_err(|e| ServiceError::invalid_input(format!("Blue source: {e}")))?,
    })
}

/// An explicit live diagnostic, separate from the offline frame and artwork rehearsals.
/// Whether both sources of this area file come with a lens map, which is what
/// a job needs on a computer without the controller library.
pub(crate) fn has_lens_maps(path: &Path) -> bool {
    read_source_grids(path)
        .is_ok_and(|grids| grids.red.lens_map().is_some() && grids.blue.lens_map().is_some())
}

pub fn load_board_grid(path: &Path, source: &str) -> ServiceResult<GridLoadResult> {
    let profiles = profiles(path)?;
    let selected = match source {
        "red" => profiles.red,
        "blue" => profiles.blue,
        _ => {
            return Err(ServiceError::invalid_input(
                "Choose the red or blue G3 Area profile.",
            ));
        }
    };
    let grid = selected
        .load(path.parent().unwrap_or(Path::new(".")))
        .map_err(ServiceError::invalid_input)?;
    load_grid_only(&grid).map_err(ServiceError::invalid_state)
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

    #[test]
    fn an_area_has_lens_maps_only_when_both_sources_name_one() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!has_lens_maps(&area(folder.path(), &[])));
        assert!(!has_lens_maps(&area(folder.path(), &["red"])));
        let path = area(folder.path(), &["red", "blue"]);
        assert!(has_lens_maps(&path));
        let grids = read_source_grids(&path).unwrap();
        assert_eq!(
            grids.blue.lens_map().unwrap().at(0., 0.),
            Some((32768, 32768))
        );
        // A map that was damaged is an error for the whole area, not a missing map.
        std::fs::write(folder.path().join("blue.lens.json"), "{}").unwrap();
        assert!(!has_lens_maps(&path));
        let Err(error) = read_source_grids(&path) else {
            panic!("a damaged lens map was accepted");
        };
        assert!(error.message.contains("Blue source: Invalid G3 lens map"));
        assert!(!has_lens_maps(&folder.path().join("missing.json")));
    }
}
