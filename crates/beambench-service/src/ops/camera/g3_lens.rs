use base64::{Engine, engine::general_purpose::STANDARD};
use beambench_common::PinholeLens;
use beambench_core::MachineProfile;
use serde_json::Value;
use std::io::Read;

use crate::error::{ServiceError, ServiceResult};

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

fn parse(bytes: &[u8], size: (u32, u32)) -> Result<Option<PinholeLens>, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let calibrated = v["IsCalibrated"] == "true" || v["IsCalibrated"] == true;
    if !calibrated || v["CalibCameraModel"] != "PinHole" || v["DistortionModel"] != 0 {
        return Err("Expected a calibrated G3 pinhole model.".into());
    }
    let dims: [u32; 2] = serde_json::from_value(v["imgSize"].clone()).map_err(|e| e.to_string())?;
    if dims.contains(&0) {
        return Err("Invalid calibration frame dimensions.".into());
    }
    if dims != [size.0, size.1] {
        return Ok(None);
    }
    let [fx, skew, cx, lower, fy, cy, zx, zy, zz] =
        matrix(&v["CameraMatrix"], 3, 3).ok_or("Invalid G3 camera matrix.")?;
    if [skew, lower, zx, zy] != [0.0; 4]
        || zz != 1.0
        || fx <= 0.
        || fy <= 0.
        || !(0.0..size.0 as f64).contains(&cx)
        || !(0.0..size.1 as f64).contains(&cy)
    {
        return Err("Unsupported G3 camera intrinsics.".into());
    }
    Ok(Some(PinholeLens {
        focal_px: [fx, fy],
        center_px: [cx, cy],
        distortion: matrix(&v["DistCoeffs"], 1, 5).ok_or("Invalid G3 distortion coefficients.")?,
    }))
}

/// A controller readback belongs to one machine profile and camera. The
/// resulting alignment embeds its intrinsics, also after moving the profile.
pub(super) fn for_capture(
    profile: &MachineProfile,
    id: &str,
    name: &str,
    size: (u32, u32),
) -> ServiceResult<Option<PinholeLens>> {
    if profile.firmware_type != "bsl" || name != "LP-OCM-G160U2C-J" {
        return Ok(None);
    }
    let saved = profile
        .camera_alignment
        .as_ref()
        .filter(|a| (a.image_width_px, a.image_height_px) == (Some(size.0), Some(size.1)))
        .and_then(|a| a.image_warp.as_ref()?.pinhole_lens);
    let Some(index) = id
        .strip_prefix("camera-native:")
        .and_then(|s| s.parse::<u32>().ok())
    else {
        return Ok(saved);
    };
    let Some(root) = crate::persist::config_dir() else {
        return Ok(saved);
    };
    let path = root
        .join("camera-calibrations")
        .join(profile.id.to_string())
        .join(format!("g3-{index}.calib"));
    let error = |message: String| {
        ServiceError::invalid_input(format!(
            "G3 camera calibration at {}: {message}",
            path.display()
        ))
    };
    let file = match std::fs::File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(saved),
        Err(e) => return Err(error(e.to_string())),
    };
    const MAX_BYTES: usize = 8 * 1024 * 1024;
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| error(e.to_string()))?;
    if bytes.len() > MAX_BYTES {
        return Err(error("File exceeds 8 MiB.".into()));
    }
    parse(&bytes, size).map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn encoded_matrix(rows: usize, cols: usize, values: &[f64]) -> Value {
        let mut bytes = b"1d                      ".to_vec();
        for v in values {
            bytes.extend(v.to_le_bytes());
        }
        json!({"type_id":"opencv-matrix", "dt":"d", "rows":rows, "cols":cols,
            "data":format!("$base64${}",STANDARD.encode(bytes))})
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
}
