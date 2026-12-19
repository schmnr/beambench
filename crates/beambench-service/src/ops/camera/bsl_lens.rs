use base64::{Engine, engine::general_purpose::STANDARD};
use beambench_common::PinholeLens;
use beambench_core::MachineProfile;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::{ServiceError, ServiceResult};

/// The name the laser's own camera reports.
pub(crate) const FACTORY_CAMERA: &str = "LP-OCM-G160U2C-J";

fn matrix<const N: usize>(node: &Value, rows: usize, cols: usize) -> Option<[f64; N]> {
    if node["type_id"] != "opencv-matrix"
        || node["dt"] != "d"
        || node["rows"].as_u64()? != rows as u64
        || node["cols"].as_u64()? != cols as u64
    {
        return None;
    }
    // OpenCV prefixes binary matrices with a 24-byte padded format string.
    let payload = STANDARD
        .decode(node["data"].as_str()?.strip_prefix("$base64$")?)
        .ok()?;
    if payload.len() != 24 + N * 8 || payload[..24].trim_ascii() != b"1d" {
        return None;
    }
    let values = std::array::from_fn(|i| {
        f64::from_le_bytes(payload[24 + 8 * i..32 + 8 * i].try_into().unwrap())
    });
    values.iter().all(|v| v.is_finite()).then_some(values)
}

/// What the factory calibration file says about one camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FactoryCamera {
    /// The picture size the calibration was made for.
    pub(crate) size: (u32, u32),
    pub(crate) lens: PinholeLens,
    /// The axis-angle turn and the shift in millimeters from the flat
    /// surface at focus to the camera, when the file has them.
    pub(crate) surface: Option<([f64; 3], [f64; 3])>,
}

pub(crate) fn parse_factory(bytes: &[u8]) -> Result<FactoryCamera, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let calibrated = v["IsCalibrated"] == "true" || v["IsCalibrated"] == true;
    if !calibrated || v["CalibCameraModel"] != "PinHole" || v["DistortionModel"] != 0 {
        return Err("Expected a calibrated pinhole model.".into());
    }
    let dims: [u32; 2] = serde_json::from_value(v["imgSize"].clone()).map_err(|e| e.to_string())?;
    if dims.contains(&0) {
        return Err("Invalid calibration frame dimensions.".into());
    }
    let [fx, skew, cx, lower, fy, cy, zx, zy, zz] =
        matrix(&v["CameraMatrix"], 3, 3).ok_or("Invalid camera matrix.")?;
    if [skew, lower, zx, zy] != [0.0; 4]
        || zz != 1.0
        || fx <= 0.
        || fy <= 0.
        || !(0.0..f64::from(dims[0])).contains(&cx)
        || !(0.0..f64::from(dims[1])).contains(&cy)
    {
        return Err("Unsupported camera intrinsics.".into());
    }
    let vector = |key: &str| matrix::<3>(&v[key], 3, 1).or_else(|| matrix::<3>(&v[key], 1, 3));
    Ok(FactoryCamera {
        size: (dims[0], dims[1]),
        lens: PinholeLens {
            focal_px: [fx, fy],
            center_px: [cx, cy],
            distortion: matrix(&v["DistCoeffs"], 1, 5).ok_or("Invalid distortion coefficients.")?,
        },
        surface: vector("RVec").zip(vector("TVec")),
    })
}

#[cfg(test)]
fn parse(bytes: &[u8], size: (u32, u32)) -> Result<Option<PinholeLens>, String> {
    let camera = parse_factory(bytes)?;
    Ok((camera.size == size).then_some(camera.lens))
}

const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Read a calibration file. `None` when there is none at `path`.
fn read(path: &Path) -> ServiceResult<Option<Vec<u8>>> {
    let error = |message: String| {
        ServiceError::invalid_input(format!(
            "Camera calibration at {}: {message}",
            path.display()
        ))
    };
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(error(e.to_string())),
    };
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| error(e.to_string()))?;
    if bytes.len() > MAX_BYTES {
        return Err(error("File exceeds 8 MiB.".into()));
    }
    Ok(Some(bytes))
}

fn safe_camera_key(camera: &str) -> Option<String> {
    let key = camera.strip_prefix("camera-native:")?;
    if let Ok(index) = key.parse::<u32>() {
        return Some(index.to_string());
    }
    ((1..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then(|| key.to_owned())
}

fn manual_calibration_candidates_in_dir(dir: &Path, id: &str) -> Vec<PathBuf> {
    let Some(key) = safe_camera_key(id) else {
        return Vec::new();
    };
    let mut candidates = vec![dir.join(format!("g3-{key}.calib"))];
    if let Some((vid, pid)) = beambench_camera::extract_canonical_usb_vid_pid(&key)
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        let mut macos_matches = Vec::new();
        let mut numeric_matches = Vec::new();
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            let Some(candidate) = name
                .strip_prefix("g3-")
                .and_then(|rest| rest.strip_suffix(".calib"))
            else {
                continue;
            };
            if candidate == key || candidate.is_empty() {
                continue;
            }
            if beambench_camera::extract_macos_legacy_uvc_vid_pid(candidate) == Some((vid, pid)) {
                macos_matches.push(dir.join(name));
            } else if candidate.bytes().all(|b| b.is_ascii_digit()) {
                numeric_matches.push(dir.join(name));
            }
        }
        if macos_matches.len() == 1 {
            candidates.push(macos_matches.swap_remove(0));
        } else if macos_matches.is_empty() && numeric_matches.len() == 1 {
            candidates.push(numeric_matches.swap_remove(0));
        }
    }
    candidates
}

/// The calibration file of one profile's camera: the one copied by hand
/// for this camera (or its legacy numbered/macOS override), else the one
/// setup saved. With `fetch`, a profile that has neither takes it from
/// this computer's installation.
pub(crate) fn factory_camera(
    profile: &MachineProfile,
    id: &str,
    fetch: bool,
) -> ServiceResult<Option<FactoryCamera>> {
    let by_hand = crate::persist::config_dir()
        .map(|root| {
            manual_calibration_candidates_in_dir(
                &root
                    .join("camera-calibrations")
                    .join(profile.id.to_string()),
                id,
            )
        })
        .unwrap_or_default();
    let saved = crate::ops::bsl_setup::camera_calibration_path(profile.id).ok();
    for path in by_hand.into_iter().chain(saved) {
        if let Some(bytes) = read(&path)? {
            return parse_factory(&bytes).map(Some).map_err(|message| {
                ServiceError::invalid_input(format!(
                    "Camera calibration at {}: {message}",
                    path.display()
                ))
            });
        }
    }
    if !fetch {
        return Ok(None);
    }
    crate::ops::bsl_setup::fetch_camera_calibration(profile.id)?
        .map(|bytes| {
            parse_factory(&bytes).map_err(|message| {
                ServiceError::invalid_input(format!("Camera calibration: {message}"))
            })
        })
        .transpose()
}

/// A controller readback belongs to one machine profile and camera. The
/// resulting alignment embeds its intrinsics, also after moving the profile.
pub(super) fn for_capture(
    profile: &MachineProfile,
    id: &str,
    name: &str,
    size: (u32, u32),
) -> ServiceResult<Option<PinholeLens>> {
    if profile.firmware_type != "bsl" || name != FACTORY_CAMERA {
        return Ok(None);
    }
    let saved = profile
        .camera_alignment
        .as_ref()
        .filter(|a| (a.image_width_px, a.image_height_px) == (Some(size.0), Some(size.1)))
        .and_then(|a| a.image_warp.as_ref()?.pinhole_lens);
    Ok(match factory_camera(profile, id, false)? {
        Some(camera) => (camera.size == size).then_some(camera.lens),
        None => saved,
    })
}

#[cfg(test)]
fn encoded_matrix(rows: usize, cols: usize, values: &[f64]) -> Value {
    let mut bytes = b"1d                      ".to_vec();
    for v in values {
        bytes.extend(v.to_le_bytes());
    }
    serde_json::json!({"type_id":"opencv-matrix", "dt":"d", "rows":rows, "cols":cols,
        "data":format!("$base64${}",STANDARD.encode(bytes))})
}

/// A made-up calibration file for a 1280 x 960 camera, with or without the
/// camera's place over the surface.
#[cfg(test)]
pub(crate) fn made_up_calibration(with_surface: bool) -> Vec<u8> {
    let mut doc = serde_json::json!({"IsCalibrated":"true","CalibCameraModel":"PinHole",
        "DistortionModel":0,"imgSize":[1280,960],
        "CameraMatrix":encoded_matrix(3,3,&[900.,0.,640.,0.,880.,470.,0.,0.,1.]),
        "DistCoeffs":encoded_matrix(1,5,&[0.05,-0.08,0.002,-0.001,0.03])});
    if with_surface {
        doc["RVec"] = encoded_matrix(3, 1, &[0.25, -0.2, 1.4]);
        doc["TVec"] = encoded_matrix(3, 1, &[60., -90., 240.]);
    }
    serde_json::to_vec(&doc).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_where_the_camera_is_when_the_file_says_so() {
        let camera = parse_factory(&made_up_calibration(true)).unwrap();
        assert_eq!(camera.size, (1280, 960));
        assert_eq!(camera.lens.focal_px, [900., 880.]);
        assert_eq!(camera.surface, Some(([0.25, -0.2, 1.4], [60., -90., 240.])));
        assert_eq!(
            parse_factory(&made_up_calibration(false)).unwrap().surface,
            None
        );
    }

    #[test]
    fn only_interprets_matching_native_pinhole_matrices() {
        let mut doc = json!({"IsCalibrated":"true","CalibCameraModel":"PinHole","DistortionModel":0,
            "imgSize":[800,600],"CameraMatrix":encoded_matrix(3,3,&[500.,0.,405.,0.,490.,295.,0.,0.,1.]),
            "DistCoeffs":encoded_matrix(1,5,&[0.07,-0.02,0.003,-0.004,0.01])});
        let decode = |doc: &Value, size| parse(&serde_json::to_vec(doc).unwrap(), size);
        let lens = decode(&doc, (800, 600)).unwrap().unwrap();
        assert_eq!(lens.center_px, [405., 295.]);
        assert_eq!(decode(&doc, (1280, 720)).unwrap(), None);
        // Forward distortion at normalized (+0.4, -0.2) gives this raw pixel.
        let (x, y) = lens.undistort_pixel((606.376, 196.42376)).unwrap();
        assert!(
            (x - 605.).abs() < 1e-4 && (y - 197.).abs() < 1e-4,
            "{x} {y}"
        );
        doc["IsCalibrated"] = json!("false");
        assert!(decode(&doc, (800, 600)).is_err());
        doc["IsCalibrated"] = json!("true");
        doc["DistCoeffs"]["data"] = json!("$base64$MQ==");
        assert!(decode(&doc, (800, 600)).is_err());
    }

    #[test]
    fn manual_calibration_candidates_support_canonical_keys_and_legacy_fallback() {
        let dir = std::env::temp_dir().join(format!("beambench-bsl-lens-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("g3-0.calib"), b"legacy-num").unwrap();

        let candidates =
            manual_calibration_candidates_in_dir(&dir, "camera-native:usb-0c45-636d-mi00");
        assert_eq!(
            candidates,
            vec![
                dir.join("g3-usb-0c45-636d-mi00.calib"),
                dir.join("g3-0.calib"),
            ]
        );

        // macOS legacy VID/PID file takes precedence over unrelated numeric files.
        std::fs::write(dir.join("g3-0x1422200c45636d.calib"), b"legacy-mac").unwrap();
        let mac_candidates =
            manual_calibration_candidates_in_dir(&dir, "camera-native:uvc-0c45-636d");
        assert_eq!(
            mac_candidates,
            vec![
                dir.join("g3-uvc-0c45-636d.calib"),
                dir.join("g3-0x1422200c45636d.calib"),
            ]
        );

        // Path traversal / invalid keys are rejected.
        assert!(manual_calibration_candidates_in_dir(&dir, "camera-native:../etc").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
