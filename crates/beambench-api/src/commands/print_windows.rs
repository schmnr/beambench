//! Use the system spooler and GDI directly. The normal path uses the
//! printer driver. Only an explicitly selected PDF queue receives raw PDF.
use super::Paper;
use std::{
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Graphics::{Gdi::*, Printing::*},
    Storage::Xps::*,
};

fn error() -> String {
    std::io::Error::last_os_error().to_string()
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn text(s: &[u16]) -> String {
    String::from_utf16_lossy(s.split(|&c| c == 0).next().unwrap_or_default())
}

pub(super) fn list() -> Result<Vec<String>, String> {
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut bytes, mut count) = (0, 0);
    // SAFETY: Request the size first. The aligned buffer owns both the
    // PRINTER_INFO_4W records and the strings to which they point.
    unsafe {
        let first = EnumPrintersW(flags, null(), 4, null_mut(), 0, &mut bytes, &mut count);
        if bytes == 0 {
            return if first != 0 {
                Ok(Vec::new())
            } else {
                Err(error())
            };
        }
        let mut buf = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        let start = buf.as_mut_ptr().cast::<u8>();
        let capacity = bytes;
        if EnumPrintersW(flags, null(), 4, start, capacity, &mut bytes, &mut count) == 0 {
            return Err(error());
        }
        let records = std::slice::from_raw_parts(start.cast::<PRINTER_INFO_4W>(), count as usize);
        Ok(records
            .iter()
            .filter_map(|r| {
                let off = (r.pPrinterName as usize).checked_sub(start as usize)?;
                if off >= capacity as usize {
                    return None;
                }
                Some(text(std::slice::from_raw_parts(
                    r.pPrinterName,
                    (capacity as usize - off) / 2,
                )))
            })
            .collect())
    }
}

struct Printer(PRINTER_HANDLE);
impl Drop for Printer {
    fn drop(&mut self) {
        unsafe {
            ClosePrinter(self.0);
        }
    }
}
struct Dc(HDC);
impl Drop for Dc {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.0);
        }
    }
}

fn option_id(
    name: &[u16],
    label: &str,
    names: u16,
    values: u16,
    width: usize,
) -> Result<i16, String> {
    // SAFETY: DeviceCapabilities writes 24 wide chars per bin, 64 per
    // form and one WORD per ID. The UTF-16 queue name is zero-terminated.
    unsafe {
        let read = |kind, stride: usize| -> Result<Vec<u16>, String> {
            let count = DeviceCapabilitiesW(name.as_ptr(), null(), kind, null_mut(), null());
            if count <= 0 {
                return Err(format!("Unsupported printer option {label}"));
            }
            let mut out = vec![0u16; count as usize * stride];
            if DeviceCapabilitiesW(name.as_ptr(), null(), kind, out.as_mut_ptr(), null()) != count {
                return Err(error());
            }
            Ok(out)
        };
        let labels = read(names, width)?;
        let codes = read(values, 1)?;
        labels
            .chunks_exact(width)
            .position(|s| text(s) == label)
            .and_then(|i| codes.get(i))
            .map(|v| *v as i16)
            .ok_or_else(|| format!("Unknown printer option {label}"))
    }
}

fn raw_pdf(printer: &Printer, p: &Paper<'_>, data: &[u8]) -> Result<i32, String> {
    if !p.size.is_empty() || !p.tray.is_empty() || p.landscape.is_some() {
        return Err("Direct PDF queues use their configured paper settings".into());
    }
    let mut name = wide("Beam Bench");
    let mut format = wide("RAW");
    let info = DOC_INFO_1W {
        pDocName: name.as_mut_ptr(),
        pOutputFile: null_mut(),
        pDatatype: format.as_mut_ptr(),
    };
    let size = u32::try_from(data.len()).map_err(|e| e.to_string())?;
    let mut job = 0;
    // SAFETY: All buffers outlive the synchronous spooler calls.
    unsafe {
        for _ in 0..p.copies {
            job = StartDocPrinterW(printer.0, 1, &info);
            if job == 0 {
                return Err(error());
            }
            let mut written = 0;
            if WritePrinter(printer.0, data.as_ptr().cast(), size, &mut written) == 0
                || written != size
            {
                let msg = error();
                AbortPrinter(printer.0);
                return Err(msg);
            }
            if EndDocPrinter(printer.0) == 0 {
                return Err(error());
            }
        }
    }
    Ok(job as i32)
}

pub(super) fn submit(p: Paper<'_>, bytes: &[u8]) -> Result<i32, String> {
    let name = wide(p.printer);
    let mut handle = PRINTER_HANDLE::default();
    // SAFETY: The queue is a name returned by EnumPrintersW. Driver-specific
    // bytes follow DEVMODEW, so allocate the entire requested aligned buffer.
    unsafe {
        if OpenPrinterW(name.as_ptr(), &mut handle, null()) == 0 {
            return Err(error());
        }
        let printer = Printer(handle);
        if p.vector {
            return raw_pdf(&printer, &p, bytes);
        }
        let n = DocumentPropertiesW(null_mut(), printer.0, name.as_ptr(), null_mut(), null(), 0);
        if n < size_of::<DEVMODEW>() as i32 {
            return Err(error());
        }
        let mut buffer = vec![0usize; (n as usize).div_ceil(size_of::<usize>())];
        // Keep the pointer derived from the whole allocation for the driver,
        // including its trailing dmDriverExtra bytes.
        let mode = buffer.as_mut_ptr().cast::<DEVMODEW>();
        if DocumentPropertiesW(
            null_mut(),
            printer.0,
            name.as_ptr(),
            mode,
            null(),
            DM_OUT_BUFFER,
        ) != 1
        {
            return Err(error());
        }
        if let Some(horizontal) = p.landscape {
            (*mode).dmFields |= DM_ORIENTATION;
            (*mode).Anonymous1.Anonymous1.dmOrientation = if horizontal { 2 } else { 1 };
        }
        if !p.size.is_empty() {
            (*mode).dmFields &= !(DM_PAPERLENGTH | DM_PAPERWIDTH | DM_FORMNAME);
            (*mode).dmFields |= DM_PAPERSIZE;
            (*mode).Anonymous1.Anonymous1.dmPaperSize =
                option_id(&name, p.size, DC_PAPERNAMES, DC_PAPERS, 64)?;
        }
        if !p.tray.is_empty() {
            (*mode).dmFields |= DM_DEFAULTSOURCE;
            (*mode).Anonymous1.Anonymous1.dmDefaultSource =
                option_id(&name, p.tray, DC_BINNAMES, DC_BINS, 24)?;
        }
        // Let the driver validate the public fields and update its private
        // data before creating a print context with the requested settings.
        let changed = p.landscape.is_some() || !p.size.is_empty() || !p.tray.is_empty();
        if changed
            && DocumentPropertiesW(
                null_mut(),
                printer.0,
                name.as_ptr(),
                mode,
                mode,
                DM_IN_BUFFER | DM_OUT_BUFFER,
            ) != 1
        {
            return Err("The printer could not apply the requested page options".into());
        }
        let hdc = CreateDCW(null(), name.as_ptr(), null(), mode);
        if hdc.is_null() {
            return Err(error());
        }
        let dc = Dc(hdc);
        let mut image = image::load_from_memory(bytes)
            .map_err(|e| e.to_string())?
            .to_rgba8();
        for px in image.pixels_mut() {
            px.0.swap(0, 2)
        }
        let (w, h) = (image.width() as i32, image.height() as i32);
        let bitmap = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let (pw, ph) = (
            GetDeviceCaps(dc.0, HORZRES as i32),
            GetDeviceCaps(dc.0, VERTRES as i32),
        );
        let sx = f64::from(GetDeviceCaps(dc.0, LOGPIXELSX as i32)) / 300.;
        let sy = f64::from(GetDeviceCaps(dc.0, LOGPIXELSY as i32)) / 300.;
        let scale = if p.actual {
            1.
        } else {
            (pw as f64 / (w as f64 * sx)).min(ph as f64 / (h as f64 * sy))
        };
        let (dw, dh) = (
            (w as f64 * sx * scale).round() as i32,
            (h as f64 * sy * scale).round() as i32,
        );
        let title = wide("Beam Bench");
        let info = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: title.as_ptr(),
            ..Default::default()
        };
        let job = StartDocW(dc.0, &info);
        if job <= 0 {
            return Err(error());
        }
        for _ in 0..p.copies {
            if StartPage(dc.0) <= 0
                || StretchDIBits(
                    dc.0,
                    (pw - dw) / 2,
                    (ph - dh) / 2,
                    dw,
                    dh,
                    0,
                    0,
                    w,
                    h,
                    image.as_raw().as_ptr().cast(),
                    &bitmap,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                ) <= 0
                || EndPage(dc.0) <= 0
            {
                let msg = error();
                AbortDoc(dc.0);
                return Err(msg);
            }
        }
        if EndDoc(dc.0) <= 0 {
            return Err(error());
        }
        Ok(job)
    }
}
