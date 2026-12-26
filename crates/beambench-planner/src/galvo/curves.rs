//! Distinguish samples along curves from corners before cylinder correction
//! or conversion to scanner coordinates changes the direction of the chords.
use super::GalvoProgram;
use beambench_common::geometry::Point2D;
use beambench_core::{ObjectData, Project, ShapeKind};
use std::collections::{HashMap, HashSet};

pub(super) fn smooth_loop(a: Point2D, b: Point2D, c: Point2D) -> bool {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let (ex, ey) = (c.x - b.x, c.y - b.y);
    let dot = dx * ex + dy * ey;
    let cross = dx * ey - dy * ex;
    dot > 0. && cross * cross <= 3. * dot * dot
}

#[derive(Clone, Copy)]
enum Path {
    /// Every point lies on a curve.
    Loop,
    /// Every turn was drawn as a corner.
    Corners,
    /// Told apart by the turns themselves. A curve may be saved as short
    /// straight lines: files, welds and offsets all do that.
    Mixed,
}

pub(super) struct Curves {
    /// Objects whose kind settles it. Everything else is `Path::Mixed`.
    paths: HashMap<String, Path>,
    wobble: HashSet<String>,
    default_wobble: HashSet<String>,
}

impl Curves {
    pub(super) fn new(project: &Project) -> Self {
        let paths = project
            .objects
            .iter()
            .filter_map(|object| {
                let resolved = project.resolve_clone(object);
                let path = match &resolved.as_ref().unwrap_or(object).data {
                    ObjectData::Shape {
                        kind: ShapeKind::Ellipse,
                        ..
                    } => Path::Loop,
                    ObjectData::Shape { corner_radius, .. } if *corner_radius <= 0. => {
                        Path::Corners
                    }
                    ObjectData::Polygon { .. } => Path::Corners,
                    ObjectData::Star {
                        bulge,
                        corner_radius,
                        corner_radii,
                        ..
                    } if *bulge == 0.
                        && *corner_radius <= 0.
                        && corner_radii.iter().all(|&r| r <= 0.) =>
                    {
                        Path::Corners
                    }
                    _ => return None,
                };
                Some((object.id.to_string(), path))
            })
            .collect();
        let mut wobble = HashSet::new();
        let mut default_wobble = HashSet::new();
        for layer in &project.layers {
            for (index, entry) in layer.entries.iter().enumerate() {
                if entry
                    .galvo
                    .as_ref()
                    .and_then(|g| g.wobble.as_ref())
                    .is_some_and(|w| w.enabled)
                {
                    wobble.insert(entry.id.to_string());
                    if index == 0 {
                        default_wobble.insert(layer.id.to_string());
                    }
                }
            }
        }
        Self {
            paths,
            wobble,
            default_wobble,
        }
    }

    pub(super) fn flag(
        &self,
        program: &mut GalvoProgram,
        points: &[Point2D],
        object: Option<&str>,
        layer: &str,
        entry: &str,
    ) {
        if points.len() < 3 {
            return;
        }
        let path = if self.wobble.contains(entry)
            || (entry.is_empty() && self.default_wobble.contains(layer))
        {
            Path::Loop
        } else {
            object
                .and_then(|id| self.paths.get(id).copied())
                .unwrap_or(Path::Mixed)
        };
        let mut flags = Vec::new();
        let mut previous_bend = None;
        for (i, triple) in points.windows(3).enumerate() {
            let [a, b, c] = [triple[0], triple[1], triple[2]];
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let (ex, ey) = (c.x - b.x, c.y - b.y);
            let dot = dx * ex + dy * ey;
            let cross = dx * ey - dy * ex;
            // Keep reversals and sharp turns. For mixed outlines (e.g. text),
            // require adjacent gentle turns in the same direction so isolated
            // shallow corners remain corners.
            let bend = match path {
                Path::Mixed if dot > 0. && cross != 0. && 3. * cross * cross <= dot * dot => {
                    Some(cross.is_sign_positive())
                }
                _ => None,
            };
            let consecutive = bend.is_some() && bend == previous_bend;
            previous_bend = bend;
            let loop_sample = matches!(path, Path::Loop) && cross * cross <= 3. * dot * dot;
            if dot > 0. && (cross == 0. || loop_sample || consecutive) {
                if flags.is_empty() {
                    flags.resize(points.len(), false);
                }
                if consecutive {
                    flags[i] = true;
                }
                flags[i + 1] = true;
            }
        }
        if !flags.is_empty() {
            program
                .smooth_points
                .resize_with(program.strokes.len(), Vec::new);
            program.smooth_points.push(flags);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn star_with_only_one_rounded_vertex_preserves_sharp_tips() {
        use beambench_common::geometry::Bounds;
        use beambench_core::{Layer, OperationType, ProjectObject};
        let mut project = Project::new("Star");
        let star = ProjectObject::new(
            "Star",
            Layer::new("Star", OperationType::Line).id,
            Bounds::new(Point2D::zero(), Point2D::new(20., 20.)),
            ObjectData::Star {
                points: 5,
                bulge: 0.,
                ratio: 0.5,
                dual_radius: false,
                ratio2: None,
                corner_radius: 0.,
                corner_radii: vec![1., 0., 0., 0., 0., 0., 0., 0., 0., 0.],
            },
        );
        let id = star.id.to_string();
        project.objects.push(star);
        let mut program = GalvoProgram::default();
        let points =
            [(0., 0.), (1., 0.), (2., 0.2), (3., 0.6), (2., 2.)].map(|(x, y)| Point2D::new(x, y));
        Curves::new(&project).flag(&mut program, &points, Some(&id), "", "");
        assert!(program.is_smooth(0, 1) && program.is_smooth(0, 2));
        assert!(!program.is_smooth(0, 3));
    }

    #[test]
    fn mixed_outlines_keep_isolated_corners_and_reversals() {
        let paths = Curves {
            paths: HashMap::from([("text".into(), Path::Mixed)]),
            wobble: HashSet::new(),
            default_wobble: HashSet::new(),
        };
        let mut program = GalvoProgram::default();
        let points = [
            (0., 0.),
            (1., 0.),
            (2., 0.2),
            (3., 0.6),
            (3., 1.6),
            (3.25, 2.6),
            (3.5, 3.6),
            (3.25, 2.6),
        ]
        .map(|(x, y)| Point2D::new(x, y));
        paths.flag(&mut program, &points, Some("text"), "", "");
        // Two small successive turns on the arc, a sharp bend, an isolated
        // shallow turn, a straight join, and a reversal.
        assert_eq!(
            program.smooth_points[0],
            [false, true, true, false, false, true, false, false]
        );
    }
}
