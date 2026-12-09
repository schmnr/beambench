//! Read with the owner's locally installed x64 serializer. Its C++ ABI is build-specific.
use super::fail;
use crate::error::ServiceResult;
use base64::{Engine, engine::general_purpose::STANDARD};
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

type Object = *mut c_void;
type PathNew = unsafe extern "system" fn(Object, *const u16) -> Object;
type DocumentNew = unsafe extern "system" fn(Object, u8) -> Object;
type DropObject = unsafe extern "system" fn(Object);
type Read = unsafe extern "system" fn(Object, Object, *mut u32) -> i32;
type Write = unsafe extern "system" fn(Object, Object, u32) -> i32;

#[repr(align(16))]
struct Storage([u8; 4096]);
struct Owned {
    storage: Box<Storage>,
    destroy: DropObject,
}
impl Owned {
    fn ptr(&mut self) -> Object {
        self.storage.0.as_mut_ptr().cast()
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.ptr()) }
    }
}

fn checked_library(path: &Path, digest: &str) -> ServiceResult<Library> {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(fail)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).map_err(fail)?;
    if format!("{:x}", hash.finalize()) != digest {
        return Err(fail(
            "This version of the installed parameter reader has not been verified.",
        ));
    }
    // Only the explicitly selected library and system dependencies are eligible.
    unsafe { Library::load_with_flags(path, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(fail)
}

pub(super) fn read(root: &Path, input: &Path) -> ServiceResult<Value> {
    let utils = checked_library(
        &root.join("utils.dll"),
        "02216809f232d3690997fc6c4c6aca47647ff64074c29ea665a6d0fdfa651e4d",
    )?;
    let param = checked_library(
        &root.join("param.dll"),
        "fa1a2a8b2198f456ab9ff13404e584fe44f9e74955ec81214ad6326c4c5c7bc2",
    )?;
    let dir = tempfile::tempdir().map_err(fail)?;
    let output = dir.path().join("settings.json");
    if fs::metadata(input).map_err(fail)?.len() > 16 * 1024 * 1024 {
        return Err(fail("Parameter file is too large."));
    }
    // These constructors, calling convention, opaque storage and destructors are
    // paired only for the two x64 binaries fingerprinted above.
    unsafe {
        let new_path = utils
            .get::<PathNew>(b"??0path@utils@@QEAA@PEB_W@Z")
            .map_err(fail)?;
        let del_path = *utils
            .get::<DropObject>(b"??1path@utils@@QEAA@XZ")
            .map_err(fail)?;
        let new_doc = param
            .get::<DocumentNew>(b"??0SeriDocument@@QEAA@UJsonLoad@utils@@@Z")
            .map_err(fail)?;
        let del_doc = *param
            .get::<DropObject>(b"??1SeriDocument@@UEAA@XZ")
            .map_err(fail)?;
        let read = param
            .get::<Read>(
                b"?readFromFile@SeriDocument@@QEAA?AW4SdkError@@AEBVpath@utils@@PEATSeriOption@@@Z",
            )
            .map_err(fail)?;
        let write = param
            .get::<Write>(
                b"?writeToFile@SeriDocument@@QEBA?AW4SdkError@@AEBVpath@utils@@TSeriOption@@@Z",
            )
            .map_err(fail)?;
        let path_object = |p: &Path| {
            let wide: Vec<_> = p.as_os_str().encode_wide().chain(Some(0)).collect();
            let mut storage = Box::new(Storage([0; 4096]));
            new_path(storage.0.as_mut_ptr().cast(), wide.as_ptr());
            Owned {
                storage,
                destroy: del_path,
            }
        };
        let mut storage = Box::new(Storage([0; 4096]));
        new_doc(storage.0.as_mut_ptr().cast(), 0);
        let mut doc = Owned {
            storage,
            destroy: del_doc,
        };
        let mut src = path_object(input);
        let mut dst = path_object(&output);
        let mut flags = 0;
        if read(doc.ptr(), src.ptr(), &mut flags) != 0 || write(doc.ptr(), dst.ptr(), 0) != 0 {
            return Err(fail(
                "The installed parameter reader could not export these settings.",
            ));
        }
    }
    if fs::metadata(&output).map_err(fail)?.len() > 32 * 1024 * 1024 {
        return Err(fail("Parameter export is too large."));
    }
    let bytes = fs::read(output).map_err(fail)?;
    let payload = bytes
        .strip_prefix(&[0u8; 8])
        .ok_or_else(|| fail("Unknown parameter export format."))?;
    serde_json::from_slice(&STANDARD.decode(payload).map_err(fail)?).map_err(fail)
}
