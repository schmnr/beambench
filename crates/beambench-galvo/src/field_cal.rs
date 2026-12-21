//! DIY galvo field calibration: printable target sheets, burn patterns,
//! photo/flatbed-scan/ruler distortion solver, and field correction model.
//!
//! Copyright (c) 2026 PiLight Developers
//! Adapted from MIT-licensed PiLight `crates/core/src/galvo_cal.rs` (commit `1aed62f`).
//!
//! 1. Generate a printable target sheet ([`Sheet`], [`sheet_pdf`], [`sheet_png`]): a square ring
//!    of black targets around an empty gray box. Because the printer places the targets, they
//!    calibrate the camera's perspective and radial lens distortion.
//! 2. Burn a grid of small filled dots inside the box, a cross at each corner, and a small
//!    orientation square near the top-left cross ([`Layout`]), without field correction.
//! 3. Analyze a phone photo ([`read_photo`]), a flatbed scan ([`read_scan`]), or 6 manual ruler
//!    measurements ([`ruler_points`]).
//! 4. Fit a [`FieldCorrection`] ([`fit`]): a 10-term cubic polynomial (per-axis scale, skew,
//!    trapezoid, pincushion/barrel bulge) plus a smoothed residual bilinear grid.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Terms of the 2D cubic polynomial: `1, u, v, u², uv, v², u³, u²v, uv², v³`.
pub const POLY_TERMS: usize = 10;

/// Supported printable paper sizes for [`Sheet::for_paper`].
pub const PAPERS: [&str; 4] = ["a4", "letter", "a3", "tabloid"];

/// Typed errors returned by the galvo field calibration pipeline.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum FieldCalError {
    #[error("unsupported paper size '{0}'; expected one of: a4, letter, a3, tabloid")]
    InvalidPaperSize(String),
    #[error("invalid field dimensions ({width_mm} x {height_mm} mm): must be finite and positive")]
    InvalidFieldSize { width_mm: f64, height_mm: f64 },
    #[error("invalid calibration layout: grid size and half-extents must be valid")]
    InvalidLayout,
    #[error("failed to encode calibration image: {0}")]
    ImageEncode(String),
    #[error("could not decode that photo; use a JPEG or PNG image")]
    ImageDecode,
    #[error("the photo ({width}x{height} px) is too small; take it at full camera resolution")]
    PhotoTooSmall { width: u32, height: u32 },
    #[error("invalid scan resolution ({0} DPI); expected a value between 50 and 4800 DPI")]
    InvalidDpi(f64),
    #[error(
        "at {dpi:.0} DPI this scan is only {scan_w_mm:.0} x {scan_h_mm:.0} mm, smaller than the burn; check the DPI and scan the whole burn"
    )]
    ScanSmallerThanBurn {
        scan_w_mm: f64,
        scan_h_mm: f64,
        dpi: f64,
    },
    #[error(
        "the printed targets do not line up in this photo ({rms_mm:.1} mm RMS); lay the sheet flat and retake from slightly further back"
    )]
    PrintedTargetsMisaligned { rms_mm: f64 },
    #[error(
        "could not find the printed sheet's black target ring; include the whole sheet flat in even light without glare"
    )]
    PrintedSheetNotFound,
    #[error(
        "found only {found} of the four burned corner crosses; if the burn is faint, burn again with slightly more power"
    )]
    CrossesNotFound { found: usize },
    #[error("the four detected crosses are collinear; retake the photo straight-on")]
    CollinearCrosses,
    #[error(
        "found the corner crosses but not the small orientation square near the top-left cross; retake the photo slightly closer"
    )]
    OrientationSquareNotFound,
    #[error(
        "the burn appears mirrored; check swap X/Y and flip axis settings, frame to verify, then burn a new sheet"
    )]
    MirroredBurn,
    #[error(
        "at this DPI the crosses measure {measured_mm:.0} mm apart, expected about {expected_mm:.0} mm; verify the scan DPI or field scale"
    )]
    ScanDpiMismatch { measured_mm: f64, expected_mm: f64 },
    #[error("enter the {side} measurement before solving")]
    MissingMeasurement { side: &'static str },
    #[error(
        "the {side} measurement should be close to {expected_mm:.0} mm{suggested}; check it and try again"
    )]
    MeasurementOutOfRange {
        side: &'static str,
        expected_mm: f64,
        suggested: String,
    },
    #[error(
        "these six ruler lengths do not fit together (disagreement of {worst_mm:.1} mm); re-measure center-to-center between crosses"
    )]
    InconsistentRulerLengths { worst_mm: f64 },
    #[error("these ruler lengths do not form a valid quadrilateral; re-measure the four crosses")]
    DegenerateRulerShape,
    #[error(
        "found only {found} of {total} calibration dots; retake the photo closer and in even light"
    )]
    TooFewDots { found: usize, total: usize },
    #[error("the measured calibration points do not fit a valid field distortion model")]
    SingularFit,
}

fn mono(u: f64, v: f64) -> [f64; POLY_TERMS] {
    [
        1.0,
        u,
        v,
        u * u,
        u * v,
        v * v,
        u * u * u,
        u * u * v,
        u * v * v,
        v * v * v,
    ]
}

/// A 2D vector path in design millimetres for burning the calibration grid.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BurnPath {
    pub points: Vec<(f64, f64)>,
    pub closed: bool,
}

/// A fitted galvo field correction. Coordinates are millimetres from the field
/// center in design orientation (x right, y down).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct FieldCorrection {
    pub on: bool,
    /// Half the calibrated area, mm (polynomial operates on normalized `[-1, 1]`).
    pub hx: f64,
    pub hy: f64,
    /// Cubic polynomial coefficients mapping desired `(u, v)` to commanded `(x, y)` mm.
    pub px: Vec<f64>,
    pub py: Vec<f64>,
    /// Residual grid dimension `n x n` over the calibrated area (mm, row-major from top-left).
    pub n: usize,
    pub gx: Vec<f64>,
    pub gy: Vec<f64>,
    /// ISO-8601 timestamp when the fit was created.
    pub date: String,
    pub before_max_mm: f64,
    pub before_rms_mm: f64,
    pub after_max_mm: f64,
    pub after_rms_mm: f64,
    /// Measured scale error (positive = burned larger than requested), percent.
    pub scale_x_pct: f64,
    pub scale_y_pct: f64,
    /// Number of calibration dots used in the fit.
    pub dots: usize,
    /// Optional descriptor of the machine settings this calibration was built with.
    pub basis: String,
}

impl FieldCorrection {
    pub fn usable(&self) -> bool {
        self.px.len() == POLY_TERMS
            && self.py.len() == POLY_TERMS
            && self.hx.is_finite()
            && self.hx > 0.0
            && self.hy.is_finite()
            && self.hy > 0.0
            && self.px.iter().all(|v| v.is_finite())
            && self.py.iter().all(|v| v.is_finite())
            && self.gx.iter().all(|v| v.is_finite())
            && self.gy.iter().all(|v| v.is_finite())
    }

    /// The commanded point (mm from the field center) so the laser lands on `(x, y)`.
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        if !self.usable() || !x.is_finite() || !y.is_finite() {
            return (x, y);
        }
        let (u, v) = (x / self.hx, y / self.hy);
        let m = mono(u, v);
        let mut ox: f64 = m.iter().zip(&self.px).map(|(a, b)| a * b).sum();
        let mut oy: f64 = m.iter().zip(&self.py).map(|(a, b)| a * b).sum();
        if self.n >= 2 && self.gx.len() == self.n * self.n && self.gy.len() == self.n * self.n {
            let (dx, dy) = self.grid_at(u, v);
            ox += dx;
            oy += dy;
        }
        (ox, oy)
    }

    /// Apply the correction within `[-hx, hx] x [-hy, hy]`, carrying the edge shift
    /// linearly outside the calibrated area so cubic terms never diverge near corners.
    pub fn apply_clamped(&self, x: f64, y: f64) -> (f64, f64) {
        if !self.usable() || !x.is_finite() || !y.is_finite() {
            return (x, y);
        }
        let cx = x.clamp(-self.hx, self.hx);
        let cy = y.clamp(-self.hy, self.hy);
        let (ax, ay) = self.apply(cx, cy);
        (ax + (x - cx), ay + (y - cy))
    }

    /// Bilinear lookup into the residual grid; clamps to edge values outside `[-1, 1]`.
    fn grid_at(&self, u: f64, v: f64) -> (f64, f64) {
        let n = self.n;
        let max_idx = (n - 1) as f64;
        let map = |t: f64| ((t + 1.0) / 2.0 * max_idx).clamp(0.0, max_idx);
        let (fx, fy) = (map(u), map(v));
        let i0 = (fx.floor() as usize).min(n - 2);
        let j0 = (fy.floor() as usize).min(n - 2);
        let (tx, ty) = (fx - i0 as f64, fy - j0 as f64);
        let at = |g: &[f64]| {
            let q = |i: usize, j: usize| g[j * n + i];
            (q(i0, j0) * (1.0 - tx) + q(i0 + 1, j0) * tx) * (1.0 - ty)
                + (q(i0, j0 + 1) * (1.0 - tx) + q(i0 + 1, j0 + 1) * tx) * ty
        };
        (at(&self.gx), at(&self.gy))
    }
}

// ------------------------------------------------------------------ the printed sheet

/// Printed target disc radius, mm.
pub const TARGET_R: f64 = 3.0;
/// Approximate spacing between targets along the ring, mm.
const TARGET_STEP: f64 = 15.0;

/// Printable target sheet: a square ring of black discs around a clear box.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sheet {
    pub paper_w: f64,
    pub paper_h: f64,
    pub ring: f64,
    pub per_side: usize,
    pub ox: f64,
    pub oy: f64,
    pub box_half: f64,
}

impl Sheet {
    /// Strictly validate paper name against `["a4", "letter", "a3", "tabloid"]`.
    pub fn for_paper(name: &str) -> Result<Sheet, FieldCalError> {
        let (w, h): (f64, f64) = match name {
            "a4" => (210.0, 297.0),
            "letter" => (215.9, 279.4),
            "a3" => (297.0, 420.0),
            "tabloid" => (279.4, 431.8),
            other => return Err(FieldCalError::InvalidPaperSize(other.to_owned())),
        };
        let ring = (w.min(h) - 2.0 * 12.0).floor();
        let per_side = (ring / TARGET_STEP).round() as usize + 1;
        Ok(Sheet {
            paper_w: w,
            paper_h: h,
            ring,
            per_side,
            ox: (w - ring) / 2.0,
            oy: (h - ring) / 2.0 + 8.0,
            box_half: ring / 2.0 - TARGET_R - 6.0,
        })
    }

    /// Target centers in ring mm (`0..=ring`, y down), clockwise from top-left.
    pub fn targets(&self) -> Vec<(f64, f64)> {
        let k = self.per_side.saturating_sub(1);
        if k == 0 {
            return Vec::new();
        }
        let s = self.ring;
        let step = s / k as f64;
        let mut v = Vec::with_capacity(4 * k);
        for i in 0..k {
            v.push((i as f64 * step, 0.0));
        }
        for i in 0..k {
            v.push((s, i as f64 * step));
        }
        for i in 0..k {
            v.push((s - i as f64 * step, s));
        }
        for i in 0..k {
            v.push((0.0, s - i as f64 * step));
        }
        v
    }
}

/// Render the calibration sheet as a single-page vector PDF.
pub fn sheet_pdf(sheet: &Sheet, paper_name: &str) -> Result<Vec<u8>, FieldCalError> {
    if !PAPERS.contains(&paper_name) {
        return Err(FieldCalError::InvalidPaperSize(paper_name.to_owned()));
    }
    let pt = |mm: f64| mm * 72.0 / 25.4;
    let (pw, ph) = (pt(sheet.paper_w), pt(sheet.paper_h));
    let at = |x: f64, y: f64| (pt(x), ph - pt(y));
    let mut c = String::new();
    let mid = (sheet.ox + sheet.ring / 2.0, sheet.oy + sheet.ring / 2.0);
    let b = sheet.box_half;
    let (bx, by) = at(mid.0 - b, mid.1 + b);
    c.push_str(&format!(
        "0.82 G 0.6 w [4 4] 0 d {bx:.2} {by:.2} {:.2} {:.2} re S [] 0 d\n",
        pt(2.0 * b),
        pt(2.0 * b)
    ));
    c.push_str("0 g\n");
    let k = 0.552_284_75 * pt(TARGET_R);
    let r = pt(TARGET_R);
    for (x, y) in sheet.targets() {
        let (cx, cy) = at(sheet.ox + x, sheet.oy + y);
        c.push_str(&format!(
            "{:.3} {:.3} m {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c f\n",
            cx + r, cy,
            cx + r, cy + k, cx + k, cy + r, cx, cy + r,
            cx - k, cy + r, cx - r, cy + k, cx - r, cy,
            cx - r, cy - k, cx - k, cy - r, cx, cy - r,
            cx + k, cy - r, cx + r, cy - k, cx + r, cy
        ));
    }
    let text = |c: &mut String, size: f64, y_mm: f64, s: &str| {
        let (x, y) = at(sheet.ox, y_mm);
        c.push_str(&format!("BT /F1 {size} Tf {x:.2} {y:.2} Td ({s}) Tj ET\n"));
    };
    text(
        &mut c,
        13.0,
        sheet.oy - 26.0,
        "Beam Bench field calibration sheet",
    );
    text(
        &mut c,
        9.0,
        sheet.oy - 19.0,
        &format!(
            "Print at 100 % (Actual Size), not Fit to Page. Paper: {}.",
            paper_name.to_uppercase()
        ),
    );
    text(
        &mut c,
        9.0,
        sheet.oy - 13.5,
        "In the laser: Frame, align the sheet inside the gray box, then Burn.",
    );
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"
        ),
        format!("<< /Length {} >>\nstream\n{}endstream", c.len(), c),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = Vec::with_capacity(objs.len());
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    Ok(out)
}

/// Resolution of the PNG target sheet, dots per inch.
const PICTURE_DPI: f64 = 300.0;

/// Render the calibration sheet as a 300 DPI PNG with an embedded `pHYs` chunk.
pub fn sheet_png(sheet: &Sheet) -> Result<Vec<u8>, FieldCalError> {
    let k = PICTURE_DPI / 25.4;
    let w = (sheet.paper_w * k).round().max(1.0) as u32;
    let h = (sheet.paper_h * k).round().max(1.0) as u32;
    let mut img = image::GrayImage::from_pixel(w, h, image::Luma([255]));
    let mid = (sheet.ox + sheet.ring / 2.0, sheet.oy + sheet.ring / 2.0);
    let b = sheet.box_half;
    let steps = (2.0 * b * k).max(0.0) as i64;
    for i in 0..=steps {
        let t = i as f64 / k;
        if (t / 1.5) as i64 % 2 == 1 {
            continue;
        }
        for (x, y) in [
            (mid.0 - b + t, mid.1 - b),
            (mid.0 - b + t, mid.1 + b),
            (mid.0 - b, mid.1 - b + t),
            (mid.0 + b, mid.1 - b + t),
        ] {
            if x < 0.0 || y < 0.0 {
                continue;
            }
            let (px, py) = ((x * k) as u32, (y * k) as u32);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                if px + dx < w && py + dy < h {
                    img.put_pixel(px + dx, py + dy, image::Luma([209]));
                }
            }
        }
    }
    let r = TARGET_R * k;
    for (x, y) in sheet.targets() {
        let (cx, cy) = ((sheet.ox + x) * k, (sheet.oy + y) * k);
        let y0 = (cy - r - 1.0).floor().max(0.0) as u32;
        let y1 = ((cy + r + 1.0).ceil().max(0.0) as u32).min(h.saturating_sub(1));
        let x0 = (cx - r - 1.0).floor().max(0.0) as u32;
        let x1 = ((cx + r + 1.0).ceil().max(0.0) as u32).min(w.saturating_sub(1));
        for py in y0..=y1 {
            for px in x0..=x1 {
                let d = (px as f64 + 0.5 - cx).hypot(py as f64 + 0.5 - cy);
                let ink = (r - d + 0.5).clamp(0.0, 1.0);
                if ink > 0.0 {
                    img.put_pixel(px, py, image::Luma([(255.0 * (1.0 - ink)).round() as u8]));
                }
            }
        }
    }
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| FieldCalError::ImageEncode(e.to_string()))?;
    let mut png = png.into_inner();
    if png.len() < 33 {
        return Err(FieldCalError::ImageEncode("truncated PNG header".into()));
    }
    // Insert pHYs chunk right after PNG signature (8 bytes) + IHDR chunk (25 bytes).
    let mut chunk = b"pHYs".to_vec();
    let per_m = (PICTURE_DPI / 0.0254).round() as u32;
    chunk.extend_from_slice(&per_m.to_be_bytes());
    chunk.extend_from_slice(&per_m.to_be_bytes());
    chunk.push(1);
    let mut crc = flate2::Crc::new();
    crc.update(&chunk);
    let mut all = 9u32.to_be_bytes().to_vec();
    all.extend_from_slice(&chunk);
    all.extend_from_slice(&crc.sum().to_be_bytes());
    png.splice(33..33, all);
    Ok(png)
}

// ------------------------------------------------------------------ the burned grid

/// Dot radius, cross arm (center to tip), cross bar width, square side, default hatch spacing (mm).
pub const DOT_R: f64 = 0.75;
pub const CROSS_ARM: f64 = 4.0;
pub const CROSS_BAR: f64 = 1.0;
pub const SQUARE: f64 = 3.0;
pub const HATCH: f64 = 0.12;
/// Margin left around the burn inside the sheet's box for hand placement (mm).
const SLACK: f64 = 8.0;

/// Calibration grid layout placed inside a galvo field.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    /// Nodes per row/column (corners are crosses).
    pub n: usize,
    /// Half the grid's width / height, mm.
    pub hx: f64,
    pub hy: f64,
    /// Field center, design mm.
    pub cx: f64,
    pub cy: f64,
}

impl Layout {
    /// Fit 90% of the field inside the sheet's box (`9x9`, or `11x11` over 200 mm).
    pub fn on_sheet(w: f64, h: f64, sheet: &Sheet) -> Result<Layout, FieldCalError> {
        if !w.is_finite() || !h.is_finite() || w < 20.0 || h < 20.0 {
            return Err(FieldCalError::InvalidFieldSize {
                width_mm: w,
                height_mm: h,
            });
        }
        let most = (sheet.box_half - SLACK - CROSS_ARM).max(1.0);
        let (hx, hy) = ((0.45 * w).min(most), (0.45 * h).min(most));
        Ok(Layout {
            n: if 2.0 * hx.max(hy) > 200.0 { 11 } else { 9 },
            hx,
            hy,
            cx: w / 2.0,
            cy: h / 2.0,
        })
    }

    pub fn validate(&self) -> Result<(), FieldCalError> {
        if self.n < 3
            || !self.hx.is_finite()
            || self.hx <= 0.0
            || !self.hy.is_finite()
            || self.hy <= 0.0
            || !self.cx.is_finite()
            || !self.cy.is_finite()
        {
            return Err(FieldCalError::InvalidLayout);
        }
        Ok(())
    }

    /// True if the chosen paper sheet covers less than 90% of the field.
    pub fn short_of(&self, w: f64, h: f64) -> bool {
        self.hx < 0.45 * w - 0.01 || self.hy < 0.45 * h - 0.01
    }

    pub fn spacing(&self) -> (f64, f64) {
        let denom = self.n.saturating_sub(1).max(1) as f64;
        (2.0 * self.hx / denom, 2.0 * self.hy / denom)
    }

    /// Grid node `(i right, j down)` in mm from the field center.
    pub fn node(&self, i: usize, j: usize) -> (f64, f64) {
        let (sx, sy) = self.spacing();
        (-self.hx + sx * i as f64, -self.hy + sy * j as f64)
    }

    pub fn is_corner(&self, i: usize, j: usize) -> bool {
        (i == 0 || i + 1 == self.n) && (j == 0 || j + 1 == self.n)
    }

    /// Orientation square center: in the top-left cell, halfway right and a quarter down.
    pub fn marker(&self) -> (f64, f64) {
        let (sx, sy) = self.spacing();
        (-self.hx + 0.5 * sx, -self.hy + 0.25 * sy)
    }

    /// Burn paths in design mm using the default hatch spacing.
    pub fn paths(&self) -> Vec<BurnPath> {
        self.paths_at(HATCH)
    }

    /// Burn paths in design mm with fill line spacing `hatch` mm (clamped to `0.02..=0.5`).
    pub fn paths_at(&self, hatch: f64) -> Vec<BurnPath> {
        let hatch = if hatch.is_finite() {
            hatch.clamp(0.02, 0.5)
        } else {
            HATCH
        };
        let mut out = Vec::new();
        let at = |p: (f64, f64)| (p.0 + self.cx, p.1 + self.cy);
        let line = |a: (f64, f64), b: (f64, f64)| BurnPath {
            points: vec![a, b],
            closed: false,
        };
        for j in 0..self.n {
            for i in 0..self.n {
                let (x, y) = at(self.node(i, j));
                if self.is_corner(i, j) {
                    let k = (CROSS_BAR / hatch).round().max(1.0) as i32;
                    for s in 0..=k {
                        let o = -CROSS_BAR / 2.0 + CROSS_BAR * s as f64 / k as f64;
                        out.push(line((x - CROSS_ARM, y + o), (x + CROSS_ARM, y + o)));
                        out.push(line((x + o, y - CROSS_ARM), (x + o, y + CROSS_ARM)));
                    }
                } else {
                    let mut r = DOT_R;
                    while r > 0.05 {
                        let pts = (0..32)
                            .map(|k| {
                                let a = k as f64 / 32.0 * std::f64::consts::TAU;
                                (x + r * a.cos(), y + r * a.sin())
                            })
                            .collect();
                        out.push(BurnPath {
                            points: pts,
                            closed: true,
                        });
                        r -= hatch;
                    }
                }
            }
        }
        let (mx, my) = at(self.marker());
        let k = (SQUARE / hatch).round().max(1.0) as i32;
        for s in 0..=k {
            let o = -SQUARE / 2.0 + SQUARE * s as f64 / k as f64;
            out.push(line(
                (mx - SQUARE / 2.0, my + o),
                (mx + SQUARE / 2.0, my + o),
            ));
        }
        out
    }

    /// Closed burn perimeter outline for framing, in design mm.
    pub fn outline(&self) -> Vec<(f64, f64)> {
        let (x0, y0, x1, y1) = (
            self.cx - self.hx - CROSS_ARM,
            self.cy - self.hy - CROSS_ARM,
            self.cx + self.hx + CROSS_ARM,
            self.cy + self.hy + CROSS_ARM,
        );
        vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
    }
}

// ------------------------------------------------------------------ maths

/// Damped Gauss-Newton least squares with finite-difference Jacobian.
fn least_squares(f: &dyn Fn(&[f64]) -> Vec<f64>, mut p: Vec<f64>, iters: usize) -> Vec<f64> {
    let n = p.len();
    for _ in 0..iters {
        let r0 = f(&p);
        let mut jt = vec![vec![0.0; r0.len()]; n];
        for k in 0..n {
            let mut q = p.clone();
            let h = 1e-6 * p[k].abs().max(1.0);
            q[k] += h;
            let r1 = f(&q);
            for (i, v) in r1.iter().enumerate() {
                if let Some(&r0_i) = r0.get(i) {
                    jt[k][i] = (v - r0_i) / h;
                }
            }
        }
        let mut a = vec![vec![0.0; n]; n];
        let mut b = vec![0.0; n];
        for x in 0..n {
            for y in 0..n {
                a[x][y] = jt[x].iter().zip(&jt[y]).map(|(s, t)| s * t).sum();
            }
            a[x][x] *= 1.0 + 1e-6;
            b[x] = -jt[x].iter().zip(&r0).map(|(s, t)| s * t).sum::<f64>();
        }
        let Some(step) = solve(a, b) else { break };
        if !step.iter().all(|v| v.is_finite()) {
            break;
        }
        let size: f64 = step.iter().map(|s| s * s).sum::<f64>().sqrt();
        for k in 0..n {
            p[k] += step[k];
        }
        if size < 1e-10 {
            break;
        }
    }
    p
}

/// Solve `a * x = b` via Gaussian elimination with partial pivoting.
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    if n == 0 || a.len() != n || a.iter().any(|row| row.len() != n) {
        return None;
    }
    for c in 0..n {
        let piv = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if !a[piv][c].is_finite() || a[piv][c].abs() < 1e-12 {
            return None;
        }
        a.swap(c, piv);
        b.swap(c, piv);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            if f != 0.0 {
                for k in c..n {
                    a[r][k] -= f * a[c][k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|k| a[r][k] * x[k]).sum();
        x[r] = (b[r] - s) / a[r][r];
        if !x[r].is_finite() {
            return None;
        }
    }
    Some(x)
}

pub type Homography = [f64; 9];

/// Fit the planar homography mapping `src` to `dst` (4+ point pairs).
pub fn homography(src: &[(f64, f64)], dst: &[(f64, f64)]) -> Option<Homography> {
    if src.len() < 4 || src.len() != dst.len() {
        return None;
    }
    let norm = |p: &[(f64, f64)]| {
        let mx = p.iter().map(|q| q.0).sum::<f64>() / p.len() as f64;
        let my = p.iter().map(|q| q.1).sum::<f64>() / p.len() as f64;
        let s = p
            .iter()
            .map(|q| ((q.0 - mx).powi(2) + (q.1 - my).powi(2)).sqrt())
            .sum::<f64>()
            / p.len() as f64;
        let s = if s > 1e-12 {
            std::f64::consts::SQRT_2 / s
        } else {
            1.0
        };
        (mx, my, s)
    };
    let (sx, sy, ss) = norm(src);
    let (dx, dy, ds) = norm(dst);
    let mut a = vec![vec![0.0; 8]; 8];
    let mut b = vec![0.0; 8];
    let mut add = |row: [f64; 8], rhs: f64| {
        for i in 0..8 {
            for j in 0..8 {
                a[i][j] += row[i] * row[j];
            }
            b[i] += row[i] * rhs;
        }
    };
    for (s, d) in src.iter().zip(dst) {
        let (x, y) = ((s.0 - sx) * ss, (s.1 - sy) * ss);
        let (u, v) = ((d.0 - dx) * ds, (d.1 - dy) * ds);
        add([x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y], u);
        add([0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y], v);
    }
    let h = solve(a, b)?;
    let hn = [h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.0];
    let ts = [ss, 0.0, -ss * sx, 0.0, ss, -ss * sy, 0.0, 0.0, 1.0];
    let td_inv = [1.0 / ds, 0.0, dx, 0.0, 1.0 / ds, dy, 0.0, 0.0, 1.0];
    let m = mul(&td_inv, &mul(&hn, &ts));
    if !m[8].is_finite() || m[8].abs() < 1e-12 {
        return None;
    }
    let out = m.map(|v| v / m[8]);
    out.iter().all(|v| v.is_finite()).then_some(out)
}

fn mul(a: &Homography, b: &Homography) -> Homography {
    let mut c = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            c[i * 3 + j] = (0..3).map(|k| a[i * 3 + k] * b[k * 3 + j]).sum();
        }
    }
    c
}

pub fn apply_h(h: &Homography, p: (f64, f64)) -> (f64, f64) {
    let w = h[6] * p.0 + h[7] * p.1 + h[8];
    if !w.is_finite() || w.abs() < 1e-12 {
        return (f64::NAN, f64::NAN);
    }
    (
        (h[0] * p.0 + h[1] * p.1 + h[2]) / w,
        (h[3] * p.0 + h[4] * p.1 + h[5]) / w,
    )
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

// ------------------------------------------------------------------ the camera

/// Maps photo pixels to sheet ring mm via radial undistortion (`k1`) + homography.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Camera {
    pub cx: f64,
    pub cy: f64,
    pub d: f64,
    pub k1: f64,
    pub h: Homography,
}

impl Camera {
    fn straight(&self, p: (f64, f64)) -> (f64, f64) {
        let (x, y) = ((p.0 - self.cx) / self.d, (p.1 - self.cy) / self.d);
        let f = 1.0 + self.k1 * (x * x + y * y);
        (x * f, y * f)
    }

    pub fn to_sheet(&self, p: (f64, f64)) -> (f64, f64) {
        apply_h(&self.h, self.straight(p))
    }
}

fn fit_camera(px: &[(f64, f64)], mm: &[(f64, f64)], w: f64, h: f64) -> Option<(Camera, f64)> {
    let d = w.hypot(h) / 2.0;
    if !d.is_finite() || d <= 0.0 {
        return None;
    }
    let base = Camera {
        cx: w / 2.0,
        cy: h / 2.0,
        d,
        k1: 0.0,
        h: [0.0; 9],
    };
    let norm: Vec<(f64, f64)> = px.iter().map(|p| base.straight(*p)).collect();
    let h0 = homography(&norm, mm)?;
    let cam_of = |p: &[f64]| Camera {
        k1: p[8],
        h: [p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7], 1.0],
        ..base
    };
    let resid = |p: &[f64]| -> Vec<f64> {
        let c = cam_of(p);
        let mut r = Vec::with_capacity(px.len() * 2);
        for (a, b) in px.iter().zip(mm) {
            let s = c.to_sheet(*a);
            r.push(s.0 - b.0);
            r.push(s.1 - b.1);
        }
        r
    };
    let mut p0: Vec<f64> = h0[..8].to_vec();
    p0.push(0.0);
    let p = least_squares(&resid, p0, 40);
    let r = resid(&p);
    let rms = (r.iter().map(|v| v * v).sum::<f64>() / (r.len() / 2).max(1) as f64).sqrt();
    rms.is_finite().then_some((cam_of(&p), rms))
}

// ------------------------------------------------------------------ reading the photo

/// A detected grid mark in photo pixels and sheet mm.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PhotoDot {
    pub i: usize,
    pub j: usize,
    pub x: f64,
    pub y: f64,
    pub sx: f64,
    pub sy: f64,
}

/// Result of analyzing a calibration photo or flatbed scan.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PhotoRead {
    pub width: u32,
    pub height: u32,
    /// True if straightened using the printed sheet ring (or flatbed scan).
    pub sheet: bool,
    /// Printed targets found in photo pixels.
    pub printed: Vec<(f64, f64)>,
    /// Camera fit RMS error on the printed targets, mm.
    pub camera_rms_mm: f64,
    /// Detected burned corner crosses (TL, TR, BR, BL) in sheet mm.
    pub corners: [(f64, f64); 4],
    /// Every detected grid node (corners included).
    pub dots: Vec<PhotoDot>,
    /// Grid nodes that were not detected.
    pub missing: Vec<(usize, usize)>,
    /// True for a flatbed scan at known DPI (no ruler measurement needed).
    #[serde(default)]
    pub scan: bool,
}

struct Comp {
    area: usize,
    w: f64,
    wx: f64,
    wy: f64,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    border: bool,
}

impl Comp {
    fn center(&self) -> (f64, f64) {
        if self.w > 0.0 {
            (self.wx / self.w, self.wy / self.w)
        } else {
            (0.0, 0.0)
        }
    }
    fn bw(&self) -> f64 {
        (self.x1.saturating_sub(self.x0) + 1) as f64
    }
    fn bh(&self) -> f64 {
        (self.y1.saturating_sub(self.y0) + 1) as f64
    }
    fn fill(&self) -> f64 {
        self.area as f64 / (self.bw() * self.bh())
    }
    fn aspect(&self) -> f64 {
        self.bw() / self.bh()
    }
    fn solid(&self) -> bool {
        !self.border && self.fill() > 0.45 && (0.4..=2.5).contains(&self.aspect())
    }
}

/// Maximum working dimension for connected-component detection.
const MAX_SIDE: usize = 3200;

type Patches = (Vec<Comp>, Vec<u32>, usize, usize, usize);

fn patches(img: &image::DynamicImage, bright: bool) -> Patches {
    patches_closed(img, bright, None)
}

fn patches_closed(img: &image::DynamicImage, bright: bool, close: Option<usize>) -> Patches {
    let luma = img.to_luma8();
    let (w0, h0) = (luma.width() as usize, luma.height() as usize);
    let k = w0.max(h0).div_ceil(MAX_SIDE).max(1);
    let (w, h) = (w0 / k, h0 / k);
    if w < 4 || h < 4 {
        return (Vec::new(), Vec::new(), w, h, k);
    }
    let mut g = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut s = 0u32;
            for dy in 0..k {
                for dx in 0..k {
                    s += luma.get_pixel((x * k + dx) as u32, (y * k + dy) as u32).0[0] as u32;
                }
            }
            g[y * w + x] = s as f32 / (k * k) as f32;
        }
    }
    let r = (w.max(h) / 40).max(8);
    let mut ii = vec![0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0.0;
        for x in 0..w {
            row += g[y * w + x] as f64;
            ii[(y + 1) * (w + 1) + x + 1] = ii[y * (w + 1) + x + 1] + row;
        }
    }
    let mut weight = vec![0f32; w * h];
    for y in 0..h {
        let (ya, yb) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (xa, xb) = (x.saturating_sub(r), (x + r + 1).min(w));
            let s = ii[yb * (w + 1) + xb] - ii[ya * (w + 1) + xb] - ii[yb * (w + 1) + xa]
                + ii[ya * (w + 1) + xa];
            let mean = (s / ((yb - ya) * (xb - xa)) as f64) as f32;
            let v = g[y * w + x];
            let (ratio, gap) = if close.is_some() {
                (0.95, 5.0)
            } else {
                (0.80, 12.0)
            };
            if !bright && v < mean * ratio && mean - v > gap {
                weight[y * w + x] = mean - v;
            } else if bright && v > mean * 1.20 && v - mean > 12.0 {
                weight[y * w + x] = v - mean;
            }
        }
    }
    drop(ii);
    if let Some(r) = close {
        close_gaps(&mut weight, w, h, r, !bright);
    }
    let mut label = vec![0u32; w * h];
    let mut comps: Vec<Comp> = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if weight[start] <= 0.0 || label[start] != 0 {
            continue;
        }
        let id = comps.len() as u32 + 1;
        let mut c = Comp {
            area: 0,
            w: 0.0,
            wx: 0.0,
            wy: 0.0,
            x0: usize::MAX,
            y0: usize::MAX,
            x1: 0,
            y1: 0,
            border: false,
        };
        label[start] = id;
        stack.push(start);
        while let Some(p) = stack.pop() {
            let (x, y) = (p % w, p / w);
            let wt = weight[p] as f64;
            c.area += 1;
            c.w += wt;
            c.wx += wt * (x as f64 + 0.5) * k as f64;
            c.wy += wt * (y as f64 + 0.5) * k as f64;
            c.x0 = c.x0.min(x);
            c.y0 = c.y0.min(y);
            c.x1 = c.x1.max(x);
            c.y1 = c.y1.max(y);
            if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                c.border = true;
            }
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let q = ny as usize * w + nx as usize;
                    if weight[q] > 0.0 && label[q] == 0 {
                        label[q] = id;
                        stack.push(q);
                    }
                }
            }
        }
        comps.push(c);
    }
    // Refine centroids weighted against each mark's own surrounding ring.
    for (n, c) in comps.iter_mut().enumerate() {
        if c.area < 4 {
            continue;
        }
        let id = n as u32 + 1;
        let (xa, ya, xb, yb) = (
            c.x0.saturating_sub(2),
            c.y0.saturating_sub(2),
            (c.x1 + 2).min(w - 1),
            (c.y1 + 2).min(h - 1),
        );
        let (mut sum, mut cnt) = (0.0f64, 0usize);
        for y in ya..=yb {
            for x in xa..=xb {
                let edge = x < c.x0 || x > c.x1 || y < c.y0 || y > c.y1;
                if edge && label[y * w + x] != id {
                    sum += g[y * w + x] as f64;
                    cnt += 1;
                }
            }
        }
        if cnt == 0 {
            continue;
        }
        let bg = sum / cnt as f64;
        let (mut sw, mut sx, mut sy) = (0.0, 0.0, 0.0);
        for y in c.y0.saturating_sub(1)..=(c.y1 + 1).min(h - 1) {
            for x in c.x0.saturating_sub(1)..=(c.x1 + 1).min(w - 1) {
                let near = label[y * w + x] == id
                    || (x > 0 && label[y * w + x - 1] == id)
                    || (x + 1 < w && label[y * w + x + 1] == id)
                    || (y > 0 && label[(y - 1) * w + x] == id)
                    || (y + 1 < h && label[(y + 1) * w + x] == id);
                if !near || (label[y * w + x] != 0 && label[y * w + x] != id) {
                    continue;
                }
                let v = g[y * w + x] as f64;
                let wt = if bright { v - bg } else { bg - v }.max(0.0);
                sw += wt;
                sx += wt * (x as f64 + 0.5) * k as f64;
                sy += wt * (y as f64 + 0.5) * k as f64;
            }
        }
        if sw > 0.0 {
            c.w = sw;
            c.wx = sx;
            c.wy = sy;
        }
    }
    (comps, label, w, h, k)
}

fn square_filter(src: &[bool], w: usize, h: usize, r: usize, any: bool) -> Vec<bool> {
    let pick = |it: &mut dyn Iterator<Item = bool>| {
        let mut n = 0usize;
        let mut on = 0usize;
        for v in it {
            n += 1;
            on += usize::from(v);
        }
        if any { on > 0 } else { on == n }
    };
    let mut rows = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
            rows[y * w + x] = pick(&mut (a..=b).map(|xx| src[y * w + xx]));
        }
    }
    let mut out = vec![false; w * h];
    for y in 0..h {
        let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
        for x in 0..w {
            out[y * w + x] = pick(&mut (a..=b).map(|yy| rows[yy * w + x]));
        }
    }
    out
}

fn close_gaps(weight: &mut [f32], w: usize, h: usize, r: usize, unthread: bool) {
    let on: Vec<bool> = weight.iter().map(|&v| v > 0.0).collect();
    let closed = square_filter(&square_filter(&on, w, h, r, true), w, h, r, false);
    for (i, &c) in closed.iter().enumerate() {
        if c && weight[i] <= 0.0 {
            weight[i] = 1.0;
        }
    }
    let kept = if unthread {
        square_filter(&square_filter(&closed, w, h, 2, false), w, h, 2, true)
    } else {
        closed
    };
    for i in 0..w * h {
        if !kept[i] {
            weight[i] = 0.0;
        }
    }
    let closed = kept;
    let solid = square_filter(&square_filter(&closed, w, h, r, false), w, h, r, true);
    let near = square_filter(&solid, w, h, 2, true);
    for i in 0..w * h {
        if closed[i] && !solid[i] && near[i] {
            weight[i] = 0.0;
        }
    }
}

/// Detect the printed ring (if present), fit the camera, then detect burned crosses, marker, and dots.
pub fn read_photo(
    img: &image::DynamicImage,
    sheet: &Sheet,
    layout: &Layout,
) -> Result<PhotoRead, FieldCalError> {
    layout.validate()?;
    let (w_u32, h_u32) = (img.width(), img.height());
    let (w0, h0) = (f64::from(w_u32), f64::from(h_u32));
    if w_u32 < 400 || h_u32 < 400 {
        return Err(FieldCalError::PhotoTooSmall {
            width: w_u32,
            height: h_u32,
        });
    }
    let dark = patches(img, false);
    let ring = find_ring(&dark.0, sheet, (w0, h0));
    if let Err(err) = &ring
        && !matches!(err, FieldCalError::PrintedSheetNotFound)
    {
        return Err(err.clone());
    }
    let (cam, rms, seen_px, printed) = match ring {
        Ok((c, r, s, p)) => (Some(c), r, s, p),
        Err(_) => (None, 0.0, Vec::new(), Vec::new()),
    };
    let zone = cam.map(|_| ((sheet.ring / 2.0, sheet.ring / 2.0), sheet.box_half + 2.0));
    let (corners, dots, missing) = read_marks(img, &dark, &printed, cam.as_ref(), zone, layout)?;
    Ok(PhotoRead {
        width: w_u32,
        height: h_u32,
        sheet: cam.is_some(),
        printed: seen_px,
        camera_rms_mm: rms,
        corners,
        dots,
        missing,
        scan: false,
    })
}

fn read_marks(
    img: &image::DynamicImage,
    dark: &Patches,
    printed: &[usize],
    cam: Option<&Camera>,
    zone: Option<((f64, f64), f64)>,
    layout: &Layout,
) -> Result<Burn, FieldCalError> {
    let size = (f64::from(img.width()), f64::from(img.height()));
    match read_burn(
        &dark.0, &dark.1, dark.2, dark.3, size, printed, cam, zone, layout,
    ) {
        Ok(r) if r.2.is_empty() => Ok(r),
        first => {
            let (bc, bl, bw, bh, _) = patches(img, true);
            let light = read_burn(&bc, &bl, bw, bh, size, &[], cam, zone, layout);
            match (first, light) {
                (Ok(a), Ok(b)) => Ok(if b.2.len() < a.2.len() { b } else { a }),
                (Ok(a), Err(_)) => Ok(a),
                (Err(_), Ok(b)) => Ok(b),
                (Err(a), Err(b)) => {
                    let closed =
                        patches_closed(img, false, Some((dark.2.max(dark.3) / 150).max(3)));
                    let c = match read_burn(
                        &closed.0, &closed.1, closed.2, closed.3, size, printed, cam, zone, layout,
                    ) {
                        Ok(r) => return Ok(r),
                        Err(c) => c,
                    };
                    let mut best: Option<Burn> = None;
                    for r in 1..=(dark.2.max(dark.3) / 430).max(3) {
                        let p = patches_closed(img, true, Some(r));
                        if let Ok(found) =
                            read_burn(&p.0, &p.1, p.2, p.3, size, &[], cam, zone, layout)
                        {
                            if best.as_ref().is_none_or(|cur| found.2.len() < cur.2.len()) {
                                best = Some(found);
                            }
                            if best.as_ref().is_some_and(|cur| cur.2.is_empty()) {
                                break;
                            }
                        }
                    }
                    if let Some(found) = best {
                        return Ok(found);
                    }
                    let chosen = [a, b, c]
                        .into_iter()
                        .max_by_key(error_stage)
                        .unwrap_or(FieldCalError::CrossesNotFound { found: 0 });
                    Err(chosen)
                }
            }
        }
    }
}

/// Analyze a flatbed scan made at a known DPI (no perspective or lens distortion, no ruler needed).
pub fn read_scan(
    img: &image::DynamicImage,
    layout: &Layout,
    dpi: f64,
) -> Result<PhotoRead, FieldCalError> {
    layout.validate()?;
    let (w_u32, h_u32) = (img.width(), img.height());
    let (w0, h0) = (f64::from(w_u32), f64::from(h_u32));
    if !dpi.is_finite() || !(50.0..=4800.0).contains(&dpi) {
        return Err(FieldCalError::InvalidDpi(dpi));
    }
    let mm = 25.4 / dpi;
    if w0.min(h0) * mm < 2.0 * layout.hx.max(layout.hy) {
        return Err(FieldCalError::ScanSmallerThanBurn {
            scan_w_mm: w0 * mm,
            scan_h_mm: h0 * mm,
            dpi,
        });
    }
    let cam = Camera {
        cx: 0.0,
        cy: 0.0,
        d: 1.0,
        k1: 0.0,
        h: [mm, 0.0, 0.0, 0.0, mm, 0.0, 0.0, 0.0, 1.0],
    };
    let dark = patches(img, false);
    let printed = PAPERS
        .iter()
        .find_map(|p| {
            let sheet = Sheet::for_paper(p).ok()?;
            find_ring(&dark.0, &sheet, (w0, h0)).ok()
        })
        .map(|r| r.3)
        .unwrap_or_default();
    let (corners, dots, missing) = read_marks(img, &dark, &printed, Some(&cam), None, layout)?;
    Ok(PhotoRead {
        width: w_u32,
        height: h_u32,
        sheet: true,
        printed: Vec::new(),
        camera_rms_mm: 0.0,
        corners,
        dots,
        missing,
        scan: true,
    })
}

/// Detect which paper size's printed target ring is present in `img`, if any.
pub fn paper_in_photo<'a>(img: &image::DynamicImage, papers: &[&'a str]) -> Option<&'a str> {
    let (comps, ..) = patches(img, false);
    let size = (f64::from(img.width()), f64::from(img.height()));
    papers.iter().copied().find(|p| {
        Sheet::for_paper(p)
            .ok()
            .is_some_and(|sheet| find_ring(&comps, &sheet, size).is_ok())
    })
}

type RingMatch = (Camera, f64, Vec<(f64, f64)>, Vec<usize>);

fn find_ring(comps: &[Comp], sheet: &Sheet, size: (f64, f64)) -> Result<RingMatch, FieldCalError> {
    let (w0, h0) = size;
    let want = 4 * sheet.per_side.saturating_sub(1);
    if want < 4 {
        return Err(FieldCalError::PrintedSheetNotFound);
    }
    let mut solid: Vec<usize> = (0..comps.len())
        .filter(|&i| comps[i].solid() && comps[i].area >= 30)
        .collect();
    solid.sort_by(|&a, &b| comps[b].area.cmp(&comps[a].area));
    let top: Vec<usize> = solid.iter().take(want).copied().collect();
    let mut areas: Vec<usize> = top.iter().map(|&i| comps[i].area).collect();
    areas.sort_unstable();
    let median = *areas
        .get(areas.len() / 2)
        .ok_or(FieldCalError::PrintedSheetNotFound)? as f64;
    let printed: Vec<usize> = solid
        .iter()
        .copied()
        .take(want + want / 2)
        .filter(|&i| (0.45 * median..=2.2 * median).contains(&(comps[i].area as f64)))
        .collect();
    if printed.len() < want * 3 / 4 {
        return Err(FieldCalError::PrintedSheetNotFound);
    }
    let pc: Vec<(f64, f64)> = printed.iter().map(|&i| comps[i].center()).collect();
    let quad = biggest_quad(&pc).ok_or(FieldCalError::PrintedSheetNotFound)?;
    let mut q: Vec<(f64, f64)> = quad.iter().map(|&i| pc[i]).collect();
    let (mx, my) = (
        q.iter().map(|p| p.0).sum::<f64>() / 4.0,
        q.iter().map(|p| p.1).sum::<f64>() / 4.0,
    );
    q.sort_by(|a, b| {
        (a.1 - my)
            .atan2(a.0 - mx)
            .total_cmp(&(b.1 - my).atan2(b.0 - mx))
    });
    let s = sheet.ring;
    let rough = homography(&q, &[(0.0, 0.0), (s, 0.0), (s, s), (0.0, s)])
        .ok_or(FieldCalError::PrintedSheetNotFound)?;
    let targets = sheet.targets();
    let step = s / (sheet.per_side - 1) as f64;
    let mut seen_px = Vec::new();
    let mut seen_mm = Vec::new();
    for t in &targets {
        if let Some((d, p)) = pc
            .iter()
            .map(|p| (dist(apply_h(&rough, *p), *t), *p))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            && d < 0.35 * step
        {
            seen_px.push(p);
            seen_mm.push(*t);
        }
    }
    if seen_px.len() < want * 3 / 4 {
        return Err(FieldCalError::PrintedSheetNotFound);
    }
    let (cam, rms) =
        fit_camera(&seen_px, &seen_mm, w0, h0).ok_or(FieldCalError::PrintedSheetNotFound)?;
    if rms > 0.3 {
        return Err(FieldCalError::PrintedTargetsMisaligned { rms_mm: rms });
    }
    Ok((cam, rms, seen_px, printed))
}

fn crosses_camera(px: &[(f64, f64); 4], size: (f64, f64), layout: &Layout) -> Option<Camera> {
    let (w0, h0) = size;
    let d = w0.hypot(h0) / 2.0;
    if !d.is_finite() || d <= 0.0 {
        return None;
    }
    let base = Camera {
        cx: w0 / 2.0,
        cy: h0 / 2.0,
        d,
        k1: 0.0,
        h: [0.0; 9],
    };
    let mut p: Vec<(f64, f64)> = px.to_vec();
    let (mx, my) = (
        p.iter().map(|q| q.0).sum::<f64>() / 4.0,
        p.iter().map(|q| q.1).sum::<f64>() / 4.0,
    );
    p.sort_by(|a, b| {
        (a.1 - my)
            .atan2(a.0 - mx)
            .total_cmp(&(b.1 - my).atan2(b.0 - mx))
    });
    let n = layout.n;
    let nominal = [
        layout.node(0, 0),
        layout.node(n - 1, 0),
        layout.node(n - 1, n - 1),
        layout.node(0, n - 1),
    ];
    let norm: Vec<(f64, f64)> = p.iter().map(|q| base.straight(*q)).collect();
    Some(Camera {
        h: homography(&norm, &nominal)?,
        ..base
    })
}

fn error_stage(e: &FieldCalError) -> u8 {
    match e {
        FieldCalError::MirroredBurn => 3,
        FieldCalError::OrientationSquareNotFound => 2,
        _ => 1,
    }
}

type Burn = ([(f64, f64); 4], Vec<PhotoDot>, Vec<(usize, usize)>);

#[allow(clippy::too_many_arguments)]
fn read_burn(
    comps: &[Comp],
    label: &[u32],
    w: usize,
    h: usize,
    size: (f64, f64),
    printed: &[usize],
    cam: Option<&Camera>,
    zone: Option<((f64, f64), f64)>,
    layout: &Layout,
) -> Result<Burn, FieldCalError> {
    if w == 0 || h == 0 || label.len() < w * h {
        return Err(FieldCalError::CrossesNotFound { found: 0 });
    }
    let (w0, h0) = size;
    let in_box = |p: (f64, f64)| {
        zone.is_none_or(|(mid, half)| (p.0 - mid.0).abs() < half && (p.1 - mid.1).abs() < half)
    };

    let k = (w0 as usize).max(h0 as usize).div_ceil(MAX_SIDE).max(1) as f64;
    let is_cross = |id: usize, c: &Comp| -> bool {
        if c.border || c.area < 40 || c.w <= 0.0 || !(0.3..=3.0).contains(&c.aspect()) {
            return false;
        }
        let (mx, my) = (c.wx / c.w / k - 0.5, c.wy / c.w / k - 0.5);
        if !mx.is_finite() || !my.is_finite() || mx < 0.0 || my < 0.0 {
            return false;
        }
        let (mut sxx, mut syy, mut sxy, mut rmax) = (0.0, 0.0, 0.0, 0.0f64);
        for y in c.y0..=c.y1.min(h - 1) {
            for x in c.x0..=c.x1.min(w - 1) {
                if label[y * w + x] == id as u32 + 1 {
                    let (dx, dy) = (x as f64 - mx, y as f64 - my);
                    sxx += dx * dx;
                    syy += dy * dy;
                    sxy += dx * dy;
                    rmax = rmax.max(dx.hypot(dy));
                }
            }
        }
        let spread = c.area as f64 / (std::f64::consts::PI * (rmax + 0.5).powi(2));
        let (t, d) = (sxx + syy, ((sxx - syy).powi(2) + 4.0 * sxy * sxy).sqrt());
        let even = (t - d) / (t + d).max(1e-9);
        let (cx, cy) = (mx.round() as usize, my.round() as usize);
        let solid_middle = cx < w && cy < h && label[cy * w + cx] == id as u32 + 1;
        (0.12..=0.48).contains(&spread) && even > 0.6 && solid_middle
    };

    let mut crosses: Vec<usize> = (0..comps.len())
        .filter(|&i| {
            is_cross(i, &comps[i]) && cam.is_none_or(|c| in_box(c.to_sheet(comps[i].center())))
        })
        .collect();
    crosses.sort_by(|&a, &b| comps[b].area.cmp(&comps[a].area));
    let pick: Vec<usize> = crosses.iter().take(8).copied().collect();
    let dotlike: Vec<f64> = comps
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            !printed.contains(i)
                && !crosses.contains(i)
                && c.solid()
                && cam.is_none_or(|k| in_box(k.to_sheet(c.center())))
        })
        .map(|(_, c)| c.area as f64)
        .collect();

    let mut best: Option<[usize; 4]> = None;
    let mut best_score = 0.0;
    for a in 0..pick.len() {
        for b in a + 1..pick.len() {
            for c in b + 1..pick.len() {
                for d in c + 1..pick.len() {
                    let ids = [pick[a], pick[b], pick[c], pick[d]];
                    let ar = ids.map(|i| comps[i].area as f64);
                    let lo = ar.iter().copied().fold(f64::MAX, f64::min);
                    let hi = ar.iter().copied().fold(0.0, f64::max);
                    if hi > 3.0 * lo {
                        continue;
                    }
                    if dotlike
                        .iter()
                        .filter(|&&v| v > 0.5 * lo && v < 1.5 * hi)
                        .count()
                        >= 8
                    {
                        continue;
                    }
                    let score = lo + ar.iter().sum::<f64>() * 0.01;
                    if score > best_score {
                        best_score = score;
                        best = Some(ids);
                    }
                }
            }
        }
    }
    let Some(ids) = best else {
        return Err(FieldCalError::CrossesNotFound {
            found: crosses.len().min(3),
        });
    };
    let cross_area = ids.iter().map(|&i| comps[i].area as f64).sum::<f64>() / 4.0;
    let cam = match cam {
        Some(c) => *c,
        None => crosses_camera(&ids.map(|i| comps[i].center()), size, layout)
            .ok_or(FieldCalError::CollinearCrosses)?,
    };
    let mut cs: Vec<(f64, f64)> = ids
        .iter()
        .map(|&i| cam.to_sheet(comps[i].center()))
        .collect();
    let (cmx, cmy) = (
        cs.iter().map(|p| p.0).sum::<f64>() / 4.0,
        cs.iter().map(|p| p.1).sum::<f64>() / 4.0,
    );
    cs.sort_by(|a, b| {
        (a.1 - cmy)
            .atan2(a.0 - cmx)
            .total_cmp(&(b.1 - cmy).atan2(b.0 - cmx))
    });

    // Orientation square near the top-left cross.
    let (gsx, gsy) = layout.spacing();
    let want_mm = (0.5 * gsx).hypot(0.25 * gsy);
    let mut marker: Option<((f64, f64), f64)> = None;
    for (i, c) in comps.iter().enumerate() {
        if ids.contains(&i) || printed.contains(&i) || !c.solid() {
            continue;
        }
        if !(0.15 * cross_area..=1.5 * cross_area).contains(&(c.area as f64)) {
            continue;
        }
        let p = cam.to_sheet(c.center());
        if !in_box(p) {
            continue;
        }
        let near = cs.iter().map(|q| dist(p, *q)).fold(f64::MAX, f64::min);
        let miss = (near - want_mm).abs();
        if miss < 0.4 * want_mm && marker.is_none_or(|m| miss < m.1) {
            marker = Some((p, miss));
        }
    }
    let Some((mk, _)) = marker else {
        return Err(FieldCalError::OrientationSquareNotFound);
    };
    let tl = (0..4)
        .min_by(|&a, &b| dist(cs[a], mk).total_cmp(&dist(cs[b], mk)))
        .unwrap_or(0);
    let (c0, n1, opp, n2) = (cs[tl], cs[(tl + 1) % 4], cs[(tl + 2) % 4], cs[(tl + 3) % 4]);
    let along = |e: (f64, f64)| {
        let denom = dist(c0, e).powi(2).max(1e-12);
        ((mk.0 - c0.0) * (e.0 - c0.0) + (mk.1 - c0.1) * (e.1 - c0.1)) / denom
    };
    if along(n2) > along(n1) {
        return Err(FieldCalError::MirroredBurn);
    }
    let corners = [c0, n1, opp, n2];
    let n = layout.n;
    let nominal = [
        layout.node(0, 0),
        layout.node(n - 1, 0),
        layout.node(n - 1, n - 1),
        layout.node(0, n - 1),
    ];
    let to_nom = homography(&corners, &nominal).ok_or(FieldCalError::CollinearCrosses)?;

    // Match interior grid dots within a third of a cell.
    type DotCandidate = ((f64, f64), (f64, f64), (f64, f64));
    let cand: Vec<DotCandidate> = comps
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            !ids.contains(i)
                && !printed.contains(i)
                && c.solid()
                && (0.015 * cross_area..=0.45 * cross_area).contains(&(c.area as f64))
        })
        .map(|(_, c)| {
            let sh = cam.to_sheet(c.center());
            (apply_h(&to_nom, sh), c.center(), sh)
        })
        .collect();
    let reach = 0.33 * gsx.min(gsy);
    let mut dots = Vec::with_capacity(n * n);
    let mut missing = Vec::new();
    let px_of = |idx: usize| comps[ids[idx]].center();
    for j in 0..n {
        for i in 0..n {
            if layout.is_corner(i, j) {
                let k_idx = match (i == 0, j == 0) {
                    (true, true) => 0,
                    (false, true) => 1,
                    (false, false) => 2,
                    (true, false) => 3,
                };
                let id = (0..4)
                    .min_by(|&a, &b| {
                        dist(cam.to_sheet(px_of(a)), corners[k_idx])
                            .total_cmp(&dist(cam.to_sheet(px_of(b)), corners[k_idx]))
                    })
                    .unwrap_or(0);
                let p = px_of(id);
                dots.push(PhotoDot {
                    i,
                    j,
                    x: p.0,
                    y: p.1,
                    sx: corners[k_idx].0,
                    sy: corners[k_idx].1,
                });
                continue;
            }
            let p = layout.node(i, j);
            match cand
                .iter()
                .map(|(nom, px, sh)| (dist(*nom, p), *px, *sh))
                .min_by(|a, b| a.0.total_cmp(&b.0))
            {
                Some((d, px, sh)) if d < reach => dots.push(PhotoDot {
                    i,
                    j,
                    x: px.0,
                    y: px.1,
                    sx: sh.0,
                    sy: sh.1,
                }),
                _ => missing.push((i, j)),
            }
        }
    }
    Ok((corners, dots, missing))
}

fn biggest_quad(p: &[(f64, f64)]) -> Option<[usize; 4]> {
    if p.len() < 4 {
        return None;
    }
    let hull = hull(p);
    let h = &hull;
    let area = |a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)| {
        0.5 * ((a.0 * b.1 - b.0 * a.1)
            + (b.0 * c.1 - c.0 * b.1)
            + (c.0 * d.1 - d.0 * c.1)
            + (d.0 * a.1 - a.0 * d.1))
            .abs()
    };
    let mut best = None;
    let mut most = 0.0;
    for a in 0..h.len() {
        for b in a + 1..h.len() {
            for c in b + 1..h.len() {
                for d in c + 1..h.len() {
                    let v = area(p[h[a]], p[h[b]], p[h[c]], p[h[d]]);
                    if v > most {
                        most = v;
                        best = Some([h[a], h[b], h[c], h[d]]);
                    }
                }
            }
        }
    }
    best
}

fn hull(p: &[(f64, f64)]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..p.len()).collect();
    idx.sort_by(|&a, &b| p[a].0.total_cmp(&p[b].0).then(p[a].1.total_cmp(&p[b].1)));
    let cross = |o: usize, a: usize, b: usize| {
        (p[a].0 - p[o].0) * (p[b].1 - p[o].1) - (p[a].1 - p[o].1) * (p[b].0 - p[o].0)
    };
    let mut lower: Vec<usize> = Vec::new();
    for &i in &idx {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], i) <= 0.0 {
            lower.pop();
        }
        lower.push(i);
    }
    let mut upper: Vec<usize> = Vec::new();
    for &i in idx.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], i) <= 0.0 {
            upper.pop();
        }
        upper.push(i);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Extract scan DPI from a JPEG JFIF header or PNG `pHYs` chunk, if present in `[100, 4800]`.
pub fn image_dpi(bytes: &[u8]) -> Option<f64> {
    let u16be = |i: usize| -> Option<f64> {
        let s = bytes.get(i..i.checked_add(2)?)?;
        Some(f64::from(u16::from_be_bytes([s[0], s[1]])))
    };
    let u32be = |i: usize| -> Option<f64> {
        let s = bytes.get(i..i.checked_add(4)?)?;
        Some(f64::from(u32::from_be_bytes([s[0], s[1], s[2], s[3]])))
    };
    let dpi = if bytes.starts_with(&[0xFF, 0xD8]) && bytes.get(6..11) == Some(b"JFIF\0") {
        match bytes.get(13)? {
            1 => u16be(14)?,
            2 => u16be(14)? * 2.54,
            _ => return None,
        }
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut i = 8usize;
        loop {
            let len = u32be(i)? as usize;
            let kind = bytes.get(i.checked_add(4)?..i.checked_add(8)?)?;
            if kind == b"pHYs" && bytes.get(i.checked_add(16)?) == Some(&1) {
                break u32be(i.checked_add(8)?)? * 0.0254;
            }
            if kind == b"IDAT" || kind == b"IEND" {
                return None;
            }
            i = i.checked_add(12)?.checked_add(len)?;
        }
    } else {
        return None;
    };
    (100.0..=4800.0).contains(&dpi).then_some(dpi)
}

/// Decode a photo or scan from memory bytes.
pub fn load_photo(bytes: &[u8]) -> Result<image::DynamicImage, FieldCalError> {
    image::load_from_memory(bytes).map_err(|_| FieldCalError::ImageDecode)
}

/// Render a smaller JPEG preview of the photo (same orientation as detector coordinates).
pub fn preview_jpeg(img: &image::DynamicImage, max_side: u32) -> (Vec<u8>, u32, u32) {
    let small = img.thumbnail(max_side.max(1), max_side.max(1)).to_rgb8();
    let (w, h) = (small.width(), small.height());
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
    let _ = enc.encode_image(&small);
    (out, w, h)
}

// ------------------------------------------------------------------ the fit

/// One calibration correspondence: commanded `(asked)` vs measured `(landed)` in centered mm.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CalPoint {
    pub i: usize,
    pub j: usize,
    pub asked: (f64, f64),
    pub landed: (f64, f64),
}

/// Convert detected photo/scan marks into centered, levelled, ruler-scaled [`CalPoint`]s.
pub fn landed(
    layout: &Layout,
    read: &PhotoRead,
    top: f64,
    left: Option<f64>,
) -> Result<Vec<CalPoint>, FieldCalError> {
    layout.validate()?;
    let c = read.corners;
    let on_sheet = dist(c[0], c[1]);
    if !on_sheet.is_finite() || on_sheet <= 1e-9 {
        return Err(FieldCalError::CollinearCrosses);
    }
    let asked = 2.0 * layout.hx;
    let top = if read.scan {
        if (on_sheet / asked - 1.0).abs() > 0.05 {
            return Err(FieldCalError::ScanDpiMismatch {
                measured_mm: on_sheet,
                expected_mm: asked,
            });
        }
        on_sheet
    } else {
        top
    };
    if !top.is_finite() || top <= 0.0 {
        return Err(FieldCalError::MissingMeasurement { side: "top" });
    }
    if (top / asked - 1.0).abs() > 0.1 {
        return Err(FieldCalError::MeasurementOutOfRange {
            side: "top",
            expected_mm: asked,
            suggested: format!(" (the photo suggests about {on_sheet:.0} mm)"),
        });
    }
    let (mx, my) = (
        c.iter().map(|p| p.0).sum::<f64>() / 4.0,
        c.iter().map(|p| p.1).sum::<f64>() / 4.0,
    );
    let (ex, ey) = ((c[1].0 - c[0].0) / on_sheet, (c[1].1 - c[0].1) / on_sheet);
    let k = top / on_sheet;
    let ky = if read.sheet {
        k
    } else {
        let left = left
            .filter(|v| v.is_finite() && *v > 0.0)
            .ok_or(FieldCalError::MissingMeasurement { side: "left" })?;
        let tall = 2.0 * layout.hy;
        if (left / tall - 1.0).abs() > 0.1 {
            return Err(FieldCalError::MeasurementOutOfRange {
                side: "left",
                expected_mm: tall,
                suggested: String::new(),
            });
        }
        let down = |p: (f64, f64)| -(p.0 - c[0].0) * ey + (p.1 - c[0].1) * ex;
        let height_on_sheet = down(c[3]).abs();
        if !height_on_sheet.is_finite() || height_on_sheet <= 1e-9 {
            return Err(FieldCalError::CollinearCrosses);
        }
        left / height_on_sheet
    };
    let place = |p: (f64, f64)| {
        let (x, y) = (p.0 - mx, p.1 - my);
        (k * (x * ex + y * ey), ky * (-x * ey + y * ex))
    };
    Ok(read
        .dots
        .iter()
        .map(|d| CalPoint {
            i: d.i,
            j: d.j,
            asked: layout.node(d.i, d.j),
            landed: place((d.sx, d.sy)),
        })
        .collect())
}

/// Six manual ruler lengths between the four burned corner crosses (mm).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RulerLengths {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
    /// Top-left cross to bottom-right cross.
    pub down: f64,
    /// Bottom-left cross to top-right cross.
    pub up: f64,
}

/// Fallback without a photo: reconstruct the four corner crosses from 6 ruler lengths
/// and project the grid via planar homography (corrects scale, skew, and trapezoid).
pub fn ruler_points(layout: &Layout, r: &RulerLengths) -> Result<Vec<CalPoint>, FieldCalError> {
    layout.validate()?;
    let n = layout.n - 1;
    let asked = [
        layout.node(0, 0),
        layout.node(n, 0),
        layout.node(n, n),
        layout.node(0, n),
    ];
    let pairs = [
        (0, 1, r.top, "top"),
        (1, 2, r.right, "right"),
        (2, 3, r.bottom, "bottom"),
        (3, 0, r.left, "left"),
        (0, 2, r.down, "top-left to bottom-right"),
        (3, 1, r.up, "bottom-left to top-right"),
    ];
    for (a, b, v, name) in pairs {
        let want = dist(asked[a], asked[b]);
        if !v.is_finite() || v <= 0.0 {
            return Err(FieldCalError::MissingMeasurement { side: name });
        }
        if (v / want - 1.0).abs() > 0.1 {
            return Err(FieldCalError::MeasurementOutOfRange {
                side: name,
                expected_mm: want,
                suggested: String::new(),
            });
        }
    }
    let at = |p: &[f64]| [(0.0, 0.0), (p[0], 0.0), (p[1], p[2]), (p[3], p[4])];
    let resid = |p: &[f64]| {
        pairs
            .iter()
            .map(|&(a, b, v, _)| dist(at(p)[a], at(p)[b]) - v)
            .collect::<Vec<_>>()
    };
    let (w, h) = (2.0 * layout.hx, 2.0 * layout.hy);
    let p = least_squares(&resid, vec![r.top, w, h, 0.0, h], 30);
    let worst = resid(&p).iter().fold(0.0f64, |m, e| m.max(e.abs()));
    if !worst.is_finite() || worst > 0.5 {
        return Err(FieldCalError::InconsistentRulerLengths { worst_mm: worst });
    }
    let c = at(&p);
    let (mx, my) = (
        c.iter().map(|q| q.0).sum::<f64>() / 4.0,
        c.iter().map(|q| q.1).sum::<f64>() / 4.0,
    );
    let landed_corners: Vec<(f64, f64)> = c.iter().map(|q| (q.0 - mx, q.1 - my)).collect();
    let hm = homography(&asked, &landed_corners).ok_or(FieldCalError::DegenerateRulerShape)?;
    let mut pts = Vec::with_capacity(layout.n * layout.n);
    for j in 0..layout.n {
        for i in 0..layout.n {
            let a = layout.node(i, j);
            pts.push(CalPoint {
                i,
                j,
                asked: a,
                landed: apply_h(&hm, a),
            });
        }
    }
    Ok(pts)
}

/// Fit a 10-term cubic polynomial + smoothed residual grid to measured calibration points.
pub fn fit(layout: &Layout, pts: &[CalPoint]) -> Result<FieldCorrection, FieldCalError> {
    layout.validate()?;
    let total = layout.n * layout.n;
    let need = total * 7 / 10;
    if pts.len() < need {
        return Err(FieldCalError::TooFewDots {
            found: pts.len(),
            total,
        });
    }
    let (hx, hy) = (layout.hx, layout.hy);
    let mut a = vec![vec![0.0; POLY_TERMS]; POLY_TERMS];
    let mut bx = vec![0.0; POLY_TERMS];
    let mut by = vec![0.0; POLY_TERMS];
    for p in pts {
        if !p.asked.0.is_finite()
            || !p.asked.1.is_finite()
            || !p.landed.0.is_finite()
            || !p.landed.1.is_finite()
        {
            return Err(FieldCalError::SingularFit);
        }
        let m = mono(p.landed.0 / hx, p.landed.1 / hy);
        for r in 0..POLY_TERMS {
            for c in 0..POLY_TERMS {
                a[r][c] += m[r] * m[c];
            }
            bx[r] += m[r] * p.asked.0;
            by[r] += m[r] * p.asked.1;
        }
    }
    let px = solve(a.clone(), bx).ok_or(FieldCalError::SingularFit)?;
    let py = solve(a, by).ok_or(FieldCalError::SingularFit)?;
    let poly = |q: (f64, f64)| {
        let m = mono(q.0 / hx, q.1 / hy);
        (
            m.iter().zip(&px).map(|(a, b)| a * b).sum::<f64>(),
            m.iter().zip(&py).map(|(a, b)| a * b).sum::<f64>(),
        )
    };
    let n = layout.n;
    let mut gx = vec![f64::NAN; n * n];
    let mut gy = vec![f64::NAN; n * n];
    let mut before = Vec::with_capacity(pts.len());
    let mut after = Vec::with_capacity(pts.len());
    for p in pts {
        if p.i >= n || p.j >= n {
            return Err(FieldCalError::InvalidLayout);
        }
        let s = poly(p.landed);
        gx[p.j * n + p.i] = p.asked.0 - s.0;
        gy[p.j * n + p.i] = p.asked.1 - s.1;
        before.push(dist(p.asked, p.landed));
        after.push(dist(p.asked, s));
    }
    let smooth = |g: &[f64]| {
        let mut out = vec![0.0; n * n];
        for j in 0..n {
            for i in 0..n {
                let mut nb = Vec::with_capacity(4);
                for (di, dj) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                    let (ai, bj) = (i as i32 + di, j as i32 + dj);
                    if ai >= 0 && bj >= 0 && (ai as usize) < n && (bj as usize) < n {
                        let v = g[bj as usize * n + ai as usize];
                        if v.is_finite() {
                            nb.push(v);
                        }
                    }
                }
                let avg = if nb.is_empty() {
                    0.0
                } else {
                    nb.iter().sum::<f64>() / nb.len() as f64
                };
                let v = g[j * n + i];
                out[j * n + i] = if v.is_finite() {
                    0.5 * v + 0.5 * avg
                } else {
                    avg
                };
            }
        }
        out
    };
    let (gx, gy) = (smooth(&gx), smooth(&gy));
    let rms = |v: &[f64]| (v.iter().map(|e| e * e).sum::<f64>() / v.len().max(1) as f64).sqrt();
    let max = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    let (j00, j01, j10, j11) = (px[1] / hx, px[2] / hy, py[1] / hx, py[2] / hy);
    let det = j00 * j11 - j01 * j10;
    if !det.is_finite() || det.abs() < 1e-12 {
        return Err(FieldCalError::SingularFit);
    }
    let (i00, i10, i01, i11) = (j11 / det, -j10 / det, -j01 / det, j00 / det);
    let scale_x = i00.hypot(i10);
    let scale_y = i01.hypot(i11);
    Ok(FieldCorrection {
        on: true,
        hx,
        hy,
        px,
        py,
        n,
        gx,
        gy,
        date: String::new(),
        before_max_mm: max(&before),
        before_rms_mm: rms(&before),
        after_max_mm: max(&after),
        after_rms_mm: rms(&after),
        scale_x_pct: (scale_x - 1.0) * 100.0,
        scale_y_pct: (scale_y - 1.0) * 100.0,
        dots: pts.len(),
        basis: String::new(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Synthetic distorted laser: scale error + pincushion/barrel + trapezoid.
    pub(crate) fn synthetic_laser(c: (f64, f64)) -> (f64, f64) {
        (
            1.02 * c.0 + 4e-6 * c.0 * c.1 * c.1 + 1.2e-4 * c.0 * c.1,
            0.985 * c.1 - 3e-6 * c.1 * c.0 * c.0 - 8e-5 * c.0 * c.1,
        )
    }

    /// Symmetric pincushion/barrel laser used for photo simulation tests.
    fn symmetric_laser(c: (f64, f64)) -> (f64, f64) {
        (
            1.02 * c.0 + 4e-6 * c.0 * c.1 * c.1,
            0.985 * c.1 - 3e-6 * c.1 * c.0 * c.0,
        )
    }

    struct Phone {
        g: Homography,
        w: u32,
        h: u32,
        cam: Camera,
    }

    impl Phone {
        fn d(&self) -> f64 {
            f64::from(self.w).hypot(f64::from(self.h)) / 2.0
        }
        fn to_sheet(&self, p: (f64, f64)) -> (f64, f64) {
            self.cam.to_sheet(p)
        }
        fn rough_px(&self, s: (f64, f64)) -> (f64, f64) {
            let q = apply_h(&self.g, s);
            (
                q.0 * self.d() + f64::from(self.w) / 2.0,
                q.1 * self.d() + f64::from(self.h) / 2.0,
            )
        }
    }

    fn invert(h: &Homography) -> Homography {
        let [a, b, c, d, e, f, g, hh, i] = *h;
        let m = [
            e * i - f * hh,
            c * hh - b * i,
            b * f - c * e,
            f * g - d * i,
            a * i - c * g,
            c * d - a * f,
            d * hh - e * g,
            b * g - a * hh,
            a * e - b * d,
        ];
        m.map(|v| v / m[8])
    }

    fn phone_for(sheet: &Sheet) -> Phone {
        let (w, h) = (1600u32, 1520u32);
        let d = f64::from(w).hypot(f64::from(h)) / 2.0;
        let (s, a) = (5.7 / d * 186.0 / sheet.ring, 12f64.to_radians());
        let mut g = [
            s * a.cos(),
            -s * a.sin(),
            0.0,
            s * a.sin(),
            s * a.cos(),
            0.0,
            0.0006,
            -0.0004,
            1.0,
        ];
        let c = apply_h(&g, (sheet.ring / 2.0, sheet.ring / 2.0));
        for k in 0..3 {
            g[k] -= c.0 * g[6 + k];
            g[3 + k] -= c.1 * g[6 + k];
        }
        let k1 = 0.04;
        let cam = Camera {
            cx: f64::from(w) / 2.0,
            cy: f64::from(h) / 2.0,
            d,
            k1,
            h: invert(&g),
        };
        Phone { g, w, h, cam }
    }

    fn render_photo(
        sheet: &Sheet,
        layout: &Layout,
        cam: &Phone,
        mirrored: bool,
        turn: f64,
        black: bool,
        ring: bool,
    ) -> image::DynamicImage {
        let mut img = image::GrayImage::from_pixel(cam.w, cam.h, image::Luma([228]));
        let mid = sheet.ring / 2.0;
        if black {
            let (c4, s4) = (4f64.to_radians().cos(), 4f64.to_radians().sin());
            let half = sheet.box_half - 5.0;
            for py in 0..cam.h {
                for px in 0..cam.w {
                    let q = cam.to_sheet((f64::from(px) + 0.5, f64::from(py) + 0.5));
                    let (dx, dy) = (q.0 - mid, q.1 - mid);
                    if (dx * c4 + dy * s4).abs() <= half && (-dx * s4 + dy * c4).abs() <= half {
                        img.put_pixel(px, py, image::Luma([32]));
                    }
                }
            }
        }
        let mark: u8 = if black { 200 } else { 55 };
        type Shape = (f64, f64, f64, Box<dyn Fn(f64, f64) -> bool>, u8);
        let mut shapes: Vec<Shape> = Vec::new();
        for t in sheet.targets().into_iter().filter(|_| ring) {
            shapes.push((
                t.0,
                t.1,
                TARGET_R,
                Box::new(move |x, y| (x - t.0).powi(2) + (y - t.1).powi(2) <= TARGET_R * TARGET_R),
                20,
            ));
        }
        let (ca, sa) = (turn.to_radians().cos(), turn.to_radians().sin());
        let on_sheet = move |p: (f64, f64)| {
            let p = if mirrored { (p.1, p.0) } else { p };
            let a = symmetric_laser(p);
            (
                mid + 3.0 + a.0 * ca - a.1 * sa,
                mid - 2.0 + a.0 * sa + a.1 * ca,
            )
        };
        let n = layout.n;
        for j in 0..n {
            for i in 0..n {
                let c = on_sheet(layout.node(i, j));
                if layout.is_corner(i, j) {
                    let f = move |x: f64, y: f64| {
                        let (dx, dy) = (x - c.0, y - c.1);
                        let (u, v) = ((dx * ca + dy * sa).abs(), (-dx * sa + dy * ca).abs());
                        (u <= CROSS_ARM && v <= CROSS_BAR / 2.0)
                            || (v <= CROSS_ARM && u <= CROSS_BAR / 2.0)
                    };
                    shapes.push((c.0, c.1, CROSS_ARM * 1.5, Box::new(f), mark));
                } else {
                    shapes.push((
                        c.0,
                        c.1,
                        DOT_R,
                        Box::new(move |x, y| {
                            (x - c.0).powi(2) + (y - c.1).powi(2) <= DOT_R * DOT_R
                        }),
                        mark,
                    ));
                }
            }
        }
        let m = on_sheet(layout.marker());
        shapes.push((
            m.0,
            m.1,
            SQUARE,
            Box::new(move |x, y| {
                (x - m.0).abs() <= SQUARE / 2.0 && (y - m.1).abs() <= SQUARE / 2.0
            }),
            mark,
        ));
        for (cx, cy, r, inside, ink) in &shapes {
            let bb = [(-r, -r), (*r, -r), (*r, *r), (-r, *r)]
                .map(|(a, b)| cam.rough_px((cx + a, cy + b)));
            let pad = 60.0;
            let x0 = bb.iter().map(|p| p.0).fold(f64::MAX, f64::min) - pad;
            let x1 = bb.iter().map(|p| p.0).fold(f64::MIN, f64::max) + pad;
            let y0 = bb.iter().map(|p| p.1).fold(f64::MAX, f64::min) - pad;
            let y1 = bb.iter().map(|p| p.1).fold(f64::MIN, f64::max) + pad;
            for py in (y0.max(0.0) as u32)..(y1.min(f64::from(cam.h) - 1.0).max(0.0) as u32) {
                for px in (x0.max(0.0) as u32)..(x1.min(f64::from(cam.w) - 1.0).max(0.0) as u32) {
                    let mut hits = 0u32;
                    for sy in 0..3 {
                        for sx in 0..3 {
                            let q = cam.to_sheet((
                                f64::from(px) + (f64::from(sx) + 0.5) / 3.0,
                                f64::from(py) + (f64::from(sy) + 0.5) / 3.0,
                            ));
                            if inside(q.0, q.1) {
                                hits += 1;
                            }
                        }
                    }
                    if hits > 0 {
                        let old = f64::from(img.get_pixel(px, py).0[0]);
                        let v = old + (f64::from(*ink) - old) * f64::from(hits) / 9.0;
                        img.put_pixel(px, py, image::Luma([v.round() as u8]));
                    }
                }
            }
        }
        image::DynamicImage::ImageLuma8(img)
    }

    fn scanner(sheet: &Sheet, dpi: f64, turn: f64) -> Phone {
        let side = sheet.ring + 30.0;
        let (w, h) = ((side * dpi / 25.4) as u32, (side * dpi / 25.4) as u32);
        let d = f64::from(w).hypot(f64::from(h)) / 2.0;
        let (m, a, mid) = (d * 25.4 / dpi, turn.to_radians(), sheet.ring / 2.0);
        let h_ = [
            m * a.cos(),
            -m * a.sin(),
            mid,
            m * a.sin(),
            m * a.cos(),
            mid,
            0.0,
            0.0,
            1.0,
        ];
        let cam = Camera {
            cx: f64::from(w) / 2.0,
            cy: f64::from(h) / 2.0,
            d,
            k1: 0.0,
            h: h_,
        };
        Phone {
            g: invert(&h_),
            w,
            h,
            cam,
        }
    }

    fn setup() -> (Sheet, Layout) {
        let sheet = Sheet::for_paper("a4").unwrap();
        let layout = Layout::on_sheet(140.0, 140.0, &sheet).unwrap();
        (sheet, layout)
    }

    #[test]
    fn paper_size_validation_is_strict() {
        for paper in PAPERS {
            assert!(Sheet::for_paper(paper).is_ok());
        }
        for bad in ["", "a5", "A4", "legal", "custom"] {
            assert_eq!(
                Sheet::for_paper(bad),
                Err(FieldCalError::InvalidPaperSize(bad.to_owned()))
            );
        }
        let sheet = Sheet::for_paper("a4").unwrap();
        assert!(matches!(
            sheet_pdf(&sheet, "a5"),
            Err(FieldCalError::InvalidPaperSize(_))
        ));
    }

    #[test]
    fn distorted_pincushion_barrel_trapezoid_solver_rms_under_0_05mm() {
        let (_sheet, layout) = setup();
        let mut pts = Vec::new();
        for j in 0..layout.n {
            for i in 0..layout.n {
                let asked = layout.node(i, j);
                pts.push(CalPoint {
                    i,
                    j,
                    asked,
                    landed: synthetic_laser(asked),
                });
            }
        }
        let corr = fit(&layout, &pts).unwrap();
        assert!(corr.usable());
        assert!(
            corr.before_rms_mm > 0.8,
            "before_rms {}",
            corr.before_rms_mm
        );
        assert!(
            corr.after_rms_mm < 0.05,
            "after_rms {} >= 0.05",
            corr.after_rms_mm
        );
        // Evaluate across a dense 25x25 test grid inside the calibrated area.
        let mut sum_sq = 0.0;
        let mut count = 0usize;
        let mut worst = 0.0f64;
        for ky in 0..=24 {
            for kx in 0..=24 {
                let want = (-60.0 + 5.0 * kx as f64, -60.0 + 5.0 * ky as f64);
                let landed = synthetic_laser(corr.apply(want.0, want.1));
                let err = dist(landed, want);
                sum_sq += err * err;
                worst = worst.max(err);
                count += 1;
            }
        }
        let rms = (sum_sq / count as f64).sqrt();
        assert!(rms < 0.05, "dense residual RMS {rms} >= 0.05 mm");
        assert!(worst < 0.08, "dense worst error {worst} >= 0.08 mm");
    }

    #[test]
    fn ruler_fallback_solves_and_rejects_inconsistent_lengths() {
        let sheet = Sheet::for_paper("a4").unwrap();
        let layout = Layout::on_sheet(110.0, 110.0, &sheet).unwrap();
        let n = layout.n - 1;
        let c = [
            layout.node(0, 0),
            layout.node(n, 0),
            layout.node(n, n),
            layout.node(0, n),
        ]
        .map(symmetric_laser);
        let r = RulerLengths {
            top: dist(c[0], c[1]),
            right: dist(c[1], c[2]),
            bottom: dist(c[2], c[3]),
            left: dist(c[3], c[0]),
            down: dist(c[0], c[2]),
            up: dist(c[3], c[1]),
        };
        let pts = ruler_points(&layout, &r).unwrap();
        assert_eq!(pts.len(), layout.n * layout.n);
        let fc = fit(&layout, &pts).unwrap();
        assert!(
            fc.after_rms_mm < 0.05,
            "ruler after_rms {}",
            fc.after_rms_mm
        );
        assert!(fc.scale_x_pct > 1.5 && fc.scale_y_pct < -1.0);

        assert!(matches!(
            ruler_points(
                &layout,
                &RulerLengths {
                    down: r.down + 3.0,
                    ..r
                }
            ),
            Err(FieldCalError::InconsistentRulerLengths { .. })
        ));
        assert!(matches!(
            ruler_points(&layout, &RulerLengths { left: 0.0, ..r }),
            Err(FieldCalError::MissingMeasurement { side: "left" })
        ));
        assert!(matches!(
            ruler_points(
                &layout,
                &RulerLengths {
                    top: r.top * 1.2,
                    ..r
                }
            ),
            Err(FieldCalError::MeasurementOutOfRange { side: "top", .. })
        ));
    }

    #[test]
    fn sheet_pdf_png_and_layout_paths() {
        let (sheet, layout) = setup();
        assert_eq!((sheet.ring, sheet.per_side), (186.0, 13));
        assert_eq!(sheet.targets().len(), 48);
        assert_eq!(layout.n, 9);
        assert!(!layout.short_of(140.0, 140.0));
        assert!(
            Layout::on_sheet(200.0, 200.0, &sheet)
                .unwrap()
                .short_of(200.0, 200.0)
        );
        for p in &layout.paths() {
            for &(x, y) in &p.points {
                assert!(x > 0.0 && x < 140.0 && y > 0.0 && y < 140.0);
            }
        }
        let pdf = sheet_pdf(&sheet, "a4").unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(String::from_utf8_lossy(&pdf).contains("Beam Bench field calibration sheet"));
        for paper in PAPERS {
            let s = Sheet::for_paper(paper).unwrap();
            let png = sheet_png(&s).unwrap();
            let img = load_photo(&png).unwrap();
            assert_eq!(paper_in_photo(&img, &PAPERS), Some(paper));
            let dpi = image_dpi(&png).expect("embedded 300 DPI");
            assert!((dpi - 300.0).abs() < 0.1, "dpi={dpi}");
        }
    }

    #[test]
    fn photo_reader_and_scan_reader_end_to_end() {
        let (sheet, layout) = setup();
        let cam = phone_for(&sheet);
        let img = render_photo(&sheet, &layout, &cam, false, 7.0, false, true);
        let read = read_photo(&img, &sheet, &layout).expect("photo read");
        assert!(read.sheet && !read.scan);
        assert!(read.missing.is_empty(), "missing {:?}", read.missing);
        assert!(read.camera_rms_mm < 0.08, "camera {}", read.camera_rms_mm);
        let n = layout.n;
        let top = dist(
            symmetric_laser(layout.node(0, 0)),
            symmetric_laser(layout.node(n - 1, 0)),
        );
        let pts = landed(&layout, &read, top, None).unwrap();
        let corr = fit(&layout, &pts).unwrap();
        assert!(corr.after_rms_mm < 0.05, "after_rms {}", corr.after_rms_mm);

        // Mirrored burn is flagged cleanly.
        let mirrored_img = render_photo(&sheet, &layout, &cam, true, 0.0, false, true);
        assert_eq!(
            read_photo(&mirrored_img, &sheet, &layout),
            Err(FieldCalError::MirroredBurn)
        );

        // Flatbed scan works without any ruler measurement.
        let scan_img = render_photo(
            &sheet,
            &layout,
            &scanner(&sheet, 180.0, 5.0),
            false,
            7.0,
            false,
            true,
        );
        let scan_read = read_scan(&scan_img, &layout, 180.0).expect("scan read");
        assert!(scan_read.scan && scan_read.missing.is_empty());
        let scan_pts = landed(&layout, &scan_read, 0.0, None).unwrap();
        let scan_corr = fit(&layout, &scan_pts).unwrap();
        assert!(
            scan_corr.after_rms_mm < 0.05,
            "scan after_rms {}",
            scan_corr.after_rms_mm
        );
    }

    #[test]
    fn reads_dpi_from_jfif_and_png_and_handles_truncated_bytes() {
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        jpg.extend_from_slice(b"JFIF\0\x01\x01\x01\x02\x58\x02\x58\0\0");
        assert_eq!(image_dpi(&jpg), Some(600.0));
        jpg[13] = 0;
        assert_eq!(image_dpi(&jpg), None);
        assert_eq!(image_dpi(b"not an image"), None);
        // Malformed huge PNG chunk length must not overflow.
        let mut evil_png = b"\x89PNG\r\n\x1a\n".to_vec();
        evil_png.extend_from_slice(&u32::MAX.to_be_bytes());
        evil_png.extend_from_slice(b"xxxx");
        assert_eq!(image_dpi(&evil_png), None);
    }
}
