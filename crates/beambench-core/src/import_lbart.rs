//! Read named artwork without loading thumbnail images or machine settings.
use crate::LbrnDocument;
use std::io::Read;

const BAD: &str = "Invalid or incomplete art library";
pub const MAX_LIBRARY_BYTES: usize = 128 * 1024 * 1024;
const XML_LIMIT: usize = 32 * 1024 * 1024;

fn word(data: &[u8]) -> Result<usize, String> {
    Ok(u32::from_be_bytes(data.first_chunk().ok_or(BAD)?.to_owned()) as usize)
}

pub fn read_library(
    bytes: &[u8],
    mut add: impl FnMut(String, LbrnDocument) -> Result<(), String>,
) -> Result<(), String> {
    if !(8..=MAX_LIBRARY_BYTES).contains(&bytes.len()) {
        return Err(BAD.into());
    }
    let start = word(bytes)?;
    let count = word(&bytes[4..])?;
    let directory = bytes.get(start..).ok_or(BAD)?;
    if !(1..=2048).contains(&count) || !directory.len().is_multiple_of(count) {
        return Err(BAD.into());
    }
    let stride = directory.len() / count;
    if !(136..=4096).contains(&stride) || !stride.is_multiple_of(2) {
        return Err(BAD.into());
    }
    let mut remaining = XML_LIMIT;
    for (i, record) in directory.chunks_exact(stride).enumerate() {
        let (label, fields) = record.split_at(stride - 32);
        let name = String::from_utf16_lossy(
            &label
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_be_bytes(pair))
                .take_while(|&ch| ch != 0)
                .collect::<Vec<_>>(),
        );
        let name = if name.trim().is_empty() {
            format!("Design {}", i + 1)
        } else {
            name.trim().to_owned()
        };
        let image = word(fields)?;
        let offset = word(&fields[8..])?;
        let size = word(&fields[12..])?;
        let preview_size = word(&fields[4..])?;
        let payload_end = offset.checked_add(size).ok_or(BAD)?;
        if offset < 8
            || size < 10
            || payload_end > start
            || (preview_size > 0
                && (image < 8
                    || image
                        .checked_add(preview_size)
                        .is_none_or(|end| end > start || (end > offset && image < payload_end))))
        {
            return Err(BAD.into());
        }
        let length = word(&bytes[offset..])?;
        if length == 0 || length > remaining {
            return Err("Invalid or excessive expanded artwork size".into());
        }
        remaining -= length;
        let packed = &bytes[offset + 4..offset + size];
        let mut xml = Vec::new();
        let mut reader = flate2::read::ZlibDecoder::new(packed);
        reader
            .by_ref()
            .take(length as u64 + 1)
            .read_to_end(&mut xml)
            .map_err(|_| BAD)?;
        if xml.len() != length || reader.total_in() != packed.len() as u64 {
            return Err(BAD.into());
        }
        let doc = crate::import_lbrn::read_artwork(&xml).map_err(|e| format!("{name}: {e}"))?;
        add(name, doc)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn named_design_and_bad_offsets() {
        let xml = concat!(
            "<Light",
            "BurnShapes><Shape Type=\"Rect\" CutIndex=\"0\" W=\"12\" H=\"5\"/></Light",
            "BurnShapes>"
        )
        .as_bytes();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(xml).unwrap();
        let data = z.finish().unwrap();
        let mut b = vec![0; 8];
        b.extend(b"\x89PNG\r\n\x1a\nIEND\xaeB\x60\x82");
        b.extend((xml.len() as u32).to_be_bytes());
        b.extend(&data);
        let start = b.len();
        b[0..4].copy_from_slice(&(start as u32).to_be_bytes());
        b[7] = 1;
        b.resize(start + 104, 0);
        b[start + 1] = b'A';
        for n in [8u32, 16, 24, 4 + data.len() as u32, 0, 0, 0, 0] {
            b.extend(n.to_be_bytes());
        }
        let mut count = 0;
        read_library(&b, |name, doc| {
            assert_eq!(name, "A");
            assert_eq!(doc.shapes.len(), 1);
            count += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(count, 1);
        // The directory can point at a preview stored after the artwork.
        let mut reordered = b.clone();
        reordered[8..start].rotate_left(16);
        reordered[start + 104..start + 108].copy_from_slice(&((start - 16) as u32).to_be_bytes());
        reordered[start + 112..start + 116].copy_from_slice(&8u32.to_be_bytes());
        read_library(&reordered, |_, _| Ok(())).unwrap();
        for i in [0, 4, 24, start + 104, start + 112, start + 116] {
            let mut bad = b.clone();
            bad[i..i + 4].fill(255);
            assert!(read_library(&bad, |_, _| panic!()).is_err());
        }
    }
}
