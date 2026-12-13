//! Pass schedule for sliced depth engraving.
//!
//! A depth image is engraved in many binary passes. [`depth_schedule`] lists
//! them in the order they run, including cleanup passes, so the planner only
//! has to slice and emit each one.

use beambench_core::layer::RasterSettings;

/// Most hatch runs all sliced depth passes of one plan may hold. Depth
/// stacks are budgeted apart from ordinary images because the planner
/// holds scanlines for all passes until the job is built.
pub const DEPTH_STACK_MAX_RUNS: usize = 4_000_000;
/// Most bitmap memory all sliced depth passes of one plan may retain.
pub const DEPTH_STACK_MAX_BYTES: usize = 256 * 1024 * 1024;

/// Shown when a depth stack does not fit its budget.
pub const DEPTH_MAP_TOO_LARGE: &str = "[depth_map_too_large] This 3D Sliced image is too large to prepare. Use fewer passes, a wider line interval or a smaller size.";
pub const DEPTH_MAP_UNSUPPORTED: &str =
    "3D Sliced engraving needs a GRBL gantry or a galvo machine.";

/// A gantry needs room to accelerate outside each slice. Galvos mark
/// exactly the slice footprint. Other targets must never flatten a stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DepthMapOutput {
    #[default]
    Unsupported,
    Galvo,
    Grbl,
}

/// The area one pass of a depth engraving covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepthCoverage {
    /// What the given main pass engraves.
    Pass(u32),
    /// Everything the picture covers.
    WholeImage,
}

/// One pass of a sliced depth engraving, in running order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthPassSpec {
    /// The pass, counted from 1. For a cleanup, the main pass it follows.
    pub pass: u32,
    pub total: u32,
    pub cleanup: bool,
    pub coverage: DepthCoverage,
    /// Hatch direction of this pass, in degrees.
    pub angle_deg: f64,
}

/// The passes a depth entry runs, in order.
///
/// Angles and the cleanup rhythm are counted from pass 1 whatever the first
/// pass is, so a job continued from a later pass repeats exactly what the
/// full job would have done from there.
pub fn depth_schedule(rs: &RasterSettings) -> Vec<DepthPassSpec> {
    let total = rs.depth_pass_total();
    let cleanup = rs.depth_cleanup.as_ref().filter(|c| c.every_n_passes > 0);
    let mut schedule = Vec::new();
    for pass in rs.depth_first_pass()..=total {
        let angle_deg = rs.scan_angle + f64::from(pass - 1) * rs.angle_increment_deg;
        schedule.push(DepthPassSpec {
            pass,
            total,
            cleanup: false,
            coverage: DepthCoverage::Pass(pass),
            angle_deg,
        });
        if let Some(cleanup) = cleanup {
            let every = cleanup.every_n_passes;
            if pass % every == 0 || pass == total {
                let block_start = ((pass - 1) / every) * every + 1;
                schedule.push(DepthPassSpec {
                    pass,
                    total,
                    cleanup: true,
                    coverage: if cleanup.whole_image {
                        DepthCoverage::WholeImage
                    } else {
                        DepthCoverage::Pass(block_start)
                    },
                    angle_deg,
                });
            }
        }
    }
    schedule
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::DepthCleanup;

    fn settings(
        passes: u32,
        start: u32,
        angle_increment_deg: f64,
        cleanup: Option<DepthCleanup>,
    ) -> RasterSettings {
        RasterSettings {
            depth_layers: passes,
            depth_start_layer: start,
            angle_increment_deg,
            depth_cleanup: cleanup,
            ..Default::default()
        }
    }

    fn cleanup_every(every_n_passes: u32) -> DepthCleanup {
        DepthCleanup {
            every_n_passes,
            ..Default::default()
        }
    }

    fn order(schedule: &[DepthPassSpec]) -> Vec<(u32, bool)> {
        schedule
            .iter()
            .map(|spec| (spec.pass, spec.cleanup))
            .collect()
    }

    #[test]
    fn schedule_without_cleanup_is_one_spec_per_pass_with_rotation() {
        let schedule = depth_schedule(&settings(4, 1, 30.0, None));
        assert_eq!(
            order(&schedule),
            [(1, false), (2, false), (3, false), (4, false)]
        );
        let angles: Vec<f64> = schedule.iter().map(|spec| spec.angle_deg).collect();
        assert_eq!(angles, [0.0, 30.0, 60.0, 90.0]);
        assert!(schedule.iter().all(|spec| spec.total == 4));
        assert_eq!(schedule[2].coverage, DepthCoverage::Pass(3));
    }

    #[test]
    fn rotation_starts_from_the_scan_angle() {
        let mut rs = settings(2, 1, 90.0, None);
        rs.scan_angle = 15.0;
        let angles: Vec<f64> = depth_schedule(&rs)
            .iter()
            .map(|spec| spec.angle_deg)
            .collect();
        assert_eq!(angles, [15.0, 105.0]);
    }

    #[test]
    fn cleanup_runs_every_n_passes_and_after_the_last() {
        let schedule = depth_schedule(&settings(5, 1, 0.0, Some(cleanup_every(2))));
        assert_eq!(
            order(&schedule),
            [
                (1, false),
                (2, false),
                (2, true),
                (3, false),
                (4, false),
                (4, true),
                (5, false),
                (5, true)
            ]
        );
        assert_eq!(schedule[2].coverage, DepthCoverage::Pass(1));
        assert_eq!(schedule[5].coverage, DepthCoverage::Pass(3));
        assert_eq!(schedule[7].coverage, DepthCoverage::Pass(5));
    }

    #[test]
    fn a_cleanup_keeps_the_angle_of_the_pass_it_follows() {
        let schedule = depth_schedule(&settings(2, 1, 45.0, Some(cleanup_every(2))));
        assert_eq!(schedule[1].angle_deg, 45.0);
        assert_eq!(schedule[2].angle_deg, 45.0);
        assert!(schedule[2].cleanup);
    }

    #[test]
    fn starting_at_a_later_pass_keeps_angles_and_cleanup_rhythm() {
        let schedule = depth_schedule(&settings(6, 4, 45.0, Some(cleanup_every(3))));
        assert_eq!(
            order(&schedule),
            [(4, false), (5, false), (6, false), (6, true)]
        );
        assert_eq!(schedule[0].angle_deg, 135.0);
        assert_eq!(schedule[3].coverage, DepthCoverage::Pass(4));
    }

    #[test]
    fn whole_image_cleanup_covers_the_whole_image() {
        let mut cleanup = cleanup_every(1);
        cleanup.whole_image = true;
        let schedule = depth_schedule(&settings(2, 1, 0.0, Some(cleanup)));
        assert_eq!(schedule.iter().filter(|spec| spec.cleanup).count(), 2);
        assert!(
            schedule
                .iter()
                .filter(|spec| spec.cleanup)
                .all(|spec| spec.coverage == DepthCoverage::WholeImage)
        );
    }

    #[test]
    fn a_start_beyond_the_last_pass_runs_only_the_last_pass() {
        let schedule = depth_schedule(&settings(50, 80, 0.0, None));
        assert_eq!(order(&schedule), [(50, false)]);
    }
}
