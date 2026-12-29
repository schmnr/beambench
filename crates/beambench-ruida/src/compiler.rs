use std::{
    collections::{HashMap, HashSet},
    io::{self, Write},
};

use beambench_common::{Bounds, Point2D};
use beambench_planner::{ExecutionPlan, PlanSegment, PowerMode, ScanAxis, ScanDirection, Scanline};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::protocol::{
    DEFAULT_MAGIC, RuidaCodec, RuidaProtocolError, encode_i14, encode_i32, encode_power_percent,
    encode_speed_mm_s, encode_u14, encode_u35,
};

const REF_POINT_MACHINE_ZERO: &[u8] = &[0xD8, 0x10];
const REF_POINT_USER_ORIGIN: &[u8] = &[0xD8, 0x11];
const REF_POINT_CURRENT_POSITION: &[u8] = &[0xD8, 0x12];
const SET_ABSOLUTE: &[u8] = &[0xE6, 0x01];
const REF_POINT_SET: &[u8] = &[0xF0];
const ENABLE_BLOCK_CUTTING: &[u8] = &[0xF1, 0x02];
const START_PROCESS: &[u8] = &[0xD8, 0x00];
const FEED_REPEAT: &[u8] = &[0xE7, 0x06];
const SET_FEED_AUTO_PAUSE: &[u8] = &[0xE7, 0x38];
const PROCESS_TOP_LEFT: &[u8] = &[0xE7, 0x03];
const PROCESS_BOTTOM_RIGHT: &[u8] = &[0xE7, 0x07];
const DOCUMENT_MIN_POINT: &[u8] = &[0xE7, 0x50];
const DOCUMENT_MAX_POINT: &[u8] = &[0xE7, 0x51];
const PROCESS_REPEAT: &[u8] = &[0xE7, 0x04];
const ARRAY_DIRECTION: &[u8] = &[0xE7, 0x05];
const SPEED_LASER_1_PART: &[u8] = &[0xC9, 0x04];
const MIN_POWER_1_PART: &[u8] = &[0xC6, 0x31];
const MAX_POWER_1_PART: &[u8] = &[0xC6, 0x32];
const MIN_POWER_2_PART: &[u8] = &[0xC6, 0x41];
const MAX_POWER_2_PART: &[u8] = &[0xC6, 0x42];
const LAYER_COLOR_PART: &[u8] = &[0xCA, 0x06];
const WORK_MODE_PART: &[u8] = &[0xCA, 0x41];
const PART_MIN_POINT: &[u8] = &[0xE7, 0x52];
const PART_MAX_POINT: &[u8] = &[0xE7, 0x53];
const PART_MIN_POINT_EX: &[u8] = &[0xE7, 0x61];
const PART_MAX_POINT_EX: &[u8] = &[0xE7, 0x62];
const MAX_LAYER_PART: &[u8] = &[0xCA, 0x22];
const PEN_OFFSET: &[u8] = &[0xE7, 0x54];
const LAYER_OFFSET: &[u8] = &[0xE7, 0x55];
const DISPLAY_OFFSET: &[u8] = &[0xF1, 0x03];
const FEED_INFO: &[u8] = &[0xE7, 0x0A];
const ARRAY_START: &[u8] = &[0xEA];
const SET_CURRENT_ELEMENT_INDEX: &[u8] = &[0xE7, 0x60];
const ARRAY_ENABLE_MIRROR_CUT: &[u8] = &[0xE7, 0x0B];
const ARRAY_MIN_POINT: &[u8] = &[0xE7, 0x13];
const ARRAY_MAX_POINT: &[u8] = &[0xE7, 0x17];
const ARRAY_ADD: &[u8] = &[0xE7, 0x23];
const ARRAY_MIRROR: &[u8] = &[0xE7, 0x24];
const ARRAY_REPEAT: &[u8] = &[0xE7, 0x08];
const LAYER_NUMBER_PART: &[u8] = &[0xCA, 0x02];
const WORK_MODE_HORIZONTAL_RASTER: &[u8] = &[0xCA, 0x01, 0x01];
const WORK_MODE_VERTICAL_RASTER: &[u8] = &[0xCA, 0x01, 0x03];
const LASER_DEVICE_0: &[u8] = &[0xCA, 0x01, 0x10];
const AIR_ASSIST_OFF: &[u8] = &[0xCA, 0x01, 0x12];
const AIR_ASSIST_ON: &[u8] = &[0xCA, 0x01, 0x13];
const SPEED_LASER_1: &[u8] = &[0xC9, 0x02];
const LASER_ON_DELAY: &[u8] = &[0xC6, 0x12];
const LASER_OFF_DELAY: &[u8] = &[0xC6, 0x13];
const MIN_POWER_1: &[u8] = &[0xC6, 0x01];
const MAX_POWER_1: &[u8] = &[0xC6, 0x02];
const MIN_POWER_2: &[u8] = &[0xC6, 0x21];
const MAX_POWER_2: &[u8] = &[0xC6, 0x22];
const ENABLE_LASER_TUBE_START: &[u8] = &[0xCA, 0x03];
const MOVE_ABS_XY: &[u8] = &[0x88];
const CUT_ABS_XY: &[u8] = &[0xA8];
const BLOCK_END: &[u8] = &[0xE7, 0x00];
const LAYER_END: &[u8] = &[0xCA, 0x01, 0x00];
const DISABLE_LASER_2_OFFSET: &[u8] = &[0xCA, 0x01, 0x30];
const SET_FILE_SUM: &[u8] = &[0xE5, 0x05];
const END_OF_FILE: &[u8] = &[0xD7];
const MIN_NATIVE_PERFORATION_DISTANCE_MM: f64 = 0.001;
const MAX_PERFORATION_MOTIONS: usize = 1_000_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuidaReferencePoint {
    #[default]
    MachineZero,
    UserOrigin,
    CurrentPosition,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuidaCoordinateTransform {
    #[serde(default)]
    pub offset_x_mm: f64,
    #[serde(default)]
    pub offset_y_mm: f64,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
    #[serde(default)]
    pub bed_width_mm: f64,
    #[serde(default)]
    pub bed_height_mm: f64,
}

impl Default for RuidaCoordinateTransform {
    fn default() -> Self {
        Self {
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
            flip_x: false,
            flip_y: false,
            bed_width_mm: 0.0,
            bed_height_mm: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuidaPowerOverride {
    pub cut_entry_id: String,
    pub min_power_percent: f64,
}

/// Laser tube that burns a cut entry on a machine with two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuidaTube {
    #[default]
    First,
    Second,
    Both,
}

impl RuidaTube {
    /// Bit mask of the enabled tubes, as the controller expects it.
    const fn mask(self) -> u8 {
        match self {
            Self::First => 1,
            Self::Second => 2,
            Self::Both => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RuidaTubePower {
    /// Absent means "not set": a cut then keeps its power through corners, and
    /// a picture shades down to nothing.
    #[serde(default)]
    pub min_power_percent: Option<f64>,
    pub max_power_percent: f64,
    /// The layer's power for the first tube. A shape that burns with a share of
    /// it gets the same share from the second.
    pub first_max_power_percent: f64,
}

impl RuidaTubePower {
    fn for_part(
        &self,
        first: NativePower,
        operation: &NativeOperation,
    ) -> Result<NativePower, RuidaCompilationError> {
        // Older projects may keep a minimum above the current maximum.
        let minimum = self.min_power_percent.map(|value| {
            if (0.0..=100.0).contains(&value) {
                value.min(self.max_power_percent)
            } else {
                value
            }
        });
        validate_operation_settings(
            operation.speed_mm_min,
            minimum.unwrap_or(0.0),
            self.max_power_percent,
        )?;
        // Grayscale compresses the range above the layer minimum. Binary
        // images scale both ends. Vector minimums stay fixed up to the cap.
        if operation.raster_mode == Some(PowerMode::Grayscale)
            && self.first_max_power_percent > first.min_power_percent
        {
            let share = (first.max_power_percent - first.min_power_percent)
                / (self.first_max_power_percent - first.min_power_percent);
            let low = if first.max_power_percent == 0.0 {
                0.0
            } else {
                minimum.unwrap_or(0.0)
            };
            return Ok(NativePower {
                min_power_percent: low,
                max_power_percent: interpolate_power_percent(share, low, self.max_power_percent),
            });
        }
        let share = if self.first_max_power_percent > 0.0 {
            first.max_power_percent / self.first_max_power_percent
        } else {
            1.0
        };
        let max_power_percent = (self.max_power_percent * share).min(100.0);
        let minimum = if operation.raster_mode == Some(PowerMode::Binary) {
            minimum.map(|value| value * share)
        } else {
            minimum
        };
        let not_set = if operation.raster_axis.is_some() {
            0.0
        } else {
            max_power_percent
        };
        Ok(NativePower {
            min_power_percent: minimum.unwrap_or(not_set).min(max_power_percent),
            max_power_percent,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuidaTubeSetting {
    pub cut_entry_id: String,
    pub tube: RuidaTube,
    /// The second tube's own powers while both burn. Without them it burns
    /// with the powers of the first.
    #[serde(default)]
    pub second_power: Option<RuidaTubePower>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuidaCompilationConfig {
    #[serde(default = "default_magic")]
    pub magic: u8,
    #[serde(default)]
    pub reference_point: RuidaReferencePoint,
    #[serde(default)]
    pub coordinate_transform: RuidaCoordinateTransform,
    #[serde(default)]
    pub air_assist_cut_entry_ids: Vec<String>,
    #[serde(default)]
    pub min_power_overrides: Vec<RuidaPowerOverride>,
    /// Entries that do not burn with the first tube alone.
    #[serde(default)]
    pub tube_settings: Vec<RuidaTubeSetting>,
    /// Measured position of head 2 relative to head 1 in machine coordinates.
    #[serde(default)]
    pub head2_offset_mm: [f64; 2],
}

const fn default_magic() -> u8 {
    DEFAULT_MAGIC
}

impl Default for RuidaCompilationConfig {
    fn default() -> Self {
        Self {
            magic: DEFAULT_MAGIC,
            reference_point: RuidaReferencePoint::MachineZero,
            coordinate_transform: RuidaCoordinateTransform::default(),
            air_assist_cut_entry_ids: Vec::new(),
            min_power_overrides: Vec::new(),
            tube_settings: Vec::new(),
            head2_offset_mm: [0.; 2],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuidaLayerSummary {
    pub part: u8,
    pub layer_id: String,
    pub cut_entry_id: String,
    pub path_count: usize,
    pub point_count: usize,
    #[serde(default)]
    pub raster_scanline_count: usize,
    #[serde(default)]
    pub raster_motion_count: usize,
    pub air_assist: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuidaCompiledJob {
    /// Unswizzled command stream used for command-level diagnostics.
    pub clear_bytes: Vec<u8>,
    /// Swizzled `.rd` file bytes suitable for offline comparison tooling.
    pub rd_file_bytes: Vec<u8>,
    pub clear_file_sum: u64,
    pub bounds_micrometres: [i32; 4],
    pub layers: Vec<RuidaLayerSummary>,
}

impl RuidaCompiledJob {
    /// Write the deterministic swizzled `.rd` artifact to an offline sink.
    /// This method performs no controller discovery, upload, or execution.
    pub fn write_rd(&self, writer: &mut impl Write) -> io::Result<()> {
        writer.write_all(&self.rd_file_bytes)
    }
}

/// Compile the deterministic, zero-output artifact used to exercise Ruida
/// storage transfer without exposing an execution path.
///
/// The artifact is a one-millimetre square at the lower-left of the selected
/// coordinate system, uses zero minimum and maximum power on both laser
/// channels, and leaves air assist disabled. Real-hardware validation still
/// requires a manufacturer-supported emission-inhibited controller state.
pub fn compile_ruida_storage_sentinel(
    config: &RuidaCompilationConfig,
) -> Result<RuidaCompiledJob, RuidaCompilationError> {
    let min = Point2D::new(1.0, 1.0);
    let max = Point2D::new(2.0, 2.0);
    let plan = ExecutionPlan {
        id: Default::default(),
        project_id: Default::default(),
        revision_hash: "ruida-storage-sentinel-v1".to_string(),
        created_at: Default::default(),
        bounds: Bounds::new(min, max),
        total_distance_mm: 4.0,
        estimated_duration_secs: 0.4,
        segments: vec![PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                min,
                Point2D::new(max.x, min.y),
                max,
                Point2D::new(min.x, max.y),
            ],
            closed: true,
            power_percent: 0.0,
            speed_mm_min: 600.0,
            layer_id: "__ruida_storage_sentinel__".to_string(),
            cut_entry_id: "__ruida_storage_sentinel__".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }],
        layer_order: vec!["__ruida_storage_sentinel__".to_string()],
        warnings: Vec::new(),
        failed_entries: Vec::new(),
    };
    compile_ruida_job(&plan, config)
}

#[derive(Debug, Error)]
pub enum RuidaCompilationError {
    #[error("Ruida export refused because one or more operations failed planning")]
    IncompletePlan,
    #[error(transparent)]
    Protocol(#[from] RuidaProtocolError),
    #[error("Ruida job contains no supported geometry")]
    EmptyJob,
    #[error("Ruida v1 compiler does not yet accept {segment} segments")]
    UnsupportedSegment { segment: &'static str },
    #[error("Ruida perforation on/off distances must each be at least one micrometre")]
    PerforationBelowNativeResolution,
    #[error("Ruida perforation expansion exceeds the one-million-motion safety ceiling")]
    PerforationMotionLimit,
    #[error("Ruida job contains more than 256 independently configured operations")]
    TooManyParts,
    #[error("Ruida {field} must be finite and within the supported range")]
    InvalidNumericValue { field: &'static str },
    #[error("Ruida coordinate transform requires a positive {axis} bed dimension when flipping")]
    MissingFlipDimension { axis: &'static str },
    #[error(
        "Ruida job geometry (including raster overscan travel) extends outside the machine bed"
    )]
    OutsideBed,
    #[error("Ruida coordinate is outside the signed 32-bit micrometre range")]
    CoordinateOutOfRange,
    #[error("Ruida clear job stream exceeds the 35-bit file-sum range")]
    FileSumOutOfRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NativePoint {
    x: i32,
    y: i32,
}

#[derive(Debug)]
struct NativeOperation {
    layer_id: String,
    cut_entry_id: String,
    paths: Vec<Vec<NativePoint>>,
    perforation_paths: Vec<Vec<NativePathMotion>>,
    dot_paths: Vec<Vec<NativePoint>>,
    raster_lines: Vec<NativeRasterLine>,
    raster_axis: Option<ScanAxis>,
    raster_mode: Option<PowerMode>,
    is_dot: bool,
    speed_mm_min: f64,
    min_power_percent: f64,
    max_power_percent: f64,
    laser_on_delay_us: i32,
    laser_off_delay_us: i32,
    air_assist: bool,
    burn: bool,
    bounds: NativeBounds,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct NativePower {
    min_power_percent: f64,
    max_power_percent: f64,
}

/// Which tubes burn a part, and with what power the second one does.
#[derive(Debug, Clone, Copy)]
struct NativeTubes {
    choice: RuidaTube,
    first: NativePower,
    second: NativePower,
}

impl NativeTubes {
    fn for_operation(
        operation: &NativeOperation,
        settings: &[RuidaTubeSetting],
    ) -> Result<Self, RuidaCompilationError> {
        let first = NativePower {
            min_power_percent: operation.min_power_percent,
            max_power_percent: operation.max_power_percent,
        };
        let setting = settings
            .iter()
            .find(|setting| setting.cut_entry_id == operation.cut_entry_id);
        let choice = setting.map(|setting| setting.tube).unwrap_or_default();
        let own = setting
            .filter(|_| choice == RuidaTube::Both)
            .and_then(|setting| setting.second_power);
        let second = match own {
            Some(power) => power.for_part(first, operation)?,
            None => first,
        };
        Ok(Self {
            choice,
            first,
            second,
        })
    }

    /// The second tube's power for a shade from 0 to 1.
    fn second_power(&self, shade: f64) -> f64 {
        interpolate_power_percent(
            shade,
            self.second.min_power_percent,
            self.second.max_power_percent,
        )
    }
}

#[derive(Debug, Clone, Copy)]
enum NativePathMotion {
    Move(NativePoint),
    Cut(NativePoint),
}

#[derive(Debug)]
struct NativeRasterLine {
    motions: Vec<NativeRasterMotion>,
}

#[derive(Debug, Clone, Copy)]
enum NativeRasterMotion {
    Move(NativePoint),
    Cut {
        end: NativePoint,
        min_power_percent: f64,
        max_power_percent: f64,
        /// Where the two powers lie in the power range, from 0 to 1.
        min_shade: f64,
        max_shade: f64,
    },
}

#[derive(Debug, Clone, Copy)]
struct NativeBounds {
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
}

impl NativeBounds {
    fn from_points(points: &[NativePoint]) -> Self {
        let first = points[0];
        points.iter().skip(1).fold(
            Self {
                min_x: first.x,
                min_y: first.y,
                max_x: first.x,
                max_y: first.y,
            },
            |mut bounds, point| {
                bounds.min_x = bounds.min_x.min(point.x);
                bounds.min_y = bounds.min_y.min(point.y);
                bounds.max_x = bounds.max_x.max(point.x);
                bounds.max_y = bounds.max_y.max(point.y);
                bounds
            },
        )
    }

    fn include(self, other: Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    fn from_raster_lines(lines: &[NativeRasterLine]) -> Option<Self> {
        let mut points = lines.iter().flat_map(|line| {
            line.motions.iter().map(|motion| match motion {
                NativeRasterMotion::Move(point) => *point,
                NativeRasterMotion::Cut { end, .. } => *end,
            })
        });
        let first = points.next()?;
        Some(points.fold(
            Self {
                min_x: first.x,
                min_y: first.y,
                max_x: first.x,
                max_y: first.y,
            },
            |mut bounds, point| {
                bounds.min_x = bounds.min_x.min(point.x);
                bounds.min_y = bounds.min_y.min(point.y);
                bounds.max_x = bounds.max_x.max(point.x);
                bounds.max_y = bounds.max_y.max(point.y);
                bounds
            },
        ))
    }

    fn from_path_motions(motions: &[NativePathMotion]) -> Option<Self> {
        let mut points = motions.iter().map(|motion| match motion {
            NativePathMotion::Move(point) | NativePathMotion::Cut(point) => *point,
        });
        let first = points.next()?;
        Some(points.fold(
            Self {
                min_x: first.x,
                min_y: first.y,
                max_x: first.x,
                max_y: first.y,
            },
            |mut bounds, point| {
                bounds.min_x = bounds.min_x.min(point.x);
                bounds.min_y = bounds.min_y.min(point.y);
                bounds.max_x = bounds.max_x.max(point.x);
                bounds.max_y = bounds.max_y.max(point.y);
                bounds
            },
        ))
    }
}

pub fn compile_ruida_job(
    plan: &ExecutionPlan,
    config: &RuidaCompilationConfig,
) -> Result<RuidaCompiledJob, RuidaCompilationError> {
    if !plan.failed_entries.is_empty() {
        return Err(RuidaCompilationError::IncompletePlan);
    }
    if plan.requires_z_or_depth_passes() {
        return Err(RuidaCompilationError::UnsupportedSegment {
            segment: "Z stepping or 3D Sliced",
        });
    }
    validate_transform(&config.coordinate_transform)?;
    let air_assist: HashSet<&str> = config
        .air_assist_cut_entry_ids
        .iter()
        .map(String::as_str)
        .collect();
    let minimum_power: HashMap<&str, f64> = config
        .min_power_overrides
        .iter()
        .map(|entry| (entry.cut_entry_id.as_str(), entry.min_power_percent))
        .collect();
    // The minimum belongs to the layer. A shape turned down below it burns at
    // its own power.
    let minimum_for = |cut_entry_id: &str, power_percent: f64| match minimum_power.get(cut_entry_id)
    {
        Some(minimum) if (0.0..=100.0).contains(minimum) => minimum.min(power_percent),
        Some(minimum) => *minimum,
        None => power_percent,
    };
    let enforce_origin_bounds = config.reference_point == RuidaReferencePoint::MachineZero;
    let mut operations = Vec::new();
    let offset = if config.tube_settings.iter().any(|setting| setting.tube == RuidaTube::Second
        && plan.segments.iter().any(|segment| matches!(segment,
            PlanSegment::Vector {cut_entry_id,..} | PlanSegment::Raster {cut_entry_id,..} | PlanSegment::Dot {cut_entry_id,..}
            if *cut_entry_id == setting.cut_entry_id))) {
        let [ox, oy] = config.head2_offset_mm;
        [millimetres_to_micrometres(ox)?, millimetres_to_micrometres(oy)?]
    } else {
        [0, 0]
    };
    let mut shifted = config.coordinate_transform.clone();
    // Subtract after the axis flips. Use the exact displacement encoded in
    // the file for every path, including raster overscan and perforations.
    shifted.offset_x_mm -= f64::from(offset[0]) / 1000.;
    shifted.offset_y_mm -= f64::from(offset[1]) / 1000.;
    let transform_for = |id: &str| {
        if offset != [0, 0]
            && config
                .tube_settings
                .iter()
                .find(|v| v.cut_entry_id == id)
                .is_some_and(|v| v.tube == RuidaTube::Second)
        {
            &shifted
        } else {
            &config.coordinate_transform
        }
    };

    for segment in &plan.segments {
        match segment {
            PlanSegment::Travel { .. } => {}
            PlanSegment::Vector {
                polyline,
                closed,
                power_percent,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                perforation_enabled,
                perforation_on_ms,
                perforation_off_ms,
                wait,
                ..
            } => {
                if polyline.len() < 2 {
                    continue;
                }
                let mut emission_polyline = polyline.clone();
                if *closed && emission_polyline.last() != emission_polyline.first() {
                    emission_polyline.push(emission_polyline[0]);
                }
                let min_power = minimum_for(cut_entry_id, *power_percent);
                if *perforation_enabled {
                    let motions = compile_perforation_path(
                        &emission_polyline,
                        *speed_mm_min,
                        *perforation_on_ms,
                        *perforation_off_ms,
                        transform_for(cut_entry_id),
                        enforce_origin_bounds,
                    )?;
                    add_perforation_operation(
                        &mut operations,
                        layer_id.clone(),
                        cut_entry_id.clone(),
                        motions,
                        *speed_mm_min,
                        min_power,
                        *power_percent,
                        wait.start_pause_ms,
                        wait.end_pause_ms,
                        air_assist.contains(cut_entry_id.as_str()),
                    )?;
                } else {
                    add_operation(
                        &mut operations,
                        layer_id.clone(),
                        cut_entry_id.clone(),
                        transform_points(
                            &emission_polyline,
                            transform_for(cut_entry_id),
                            enforce_origin_bounds,
                        )?,
                        *speed_mm_min,
                        min_power,
                        *power_percent,
                        wait.start_pause_ms,
                        wait.end_pause_ms,
                        air_assist.contains(cut_entry_id.as_str()),
                    )?;
                }
            }
            PlanSegment::Dot {
                points,
                dot_time_ms,
                power_percent,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                ..
            } => {
                if points.is_empty() {
                    continue;
                }
                if !dot_time_ms.is_finite() || *dot_time_ms <= 0.0 || *dot_time_ms > 5_000.0 {
                    return Err(RuidaCompilationError::InvalidNumericValue { field: "dot time" });
                }
                let laser_on_delay_us =
                    ((*dot_time_ms * 1_000.0).round() as i32).clamp(1, 5_000_000);
                let min_power = minimum_for(cut_entry_id, *power_percent);
                add_dot_operation(
                    &mut operations,
                    layer_id.clone(),
                    cut_entry_id.clone(),
                    transform_points(points, transform_for(cut_entry_id), enforce_origin_bounds)?,
                    *speed_mm_min,
                    min_power,
                    *power_percent,
                    laser_on_delay_us,
                    air_assist.contains(cut_entry_id.as_str()),
                )?;
            }
            PlanSegment::Frame {
                path,
                power_percent,
                speed_mm_min,
            } => {
                if path.len() < 2 {
                    continue;
                }
                let mut points =
                    transform_points(path, &config.coordinate_transform, enforce_origin_bounds)?;
                if *power_percent == 0.0 {
                    points = compact_frame_path(points);
                    if points.len() == 1 {
                        // A point-sized frame still requests a move to that point.
                        points.push(points[0]);
                    }
                }
                add_operation(
                    &mut operations,
                    "__frame__".to_string(),
                    "__frame__".to_string(),
                    points,
                    *speed_mm_min,
                    *power_percent,
                    *power_percent,
                    0,
                    0,
                    false,
                )?;
            }
            PlanSegment::Raster {
                scanlines,
                line_interval_mm,
                power_mode,
                speed_mm_min,
                layer_id,
                cut_entry_id,
                scan_angle_deg,
                scan_origin,
                overscan_mm,
                scan_axis,
                power_max_percent,
                power_min_percent,
                ramp_length_mm,
                ..
            } => {
                let raster_lines = compile_raster_lines(
                    scanlines,
                    *line_interval_mm,
                    *power_mode,
                    *scan_angle_deg,
                    *scan_origin,
                    *scan_axis,
                    *overscan_mm,
                    *ramp_length_mm,
                    *power_min_percent,
                    *power_max_percent,
                    transform_for(cut_entry_id),
                    enforce_origin_bounds,
                )?;
                if raster_lines.is_empty() {
                    continue;
                }
                add_raster_operation(
                    &mut operations,
                    layer_id.clone(),
                    cut_entry_id.clone(),
                    raster_lines,
                    *scan_axis,
                    *power_mode,
                    *speed_mm_min,
                    *power_min_percent,
                    *power_max_percent,
                    air_assist.contains(cut_entry_id.as_str()),
                )?;
            }
            PlanSegment::GalvoPath { .. } => {
                return Err(RuidaCompilationError::UnsupportedSegment {
                    segment: "galvo path",
                });
            }
            PlanSegment::OffsetFill { .. } => {
                return Err(RuidaCompilationError::UnsupportedSegment {
                    segment: "unresolved offset-fill",
                });
            }
        }
    }

    if operations.is_empty() {
        return Err(RuidaCompilationError::EmptyJob);
    }
    if operations.len() > 256 {
        return Err(RuidaCompilationError::TooManyParts);
    }

    let tubes = operations
        .iter()
        .map(|operation| NativeTubes::for_operation(operation, &config.tube_settings))
        .collect::<Result<Vec<_>, _>>()?;
    let offset = if tubes.iter().any(|v| v.choice == RuidaTube::Second) {
        offset
    } else {
        [0, 0]
    };
    // The registration rectangle must stay with the artwork in relative
    // modes. Independently check the union of carriage and spot positions
    // across *all* layers, including scan overshoot, in integer machine units.
    let mut job_bounds = operations[0].bounds;
    let mut artwork = None::<NativeBounds>;
    for (op, tube) in operations.iter().zip(&tubes) {
        job_bounds = job_bounds.include(op.bounds);
        let mut spot = op.bounds;
        if tube.choice == RuidaTube::Second {
            for (edge, delta) in [
                (&mut spot.min_x, offset[0]),
                (&mut spot.max_x, offset[0]),
                (&mut spot.min_y, offset[1]),
                (&mut spot.max_y, offset[1]),
            ] {
                *edge = edge
                    .checked_add(delta)
                    .ok_or(RuidaCompilationError::CoordinateOutOfRange)?;
            }
        }
        artwork = Some(artwork.map_or(spot, |b| b.include(spot)));
    }
    let artwork = artwork.unwrap_or(job_bounds);
    let total = job_bounds.include(artwork);
    let bed = &config.coordinate_transform;
    for (min, max, size) in [
        (total.min_x, total.max_x, bed.bed_width_mm),
        (total.min_y, total.max_y, bed.bed_height_mm),
    ] {
        let span = (size * 1000.).round() as i64;
        if size > 0.
            && (i64::from(max) - i64::from(min) > span
                || (enforce_origin_bounds && (min < 0 || i64::from(max) > span)))
        {
            return Err(RuidaCompilationError::OutsideBed);
        }
    }
    let mut builder = JobBuilder::default();
    write_header(
        &mut builder,
        &operations,
        &tubes,
        if enforce_origin_bounds {
            job_bounds
        } else {
            artwork
        },
        config.reference_point,
        offset,
    )?;
    for (index, (operation, tubes)) in operations.iter().zip(&tubes).enumerate() {
        write_operation(
            &mut builder,
            index as u8,
            operation,
            tubes,
            offset != [0, 0] && tubes.choice == RuidaTube::Second,
        )?;
        write_layer_end(&mut builder);
    }
    let clear_file_sum = builder
        .bytes
        .iter()
        .try_fold(0_u64, |sum, byte| sum.checked_add(u64::from(*byte)))
        .and_then(|sum| sum.checked_add(u64::from(END_OF_FILE[0])))
        .ok_or(RuidaCompilationError::FileSumOutOfRange)?;
    if clear_file_sum > 0x07_FFFF_FFFF {
        return Err(RuidaCompilationError::FileSumOutOfRange);
    }
    builder.push(SET_FILE_SUM);
    builder.push(&encode_u35(clear_file_sum)?);
    builder.push(END_OF_FILE);

    let clear_bytes = builder.bytes;
    let rd_file_bytes = RuidaCodec::new(config.magic).swizzle(&clear_bytes);
    let layers = operations
        .iter()
        .enumerate()
        .map(|(index, operation)| RuidaLayerSummary {
            part: index as u8,
            layer_id: operation.layer_id.clone(),
            cut_entry_id: operation.cut_entry_id.clone(),
            path_count: operation.paths.len()
                + operation.perforation_paths.len()
                + operation.dot_paths.len(),
            point_count: operation.paths.iter().map(Vec::len).sum::<usize>()
                + operation
                    .perforation_paths
                    .iter()
                    .map(Vec::len)
                    .sum::<usize>()
                + operation.dot_paths.iter().map(Vec::len).sum::<usize>(),
            raster_scanline_count: operation.raster_lines.len(),
            raster_motion_count: operation
                .raster_lines
                .iter()
                .map(|line| line.motions.len())
                .sum(),
            air_assist: operation.air_assist,
        })
        .collect();
    Ok(RuidaCompiledJob {
        clear_bytes,
        rd_file_bytes,
        clear_file_sum,
        bounds_micrometres: [
            job_bounds.min_x,
            job_bounds.min_y,
            job_bounds.max_x,
            job_bounds.max_y,
        ],
        layers,
    })
}

fn validate_transform(transform: &RuidaCoordinateTransform) -> Result<(), RuidaCompilationError> {
    for (field, value) in [
        ("X offset", transform.offset_x_mm),
        ("Y offset", transform.offset_y_mm),
        ("bed width", transform.bed_width_mm),
        ("bed height", transform.bed_height_mm),
    ] {
        if !value.is_finite() {
            return Err(RuidaCompilationError::InvalidNumericValue { field });
        }
    }
    if transform.flip_x && transform.bed_width_mm <= 0.0 {
        return Err(RuidaCompilationError::MissingFlipDimension { axis: "X" });
    }
    if transform.flip_y && transform.bed_height_mm <= 0.0 {
        return Err(RuidaCompilationError::MissingFlipDimension { axis: "Y" });
    }
    Ok(())
}

/// Eliminate redundant stops on laser-off frames after conversion to controller
/// units. Preserve corners, reversals, the approach point and the return leg.
fn compact_frame_path(points: Vec<NativePoint>) -> Vec<NativePoint> {
    let mut path: Vec<NativePoint> = Vec::with_capacity(points.len());
    for c in points {
        if path.last() == Some(&c) {
            continue;
        }
        if let [.., a, b] = path.as_slice() {
            let dx = i128::from(b.x) - i128::from(a.x);
            let dy = i128::from(b.y) - i128::from(a.y);
            let ex = i128::from(c.x) - i128::from(b.x);
            let ey = i128::from(c.y) - i128::from(b.y);
            if dx * ey == dy * ex && dx * ex + dy * ey > 0 {
                path.pop();
            }
        }
        path.push(c);
    }
    path
}

fn transform_points(
    points: &[Point2D],
    transform: &RuidaCoordinateTransform,
    enforce_origin_bounds: bool,
) -> Result<Vec<NativePoint>, RuidaCompilationError> {
    points
        .iter()
        .map(|point| transform_point(*point, transform, enforce_origin_bounds))
        .collect()
}

fn transform_point(
    point: Point2D,
    transform: &RuidaCoordinateTransform,
    enforce_origin_bounds: bool,
) -> Result<NativePoint, RuidaCompilationError> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return Err(RuidaCompilationError::InvalidNumericValue {
            field: "coordinate",
        });
    }
    let x = if transform.flip_x {
        transform.bed_width_mm - point.x
    } else {
        point.x
    } + transform.offset_x_mm;
    let y = if transform.flip_y {
        transform.bed_height_mm - point.y
    } else {
        point.y
    } + transform.offset_y_mm;
    // Fail closed on any commanded position outside a known bed in absolute
    // (machine-zero) mode — including raster overscan travel. Relative modes
    // (User Origin / Current Position) allow signed offsets around (0, 0) and
    // enforce the overall job span against the bed dimensions instead.
    if enforce_origin_bounds
        && ((transform.bed_width_mm > 0.0 && (x < 0.0 || x > transform.bed_width_mm))
            || (transform.bed_height_mm > 0.0 && (y < 0.0 || y > transform.bed_height_mm)))
    {
        return Err(RuidaCompilationError::OutsideBed);
    }
    Ok(NativePoint {
        x: millimetres_to_micrometres(x)?,
        y: millimetres_to_micrometres(y)?,
    })
}

fn millimetres_to_micrometres(value: f64) -> Result<i32, RuidaCompilationError> {
    let value = value * 1_000.0;
    if !value.is_finite() || value < f64::from(i32::MIN) || value > f64::from(i32::MAX) {
        return Err(RuidaCompilationError::CoordinateOutOfRange);
    }
    Ok(value.round() as i32)
}

#[allow(clippy::too_many_arguments)]
fn add_operation(
    operations: &mut Vec<NativeOperation>,
    layer_id: String,
    cut_entry_id: String,
    points: Vec<NativePoint>,
    speed_mm_min: f64,
    min_power_percent: f64,
    max_power_percent: f64,
    start_pause_ms: u32,
    end_pause_ms: u32,
    air_assist: bool,
) -> Result<(), RuidaCompilationError> {
    validate_operation_settings(speed_mm_min, min_power_percent, max_power_percent)?;
    validate_laser_delays(start_pause_ms, end_pause_ms)?;
    let laser_on_delay_us = (start_pause_ms as i32) * 1_000;
    let laser_off_delay_us = (end_pause_ms as i32) * 1_000;
    let path_bounds = NativeBounds::from_points(&points);
    let burn = max_power_percent > 0.0;
    if let Some(operation) = operations.last_mut().filter(|operation| {
        operation.layer_id == layer_id
            && operation.cut_entry_id == cut_entry_id
            && operation.speed_mm_min.to_bits() == speed_mm_min.to_bits()
            && operation.min_power_percent.to_bits() == min_power_percent.to_bits()
            && operation.max_power_percent.to_bits() == max_power_percent.to_bits()
            && operation.laser_on_delay_us == laser_on_delay_us
            && operation.laser_off_delay_us == laser_off_delay_us
            && operation.air_assist == air_assist
            && operation.burn == burn
            && operation.raster_axis.is_none()
            && !operation.is_dot
    }) {
        operation.bounds = operation.bounds.include(path_bounds);
        operation.paths.push(points);
    } else {
        operations.push(NativeOperation {
            layer_id,
            cut_entry_id,
            bounds: path_bounds,
            burn,
            paths: vec![points],
            perforation_paths: Vec::new(),
            dot_paths: Vec::new(),
            raster_lines: Vec::new(),
            raster_axis: None,
            raster_mode: None,
            is_dot: false,
            speed_mm_min,
            min_power_percent,
            max_power_percent,
            laser_on_delay_us,
            laser_off_delay_us,
            air_assist,
        });
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn add_dot_operation(
    operations: &mut Vec<NativeOperation>,
    layer_id: String,
    cut_entry_id: String,
    points: Vec<NativePoint>,
    speed_mm_min: f64,
    min_power_percent: f64,
    max_power_percent: f64,
    laser_on_delay_us: i32,
    air_assist: bool,
) -> Result<(), RuidaCompilationError> {
    validate_operation_settings(speed_mm_min, min_power_percent, max_power_percent)?;
    let path_bounds = NativeBounds::from_points(&points);
    let burn = max_power_percent > 0.0;
    if let Some(operation) = operations.last_mut().filter(|operation| {
        operation.layer_id == layer_id
            && operation.cut_entry_id == cut_entry_id
            && operation.speed_mm_min.to_bits() == speed_mm_min.to_bits()
            && operation.min_power_percent.to_bits() == min_power_percent.to_bits()
            && operation.max_power_percent.to_bits() == max_power_percent.to_bits()
            && operation.laser_on_delay_us == laser_on_delay_us
            && operation.laser_off_delay_us == 0
            && operation.air_assist == air_assist
            && operation.burn == burn
            && operation.raster_axis.is_none()
            && operation.is_dot
    }) {
        operation.bounds = operation.bounds.include(path_bounds);
        operation.dot_paths.push(points);
    } else {
        operations.push(NativeOperation {
            layer_id,
            cut_entry_id,
            bounds: path_bounds,
            burn,
            paths: Vec::new(),
            perforation_paths: Vec::new(),
            dot_paths: vec![points],
            raster_lines: Vec::new(),
            raster_axis: None,
            raster_mode: None,
            is_dot: true,
            speed_mm_min,
            min_power_percent,
            max_power_percent,
            laser_on_delay_us,
            laser_off_delay_us: 0,
            air_assist,
        });
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn add_perforation_operation(
    operations: &mut Vec<NativeOperation>,
    layer_id: String,
    cut_entry_id: String,
    motions: Vec<NativePathMotion>,
    speed_mm_min: f64,
    min_power_percent: f64,
    max_power_percent: f64,
    start_pause_ms: u32,
    end_pause_ms: u32,
    air_assist: bool,
) -> Result<(), RuidaCompilationError> {
    validate_operation_settings(speed_mm_min, min_power_percent, max_power_percent)?;
    validate_laser_delays(start_pause_ms, end_pause_ms)?;
    let laser_on_delay_us = (start_pause_ms as i32) * 1_000;
    let laser_off_delay_us = (end_pause_ms as i32) * 1_000;
    let path_bounds =
        NativeBounds::from_path_motions(&motions).ok_or(RuidaCompilationError::EmptyJob)?;
    let burn = max_power_percent > 0.0;
    if let Some(operation) = operations.last_mut().filter(|operation| {
        operation.layer_id == layer_id
            && operation.cut_entry_id == cut_entry_id
            && operation.speed_mm_min.to_bits() == speed_mm_min.to_bits()
            && operation.min_power_percent.to_bits() == min_power_percent.to_bits()
            && operation.max_power_percent.to_bits() == max_power_percent.to_bits()
            && operation.laser_on_delay_us == laser_on_delay_us
            && operation.laser_off_delay_us == laser_off_delay_us
            && operation.air_assist == air_assist
            && operation.burn == burn
            && operation.raster_axis.is_none()
            && !operation.is_dot
    }) {
        operation.bounds = operation.bounds.include(path_bounds);
        operation.perforation_paths.push(motions);
    } else {
        operations.push(NativeOperation {
            layer_id,
            cut_entry_id,
            paths: Vec::new(),
            perforation_paths: vec![motions],
            dot_paths: Vec::new(),
            raster_lines: Vec::new(),
            raster_axis: None,
            raster_mode: None,
            is_dot: false,
            speed_mm_min,
            min_power_percent,
            max_power_percent,
            laser_on_delay_us,
            laser_off_delay_us,
            air_assist,
            burn,
            bounds: path_bounds,
        });
    }
    Ok(())
}

fn validate_laser_delays(
    start_pause_ms: u32,
    end_pause_ms: u32,
) -> Result<(), RuidaCompilationError> {
    if start_pause_ms > 5_000 {
        return Err(RuidaCompilationError::InvalidNumericValue {
            field: "laser on delay",
        });
    }
    if end_pause_ms > 5_000 {
        return Err(RuidaCompilationError::InvalidNumericValue {
            field: "laser off delay",
        });
    }
    Ok(())
}

fn compile_perforation_path(
    points: &[Point2D],
    speed_mm_min: f64,
    on_ms: f64,
    off_ms: f64,
    transform: &RuidaCoordinateTransform,
    enforce_origin_bounds: bool,
) -> Result<Vec<NativePathMotion>, RuidaCompilationError> {
    if !speed_mm_min.is_finite() || speed_mm_min <= 0.0 {
        return Err(RuidaCompilationError::InvalidNumericValue { field: "speed" });
    }
    for (field, value) in [
        ("perforation on time", on_ms),
        ("perforation off time", off_ms),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(RuidaCompilationError::InvalidNumericValue { field });
        }
    }
    let on_distance = speed_mm_min / 60_000.0 * on_ms;
    let off_distance = speed_mm_min / 60_000.0 * off_ms;
    if on_distance < MIN_NATIVE_PERFORATION_DISTANCE_MM
        || off_distance < MIN_NATIVE_PERFORATION_DISTANCE_MM
    {
        return Err(RuidaCompilationError::PerforationBelowNativeResolution);
    }

    let mut motions = vec![NativePathMotion::Move(transform_point(
        points[0],
        transform,
        enforce_origin_bounds,
    )?)];
    let mut in_on_phase = true;
    let mut remaining = on_distance;
    for pair in points.windows(2) {
        let start = pair[0];
        let end = pair[1];
        if !start.x.is_finite() || !start.y.is_finite() || !end.x.is_finite() || !end.y.is_finite()
        {
            return Err(RuidaCompilationError::InvalidNumericValue {
                field: "coordinate",
            });
        }
        let dx = end.x - start.x;
        let dy = end.y - start.y;
        let segment_length = dx.hypot(dy);
        if segment_length < 1e-9 {
            continue;
        }
        let ux = dx / segment_length;
        let uy = dy / segment_length;
        let mut travelled = 0.0;
        while travelled < segment_length - 1e-9 {
            let advance = (segment_length - travelled).min(remaining);
            travelled += advance;
            remaining -= advance;
            let native = transform_point(
                Point2D::new(start.x + ux * travelled, start.y + uy * travelled),
                transform,
                enforce_origin_bounds,
            )?;
            motions.push(if in_on_phase {
                NativePathMotion::Cut(native)
            } else {
                NativePathMotion::Move(native)
            });
            if motions.len() > MAX_PERFORATION_MOTIONS {
                return Err(RuidaCompilationError::PerforationMotionLimit);
            }
            if remaining < 1e-9 {
                in_on_phase = !in_on_phase;
                remaining = if in_on_phase {
                    on_distance
                } else {
                    off_distance
                };
            }
        }
    }
    Ok(motions)
}

#[allow(clippy::too_many_arguments)]
fn add_raster_operation(
    operations: &mut Vec<NativeOperation>,
    layer_id: String,
    cut_entry_id: String,
    raster_lines: Vec<NativeRasterLine>,
    raster_axis: ScanAxis,
    raster_mode: PowerMode,
    speed_mm_min: f64,
    min_power_percent: f64,
    max_power_percent: f64,
    air_assist: bool,
) -> Result<(), RuidaCompilationError> {
    validate_operation_settings(speed_mm_min, min_power_percent, max_power_percent)?;
    let raster_bounds =
        NativeBounds::from_raster_lines(&raster_lines).ok_or(RuidaCompilationError::EmptyJob)?;
    let burn = max_power_percent > 0.0;
    if let Some(operation) = operations.last_mut().filter(|operation| {
        operation.layer_id == layer_id
            && operation.cut_entry_id == cut_entry_id
            && operation.speed_mm_min.to_bits() == speed_mm_min.to_bits()
            && operation.min_power_percent.to_bits() == min_power_percent.to_bits()
            && operation.max_power_percent.to_bits() == max_power_percent.to_bits()
            && operation.air_assist == air_assist
            && operation.burn == burn
            && operation.raster_axis == Some(raster_axis)
            && operation.raster_mode == Some(raster_mode)
    }) {
        operation.bounds = operation.bounds.include(raster_bounds);
        operation.raster_lines.extend(raster_lines);
    } else {
        operations.push(NativeOperation {
            layer_id,
            cut_entry_id,
            paths: Vec::new(),
            perforation_paths: Vec::new(),
            dot_paths: Vec::new(),
            raster_lines,
            raster_axis: Some(raster_axis),
            raster_mode: Some(raster_mode),
            is_dot: false,
            speed_mm_min,
            min_power_percent,
            max_power_percent,
            laser_on_delay_us: 0,
            laser_off_delay_us: 0,
            air_assist,
            burn,
            bounds: raster_bounds,
        });
    }
    Ok(())
}

fn validate_operation_settings(
    speed_mm_min: f64,
    min_power_percent: f64,
    max_power_percent: f64,
) -> Result<(), RuidaCompilationError> {
    if !speed_mm_min.is_finite() || speed_mm_min <= 0.0 {
        return Err(RuidaCompilationError::InvalidNumericValue { field: "speed" });
    }
    for (field, power) in [
        ("minimum power", min_power_percent),
        ("maximum power", max_power_percent),
    ] {
        if !power.is_finite() || !(0.0..=100.0).contains(&power) {
            return Err(RuidaCompilationError::InvalidNumericValue { field });
        }
    }
    if min_power_percent > max_power_percent {
        return Err(RuidaCompilationError::InvalidNumericValue {
            field: "minimum power above maximum power",
        });
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn compile_raster_lines(
    scanlines: &[Scanline],
    line_interval_mm: f64,
    power_mode: PowerMode,
    scan_angle_deg: f64,
    scan_origin: Point2D,
    scan_axis: ScanAxis,
    overscan_mm: f64,
    ramp_length_mm: f64,
    min_power_percent: f64,
    max_power_percent: f64,
    transform: &RuidaCoordinateTransform,
    enforce_origin_bounds: bool,
) -> Result<Vec<NativeRasterLine>, RuidaCompilationError> {
    validate_operation_settings(1.0, min_power_percent, max_power_percent)?;
    for (field, value) in [
        ("raster line interval", line_interval_mm),
        ("raster scan angle", scan_angle_deg),
        ("raster scan origin X", scan_origin.x),
        ("raster scan origin Y", scan_origin.y),
        ("raster overscan", overscan_mm),
        ("raster ramp length", ramp_length_mm),
    ] {
        if !value.is_finite() {
            return Err(RuidaCompilationError::InvalidNumericValue { field });
        }
    }
    if line_interval_mm <= 0.0 {
        return Err(RuidaCompilationError::InvalidNumericValue {
            field: "raster line interval",
        });
    }
    if overscan_mm < 0.0 {
        return Err(RuidaCompilationError::InvalidNumericValue {
            field: "raster overscan",
        });
    }
    if ramp_length_mm < 0.0 {
        return Err(RuidaCompilationError::InvalidNumericValue {
            field: "raster ramp length",
        });
    }

    let orthogonal = is_orthogonal_scan_angle(scan_angle_deg);
    let (cos_a, sin_a) = if orthogonal {
        (1.0, 0.0)
    } else {
        let radians = scan_angle_deg.to_radians();
        (radians.cos(), radians.sin())
    };
    let to_native = |run_pos: f64, cross_pos: f64| {
        let point = if orthogonal {
            match scan_axis {
                ScanAxis::Horizontal => Point2D::new(run_pos, cross_pos),
                ScanAxis::Vertical => Point2D::new(cross_pos, run_pos),
            }
        } else {
            Point2D::new(
                scan_origin.x + run_pos * cos_a - cross_pos * sin_a,
                scan_origin.y + run_pos * sin_a + cross_pos * cos_a,
            )
        };
        transform_point(point, transform, enforce_origin_bounds)
    };

    let mut compiled = Vec::new();
    for scanline in scanlines {
        if !scanline.y_mm.is_finite() {
            return Err(RuidaCompilationError::InvalidNumericValue {
                field: "raster scanline coordinate",
            });
        }
        let is_ltr = matches!(scanline.direction, ScanDirection::LeftToRight);
        let direction = if is_ltr { 1.0 } else { -1.0 };
        let mut runs: Vec<_> = scanline.runs.iter().collect();
        for run in &runs {
            if !run.start_x_mm.is_finite() || !run.end_x_mm.is_finite() {
                return Err(RuidaCompilationError::InvalidNumericValue {
                    field: "raster run coordinate",
                });
            }
        }
        runs.retain(|run| (run.start_x_mm - run.end_x_mm).abs() > 1e-9);
        if runs.is_empty() {
            continue;
        }
        runs.sort_by(|a, b| {
            let a_min = a.start_x_mm.min(a.end_x_mm);
            let b_min = b.start_x_mm.min(b.end_x_mm);
            if is_ltr {
                a_min.total_cmp(&b_min)
            } else {
                b_min.total_cmp(&a_min)
            }
        });
        let directed_bounds = |run: &beambench_planner::ScanRun| {
            let min = run.start_x_mm.min(run.end_x_mm);
            let max = run.start_x_mm.max(run.end_x_mm);
            if is_ltr { (min, max) } else { (max, min) }
        };
        let (row_start, _) = directed_bounds(&runs[0]);
        let (_, row_end) = directed_bounds(&runs[runs.len() - 1]);
        let overscan_start = row_start - direction * overscan_mm;
        let overscan_end = row_end + direction * overscan_mm;
        let mut motions = Vec::new();
        if overscan_mm > 0.0 {
            motions.push(NativeRasterMotion::Move(to_native(
                overscan_start,
                scanline.y_mm,
            )?));
        }
        motions.push(NativeRasterMotion::Move(to_native(
            row_start,
            scanline.y_mm,
        )?));

        let mut current_pos = row_start;
        for run in runs {
            let (run_start, run_end) = directed_bounds(&run);
            if (run_start - current_pos).abs() > 1e-9 {
                motions.push(NativeRasterMotion::Move(to_native(
                    run_start,
                    scanline.y_mm,
                )?));
            }
            match power_mode {
                PowerMode::Binary => {
                    for segment in beambench_planner::ramp::expand_threshold_run(
                        run_start,
                        run_end,
                        ramp_length_mm,
                    ) {
                        let ramped = ramp_length_mm > 0.0;
                        let (min_power, max_power) = if ramped {
                            let power = interpolate_power_percent(
                                segment.power_fraction,
                                min_power_percent,
                                max_power_percent,
                            );
                            (power, power)
                        } else {
                            (min_power_percent, max_power_percent)
                        };
                        push_raster_cut(
                            &mut motions,
                            to_native(segment.end_x_mm, scanline.y_mm)?,
                            (min_power, max_power),
                            if ramped {
                                (segment.power_fraction, segment.power_fraction)
                            } else {
                                (0.0, 1.0)
                            },
                        );
                    }
                }
                PowerMode::Grayscale if run.power_values.is_empty() => {
                    push_raster_cut(
                        &mut motions,
                        to_native(run_end, scanline.y_mm)?,
                        (max_power_percent, max_power_percent),
                        (1.0, 1.0),
                    );
                }
                PowerMode::Grayscale => {
                    let mut powers = run.power_values.clone();
                    if !is_ltr {
                        powers.reverse();
                    }
                    let pixel_width = (run_end - run_start) / powers.len() as f64;
                    let mut group_power = powers[0];
                    for index in 1..=powers.len() {
                        if index == powers.len() || powers[index] != group_power {
                            let end_pos = run_start + index as f64 * pixel_width;
                            let shade = f64::from(group_power) / 255.0;
                            let power = interpolate_power_percent(
                                shade,
                                min_power_percent,
                                max_power_percent,
                            );
                            push_raster_cut(
                                &mut motions,
                                to_native(end_pos, scanline.y_mm)?,
                                (power, power),
                                (shade, shade),
                            );
                            if index < powers.len() {
                                group_power = powers[index];
                            }
                        }
                    }
                }
            }
            current_pos = run_end;
        }
        if overscan_mm > 0.0 {
            motions.push(NativeRasterMotion::Move(to_native(
                overscan_end,
                scanline.y_mm,
            )?));
        }
        compiled.push(NativeRasterLine { motions });
    }
    Ok(compiled)
}

fn is_orthogonal_scan_angle(angle_deg: f64) -> bool {
    let angle = angle_deg.abs();
    angle < 0.5
        || (angle - 90.0).abs() < 0.5
        || (angle - 180.0).abs() < 0.5
        || (angle - 270.0).abs() < 0.5
        || (angle - 360.0).abs() < 0.5
}

fn interpolate_power_percent(fraction: f64, min_power: f64, max_power: f64) -> f64 {
    if min_power >= max_power {
        max_power
    } else {
        min_power + fraction.clamp(0.0, 1.0) * (max_power - min_power)
    }
}

fn push_raster_cut(
    motions: &mut Vec<NativeRasterMotion>,
    end: NativePoint,
    (min_power_percent, max_power_percent): (f64, f64),
    (min_shade, max_shade): (f64, f64),
) {
    if max_power_percent > 0.0 {
        motions.push(NativeRasterMotion::Cut {
            end,
            min_power_percent,
            max_power_percent,
            min_shade,
            max_shade,
        });
    } else {
        motions.push(NativeRasterMotion::Move(end));
    }
}

#[derive(Default)]
struct JobBuilder {
    bytes: Vec<u8>,
}

impl JobBuilder {
    fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    fn push_point(&mut self, point: NativePoint) {
        self.push(&encode_i32(point.x));
        self.push(&encode_i32(point.y));
    }
}

fn write_header(
    builder: &mut JobBuilder,
    operations: &[NativeOperation],
    tubes: &[NativeTubes],
    bounds: NativeBounds,
    reference_point: RuidaReferencePoint,
    offset: [i32; 2],
) -> Result<(), RuidaCompilationError> {
    builder.push(match reference_point {
        RuidaReferencePoint::MachineZero => REF_POINT_MACHINE_ZERO,
        RuidaReferencePoint::UserOrigin => REF_POINT_USER_ORIGIN,
        RuidaReferencePoint::CurrentPosition => REF_POINT_CURRENT_POSITION,
    });
    builder.push(SET_ABSOLUTE);
    builder.push(REF_POINT_SET);
    builder.push(ENABLE_BLOCK_CUTTING);
    builder.push(&[0]);
    builder.push(START_PROCESS);
    builder.push(FEED_REPEAT);
    builder.push(&encode_i32(0));
    builder.push(&encode_i32(0));
    builder.push(SET_FEED_AUTO_PAUSE);
    builder.push(&[0]);

    let top_left = NativePoint {
        x: bounds.max_x,
        y: bounds.min_y,
    };
    let bottom_right = NativePoint {
        x: bounds.min_x,
        y: bounds.max_y,
    };
    for (command, point) in [
        (PROCESS_TOP_LEFT, top_left),
        (PROCESS_BOTTOM_RIGHT, bottom_right),
        (DOCUMENT_MIN_POINT, top_left),
        (DOCUMENT_MAX_POINT, bottom_right),
    ] {
        builder.push(command);
        builder.push_point(point);
    }
    builder.push(PROCESS_REPEAT);
    for value in [1, 1, 0, 0, 0, 0, 0] {
        builder.push(&encode_u14(value)?);
    }
    builder.push(ARRAY_DIRECTION);
    builder.push(&[0]);

    for (index, (operation, tubes)) in operations.iter().zip(tubes).enumerate() {
        let part = index as u8;
        let min_point = NativePoint {
            x: operation.bounds.min_x,
            y: operation.bounds.min_y,
        };
        let max_point = NativePoint {
            x: operation.bounds.max_x,
            y: operation.bounds.max_y,
        };
        push_part_speed(builder, SPEED_LASER_1_PART, part, operation.speed_mm_min)?;
        push_part_power(builder, MIN_POWER_1_PART, part, operation.min_power_percent)?;
        push_part_power(builder, MAX_POWER_1_PART, part, operation.max_power_percent)?;
        push_part_power(
            builder,
            MIN_POWER_2_PART,
            part,
            tubes.second.min_power_percent,
        )?;
        push_part_power(
            builder,
            MAX_POWER_2_PART,
            part,
            tubes.second.max_power_percent,
        )?;
        builder.push(LAYER_COLOR_PART);
        builder.push(&[part]);
        builder.push(&encode_i32(layer_color(index)));
        builder.push(WORK_MODE_PART);
        builder.push(&[part, 0]);
        for (command, point) in [
            (PART_MIN_POINT, min_point),
            (PART_MAX_POINT, max_point),
            (PART_MIN_POINT_EX, min_point),
            (PART_MAX_POINT_EX, max_point),
        ] {
            builder.push(command);
            builder.push(&[part]);
            builder.push_point(point);
        }
    }
    builder.push(MAX_LAYER_PART);
    builder.push(&[(operations.len() - 1) as u8]);
    for (command, values) in [(PEN_OFFSET, [0, 0]), (LAYER_OFFSET, offset)] {
        for (axis, value) in values.into_iter().enumerate() {
            builder.push(command);
            builder.push(&[axis as u8]);
            builder.push(&encode_i32(value));
        }
    }
    builder.push(DISPLAY_OFFSET);
    builder.push_point(NativePoint { x: 0, y: 0 });
    builder.push(FEED_INFO);
    builder.push(&encode_i32(0));
    builder.push(ARRAY_START);
    builder.push(&[0]);
    builder.push(SET_CURRENT_ELEMENT_INDEX);
    builder.push(&[0]);
    builder.push(ARRAY_ENABLE_MIRROR_CUT);
    builder.push(&[0]);
    builder.push(ARRAY_MIN_POINT);
    builder.push_point(NativePoint {
        x: bounds.min_x,
        y: bounds.min_y,
    });
    builder.push(ARRAY_MAX_POINT);
    builder.push_point(NativePoint {
        x: bounds.max_x,
        y: bounds.max_y,
    });
    builder.push(ARRAY_ADD);
    builder.push_point(NativePoint { x: 0, y: 0 });
    builder.push(ARRAY_MIRROR);
    builder.push(&[0]);
    builder.push(ARRAY_REPEAT);
    for value in [1_i16, 1, 0, 1_123, -3_328, 4, 3_480] {
        builder.push(&encode_i14(value)?);
    }
    Ok(())
}

fn write_operation(
    builder: &mut JobBuilder,
    part: u8,
    operation: &NativeOperation,
    tubes: &NativeTubes,
    use_head2_offset: bool,
) -> Result<(), RuidaCompilationError> {
    if let Some(axis) = operation.raster_axis {
        builder.push(match axis {
            ScanAxis::Horizontal => WORK_MODE_HORIZONTAL_RASTER,
            ScanAxis::Vertical => WORK_MODE_VERTICAL_RASTER,
        });
    }
    builder.push(LAYER_NUMBER_PART);
    builder.push(&[part]);
    if use_head2_offset {
        builder.push(&[0xCA, 0x01, 0x31]);
    }
    builder.push(LASER_DEVICE_0);
    builder.push(if operation.air_assist {
        AIR_ASSIST_ON
    } else {
        AIR_ASSIST_OFF
    });
    builder.push(SPEED_LASER_1);
    builder.push(&encode_speed_mm_s(operation.speed_mm_min / 60.0)?);
    builder.push(LASER_ON_DELAY);
    builder.push(&encode_i32(operation.laser_on_delay_us));
    builder.push(LASER_OFF_DELAY);
    builder.push(&encode_i32(operation.laser_off_delay_us));
    push_power(builder, MIN_POWER_1, operation.min_power_percent)?;
    push_power(builder, MAX_POWER_1, operation.max_power_percent)?;
    push_power(builder, MIN_POWER_2, tubes.second.min_power_percent)?;
    push_power(builder, MAX_POWER_2, tubes.second.max_power_percent)?;
    builder.push(ENABLE_LASER_TUBE_START);
    builder.push(&[tubes.choice.mask()]);

    for path in &operation.paths {
        builder.push(MOVE_ABS_XY);
        builder.push_point(path[0]);
        for point in path.iter().skip(1) {
            builder.push(if operation.burn {
                CUT_ABS_XY
            } else {
                MOVE_ABS_XY
            });
            builder.push_point(*point);
        }
    }
    for path in &operation.perforation_paths {
        for motion in path {
            let (command, point) = match *motion {
                NativePathMotion::Move(point) => (MOVE_ABS_XY, point),
                NativePathMotion::Cut(point) if operation.burn => (CUT_ABS_XY, point),
                NativePathMotion::Cut(point) => (MOVE_ABS_XY, point),
            };
            builder.push(command);
            builder.push_point(point);
        }
    }
    for path in &operation.dot_paths {
        for &dot in path {
            builder.push(MOVE_ABS_XY);
            builder.push_point(dot);
            builder.push(if operation.burn {
                CUT_ABS_XY
            } else {
                MOVE_ABS_XY
            });
            builder.push_point(dot);
        }
    }
    let mut active_raster_power = (tubes.first, tubes.second);
    for line in &operation.raster_lines {
        for motion in &line.motions {
            match *motion {
                NativeRasterMotion::Move(point) => {
                    builder.push(MOVE_ABS_XY);
                    builder.push_point(point);
                }
                NativeRasterMotion::Cut {
                    end,
                    min_power_percent,
                    max_power_percent,
                    min_shade,
                    max_shade,
                } => {
                    let first = NativePower {
                        min_power_percent,
                        max_power_percent,
                    };
                    let second = if tubes.choice == RuidaTube::First {
                        tubes.second
                    } else {
                        NativePower {
                            min_power_percent: tubes.second_power(min_shade),
                            max_power_percent: tubes.second_power(max_shade),
                        }
                    };
                    if (first, second) != active_raster_power {
                        // The reference implementation's Ruida raster path changes channel-one
                        // max then min power immediately before the affected cut.
                        push_power(builder, MAX_POWER_1, first.max_power_percent)?;
                        push_power(builder, MIN_POWER_1, first.min_power_percent)?;
                        if tubes.choice != RuidaTube::First {
                            push_power(builder, MAX_POWER_2, second.max_power_percent)?;
                            push_power(builder, MIN_POWER_2, second.min_power_percent)?;
                        }
                        active_raster_power = (first, second);
                    }
                    builder.push(CUT_ABS_XY);
                    builder.push_point(end);
                }
            }
        }
    }
    Ok(())
}

fn write_layer_end(builder: &mut JobBuilder) {
    builder.push(BLOCK_END);
    builder.push(LAYER_END);
    builder.push(DISABLE_LASER_2_OFFSET);
}

fn push_part_speed(
    builder: &mut JobBuilder,
    command: &[u8],
    part: u8,
    speed_mm_min: f64,
) -> Result<(), RuidaProtocolError> {
    builder.push(command);
    builder.push(&[part]);
    builder.push(&encode_speed_mm_s(speed_mm_min / 60.0)?);
    Ok(())
}

fn push_part_power(
    builder: &mut JobBuilder,
    command: &[u8],
    part: u8,
    power_percent: f64,
) -> Result<(), RuidaProtocolError> {
    builder.push(command);
    builder.push(&[part]);
    builder.push(&encode_power_percent(power_percent)?);
    Ok(())
}

fn push_power(
    builder: &mut JobBuilder,
    command: &[u8],
    power_percent: f64,
) -> Result<(), RuidaProtocolError> {
    builder.push(command);
    builder.push(&encode_power_percent(power_percent)?);
    Ok(())
}

fn layer_color(index: usize) -> i32 {
    const COLORS: [i32; 8] = [
        0x0000FF, 0xFF0000, 0x00AA00, 0x00A5FF, 0x800080, 0x00FFFF, 0x808000, 0x404040,
    ];
    COLORS[index % COLORS.len()]
}

#[cfg(test)]
mod tests {
    use beambench_common::{Bounds, Point2D};
    use beambench_planner::{
        DirectionMode, PlanSegment, PowerMode, ScanAxis, ScanDirection, ScanRun, Scanline,
    };

    use super::*;

    fn plan(segments: Vec<PlanSegment>) -> ExecutionPlan {
        ExecutionPlan {
            id: Default::default(),
            project_id: Default::default(),
            revision_hash: "ruida-vector-test".to_string(),
            created_at: Default::default(),
            bounds: Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            total_distance_mm: 0.0,
            estimated_duration_secs: 0.0,
            segments,
            layer_order: vec!["layer-1".to_string()],
            warnings: Vec::new(),
            failed_entries: Vec::new(),
        }
    }

    fn square() -> PlanSegment {
        PlanSegment::Vector {
            wait: Default::default(),
            polyline: vec![
                Point2D::new(1.0, 2.0),
                Point2D::new(11.0, 2.0),
                Point2D::new(11.0, 12.0),
                Point2D::new(1.0, 12.0),
            ],
            closed: true,
            power_percent: 40.0,
            speed_mm_min: 1_200.0,
            layer_id: "layer-1".to_string(),
            cut_entry_id: "cut-1".to_string(),
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            source_object_id: None,
            source_subpath_index: None,
        }
    }

    fn raster_segment(
        direction: ScanDirection,
        power_mode: PowerMode,
        power_values: Vec<u8>,
    ) -> PlanSegment {
        PlanSegment::Raster {
            wait: Default::default(),
            scanlines: vec![Scanline {
                y_mm: 2.0,
                runs: vec![ScanRun {
                    start_x_mm: 1.0,
                    end_x_mm: 3.0,
                    power_values,
                }]
                .into(),
                direction,
            }],
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode,
            speed_mm_min: 3_000.0,
            layer_id: "layer-1".to_string(),
            cut_entry_id: "cut-1".to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.5,
            outlines: Vec::new(),
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 60.0,
            power_min_percent: 20.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 1.0,
            depth_pass: None,
        }
    }

    #[test]
    fn geometry_outside_a_known_bed_fails_closed() {
        let config = RuidaCompilationConfig {
            coordinate_transform: RuidaCoordinateTransform {
                bed_width_mm: 10.0,
                bed_height_mm: 10.0,
                ..RuidaCoordinateTransform::default()
            },
            ..RuidaCompilationConfig::default()
        };
        // square() reaches (11, 12) which is outside a 10x10 bed.
        let error = compile_ruida_job(&plan(vec![square()]), &config).unwrap_err();
        assert!(matches!(error, RuidaCompilationError::OutsideBed));
    }

    #[test]
    fn raster_overscan_travel_beyond_the_bed_fails_closed() {
        let config = RuidaCompilationConfig {
            coordinate_transform: RuidaCoordinateTransform {
                bed_width_mm: 3.2,
                bed_height_mm: 100.0,
                ..RuidaCoordinateTransform::default()
            },
            ..RuidaCompilationConfig::default()
        };
        // The burn run ends at x=3.0 (inside the 3.2mm bed) but the 0.5mm
        // overscan travel reaches x=3.5, which would drive the head past the
        // rails without a compiler-level check.
        let error = compile_ruida_job(
            &plan(vec![raster_segment(
                ScanDirection::LeftToRight,
                PowerMode::Binary,
                Vec::new(),
            )]),
            &config,
        )
        .unwrap_err();
        assert!(matches!(error, RuidaCompilationError::OutsideBed));
    }

    #[test]
    fn frame_compaction_preserves_reversals_and_full_height_coordinates() {
        let config = RuidaCompilationConfig {
            coordinate_transform: RuidaCoordinateTransform {
                bed_width_mm: 1600.0,
                bed_height_mm: 1000.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let frame = |path| {
            compile_ruida_job(
                &plan(vec![PlanSegment::Frame {
                    path,
                    power_percent: 0.0,
                    speed_mm_min: 3000.0,
                }]),
                &config,
            )
            .unwrap()
        };
        let a = Point2D::new(0.0, 1000.0);
        let b = Point2D::new(40.0, 1000.0);
        let c = Point2D::new(20.0, 1000.0);
        let d = Point2D::new(20.0, 990.0);
        let compact = frame(vec![a, b, c, d, a]);
        let dense = frame(vec![a, Point2D::new(0.0001, 1000.0), c, b, c, d, d, a]);
        assert_eq!(dense.clear_bytes, compact.clear_bytes);
        assert_eq!(dense.layers[0].point_count, 5);
        assert_eq!(dense.bounds_micrometres, [0, 990_000, 40_000, 1_000_000]);
    }

    #[test]
    fn vector_job_is_deterministic_and_closes_the_path() {
        let job =
            compile_ruida_job(&plan(vec![square()]), &RuidaCompilationConfig::default()).unwrap();
        assert_eq!(job.bounds_micrometres, [1_000, 2_000, 11_000, 12_000]);
        assert_eq!(job.layers.len(), 1);
        assert_eq!(job.layers[0].path_count, 1);
        assert_eq!(job.layers[0].point_count, 5);
        assert_eq!(job.clear_bytes.last(), Some(&0xD7));
        assert_eq!(
            job.rd_file_bytes,
            RuidaCodec::default().swizzle(&job.clear_bytes)
        );
        let mut offline_file = Vec::new();
        job.write_rd(&mut offline_file).unwrap();
        assert_eq!(offline_file, job.rd_file_bytes);
        assert_eq!(
            job,
            compile_ruida_job(&plan(vec![square()]), &RuidaCompilationConfig::default()).unwrap()
        );
    }

    #[test]
    fn storage_sentinel_is_small_deterministic_and_zero_power() {
        let job = compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap();
        assert_eq!(job.bounds_micrometres, [1_000, 1_000, 2_000, 2_000]);
        assert_eq!(job.layers.len(), 1);
        assert_eq!(job.layers[0].layer_id, "__ruida_storage_sentinel__");
        assert_eq!(job.layers[0].point_count, 5);
        assert!(!job.layers[0].air_assist);
        for command in [
            [MIN_POWER_1_PART[0], MIN_POWER_1_PART[1], 0, 0, 0],
            [MAX_POWER_1_PART[0], MAX_POWER_1_PART[1], 0, 0, 0],
            [MIN_POWER_2_PART[0], MIN_POWER_2_PART[1], 0, 0, 0],
            [MAX_POWER_2_PART[0], MAX_POWER_2_PART[1], 0, 0, 0],
        ] {
            assert!(
                job.clear_bytes
                    .windows(command.len())
                    .any(|bytes| bytes == command)
            );
        }
        for command in [MIN_POWER_1, MAX_POWER_1, MIN_POWER_2, MAX_POWER_2] {
            let expected = [command[0], command[1], 0, 0];
            assert!(
                job.clear_bytes
                    .windows(expected.len())
                    .any(|bytes| bytes == expected)
            );
        }
        assert_eq!(
            job,
            compile_ruida_storage_sentinel(&RuidaCompilationConfig::default()).unwrap()
        );
    }

    #[test]
    fn paths_with_the_same_cut_settings_share_one_controller_part() {
        let mut second = square();
        if let PlanSegment::Vector { polyline, .. } = &mut second {
            for point in polyline {
                point.x += 20.0;
            }
        }
        let job = compile_ruida_job(
            &plan(vec![square(), second]),
            &RuidaCompilationConfig::default(),
        )
        .unwrap();
        assert_eq!(job.layers.len(), 1);
        assert_eq!(job.layers[0].path_count, 2);
        assert_eq!(job.layers[0].point_count, 10);
        assert_eq!(job.bounds_micrometres, [1_000, 2_000, 31_000, 12_000]);
    }

    #[test]
    fn coordinate_transform_and_air_assist_are_explicit() {
        let config = RuidaCompilationConfig {
            coordinate_transform: RuidaCoordinateTransform {
                offset_x_mm: 1.0,
                offset_y_mm: -2.0,
                flip_x: true,
                flip_y: false,
                bed_width_mm: 100.0,
                bed_height_mm: 0.0,
            },
            air_assist_cut_entry_ids: vec!["cut-1".to_string()],
            min_power_overrides: vec![RuidaPowerOverride {
                cut_entry_id: "cut-1".to_string(),
                min_power_percent: 20.0,
            }],
            ..RuidaCompilationConfig::default()
        };
        let job = compile_ruida_job(&plan(vec![square()]), &config).unwrap();
        assert_eq!(job.bounds_micrometres, [90_000, 0, 100_000, 10_000]);
        assert!(job.layers[0].air_assist);
        assert!(
            job.clear_bytes
                .windows(AIR_ASSIST_ON.len())
                .any(|window| window == AIR_ASSIST_ON)
        );
    }

    fn tube_job(segment: PlanSegment, tube: RuidaTube, second: Option<(f64, f64)>) -> Vec<u8> {
        let layer_power = match &segment {
            PlanSegment::Vector { power_percent, .. } => *power_percent,
            PlanSegment::Raster {
                power_max_percent, ..
            } => *power_max_percent,
            _ => unreachable!(),
        };
        tube_job_of_layer(segment, layer_power, tube, second)
    }

    fn tube_job_of_layer(
        segment: PlanSegment,
        layer_power: f64,
        tube: RuidaTube,
        second: Option<(f64, f64)>,
    ) -> Vec<u8> {
        let config = RuidaCompilationConfig {
            tube_settings: vec![RuidaTubeSetting {
                cut_entry_id: "cut-1".to_string(),
                tube,
                second_power: second.map(|(min_power_percent, max_power_percent)| RuidaTubePower {
                    min_power_percent: Some(min_power_percent),
                    max_power_percent,
                    first_max_power_percent: layer_power,
                }),
            }],
            ..RuidaCompilationConfig::default()
        };
        compile_ruida_job(&plan(vec![segment]), &config)
            .unwrap()
            .clear_bytes
    }

    fn with_power(command: &[u8], power: f64) -> Vec<u8> {
        [command, &encode_power_percent(power).unwrap()].concat()
    }

    fn find(bytes: &[u8], needle: &[u8]) -> Option<usize> {
        bytes
            .windows(needle.len())
            .position(|window| window == needle)
    }

    fn layer_minimum(min_power_percent: f64) -> RuidaCompilationConfig {
        RuidaCompilationConfig {
            min_power_overrides: vec![RuidaPowerOverride {
                cut_entry_id: "cut-1".to_string(),
                min_power_percent,
            }],
            ..RuidaCompilationConfig::default()
        }
    }

    #[test]
    fn a_shape_turned_down_below_the_layer_minimum_burns_at_its_own_power() {
        let mut dashed = square();
        if let PlanSegment::Vector {
            perforation_enabled,
            perforation_on_ms,
            perforation_off_ms,
            ..
        } = &mut dashed
        {
            *perforation_enabled = true;
            *perforation_on_ms = 50.0;
            *perforation_off_ms = 50.0;
        }
        let dots = PlanSegment::Dot {
            points: vec![Point2D::new(10.0, 20.0)],
            dot_time_ms: 2.5,
            power_percent: 40.0,
            speed_mm_min: 1_200.0,
            layer_id: "layer-1".into(),
            cut_entry_id: "cut-1".into(),
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        };
        for segment in [square(), dashed, dots] {
            for (minimum, expected) in [(15.0, 15.0), (55.0, 40.0)] {
                let bytes =
                    compile_ruida_job(&plan(vec![segment.clone()]), &layer_minimum(minimum))
                        .unwrap()
                        .clear_bytes;
                assert!(find(&bytes, &with_power(MIN_POWER_1, expected)).is_some());
                assert!(find(&bytes, &with_power(MAX_POWER_1, 40.0)).is_some());
            }
        }
    }

    #[test]
    fn a_picture_turned_down_keeps_the_minimum_worked_out_for_it() {
        // The layer runs from 30 to 90 %, this picture at a third of that.
        for power_mode in [PowerMode::Binary, PowerMode::Grayscale] {
            let mut raster = raster_segment(ScanDirection::LeftToRight, power_mode, vec![0, 255]);
            if let PlanSegment::Raster {
                power_min_percent,
                power_max_percent,
                ..
            } = &mut raster
            {
                *power_min_percent = 10.0;
                *power_max_percent = 30.0;
            }
            let bytes = compile_ruida_job(&plan(vec![raster]), &layer_minimum(30.0))
                .unwrap()
                .clear_bytes;
            assert!(find(&bytes, &with_power(MIN_POWER_1, 10.0)).is_some());
            assert!(find(&bytes, &with_power(MAX_POWER_1, 30.0)).is_some());
        }
    }

    #[test]
    fn a_layer_for_the_first_tube_is_written_as_on_a_laser_with_one() {
        let untouched =
            compile_ruida_job(&plan(vec![square()]), &RuidaCompilationConfig::default())
                .unwrap()
                .clear_bytes;
        assert_eq!(tube_job(square(), RuidaTube::First, None), untouched);
        assert!(find(&untouched, &[0xCA, 0x03, 0x01]).is_some());
    }

    #[test]
    fn a_layer_for_the_second_tube_switches_on_that_tube_alone() {
        let first = tube_job(square(), RuidaTube::First, None);
        let second = tube_job(square(), RuidaTube::Second, None);
        assert!(find(&second, &[0xCA, 0x03, 0x02]).is_some());
        assert!(find(&second, &[0xCA, 0x03, 0x01]).is_none());
        // Everything but the tube and the file sum stays the same.
        let differing = first.iter().zip(&second).filter(|(a, b)| a != b).count();
        assert_eq!(first.len(), second.len());
        assert!((1..=2).contains(&differing), "{differing}");
    }

    #[test]
    fn offset_keeps_relative_registration_and_checks_the_combined_span() {
        let mut first = square();
        if let PlanSegment::Vector { cut_entry_id, .. } = &mut first {
            *cut_entry_id = "first".into();
        }
        let mut second = square();
        if let PlanSegment::Vector { polyline, .. } = &mut second {
            for point in polyline {
                point.x += 10.;
            }
        }
        let mixed = plan(vec![second, first]);
        let mut config = RuidaCompilationConfig {
            coordinate_transform: RuidaCoordinateTransform {
                bed_width_mm: 19.,
                bed_height_mm: 20.,
                ..Default::default()
            },
            head2_offset_mm: [5., 0.],
            tube_settings: vec![RuidaTubeSetting {
                cut_entry_id: "cut-1".into(),
                tube: RuidaTube::Second,
                second_power: None,
            }],
            ..Default::default()
        };
        // Carriage 1..16 and spot 1..21. Each layer individually fits.
        for reference in [
            RuidaReferencePoint::UserOrigin,
            RuidaReferencePoint::CurrentPosition,
            RuidaReferencePoint::MachineZero,
        ] {
            config.reference_point = reference;
            assert!(matches!(
                compile_ruida_job(&mixed, &config),
                Err(RuidaCompilationError::OutsideBed)
            ));
        }
        config.reference_point = RuidaReferencePoint::UserOrigin;
        config.coordinate_transform.bed_width_mm = 25.;
        let job = compile_ruida_job(&mixed, &config).unwrap();
        let mut max = ARRAY_MAX_POINT.to_vec();
        max.extend(encode_i32(21000));
        max.extend(encode_i32(12000));
        assert!(find(&job.clear_bytes, &max).is_some());
        assert_eq!(job.bounds_micrometres, [1000, 2000, 16000, 12000]);
        let raster = plan(vec![raster_segment(
            ScanDirection::LeftToRight,
            PowerMode::Binary,
            vec![],
        )]);
        config.reference_point = RuidaReferencePoint::MachineZero;
        config.head2_offset_mm = [0.5, 0.];
        assert_eq!(
            compile_ruida_job(&raster, &config)
                .unwrap()
                .bounds_micrometres,
            [0, 2000, 3000, 2000]
        );
        config.head2_offset_mm = [0.501, 0.];
        assert!(matches!(
            compile_ruida_job(&raster, &config),
            Err(RuidaCompilationError::OutsideBed)
        ));
    }

    #[test]
    fn offset_applies_only_to_second_head_alone_and_checks_both_positions() {
        let mut config = RuidaCompilationConfig {
            coordinate_transform: RuidaCoordinateTransform {
                bed_width_mm: 20.,
                bed_height_mm: 20.,
                ..Default::default()
            },
            tube_settings: vec![RuidaTubeSetting {
                cut_entry_id: "cut-1".into(),
                tube: RuidaTube::Second,
                second_power: None,
            }],
            head2_offset_mm: [0.5, -0.38],
            ..Default::default()
        };
        let source = plan(vec![square()]);
        let job = compile_ruida_job(&source, &config).unwrap();
        assert_eq!(job.bounds_micrometres, [500, 2380, 10500, 12380]);
        assert!(find(&job.clear_bytes, &[0xCA, 0x01, 0x31, 0xCA, 0x01, 0x10]).is_some());
        assert!(
            find(
                &job.clear_bytes,
                &[
                    0xe7, 0x55, 0, 0, 0, 0, 3, 116, 0xe7, 0x55, 1, 127, 127, 127, 125, 4
                ]
            )
            .is_some()
        );
        let mut point = MOVE_ABS_XY.to_vec();
        point.extend_from_slice(&encode_i32(500));
        point.extend_from_slice(&encode_i32(2380));
        assert!(find(&job.clear_bytes, &point).is_some());
        config.head2_offset_mm = [2., 0.];
        assert!(matches!(
            compile_ruida_job(&source, &config),
            Err(RuidaCompilationError::OutsideBed)
        ));
        config.head2_offset_mm = [0., -10.];
        assert!(matches!(
            compile_ruida_job(&source, &config),
            Err(RuidaCompilationError::OutsideBed)
        ));
        for tube in [RuidaTube::First, RuidaTube::Both] {
            config.tube_settings[0].tube = tube;
            let unchanged = compile_ruida_job(&source, &config).unwrap();
            assert_eq!(unchanged.clear_bytes, tube_job(square(), tube, None));
        }
    }

    #[test]
    fn both_tubes_burn_with_their_own_power() {
        let PlanSegment::Vector { power_percent, .. } = square() else {
            unreachable!()
        };
        let bytes = tube_job(square(), RuidaTube::Both, Some((12.0, 34.0)));
        assert!(find(&bytes, &[0xCA, 0x03, 0x03]).is_some());
        for (command, power) in [
            (MIN_POWER_1, power_percent),
            (MAX_POWER_1, power_percent),
            (MIN_POWER_2, 12.0),
            (MAX_POWER_2, 34.0),
        ] {
            assert!(find(&bytes, &with_power(command, power)).is_some());
        }
        for (command, power) in [
            (MAX_POWER_1_PART, power_percent),
            (MIN_POWER_2_PART, 12.0),
            (MAX_POWER_2_PART, 34.0),
        ] {
            assert!(find(&bytes, &with_power(&[command, &[0]].concat(), power)).is_some());
        }
        let limited = tube_job(square(), RuidaTube::Both, Some((50.0, 34.0)));
        assert!(find(&limited, &with_power(MIN_POWER_2, 34.0)).is_some());
        // Without powers of its own the second tube follows the first.
        let same = tube_job(square(), RuidaTube::Both, None);
        assert!(find(&same, &with_power(MAX_POWER_2, power_percent)).is_some());
    }

    #[test]
    fn a_shape_with_less_power_gets_less_from_both_tubes() {
        let PlanSegment::Vector { power_percent, .. } = square() else {
            unreachable!()
        };
        // The layer burns with twice the power this shape is allowed.
        for (second, minimum, maximum) in [((10.0, 50.0), 10.0, 25.0), ((40.0, 50.0), 25.0, 25.0)] {
            let bytes =
                tube_job_of_layer(square(), power_percent * 2.0, RuidaTube::Both, Some(second));
            assert!(find(&bytes, &with_power(MIN_POWER_2, minimum)).is_some());
            assert!(find(&bytes, &with_power(MAX_POWER_2, maximum)).is_some());
        }
    }

    #[test]
    fn raster_power_scaling_uses_each_tubes_own_range() {
        for (mode, first_min, first_max, low, high) in [
            (PowerMode::Grayscale, 20., 50., 10., 35.),
            (PowerMode::Binary, 10., 40., 5., 30.),
            (PowerMode::Grayscale, 0., 0., 0., 0.),
        ] {
            let mut image = raster_segment(ScanDirection::LeftToRight, mode, vec![0, 255]);
            if let PlanSegment::Raster {
                power_min_percent,
                power_max_percent,
                ..
            } = &mut image
            {
                *power_min_percent = first_min;
                *power_max_percent = first_max;
            }
            let bytes = tube_job_of_layer(image, 80., RuidaTube::Both, Some((10., 60.)));
            assert!(find(&bytes, &with_power(MIN_POWER_2, low)).is_some());
            assert!(find(&bytes, &with_power(MAX_POWER_2, high)).is_some());
        }
    }

    #[test]
    fn a_shaded_picture_changes_the_power_of_every_burning_tube() {
        let picture = |min: f64, max: f64| {
            let mut raster = raster_segment(
                ScanDirection::LeftToRight,
                PowerMode::Grayscale,
                vec![0, 128],
            );
            if let PlanSegment::Raster {
                power_min_percent,
                power_max_percent,
                ..
            } = &mut raster
            {
                *power_min_percent = min;
                *power_max_percent = max;
            }
            raster
        };
        let shade = 128.0 / 255.0;
        let first = interpolate_power_percent(shade, 10.0, 90.0);
        let pair = |one: f64, two: f64| {
            [
                with_power(MAX_POWER_1, one),
                with_power(MIN_POWER_1, one),
                with_power(MAX_POWER_2, two),
                with_power(MIN_POWER_2, two),
            ]
            .concat()
        };

        let both = tube_job(picture(10.0, 90.0), RuidaTube::Both, Some((20.0, 40.0)));
        let second = interpolate_power_percent(shade, 20.0, 40.0);
        assert!(find(&both, &pair(first, second)).is_some());
        assert!(find(&both, &pair(10.0, 20.0)).is_some());

        // The first tube may keep one power while the second one shades.
        let steady = tube_job(picture(50.0, 50.0), RuidaTube::Both, Some((20.0, 40.0)));
        assert!(find(&steady, &pair(50.0, second)).is_some());
        assert!(find(&steady, &pair(50.0, 20.0)).is_some());

        let alone = tube_job(picture(10.0, 90.0), RuidaTube::Second, None);
        assert!(find(&alone, &pair(first, first)).is_some());

        // One tube: only its own channel changes, as before.
        let one = tube_job(picture(10.0, 90.0), RuidaTube::First, None);
        assert!(find(&one, &pair(first, first)).is_none());
        assert!(
            find(
                &one,
                &[
                    with_power(MAX_POWER_1, first),
                    with_power(MIN_POWER_1, first)
                ]
                .concat()
            )
            .is_some()
        );
    }

    #[test]
    fn a_second_tube_power_outside_its_range_is_refused() {
        for second_power in [
            (0.0, 101.0),
            (101.0, 40.0),
            (0.0, f64::NAN),
            (f64::NAN, 40.0),
        ] {
            let config = RuidaCompilationConfig {
                tube_settings: vec![RuidaTubeSetting {
                    cut_entry_id: "cut-1".to_string(),
                    tube: RuidaTube::Both,
                    second_power: Some(RuidaTubePower {
                        min_power_percent: Some(second_power.0),
                        max_power_percent: second_power.1,
                        first_max_power_percent: 60.0,
                    }),
                }],
                ..RuidaCompilationConfig::default()
            };
            assert!(matches!(
                compile_ruida_job(&plan(vec![square()]), &config),
                Err(RuidaCompilationError::InvalidNumericValue { .. })
            ));
        }
    }

    #[test]
    fn binary_raster_emits_native_scan_mode_overscan_and_cut_motion() {
        let job = compile_ruida_job(
            &plan(vec![raster_segment(
                ScanDirection::LeftToRight,
                PowerMode::Binary,
                Vec::new(),
            )]),
            &RuidaCompilationConfig::default(),
        )
        .unwrap();
        assert_eq!(job.bounds_micrometres, [500, 2_000, 3_500, 2_000]);
        assert_eq!(job.layers[0].path_count, 0);
        assert_eq!(job.layers[0].raster_scanline_count, 1);
        assert_eq!(job.layers[0].raster_motion_count, 4);
        assert!(
            job.clear_bytes
                .windows(WORK_MODE_HORIZONTAL_RASTER.len())
                .any(|window| window == WORK_MODE_HORIZONTAL_RASTER)
        );
        assert!(
            job.clear_bytes
                .windows(CUT_ABS_XY.len())
                .any(|window| window == CUT_ABS_XY)
        );
    }

    #[test]
    fn grayscale_raster_reverses_pixels_and_rotates_native_coordinates() {
        let mut raster = raster_segment(
            ScanDirection::RightToLeft,
            PowerMode::Grayscale,
            vec![64, 128],
        );
        if let PlanSegment::Raster {
            scanlines,
            scan_angle_deg,
            scan_origin,
            overscan_mm,
            power_min_percent,
            power_max_percent,
            ..
        } = &mut raster
        {
            scanlines[0].y_mm = 0.0;
            scanlines[0].runs.iter_mut().next().unwrap().start_x_mm = 0.0;
            scanlines[0].runs.iter_mut().next().unwrap().end_x_mm = 2.0;
            *scan_angle_deg = 45.0;
            *scan_origin = Point2D::new(10.0, 20.0);
            *overscan_mm = 0.0;
            *power_min_percent = 10.0;
            *power_max_percent = 90.0;
        }
        let job =
            compile_ruida_job(&plan(vec![raster]), &RuidaCompilationConfig::default()).unwrap();
        assert_eq!(job.bounds_micrometres, [10_000, 20_000, 11_414, 21_414]);
        assert_eq!(job.layers[0].raster_motion_count, 3);

        let first_power = interpolate_power_percent(128.0 / 255.0, 10.0, 90.0);
        let mut first_power_command = MAX_POWER_1.to_vec();
        first_power_command.extend(encode_power_percent(first_power).unwrap());
        assert!(
            job.clear_bytes
                .windows(first_power_command.len())
                .any(|window| window == first_power_command)
        );
    }

    #[test]
    fn vertical_raster_swaps_axes_and_uses_vertical_work_mode() {
        let mut raster = raster_segment(ScanDirection::LeftToRight, PowerMode::Binary, Vec::new());
        if let PlanSegment::Raster { scan_axis, .. } = &mut raster {
            *scan_axis = ScanAxis::Vertical;
        }
        let job =
            compile_ruida_job(&plan(vec![raster]), &RuidaCompilationConfig::default()).unwrap();
        assert_eq!(job.bounds_micrometres, [2_000, 500, 2_000, 3_500]);
        assert!(
            job.clear_bytes
                .windows(WORK_MODE_VERTICAL_RASTER.len())
                .any(|window| window == WORK_MODE_VERTICAL_RASTER)
        );
    }

    #[test]
    fn nonadjacent_matching_operations_preserve_plan_order() {
        let mut raster = raster_segment(ScanDirection::LeftToRight, PowerMode::Binary, Vec::new());
        if let PlanSegment::Raster {
            layer_id,
            cut_entry_id,
            ..
        } = &mut raster
        {
            *layer_id = "raster-layer".to_string();
            *cut_entry_id = "raster-cut".to_string();
        }
        let job = compile_ruida_job(
            &plan(vec![square(), raster, square()]),
            &RuidaCompilationConfig::default(),
        )
        .unwrap();
        assert_eq!(job.layers.len(), 3);
        assert_eq!(job.layers[0].cut_entry_id, "cut-1");
        assert_eq!(job.layers[1].cut_entry_id, "raster-cut");
        assert_eq!(job.layers[2].cut_entry_id, "cut-1");
    }

    #[test]
    fn perforation_expands_to_native_cut_and_move_phases_across_vertices() {
        let points = vec![
            Point2D::new(0.0, 0.0),
            Point2D::new(2.5, 0.0),
            Point2D::new(5.0, 0.0),
        ];
        let motions = compile_perforation_path(
            &points,
            6_000.0,
            20.0,
            10.0,
            &RuidaCoordinateTransform::default(),
            true,
        )
        .unwrap();
        let emitted: Vec<_> = motions
            .iter()
            .map(|motion| match motion {
                NativePathMotion::Move(point) => ("move", point.x),
                NativePathMotion::Cut(point) => ("cut", point.x),
            })
            .collect();
        assert_eq!(
            emitted,
            vec![
                ("move", 0),
                ("cut", 2_000),
                ("move", 2_500),
                ("move", 3_000),
                ("cut", 5_000),
            ]
        );

        let mut perforated = square();
        if let PlanSegment::Vector {
            polyline,
            closed,
            speed_mm_min,
            perforation_enabled,
            perforation_on_ms,
            perforation_off_ms,
            ..
        } = &mut perforated
        {
            *polyline = points;
            *closed = false;
            *speed_mm_min = 6_000.0;
            *perforation_enabled = true;
            *perforation_on_ms = 20.0;
            *perforation_off_ms = 10.0;
        }
        let job =
            compile_ruida_job(&plan(vec![perforated]), &RuidaCompilationConfig::default()).unwrap();
        assert_eq!(job.bounds_micrometres, [0, 0, 5_000, 0]);
        assert_eq!(job.layers[0].path_count, 1);
        assert_eq!(job.layers[0].point_count, 5);
    }

    #[test]
    fn unsupported_geometry_and_invalid_settings_fail_closed() {
        let empty_raster_plan = plan(vec![PlanSegment::Raster {
            wait: Default::default(),
            scanlines: Vec::new(),
            line_interval_mm: 0.1,
            direction_mode: DirectionMode::Bidirectional,
            power_mode: PowerMode::Binary,
            speed_mm_min: 1_000.0,
            layer_id: "layer-1".to_string(),
            cut_entry_id: "cut-1".to_string(),
            scan_angle_deg: 0.0,
            scan_origin: Point2D::new(0.0, 0.0),
            overscan_mm: 0.0,
            outlines: Vec::new(),
            scan_axis: ScanAxis::Horizontal,
            power_max_percent: 100.0,
            power_min_percent: 0.0,
            dot_width_correction_mm: 0.0,
            ramp_length_mm: 0.0,
            x_pixel_mm: 0.1,
            depth_pass: None,
        }]);
        assert!(matches!(
            compile_ruida_job(&empty_raster_plan, &RuidaCompilationConfig::default()),
            Err(RuidaCompilationError::EmptyJob)
        ));
        let mut raster = raster_segment(ScanDirection::LeftToRight, PowerMode::Binary, Vec::new());
        if let PlanSegment::Raster {
            line_interval_mm, ..
        } = &mut raster
        {
            *line_interval_mm = 0.0;
        }
        assert!(matches!(
            compile_ruida_job(&plan(vec![raster]), &RuidaCompilationConfig::default()),
            Err(RuidaCompilationError::InvalidNumericValue {
                field: "raster line interval"
            })
        ));

        for minimum in [-1.0, 101.0, f64::NAN] {
            assert!(matches!(
                compile_ruida_job(&plan(vec![square()]), &layer_minimum(minimum)),
                Err(RuidaCompilationError::InvalidNumericValue {
                    field: "minimum power"
                })
            ));
        }

        assert!(matches!(
            compile_perforation_path(
                &[Point2D::new(0.0, 0.0), Point2D::new(1.0, 0.0)],
                60.0,
                0.5,
                0.5,
                &RuidaCoordinateTransform::default(),
                true,
            ),
            Err(RuidaCompilationError::PerforationBelowNativeResolution)
        ));
    }

    #[test]
    fn reference_point_emits_expected_header_opcode_and_checksum() {
        let base_plan = plan(vec![square()]);
        let machine_zero = compile_ruida_job(
            &base_plan,
            &RuidaCompilationConfig {
                reference_point: RuidaReferencePoint::MachineZero,
                ..RuidaCompilationConfig::default()
            },
        )
        .unwrap();
        let user_origin = compile_ruida_job(
            &base_plan,
            &RuidaCompilationConfig {
                reference_point: RuidaReferencePoint::UserOrigin,
                ..RuidaCompilationConfig::default()
            },
        )
        .unwrap();
        let current_position = compile_ruida_job(
            &base_plan,
            &RuidaCompilationConfig {
                reference_point: RuidaReferencePoint::CurrentPosition,
                ..RuidaCompilationConfig::default()
            },
        )
        .unwrap();

        assert_eq!(&machine_zero.clear_bytes[..2], &[0xD8, 0x10]);
        assert_eq!(&user_origin.clear_bytes[..2], &[0xD8, 0x11]);
        assert_eq!(&current_position.clear_bytes[..2], &[0xD8, 0x12]);

        // Only the second opcode byte (+1 / +2) and the trailing checksum differ.
        assert_eq!(user_origin.clear_file_sum, machine_zero.clear_file_sum + 1);
        assert_eq!(
            current_position.clear_file_sum,
            machine_zero.clear_file_sum + 2
        );
        let body_end = machine_zero.clear_bytes.len() - 8;
        assert_eq!(
            &user_origin.clear_bytes[2..body_end],
            &machine_zero.clear_bytes[2..body_end]
        );
        assert_eq!(
            &current_position.clear_bytes[2..body_end],
            &machine_zero.clear_bytes[2..body_end]
        );
        assert_eq!(
            user_origin.rd_file_bytes,
            RuidaCodec::default().swizzle(&user_origin.clear_bytes)
        );
        assert_eq!(
            current_position.rd_file_bytes,
            RuidaCodec::default().swizzle(&current_position.clear_bytes)
        );
    }

    #[test]
    fn relative_reference_points_allow_signed_offsets_and_enforce_bed_span() {
        let mut centered = square();
        if let PlanSegment::Vector { polyline, .. } = &mut centered {
            // 10x10 mm square centered on (0, 0): [-5, +5] x [-5, +5]
            *polyline = vec![
                Point2D::new(-5.0, -5.0),
                Point2D::new(5.0, -5.0),
                Point2D::new(5.0, 5.0),
                Point2D::new(-5.0, 5.0),
            ];
        }
        let centered_plan = plan(vec![centered]);
        let bed = RuidaCoordinateTransform {
            bed_width_mm: 20.0,
            bed_height_mm: 20.0,
            ..RuidaCoordinateTransform::default()
        };

        // MachineZero rejects negative coordinates.
        assert!(matches!(
            compile_ruida_job(
                &centered_plan,
                &RuidaCompilationConfig {
                    reference_point: RuidaReferencePoint::MachineZero,
                    coordinate_transform: bed.clone(),
                    ..RuidaCompilationConfig::default()
                },
            ),
            Err(RuidaCompilationError::OutsideBed)
        ));

        // UserOrigin and CurrentPosition accept signed coordinates that fit the bed span.
        for (reference_point, expected_opcode) in [
            (RuidaReferencePoint::UserOrigin, [0xD8, 0x11]),
            (RuidaReferencePoint::CurrentPosition, [0xD8, 0x12]),
        ] {
            let job = compile_ruida_job(
                &centered_plan,
                &RuidaCompilationConfig {
                    reference_point,
                    coordinate_transform: bed.clone(),
                    ..RuidaCompilationConfig::default()
                },
            )
            .unwrap();
            assert_eq!(&job.clear_bytes[..2], &expected_opcode);
            assert_eq!(job.bounds_micrometres, [-5_000, -5_000, 5_000, 5_000]);

            // A bed narrower than the 10 mm span still fails closed.
            let too_small = RuidaCoordinateTransform {
                bed_width_mm: 9.0,
                bed_height_mm: 20.0,
                ..RuidaCoordinateTransform::default()
            };
            assert!(matches!(
                compile_ruida_job(
                    &centered_plan,
                    &RuidaCompilationConfig {
                        reference_point,
                        coordinate_transform: too_small,
                        ..RuidaCompilationConfig::default()
                    },
                ),
                Err(RuidaCompilationError::OutsideBed)
            ));
        }

        // Raster overscan span exceeding bed width also fails closed in relative mode.
        let overscan_raster = raster_segment(ScanDirection::LeftToRight, PowerMode::Binary, vec![]);
        assert!(matches!(
            compile_ruida_job(
                &plan(vec![overscan_raster]),
                &RuidaCompilationConfig {
                    reference_point: RuidaReferencePoint::CurrentPosition,
                    coordinate_transform: RuidaCoordinateTransform {
                        bed_width_mm: 2.5,
                        bed_height_mm: 100.0,
                        ..RuidaCoordinateTransform::default()
                    },
                    ..RuidaCompilationConfig::default()
                },
            ),
            Err(RuidaCompilationError::OutsideBed)
        ));
    }

    #[test]
    fn top_right_planned_ruida_job_matches_rear_right_bed_coordinates_without_double_flip() {
        use beambench_planner::{PlanWait, WorkspaceOrigin, apply_workspace_origin_transform};

        // Matches a 900x600 rear-right Ruida CO2 bed (OMTech/Monport/Aeon):
        // canvas square (100,100)..(150,105) maps to machine (750,100)..(800,105).
        let mut segments = vec![PlanSegment::Vector {
            layer_id: "cut".into(),
            source_object_id: None,
            source_subpath_index: None,
            cut_entry_id: "entry-1".into(),
            polyline: vec![
                Point2D::new(100.0, 100.0),
                Point2D::new(150.0, 100.0),
                Point2D::new(150.0, 105.0),
                Point2D::new(100.0, 105.0),
                Point2D::new(100.0, 100.0),
            ],
            closed: true,
            power_percent: 60.0,
            speed_mm_min: 1200.0,
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            wait: PlanWait::default(),
        }];
        apply_workspace_origin_transform(&mut segments, WorkspaceOrigin::TopRight, 900.0, 600.0);

        let compiled = compile_ruida_job(
            &plan(segments),
            &RuidaCompilationConfig {
                reference_point: RuidaReferencePoint::MachineZero,
                coordinate_transform: RuidaCoordinateTransform {
                    bed_width_mm: 900.0,
                    bed_height_mm: 600.0,
                    ..RuidaCoordinateTransform::default()
                },
                ..RuidaCompilationConfig::default()
            },
        )
        .unwrap();

        assert_eq!(
            compiled.bounds_micrometres,
            [750_000, 100_000, 800_000, 105_000]
        );
    }

    #[test]
    fn start_and_end_pause_compile_to_laser_on_and_off_delays() {
        use beambench_planner::PlanWait;

        let seg = PlanSegment::Vector {
            layer_id: "cut".into(),
            source_object_id: None,
            source_subpath_index: None,
            cut_entry_id: "entry-pause".into(),
            polyline: vec![Point2D::new(10.0, 10.0), Point2D::new(30.0, 10.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 600.0,
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            wait: PlanWait {
                start_pause_ms: 250,
                end_pause_ms: 120,
                ..PlanWait::default()
            },
        };
        let compiled = compile_ruida_job(&plan(vec![seg]), &RuidaCompilationConfig::default())
            .expect("Ruida compile with delays should succeed");

        let mut expected_on = LASER_ON_DELAY.to_vec();
        expected_on.extend_from_slice(&encode_i32(250_000));
        let mut expected_off = LASER_OFF_DELAY.to_vec();
        expected_off.extend_from_slice(&encode_i32(120_000));
        assert!(
            compiled
                .clear_bytes
                .windows(expected_on.len())
                .any(|w| w == expected_on.as_slice()),
            "expected LASER_ON_DELAY (0xC6 0x12) with 250_000 us"
        );
        assert!(
            compiled
                .clear_bytes
                .windows(expected_off.len())
                .any(|w| w == expected_off.as_slice()),
            "expected LASER_OFF_DELAY (0xC6 0x13) with 120_000 us"
        );

        // Out-of-range delay fails closed.
        let bad = PlanSegment::Vector {
            layer_id: "cut".into(),
            source_object_id: None,
            source_subpath_index: None,
            cut_entry_id: "entry-bad".into(),
            polyline: vec![Point2D::new(10.0, 10.0), Point2D::new(30.0, 10.0)],
            closed: false,
            power_percent: 80.0,
            speed_mm_min: 600.0,
            perforation_enabled: false,
            perforation_on_ms: 0.0,
            perforation_off_ms: 0.0,
            wait: PlanWait {
                start_pause_ms: 5001,
                ..PlanWait::default()
            },
        };
        assert!(matches!(
            compile_ruida_job(&plan(vec![bad]), &RuidaCompilationConfig::default()),
            Err(RuidaCompilationError::InvalidNumericValue {
                field: "laser on delay"
            })
        ));
    }

    #[test]
    fn dot_mode_compiles_to_laser_on_delay_and_move_cut_pulses_within_bed() {
        let dot_seg = PlanSegment::Dot {
            points: vec![Point2D::new(10.0, 20.0), Point2D::new(15.0, 20.0)],
            dot_time_ms: 2.5,
            power_percent: 60.0,
            speed_mm_min: 1_200.0,
            layer_id: "dots".into(),
            cut_entry_id: "entry-dots".into(),
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        };
        let config = RuidaCompilationConfig {
            coordinate_transform: RuidaCoordinateTransform {
                bed_width_mm: 100.0,
                bed_height_mm: 100.0,
                ..RuidaCoordinateTransform::default()
            },
            ..RuidaCompilationConfig::default()
        };
        let compiled = compile_ruida_job(&plan(vec![dot_seg.clone()]), &config)
            .expect("Ruida dot compile should succeed");
        assert_eq!(compiled.layers.len(), 1);
        assert_eq!(compiled.layers[0].point_count, 2);

        // LASER_ON_DELAY (0xC6 0x12) with 2.5 ms = 2_500 us.
        let mut expected_delay = LASER_ON_DELAY.to_vec();
        expected_delay.extend_from_slice(&encode_i32(2_500));
        assert!(
            compiled
                .clear_bytes
                .windows(expected_delay.len())
                .any(|w| w == expected_delay.as_slice()),
            "expected LASER_ON_DELAY with 2500 us"
        );

        // MOVE_ABS_XY (0x88) + CUT_ABS_XY (0xA8) pulse at (10 mm, 20 mm) = (10_000, 20_000) um.
        let mut expected_pulse = Vec::new();
        expected_pulse.extend_from_slice(MOVE_ABS_XY);
        expected_pulse.extend_from_slice(&encode_i32(10_000));
        expected_pulse.extend_from_slice(&encode_i32(20_000));
        expected_pulse.extend_from_slice(CUT_ABS_XY);
        expected_pulse.extend_from_slice(&encode_i32(10_000));
        expected_pulse.extend_from_slice(&encode_i32(20_000));
        assert!(
            compiled
                .clear_bytes
                .windows(expected_pulse.len())
                .any(|w| w == expected_pulse.as_slice()),
            "expected MOVE_ABS_XY + CUT_ABS_XY pulse at (10, 20) mm"
        );

        // Dot time > 5000 ms fails closed.
        let over_time = PlanSegment::Dot {
            points: vec![Point2D::new(10.0, 20.0)],
            dot_time_ms: 5_001.0,
            power_percent: 60.0,
            speed_mm_min: 1_200.0,
            layer_id: "dots".into(),
            cut_entry_id: "entry-dots".into(),
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        };
        assert!(matches!(
            compile_ruida_job(&plan(vec![over_time]), &config),
            Err(RuidaCompilationError::InvalidNumericValue { field: "dot time" })
        ));

        // Dot outside bed fails closed.
        let outside = PlanSegment::Dot {
            points: vec![Point2D::new(150.0, 20.0)],
            dot_time_ms: 1.0,
            power_percent: 60.0,
            speed_mm_min: 1_200.0,
            layer_id: "dots".into(),
            cut_entry_id: "entry-dots".into(),
            source_object_id: None,
            source_subpath_index: None,
            wait: Default::default(),
        };
        assert!(matches!(
            compile_ruida_job(&plan(vec![outside]), &config),
            Err(RuidaCompilationError::OutsideBed)
        ));
    }
}
