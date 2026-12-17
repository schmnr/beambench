//! The settings reader and lens calculation of the software that came with
//! the laser, loaded from where the owner installed it. Their C++ interface
//! is specific to one build, so only fingerprinted builds are used.
use super::super::factory_values::SettingsReader;
use super::fail;
use crate::error::ServiceResult;
use base64::{Engine, engine::general_purpose::STANDARD};
use beambench_galvo::bsl::calibration::CorrectionSetup;
use beambench_galvo::bsl::lens_map::{FORMAT, LensMap};
use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_NOW};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ffi::{CString, c_char, c_void};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// In the order they are loaded: each names the ones before it.
const BUILD: [(&str, &str); 7] = [
    (
        "libutils.dylib",
        "47c57c2f2d7259fdf2d535c748c146a70c672c3f87abe0748f48f9cf92dcb4a9",
    ),
    (
        "libcrypto3.dylib",
        "26f7cfe2a5191e3b1f82ce89d1e813828ff000a183fa035b63c958ffd2c8c29e",
    ),
    (
        "libcrypto6.0.dylib",
        "78771f531031d6078770a4c3426d00820ff20aa81d0ed2c1562823744f10d7a5",
    ),
    (
        "libtransfer.dylib",
        "d1cd98a3fa7a6c347cf3ab8c8e42692913ea986c1e6d2ecbee44010345178dbc",
    ),
    (
        "libparam.dylib",
        "1ae62ae06e654dc3c281ab2ed27c8f4262186b15ab15940250ed5d796af8ea83",
    ),
    (
        "libBslCal.dylib",
        "5a7b2d48a2c38c6585cdd4b4b161603e71b749be80274ee3b61a979f1e36a056",
    ),
    (
        "libexecutor.dylib",
        "b9773b3cd103e1b1cbfae1f2d527ae15209dccaa3dcf64a6db13581bc02f8a52",
    ),
];
const UTILS: usize = 0;
const PARAM: usize = 4;
const EXECUTOR: usize = 6;

/// Lattice lines across the correction table. The table's own lines fall on
/// lattice lines for every table size that divides this.
const LATTICE_CELLS: usize = 64;

type Object = *mut c_void;
type New = unsafe extern "C" fn(Object);
type PathNew = unsafe extern "C" fn(Object, *const c_char);
type Read = unsafe extern "C" fn(Object, Object, *mut c_void) -> i32;
type Write = unsafe extern "C" fn(Object, Object, u32) -> i32;
type Lookup = unsafe extern "C" fn(Object, *const c_char, Object) -> i32;
type Apply = unsafe extern "C" fn(Object, Object) -> i32;
type LoadGrid = unsafe extern "C" fn(*const c_char, Object) -> bool;
/// Mark type, the point in millimetres, the two coordinates, the scanner
/// settings, the pointer settings, and two options that stay off.
type Project =
    unsafe extern "C" fn(i32, f64, f64, *mut [i32; 2], Object, Object, bool, *const c_void) -> bool;

/// Zeroed room for one object of the software, larger than any of them. The
/// objects are never destroyed: this process ends when the draft is printed.
struct Storage(Vec<u128>);

impl Storage {
    fn new() -> Self {
        Self(vec![0; 8192])
    }

    fn ptr(&mut self) -> Object {
        self.0.as_mut_ptr().cast()
    }
}

pub(super) struct Installed {
    libraries: Vec<Library>,
}

fn text(path: &Path) -> ServiceResult<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(fail)
}

impl Installed {
    pub(super) fn open(folder: &Path) -> ServiceResult<Self> {
        let mut libraries = Vec::new();
        for (name, digest) in BUILD {
            let path = folder.join(name);
            let bytes = fs::read(&path).map_err(|_| {
                fail("The software that came with your laser is not complete on this Mac.")
            })?;
            if format!("{:x}", Sha256::digest(&bytes)) != digest {
                return Err(fail(
                    "This version of the software that came with your laser has not been verified.",
                ));
            }
            // Loaded by full path and in order, so each finds the ones it
            // names already in the process.
            libraries
                .push(unsafe { Library::open(Some(&path), RTLD_NOW | RTLD_GLOBAL) }.map_err(fail)?);
        }
        Ok(Self { libraries })
    }

    /// # Safety
    /// `T` must be the function's type in the fingerprinted build.
    unsafe fn function<T: Copy>(&self, library: usize, name: &[u8]) -> ServiceResult<T> {
        unsafe { self.libraries[library].get::<T>(name) }
            .map(|symbol| *symbol)
            .map_err(fail)
    }

    unsafe fn path(&self, path: &Path) -> ServiceResult<Storage> {
        let mut object = Storage::new();
        unsafe {
            self.function::<PathNew>(UTILS, b"_ZN5utils4pathC1EPKc\0")?(
                object.ptr(),
                text(path)?.as_ptr(),
            );
        }
        Ok(object)
    }

    /// A settings file, loaded.
    unsafe fn document(&self, file: &Path) -> ServiceResult<Storage> {
        let mut document = Storage::new();
        unsafe {
            self.function::<New>(PARAM, b"_ZN12SeriDocumentC1EN5utils8JsonLoadE\0")?(
                document.ptr(),
            );
            let read = self.function::<Read>(
                PARAM,
                b"_ZN12SeriDocument12readFromFileERKN5utils4pathEP10SeriOption\0",
            )?;
            if read(document.ptr(), self.path(file)?.ptr(), std::ptr::null_mut()) != 0 {
                return Err(fail(
                    "The software that came with your laser could not read these settings.",
                ));
            }
        }
        Ok(document)
    }
}

impl SettingsReader for Installed {
    fn read(&self, file: &Path) -> ServiceResult<Value> {
        if fs::metadata(file).map_err(fail)?.len() > 16 * 1024 * 1024 {
            return Err(fail("Settings file is too large."));
        }
        let dir = tempfile::tempdir().map_err(fail)?;
        let output = dir.path().join("settings.json");
        unsafe {
            let mut document = self.document(file)?;
            let write = self.function::<Write>(
                PARAM,
                b"_ZNK12SeriDocument11writeToFileERKN5utils4pathE10SeriOption\0",
            )?;
            if write(document.ptr(), self.path(&output)?.ptr(), 0) != 0 {
                return Err(fail(
                    "The software that came with your laser could not export these settings.",
                ));
            }
        }
        if fs::metadata(&output).map_err(fail)?.len() > 32 * 1024 * 1024 {
            return Err(fail("Settings export is too large."));
        }
        let bytes = fs::read(output).map_err(fail)?;
        let payload = bytes
            .strip_prefix(&[0u8; 8])
            .ok_or_else(|| fail("Unknown settings export format."))?;
        serde_json::from_slice(&STANDARD.decode(payload).map_err(fail)?).map_err(fail)
    }

    fn lens_map(
        &self,
        doc: &Value,
        galvo: &Value,
        grid: &Path,
        table: &CorrectionSetup,
        _warnings: &mut Vec<String>,
    ) -> ServiceResult<Option<LensMap>> {
        // The scanner settings of this one source, as a settings file of its own.
        const INFORMATION: &str = "__SERIALIZE__INFORMATION__";
        let settings = json!({ "galvoParam": galvo, INFORMATION: doc.get(INFORMATION) });
        let dir = tempfile::tempdir().map_err(fail)?;
        let file = dir.path().join("scanner.cfg");
        let mut bytes = vec![0u8; 8];
        bytes.extend(STANDARD.encode(settings.to_string()).into_bytes());
        fs::write(&file, bytes).map_err(fail)?;

        let origin_mm = -table.table_work_area_mm / 2.0;
        let step_mm = table.table_work_area_mm / LATTICE_CELLS as f64;
        let points = LATTICE_CELLS + 1;
        let (mut x, mut y) = (Vec::new(), Vec::new());
        unsafe {
            let mut scanner = Storage::new();
            self.function::<New>(PARAM, b"_ZN10GalvoParamC1Ev\0")?(scanner.ptr());
            // The table first, then the source's settings on top of it.
            if !self.function::<LoadGrid>(EXECUTOR, b"_ZN9CalibFunc7loadUcfEPKcR10GalvoParam\0")?(
                text(grid)?.as_ptr(),
                scanner.ptr(),
            ) {
                return Err(fail("The lens correction table could not be loaded."));
            }
            let mut document = self.document(&file)?;
            let mut object = Storage::new();
            self.function::<New>(PARAM, b"_ZN10SeriObjectC1EN5utils8JsonLoadE\0")?(object.ptr());
            let lookup = self.function::<Lookup>(
                PARAM,
                b"_ZNK12SeriDocument13getSeriObjectEPKcR10SeriObject\0",
            )?;
            let apply = self.function::<Apply>(PARAM, b"_ZN10GalvoParam4loadERK10SeriObject\0")?;
            if lookup(document.ptr(), c"galvoParam".as_ptr(), object.ptr()) != 0
                || apply(scanner.ptr(), object.ptr()) != 0
            {
                return Err(fail("The scanner settings could not be applied."));
            }
            let project = self.function::<Project>(
                EXECUTOR,
                b"_ZN9CalibFunc7LP2DPEXE8MarkType14Point2dConceptIdERS1_IiERK10GalvoParamRK13RedlightParambPK6MRPara\0",
            )?;
            // Pointer settings at rest. They do not enter a marking position.
            let mut pointer = Storage::new();
            for j in 0..points {
                for i in 0..points {
                    let mut pair = [0i32; 2];
                    if !project(
                        0,
                        origin_mm + step_mm * i as f64,
                        origin_mm + step_mm * j as f64,
                        &mut pair,
                        scanner.ptr(),
                        pointer.ptr(),
                        false,
                        std::ptr::null(),
                    ) {
                        return Err(fail("The lens correction could not be calculated."));
                    }
                    let [px, py] = pair.map(u32::try_from);
                    x.push(px.map_err(fail)?);
                    y.push(py.map_err(fail)?);
                }
            }
        }
        // Saving the profile reads the map back and checks it against the table.
        Ok(Some(LensMap {
            format: FORMAT.to_owned(),
            version: if table.work_area_mm < table.table_work_area_mm {
                2
            } else {
                1
            },
            grid_sha256: table.grid_sha256.clone(),
            scanner: table.scanner,
            origin_mm,
            step_mm,
            points_per_axis: points,
            x,
            y,
        }))
    }
}
