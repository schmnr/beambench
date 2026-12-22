use serde::{Deserialize, Serialize};

/// Workspace origin corner.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceOrigin {
    TopLeft,
    TopRight,
    #[default]
    BottomLeft,
}

impl WorkspaceOrigin {
    /// Whether machine X runs right-to-left (`machine_x = bed_width_mm - canvas_x`).
    pub const fn flips_x(self) -> bool {
        matches!(self, Self::TopRight)
    }

    /// Whether machine Y runs bottom-to-top (`machine_y = bed_height_mm - canvas_y`).
    pub const fn flips_y(self) -> bool {
        matches!(self, Self::BottomLeft)
    }

    /// Convert canvas-space `(x, y)` (top-left origin, +X right, +Y down) into
    /// machine-space coordinates for a bed of `(bed_width_mm, bed_height_mm)`.
    /// This transform is its own inverse (machine-space back to canvas-space).
    pub fn transform_xy(self, x: f64, y: f64, bed_width_mm: f64, bed_height_mm: f64) -> (f64, f64) {
        let tx = if self.flips_x() { bed_width_mm - x } else { x };
        let ty = if self.flips_y() { bed_height_mm - y } else { y };
        (tx, ty)
    }
}

/// Machine workspace dimensions and coordinate system.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub bed_width_mm: f64,
    pub bed_height_mm: f64,
    pub origin: WorkspaceOrigin,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            bed_width_mm: 400.0,
            bed_height_mm: 400.0,
            origin: WorkspaceOrigin::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_workspace_is_400x400() {
        let ws = Workspace::default();
        assert_eq!(ws.bed_width_mm, 400.0);
        assert_eq!(ws.bed_height_mm, 400.0);
        assert_eq!(ws.origin, WorkspaceOrigin::BottomLeft);
    }

    #[test]
    fn workspace_roundtrips_through_json() {
        let ws = Workspace {
            bed_width_mm: 300.0,
            bed_height_mm: 200.0,
            origin: WorkspaceOrigin::BottomLeft,
        };
        let json = serde_json::to_string(&ws).unwrap();
        let restored: Workspace = serde_json::from_str(&json).unwrap();
        assert_eq!(ws, restored);
    }

    #[test]
    fn origin_serializes_snake_case() {
        let json = serde_json::to_string(&WorkspaceOrigin::BottomLeft).unwrap();
        assert_eq!(json, "\"bottom_left\"");
        let top_right = serde_json::to_string(&WorkspaceOrigin::TopRight).unwrap();
        assert_eq!(top_right, "\"top_right\"");
        let restored: WorkspaceOrigin = serde_json::from_str("\"top_right\"").unwrap();
        assert_eq!(restored, WorkspaceOrigin::TopRight);
    }

    #[test]
    fn top_right_workspace_roundtrips_and_mirrors_x_only() {
        let ws = Workspace {
            bed_width_mm: 900.0,
            bed_height_mm: 600.0,
            origin: WorkspaceOrigin::TopRight,
        };
        let json = serde_json::to_string(&ws).unwrap();
        let restored: Workspace = serde_json::from_str(&json).unwrap();
        assert_eq!(ws, restored);

        assert!(WorkspaceOrigin::TopRight.flips_x());
        assert!(!WorkspaceOrigin::TopRight.flips_y());
        assert!(!WorkspaceOrigin::TopLeft.flips_x());
        assert!(!WorkspaceOrigin::TopLeft.flips_y());
        assert!(!WorkspaceOrigin::BottomLeft.flips_x());
        assert!(WorkspaceOrigin::BottomLeft.flips_y());

        // Rear-right corner (900, 0) is machine (0, 0); canvas (100, 50) is machine (800, 50).
        assert_eq!(ws.origin.transform_xy(900.0, 0.0, 900.0, 600.0), (0.0, 0.0));
        assert_eq!(
            ws.origin.transform_xy(100.0, 50.0, 900.0, 600.0),
            (800.0, 50.0)
        );
        // Involution across all three origins.
        for origin in [
            WorkspaceOrigin::TopLeft,
            WorkspaceOrigin::TopRight,
            WorkspaceOrigin::BottomLeft,
        ] {
            let (mx, my) = origin.transform_xy(123.5, 246.25, 900.0, 600.0);
            let (cx, cy) = origin.transform_xy(mx, my, 900.0, 600.0);
            assert!((cx - 123.5).abs() < 1e-9);
            assert!((cy - 246.25).abs() < 1e-9);
        }
    }
}
