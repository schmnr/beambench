//! A machine's local factory Area settings and fingerprinted grid correction.
//! Beam Bench checks the file identity and field dimensions. The G3's
//! BSLCLDT calibration data and the LCS2 type-2 BSLGRID table are distinct
//! formats. The pinned SDK opens BSLCLDT through its type-1 static reader.
use crate::bsl::mirror::MirrorList;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) mod windows;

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
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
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
        // Packed little-endian doubles in the G3 BSLCLDT header. Both values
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
        Ok(GridCorrection {
            bytes,
            table_galvo_size_mm,
            table_work_area_mm,
            scanner: ScannerSettings {
                galvo_size_mm: self.galvo_size_mm,
                swap_xy: self.swap_xy,
                reverse_x: self.reverse_x,
                reverse_y: self.reverse_y,
                rotation_deg: self.rotation_deg,
                offset_x_mm: self.offset_x_mm,
                offset_y_mm: self.offset_y_mm,
            },
            digest,
            work_area_mm: self.work_area_mm,
        })
    }
}

impl GridCorrection {
    // AreaProfile::load accepts only BSLCLDT. LCS2's type 2 expects BSLGRID.
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(crate) const SDK_FILE_TYPE: i32 = 1;

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(crate) fn sdk_file(&self) -> Result<(tempfile::TempPath, std::ffi::CString), String> {
        use std::io::Write;
        let mut file = tempfile::Builder::new()
            .suffix(".cor")
            .tempfile()
            .map_err(|e| e.to_string())?;
        file.write_all(&self.bytes).map_err(|e| e.to_string())?;
        let file = file.into_temp_path();
        let path = std::ffi::CString::new(
            file.to_str()
                .ok_or("The SDK needs a UTF-8 correction file path.")?,
        )
        .map_err(|e| e.to_string())?;
        Ok((file, path))
    }

    pub fn sha256(&self) -> &str {
        &self.digest
    }

    pub fn work_area_mm(&self) -> f64 {
        self.work_area_mm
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
