//! LCS2 list instructions in the units and argument types of lcsApi.h.
//! Controller setup (including source selection, focus and scanner correction)
//! is performed outside the list. These values can be generated entirely offline.
use serde::Serialize;

/// Names match the indexed SDK exports. The board index belongs to the session.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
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
