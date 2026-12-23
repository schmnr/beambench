//! LCS2 list instructions in the units and argument types of lcsApi.h.
//! Controller setup (including source selection, focus and scanner correction)
//! is performed outside the list. These values can be generated entirely offline.
use beambench_common::geometry::Point2D;
use beambench_core::galvo::GalvoProfileSettings;
use beambench_planner::galvo::MotionStroke;
use serde::Serialize;
use std::sync::Arc;

/// Names match the indexed SDK exports. The board index belongs to the session.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "function", rename_all = "snake_case")]
pub enum ListCall {
    NSetStartList {
        slot: u32,
    },
    NSetLaserPulses {
        period_us: f64,
        pulse_length_us: f64,
        mopa_width_ns: u16,
    },
    NSetLaserPower {
        percent: u8,
    },
    NSetJumpSpeed {
        mm_per_second: f64,
    },
    NSetMarkSpeed {
        mm_per_second: f64,
    },
    NSetLaserDelays {
        on_us: i32,
        off_us: i32,
    },
    NSetScannerDelays {
        mark_us: i32,
        polygon_us: i32,
    },
    NJumpAbs {
        x_mm: f64,
        y_mm: f64,
    },
    NLongDelay {
        microseconds: u32,
    },
    #[serde(skip)]
    Contour(Arc<MarkPath>),
    NMarkAbs {
        x_mm: f64,
        y_mm: f64,
        /// Pass through this endpoint without settling if the stroke continues.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        smooth: bool,
    },
    /// Not an SDK export. Where a pass of a sliced depth engraving starts,
    /// sent as the counted mark that otherwise only ends a list, so a running
    /// job can tell which pass the laser has reached.
    PassStart {
        pass: u32,
        total: u32,
        round: Option<beambench_common::DepthRound>,
    },
    NSetEndOfList,
}

impl ListCall {
    /// Number of logical instructions before lens-correction splits.
    pub fn instruction_count(&self) -> usize {
        match self {
            Self::Contour(path) => path.marks(),
            _ => 1,
        }
    }
}

pub fn destination(
    p: Point2D,
    project_center: Point2D,
    settings: &GalvoProfileSettings,
) -> Result<(crate::FieldPoint, Point2D), String> {
    let mut centered = Point2D::new(p.x - project_center.x, p.y - project_center.y);
    if centered.x.abs() > project_center.x + 1e-6 || centered.y.abs() > project_center.y + 1e-6 {
        return Err(String::from("A destination is outside the project field."));
    }
    centered.x = centered.x.clamp(-project_center.x, project_center.x);
    centered.y = centered.y.clamp(-project_center.y, project_center.y);
    let on_field = Point2D::new(
        centered.x + settings.field_width_mm / 2.,
        centered.y + settings.field_height_mm / 2.,
    );
    let unit = crate::field_point(on_field, settings).map_err(|e| e.to_string())?;
    Ok((
        unit,
        crate::compiler::oriented_centered_mm(centered, settings),
    ))
}

/// Immutable calibrated-list input. Only the jump, waits, source selection
/// and pass boundaries live in the surrounding list. Each visit regenerates
/// the same quantized destinations, keeping real corners on collisions.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkPath {
    motion: MotionStroke,
    settings: Arc<GalvoProfileSettings>,
    center: Point2D,
    anchors: [Point2D; 3],
    extent: f64,
    micros: f64,
    corners: usize,
    pieces: u64,
    marks: usize,
    smooth_end: bool,
}
impl MarkPath {
    pub fn new(
        motion: MotionStroke,
        settings: Arc<GalvoProfileSettings>,
        center: Point2D,
        speed: f64,
    ) -> Result<Self, String> {
        let mut path = Self {
            motion,
            settings,
            center,
            anchors: [Point2D::zero(); 3],
            extent: 0.,
            micros: 0.,
            corners: 0,
            pieces: 0,
            marks: 0,
            smooth_end: false,
        };
        let mut anchors = path.anchors;
        let (mut count, mut micros, mut extent, mut corners, mut pieces, mut smooth_end) =
            (0, 0., 0.0_f64, 0, 0, false);
        path.visit(|p, smooth| {
            // MirrorList stores only the anchors in compact mode. Apply
            // its strict field boundary to every retained destination.
            if !p.x.is_finite()
                || !p.y.is_finite()
                || p.x.abs() > path.settings.field_width_mm / 2.
                || p.y.abs() > path.settings.field_height_mm / 2.
            {
                return Err("A mirror destination is outside the project field.".into());
            }
            extent = extent.max(p.x.abs()).max(p.y.abs());
            if count < 2 {
                anchors[count] = p;
            }
            if count > 0 {
                let (n, us) = super::native::mark_timing(anchors[2].distance_to(&p), speed)?;
                micros += f64::from(n) * f64::from(us);
                pieces += u64::from(n);
                if count > 1 && !smooth_end {
                    corners += 1;
                }
            }
            smooth_end = smooth;
            anchors[2] = p;
            count += 1;
            Ok(())
        })?;
        if count < 2 {
            return Err("The contour has no distinct marking destinations.".into());
        }
        path.anchors = anchors;
        path.extent = extent;
        path.micros = micros;
        path.corners = corners;
        path.pieces = pieces;
        path.marks = count - 1;
        path.smooth_end = smooth_end;
        Ok(path)
    }
    pub fn anchors(&self) -> [Point2D; 3] {
        self.anchors
    }
    /// Logical marking segments after merging coincident field destinations.
    pub fn marks(&self) -> usize {
        self.marks
    }
    pub fn pieces(&self) -> u64 {
        self.pieces
    }
    pub fn smooth_end(&self) -> bool {
        self.smooth_end
    }
    pub fn duration_us(&self, polygon: f64) -> f64 {
        self.micros + self.corners as f64 * polygon
    }
    pub fn fits_work_area(&self, size_mm: f64) -> bool {
        self.extent <= size_mm / 2.
    }
    /// Visit quantized mirror destinations, including the initial jump point.
    pub fn visit(
        &self,
        mut emit: impl FnMut(Point2D, bool) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut pending = None;
        for (p, smooth) in self.motion.samples() {
            let (unit, to) = destination(p, self.center, &self.settings)?;
            if let Some((last, _, flag)) = &mut pending
                && *last == unit
            {
                *flag &= smooth;
                continue;
            }
            if let Some((_, point, flag)) = pending.replace((unit, to, smooth)) {
                emit(point, flag)?;
            }
        }
        if let Some((_, p, flag)) = pending {
            emit(p, flag)?;
        }
        Ok(())
    }
}
