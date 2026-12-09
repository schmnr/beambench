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
