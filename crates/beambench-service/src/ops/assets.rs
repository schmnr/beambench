use std::path::Path;

use beambench_core::{Asset, AssetId, AssetMediaType};

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

pub fn list_assets(ctx: &ServiceContext) -> ServiceResult<Vec<Asset>> {
    let project = ctx.project.lock().map_err(|e| lock_err("project", e))?;
    let project = project
        .as_ref()
        .ok_or_else(|| ServiceError::not_found("No project open"))?;
    Ok(project.assets.clone())
}

pub fn get_asset(ctx: &ServiceContext, asset_id: AssetId) -> ServiceResult<(Asset, Vec<u8>)> {
    let project = ctx.project.lock().map_err(|e| lock_err("project", e))?;
    let project = project
        .as_ref()
        .ok_or_else(|| ServiceError::not_found("No project open"))?;
    let asset = project
        .find_asset(asset_id)
        .cloned()
        .ok_or_else(|| ServiceError::not_found("Asset not found"))?;
    let data = project
        .get_asset_data(asset_id)
        .map(|d| d.to_vec())
        .ok_or_else(|| ServiceError::not_found("Asset data not found"))?;
    Ok((asset, data))
}

/// Largest file `import_asset_from_path` reads. Matches the per-asset limit
/// of the project archive, so anything imported can also be saved.
const MAX_IMPORTED_ASSET_BYTES: u64 = 256 * 1024 * 1024;

/// Read a file to import, refusing anything but a regular file within the
/// size limit. The size is checked before reading and enforced while reading,
/// so neither a huge file nor an endless device can exhaust memory.
fn read_asset_file(file_path: &Path, max_bytes: u64) -> ServiceResult<Vec<u8>> {
    use std::io::Read;

    let read_error =
        |e: std::io::Error| ServiceError::persistence(format!("Failed to read file: {e}"));
    let too_large = || {
        ServiceError::invalid_input(format!(
            "File is too large to import. The limit is {} MB.",
            max_bytes.div_ceil(1024 * 1024)
        ))
    };
    let file = std::fs::File::open(file_path).map_err(read_error)?;
    let metadata = file.metadata().map_err(read_error)?;
    if !metadata.is_file() {
        return Err(ServiceError::invalid_input(
            "Only regular files can be imported",
        ));
    }
    if metadata.len() > max_bytes {
        return Err(too_large());
    }
    let mut data = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(read_error)?;
    if data.len() as u64 > max_bytes {
        return Err(too_large());
    }
    Ok(data)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Whether the bytes are the kind of file the name claims.
///
/// The path comes from the local API and the bytes are stored and served
/// back as they are, so the extension alone must not decide: otherwise any
/// readable file renamed or linked as `x.png` could be read out through an
/// import. Raster types must have a header their decoder accepts; vector and
/// document types must carry their format's signature.
fn content_matches(media_type: AssetMediaType, data: &[u8]) -> bool {
    let raster = |format: image::ImageFormat| {
        image::ImageReader::with_format(std::io::Cursor::new(data), format)
            .into_dimensions()
            .is_ok()
    };
    let head = &data[..data.len().min(4096)];
    let postscript = || head.starts_with(b"%!PS") || head.starts_with(&[0xC5, 0xD0, 0xD3, 0xC6]);
    let pdf = || contains(&data[..data.len().min(1024)], b"%PDF-");
    match media_type {
        AssetMediaType::Png => raster(image::ImageFormat::Png),
        AssetMediaType::Jpeg => raster(image::ImageFormat::Jpeg),
        AssetMediaType::Bmp => raster(image::ImageFormat::Bmp),
        AssetMediaType::Gif => raster(image::ImageFormat::Gif),
        AssetMediaType::Tiff => raster(image::ImageFormat::Tiff),
        AssetMediaType::Webp => raster(image::ImageFormat::WebP),
        // TGA has no signature, so also require the fixed header fields to
        // hold values the format defines.
        AssetMediaType::Tga => {
            data.len() >= 18
                && data[1] <= 1
                && matches!(data[2], 1..=3 | 9..=11)
                && raster(image::ImageFormat::Tga)
        }
        AssetMediaType::Svg => {
            let utf16 = |bytes: fn(u16) -> [u8; 2]| -> Vec<u8> {
                "<svg".encode_utf16().flat_map(bytes).collect()
            };
            contains(data, b"<svg")
                || contains(data, &utf16(u16::to_le_bytes))
                || contains(data, &utf16(u16::to_be_bytes))
        }
        AssetMediaType::Dxf => {
            head.starts_with(b"AutoCAD Binary DXF")
                || std::str::from_utf8(head)
                    .or_else(|error| std::str::from_utf8(&head[..error.valid_up_to()]))
                    .is_ok_and(|text| {
                        let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
                        lines.next().is_some_and(|code| code.parse::<u16>().is_ok())
                            && lines.any(|line| line == "SECTION")
                    })
        }
        AssetMediaType::Pdf => pdf(),
        AssetMediaType::Eps => postscript(),
        AssetMediaType::Ai => pdf() || postscript(),
    }
}

pub fn import_asset_from_path(
    ctx: &ServiceContext,
    file_path: &Path,
) -> ServiceResult<(Asset, usize)> {
    {
        let project = ctx.project.lock().map_err(|e| lock_err("project", e))?;
        if project.is_none() {
            return Err(ServiceError::not_found("No project open"));
        }
    }

    let ext = file_path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let media_type = AssetMediaType::from_extension(ext)
        .ok_or_else(|| ServiceError::invalid_input(format!("Unsupported file type: {ext}")))?;

    let data = read_asset_file(file_path, MAX_IMPORTED_ASSET_BYTES)?;

    let filename = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();
    if !content_matches(media_type, &data) {
        return Err(ServiceError::invalid_input(format!(
            "{filename} is not a valid {} file",
            media_type.extension().to_ascii_uppercase()
        )));
    }

    let byte_size = data.len() as u64;
    let asset = Asset::new(&filename, media_type, byte_size, None, None);

    let _edit_guard = ctx.lock_project_edits();
    let mut project = ctx.project.lock().map_err(|e| lock_err("project", e))?;
    let project = project
        .as_mut()
        .ok_or_else(|| ServiceError::not_found("No project open"))?;
    project.add_asset(asset.clone(), data);
    project.dirty = true;
    Ok((asset, byte_size as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::Project;

    fn context_with_project() -> ServiceContext {
        let ctx = ServiceContext::new();
        *ctx.project.lock().unwrap() = Some(Project::new("assets"));
        ctx
    }

    fn png_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::DynamicImage::new_rgb8(2, 2)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    fn asset_count(ctx: &ServiceContext) -> usize {
        ctx.project.lock().unwrap().as_ref().unwrap().assets.len()
    }

    #[test]
    fn imports_a_real_image() {
        let ctx = context_with_project();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.png");
        std::fs::write(&path, png_bytes()).unwrap();

        let (asset, size) = import_asset_from_path(&ctx, &path).unwrap();

        assert_eq!(asset.media_type, AssetMediaType::Png);
        assert_eq!(size, png_bytes().len());
        assert_eq!(asset_count(&ctx), 1);
    }

    #[test]
    fn refuses_a_file_that_is_not_what_its_name_says() {
        let ctx = context_with_project();
        let dir = tempfile::tempdir().unwrap();
        // Any readable file could be renamed or linked to look like artwork.
        for name in [
            "secret.png",
            "secret.jpg",
            "secret.bmp",
            "secret.gif",
            "secret.tiff",
            "secret.webp",
            "secret.tga",
            "secret.svg",
            "secret.dxf",
            "secret.pdf",
            "secret.eps",
            "secret.ai",
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"-----BEGIN PRIVATE KEY-----\nnot artwork\n").unwrap();
            let error = import_asset_from_path(&ctx, &path).unwrap_err();
            assert!(error.message.contains("is not a valid"), "{name}: {error}");
        }
        assert_eq!(asset_count(&ctx), 0);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_link_to_a_file_that_is_not_artwork() {
        let ctx = context_with_project();
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret.txt");
        std::fs::write(&secret, b"not artwork").unwrap();
        let link = dir.path().join("looks-like.png");
        std::os::unix::fs::symlink(&secret, &link).unwrap();

        assert!(import_asset_from_path(&ctx, &link).is_err());
        assert_eq!(asset_count(&ctx), 0);
    }

    #[test]
    fn refuses_a_file_over_the_size_limit_without_reading_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("huge.png");
        std::fs::write(&path, png_bytes()).unwrap();

        let error = read_asset_file(&path, png_bytes().len() as u64 - 1).unwrap_err();

        assert!(error.message.contains("too large"), "{error}");
        assert!(read_asset_file(&path, png_bytes().len() as u64).is_ok());
    }

    #[test]
    fn refuses_anything_that_is_not_a_regular_file() {
        let ctx = context_with_project();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder.png");
        std::fs::create_dir(&folder).unwrap();

        assert!(import_asset_from_path(&ctx, &folder).is_err());
        assert_eq!(asset_count(&ctx), 0);
    }

    #[test]
    fn accepts_each_supported_vector_and_document_type() {
        let ctx = context_with_project();
        let dir = tempfile::tempdir().unwrap();
        let samples: [(&str, &[u8]); 7] = [
            (
                "a.svg",
                br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"/>"#,
            ),
            ("b.svg", b"\xEF\xBB\xBF<!-- made by hand -->\n<svg></svg>"),
            ("c.dxf", b"0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n"),
            ("d.dxf", b"999\nexported\n  0\nSECTION\n  2\nHEADER\n"),
            ("e.pdf", b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n"),
            ("f.eps", b"%!PS-Adobe-3.0 EPSF-3.0\n"),
            ("g.ai", b"%PDF-1.5\n"),
        ];
        for (name, bytes) in samples {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            import_asset_from_path(&ctx, &path).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        // UTF-16 SVG files are supported by the importer.
        let utf16: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("<svg/>".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let path = dir.path().join("h.svg");
        std::fs::write(&path, utf16).unwrap();
        import_asset_from_path(&ctx, &path).unwrap();
        assert_eq!(asset_count(&ctx), samples.len() + 1);
    }
}
