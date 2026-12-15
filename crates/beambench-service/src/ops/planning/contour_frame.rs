//! The path a galvo's positioning light follows to trace the real edges of a
//! job: every shape's outside edge in turn, joined into one closed loop.
use beambench_common::geometry::Point2D;
use beambench_core::object::{ObjectData, ProjectObject};

use crate::error::{ServiceError, ServiceResult};

/// The most positions one loop holds, its return to the start included. One
/// loop then fits the batch a G3 frame is sent in.
pub(crate) const LOOP_POINTS: usize = 500;
/// Edges are flattened and first simplified to this, in millimeters.
const FINE_MM: f64 = 0.1;
/// Past this much simplification a shape no longer reads as itself.
const COARSE_MM: f64 = 2.0;
const SAME_POINT_MM: f64 = 1e-6;

/// One edge to trace. A closed edge does not repeat its first point.
#[derive(Clone, Debug, PartialEq)]
struct Edge {
    points: Vec<Point2D>,
    closed: bool,
}

impl Edge {
    /// The positions this edge adds to the loop. A closed edge returns to
    /// where it was entered. An open one is traced there and back, so the
    /// light never cuts a corner the artwork does not have.
    fn loop_points(&self) -> usize {
        match (self.closed, self.points.len()) {
            (true, n) => n + 1,
            // A lone straight line gains its midpoint.
            (false, 2) => 5,
            (false, n) => 2 * n - 1,
        }
    }
}

fn loop_points(edges: &[Edge]) -> usize {
    edges.iter().map(Edge::loop_points).sum::<usize>() + 1
}

fn ring_area(ring: &[Point2D]) -> f64 {
    let n = ring.len();
    (0..n)
        .map(|i| ring[i].x * ring[(i + 1) % n].y - ring[(i + 1) % n].x * ring[i].y)
        .sum::<f64>()
        .abs()
        / 2.0
}

fn inside(ring: &[Point2D], p: Point2D) -> bool {
    let n = ring.len();
    let mut within = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            within = !within;
        }
    }
    within
}

/// The rectangle an object's bounds make once it is rotated into place.
fn placed_rectangle(object: &ProjectObject) -> Edge {
    let bounds = &object.bounds;
    let center = bounds.min.lerp(&bounds.max, 0.5);
    let points = [
        bounds.min,
        Point2D::new(bounds.max.x, bounds.min.y),
        bounds.max,
        Point2D::new(bounds.min.x, bounds.max.y),
    ]
    .iter()
    .map(|corner| object.transform.apply_around_center(corner, &center))
    .collect();
    Edge {
        points,
        closed: true,
    }
}

/// The outside edges of one object. An image, a barcode and anything with no
/// outline of its own trace as the rectangle they fill.
fn object_edges(object: &ProjectObject) -> Vec<Edge> {
    let path = match object.data {
        ObjectData::Barcode { .. } | ObjectData::RasterImage { .. } => None,
        _ => beambench_core::vector::convert::object_to_world_vecpath(object),
    };
    let mut edges: Vec<Edge> = path
        .map(|path| beambench_core::vector::flatten::flatten_vecpath(&path, FINE_MM))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|polyline| {
            let mut points = polyline.points;
            if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
                return None;
            }
            points.dedup_by(|a, b| a.distance_to(b) <= SAME_POINT_MM);
            // A path drawn back to its start is closed, whether or not it says so.
            let meets = points.len() >= 4
                && points[0].distance_to(&points[points.len() - 1]) <= SAME_POINT_MM;
            if meets {
                points.pop();
            }
            let closed = (polyline.closed || meets) && points.len() >= 3;
            (points.len() >= 2).then_some(Edge { points, closed })
        })
        .collect();
    // Only outside edges: a closed edge inside a larger one of the same
    // object is a hole, such as the middle of an O.
    let rings: Vec<(Vec<Point2D>, f64)> = edges
        .iter()
        .filter(|edge| edge.closed)
        .map(|edge| (edge.points.clone(), ring_area(&edge.points)))
        .collect();
    edges.retain(|edge| {
        !edge.closed || {
            let area = ring_area(&edge.points);
            // Most of its points, so a hole that touches the outer edge at
            // a point or two is still a hole.
            !rings.iter().any(|(ring, other)| {
                *other > area
                    && 2 * edge.points.iter().filter(|p| inside(ring, **p)).count()
                        > edge.points.len()
            })
        }
    });
    if edges.is_empty() {
        edges.push(placed_rectangle(object));
    }
    edges
}

fn line_distance(p: Point2D, a: Point2D, b: Point2D) -> f64 {
    let length = a.distance_to(&b);
    if length <= SAME_POINT_MM {
        return p.distance_to(&a);
    }
    ((b.x - a.x) * (a.y - p.y) - (a.x - p.x) * (b.y - a.y)).abs() / length
}

/// Keep the points of an open run that stand more than `tolerance` off the
/// straight line between the points kept either side. Both ends stay.
fn fewer_points(points: &[Point2D], tolerance: f64) -> Vec<Point2D> {
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut spans = vec![(0, points.len() - 1)];
    while let Some((first, last)) = spans.pop() {
        let farthest = (first + 1..last)
            .map(|i| (i, line_distance(points[i], points[first], points[last])))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((index, distance)) = farthest
            && distance > tolerance
        {
            keep[index] = true;
            spans.push((first, index));
            spans.push((index, last));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(point, kept)| kept.then_some(*point))
        .collect()
}

fn simpler(edge: &Edge, tolerance: f64) -> Edge {
    if !edge.closed {
        return Edge {
            points: fewer_points(&edge.points, tolerance),
            closed: false,
        };
    }
    // A ring has no ends to hold on to. Split it at its first point and the
    // point farthest from it, and simplify the two halves.
    let ring = &edge.points;
    let far = (1..ring.len())
        .max_by(|&a, &b| {
            ring[0]
                .distance_to(&ring[a])
                .total_cmp(&ring[0].distance_to(&ring[b]))
        })
        .expect("a ring has at least three points");
    let mut second: Vec<Point2D> = ring[far..].to_vec();
    second.push(ring[0]);
    let mut points = fewer_points(&ring[..=far], tolerance);
    points.extend(&fewer_points(&second, tolerance)[1..]);
    points.pop();
    if points.len() < 3 {
        // Never flatter than a triangle: keep the point that stands farthest
        // off the line the ring was reduced to.
        let at = (1..ring.len())
            .filter(|&index| index != far)
            .max_by(|&a, &b| {
                line_distance(ring[a], ring[0], ring[far])
                    .total_cmp(&line_distance(ring[b], ring[0], ring[far]))
            })
            .expect("a ring has at least three points");
        points.insert(if at < far { 1 } else { points.len() }, ring[at]);
    }
    Edge {
        points,
        closed: true,
    }
}

/// An object reduced to the outline stretched tight around it.
fn stretched_around(object: &ProjectObject) -> Edge {
    let points: Vec<Point2D> = beambench_core::rubber_band_outline(std::slice::from_ref(object))
        .subpaths
        .first()
        .map(|subpath| {
            subpath
                .commands
                .iter()
                .filter_map(|command| match command {
                    beambench_common::path::PathCommand::MoveTo { x, y }
                    | beambench_common::path::PathCommand::LineTo { x, y } => {
                        Some(Point2D::new(*x, *y))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut points = points;
    points.dedup_by(|a, b| a.distance_to(b) <= SAME_POINT_MM);
    if points.len() > 1 && points[0].distance_to(&points[points.len() - 1]) <= SAME_POINT_MM {
        points.pop();
    }
    if points.len() < 3 {
        return placed_rectangle(object);
    }
    simpler(
        &Edge {
            points,
            closed: true,
        },
        COARSE_MM,
    )
}

/// The edges to trace, simplified until one loop holds them all.
fn edges_within_budget(objects: &[ProjectObject]) -> ServiceResult<Vec<Edge>> {
    let too_many = || {
        ServiceError::invalid_state(
            "[frame_trace_too_many_shapes] This job has too many separate shapes to trace in one loop. Use the Outline or Box frame instead.",
        )
        .with_details(serde_json::json!({ "kind": "frame_trace_too_many_shapes" }))
    };
    // Even gone around as a whole, an object takes a triangle and its return.
    if objects.len() * 4 + 1 > LOOP_POINTS {
        return Err(too_many());
    }
    let exact: Vec<Vec<Edge>> = objects.iter().map(object_edges).collect();
    // An object with too many edges to follow each one is gone around as a
    // whole, the busiest first, until the loop fits at its coarsest.
    let mut coarse: Vec<Vec<Edge>> = exact
        .iter()
        .map(|edges| edges.iter().map(|edge| simpler(edge, COARSE_MM)).collect())
        .collect();
    let mut whole = vec![false; objects.len()];
    while loop_points(&coarse.concat()) > LOOP_POINTS {
        let busiest = (0..objects.len())
            .filter(|&index| !whole[index])
            .max_by_key(|&index| loop_points(&coarse[index]))
            .ok_or_else(too_many)?;
        whole[busiest] = true;
        coarse[busiest] = vec![stretched_around(&objects[busiest])];
    }
    // Then the finest tracing of the rest that still fits.
    let mut tolerance = FINE_MM;
    while tolerance < COARSE_MM {
        let edges: Vec<Edge> = (0..objects.len())
            .flat_map(|index| {
                if whole[index] {
                    coarse[index].clone()
                } else {
                    exact[index]
                        .iter()
                        .map(|edge| simpler(edge, tolerance))
                        .collect()
                }
            })
            .collect();
        if loop_points(&edges) <= LOOP_POINTS {
            return Ok(edges);
        }
        tolerance *= 1.5;
    }
    Ok(coarse.concat())
}

/// Where an edge is entered so the hop from `from` is shortest: any point of
/// a closed edge, either end of an open one.
fn nearest_entry(edge: &Edge, from: Point2D) -> (usize, f64) {
    let candidates: Vec<usize> = if edge.closed {
        (0..edge.points.len()).collect()
    } else {
        vec![0, edge.points.len() - 1]
    };
    candidates
        .into_iter()
        .map(|index| (index, edge.points[index].distance_to(&from)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("an edge has points")
}

/// The positions that trace `edge` from the point it is entered at and bring
/// the light back to that point.
fn traced(edge: &Edge, entry: usize) -> Vec<Point2D> {
    let n = edge.points.len();
    if edge.closed {
        return (0..=n)
            .map(|step| edge.points[(entry + step) % n])
            .collect();
    }
    let mut run = edge.points.clone();
    if entry != 0 {
        run.reverse();
    }
    if n == 2 {
        let middle = run[0].lerp(&run[1], 0.5);
        return vec![run[0], middle, run[1], middle, run[0]];
    }
    let back: Vec<Point2D> = run.iter().rev().skip(1).copied().collect();
    run.extend(back);
    run
}

/// One closed loop over the outside edges of `objects`: its last position is
/// its first. The light hops from each edge to the nearest one left.
pub(crate) fn contour_loop(objects: &[ProjectObject]) -> ServiceResult<Vec<Point2D>> {
    let mut left = edges_within_budget(objects)?;
    if left.is_empty() {
        return Err(ServiceError::invalid_state("No geometry to frame"));
    }
    let mut cycle: Vec<Point2D> = Vec::with_capacity(LOOP_POINTS);
    let mut at = left[0].points[0];
    while !left.is_empty() {
        let (index, entry) = left
            .iter()
            .enumerate()
            .map(|(index, edge)| {
                let (entry, distance) = nearest_entry(edge, at);
                (index, entry, distance)
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(index, entry, _)| (index, entry))
            .expect("edges are left");
        let edge = left.remove(index);
        at = edge.points[entry];
        cycle.extend(traced(&edge, entry));
    }
    // Start on a position the loop passes once, so the loop meets its own
    // start only when a lap is over.
    let once = (0..cycle.len())
        .find(|&i| cycle.iter().filter(|p| **p == cycle[i]).count() == 1)
        .unwrap_or(0);
    cycle.rotate_left(once);
    cycle.push(cycle[0]);
    cycle.dedup();
    if cycle.len() < 4 {
        return Err(ServiceError::invalid_state("No geometry to frame"));
    }
    Ok(cycle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::geometry::{Bounds, Transform2D};
    use beambench_core::LayerId;
    use beambench_core::object::ShapeKind;

    fn object(bounds: (f64, f64, f64, f64), data: ObjectData) -> ProjectObject {
        ProjectObject::new(
            "Object",
            LayerId::new(),
            Bounds::new(
                Point2D::new(bounds.0, bounds.1),
                Point2D::new(bounds.2, bounds.3),
            ),
            data,
        )
    }

    fn rectangle(x: f64, y: f64, w: f64, h: f64) -> ProjectObject {
        object(
            (x, y, x + w, y + h),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: w,
                height: h,
                corner_radius: 0.0,
            },
        )
    }

    fn path(bounds: (f64, f64, f64, f64), d: &str) -> ProjectObject {
        object(
            bounds,
            ObjectData::VectorPath {
                path_data: d.to_owned(),
                closed: false,
                ruler_guide_axis: None,
            },
        )
    }

    fn has(points: &[Point2D], x: f64, y: f64) -> bool {
        points
            .iter()
            .any(|p| p.distance_to(&Point2D::new(x, y)) < 1e-6)
    }

    /// Every straight piece of the loop lies on one of these segments.
    fn follows(points: &[Point2D], segments: &[((f64, f64), (f64, f64))]) -> bool {
        points.windows(2).all(|pair| {
            segments.iter().any(|(a, b)| {
                let (a, b) = (Point2D::new(a.0, a.1), Point2D::new(b.0, b.1));
                pair.iter().all(|p| {
                    line_distance(*p, a, b) < 1e-6
                        && p.distance_to(&a) + p.distance_to(&b) - a.distance_to(&b) < 1e-6
                })
            })
        })
    }

    #[test]
    fn a_shape_traces_its_own_corners_and_closes() {
        let tour = contour_loop(&[rectangle(10., 20., 30., 40.)]).unwrap();
        assert_eq!(tour.len(), 5);
        assert_eq!(tour.first(), tour.last());
        for (x, y) in [(10., 20.), (40., 20.), (40., 60.), (10., 60.)] {
            assert!(has(&tour, x, y));
        }
    }

    #[test]
    fn holes_are_left_out_and_outer_edges_kept() {
        // A square with a square hole, and a separate square beside it.
        let ring = path(
            (0., 0., 20., 20.),
            "M0 0 L20 0 L20 20 L0 20 Z M5 5 L15 5 L15 15 L5 15 Z",
        );
        let edges = object_edges(&ring);
        assert_eq!(edges.len(), 1);
        assert!((ring_area(&edges[0].points) - 400.).abs() < 1e-6);
        let tour = contour_loop(&[ring, rectangle(50., 0., 10., 10.)]).unwrap();
        assert!(!has(&tour, 5., 5.));
        assert!(has(&tour, 60., 10.));
        assert_eq!(tour.first(), tour.last());
    }

    #[test]
    fn a_path_drawn_back_to_its_start_counts_as_closed() {
        let unclosed = path(
            (0., 0., 20., 20.),
            "M0 0 L20 0 L20 20 L0 20 L0 0 M5 5 L15 5 L15 15 L5 15 L5 5",
        );
        let edges = object_edges(&unclosed);
        assert_eq!(edges.len(), 1);
        assert!(edges[0].closed);
        assert_eq!(edges[0].points.len(), 4);
    }

    #[test]
    fn an_open_path_is_traced_there_and_back_without_a_shortcut() {
        let open = path((0., 0., 20., 10.), "M0 0 L20 0 L20 10");
        let tour = contour_loop(&[open]).unwrap();
        assert_eq!(tour.first(), tour.last());
        assert!(follows(
            &tour,
            &[((0., 0.), (20., 0.)), ((20., 0.), (20., 10.))]
        ));
        assert!(has(&tour, 0., 0.) && has(&tour, 20., 10.));
    }

    #[test]
    fn a_lone_line_makes_a_loop_long_enough_to_send() {
        let line = path((0., 0., 20., 0.), "M0 0 L20 0");
        let tour = contour_loop(&[line]).unwrap();
        assert_eq!(tour.len(), 5);
        assert_eq!(tour.first(), tour.last());
        assert!(follows(&tour, &[((0., 0.), (20., 0.))]));
    }

    #[test]
    fn an_image_traces_as_the_rectangle_it_fills() {
        let mut image = object(
            (0., 0., 20., 10.),
            ObjectData::RasterImage {
                asset_key: "missing".into(),
                original_width_px: 10,
                original_height_px: 5,
                adjustments: None,
                masks: Vec::new(),
            },
        );
        image.transform = Transform2D::rotate(std::f64::consts::FRAC_PI_2);
        let tour = contour_loop(&[image]).unwrap();
        assert_eq!(tour.len(), 5);
        // Rotated a quarter turn about its center (10, 5).
        assert!(has(&tour, 15., -5.) && has(&tour, 5., 15.));
    }

    #[test]
    fn the_loop_starts_where_it_passes_only_once() {
        let tour = contour_loop(&[
            rectangle(0., 0., 10., 10.),
            rectangle(30., 0., 10., 10.),
            path((0., 30., 10., 30.), "M0 30 L10 30"),
        ])
        .unwrap();
        let start = tour[0];
        assert_eq!(tour.iter().filter(|p| **p == start).count(), 2);
        assert_eq!(tour.last(), Some(&start));
    }

    #[test]
    fn a_dense_curve_is_simplified_to_fit_one_loop() {
        let circles: Vec<ProjectObject> = (0..30)
            .map(|i| {
                let x = f64::from(i % 6) * 25.;
                let y = f64::from(i / 6) * 25.;
                object(
                    (x, y, x + 20., y + 20.),
                    ObjectData::Shape {
                        kind: ShapeKind::Ellipse,
                        width: 20.,
                        height: 20.,
                        corner_radius: 0.,
                    },
                )
            })
            .collect();
        let exact: usize = circles
            .iter()
            .flat_map(object_edges)
            .map(|edge| edge.points.len())
            .sum();
        assert!(exact > LOOP_POINTS);
        let tour = contour_loop(&circles).unwrap();
        assert!(tour.len() <= LOOP_POINTS);
        // Every circle is still visited, and still round rather than a line.
        for circle in &circles {
            let center = circle.bounds.min.lerp(&circle.bounds.max, 0.5);
            let on_it = tour
                .iter()
                .filter(|p| (p.distance_to(&center) - 10.).abs() < 0.5)
                .count();
            assert!(on_it >= 4, "{on_it}");
        }
    }

    #[test]
    fn a_closed_ring_never_collapses_below_a_triangle() {
        let ring = Edge {
            points: (0..40)
                .map(|i| {
                    let a = f64::from(i) / 40. * std::f64::consts::TAU;
                    Point2D::new(a.cos(), a.sin())
                })
                .collect(),
            closed: true,
        };
        let reduced = simpler(&ring, 100.);
        assert!(reduced.closed);
        assert_eq!(reduced.points.len(), 3);
        assert!(ring_area(&reduced.points) > 0.1);
    }

    #[test]
    fn too_many_shapes_fall_back_to_each_objects_outline_then_refuse() {
        // One object of many small squares: followed as its stretched outline.
        let d: String = (0..200)
            .map(|i| {
                let (x, y) = (f64::from(i % 20) * 3., f64::from(i / 20) * 3.);
                format!(
                    "M{x} {y} L{} {y} L{} {} L{x} {} Z ",
                    x + 2.,
                    x + 2.,
                    y + 2.,
                    y + 2.
                )
            })
            .collect();
        let grid = path((0., 0., 59., 29.), &d);
        let tour = contour_loop(std::slice::from_ref(&grid)).unwrap();
        assert_eq!(tour.len(), 5);
        assert!(has(&tour, 0., 0.) && has(&tour, 59., 29.));
        // A simple shape beside it is still followed along its own edge.
        let beside = object(
            (80., 0., 100., 20.),
            ObjectData::Shape {
                kind: ShapeKind::Ellipse,
                width: 20.,
                height: 20.,
                corner_radius: 0.,
            },
        );
        let tour = contour_loop(&[grid, beside]).unwrap();
        assert!(tour.len() > 20 && tour.len() <= LOOP_POINTS);
        assert!(has(&tour, 0., 0.) && has(&tour, 59., 29.));

        let many: Vec<ProjectObject> = (0..150)
            .map(|i| rectangle(f64::from(i % 15) * 3., f64::from(i / 15) * 3., 2., 2.))
            .collect();
        let error = contour_loop(&many).unwrap_err();
        assert!(error.message.contains("[frame_trace_too_many_shapes]"));
    }
    #[test]
    fn a_barcode_traces_as_one_rectangle_not_its_bars() {
        let mut barcode = object(
            (10., 10., 60., 30.),
            ObjectData::Barcode {
                barcode_type: beambench_common::BarcodeType::Code128,
                data: "ABC123".into(),
                width: 50.,
                height: 20.,
                options: Default::default(),
                variable_text: None,
            },
        );
        barcode.transform = Transform2D::rotate(std::f64::consts::FRAC_PI_2);
        let tour = contour_loop(&[barcode]).unwrap();
        assert_eq!(tour.len(), 5);
        // Rotated a quarter turn about its center (35, 20).
        assert!(has(&tour, 45., -5.) && has(&tour, 25., 45.));
    }

    #[test]
    fn a_closed_path_that_is_only_a_line_still_frames() {
        let flat = path((0., 0., 20., 0.), "M0 0 L10 0 L20 0 Z");
        let tour = contour_loop(&[flat]).unwrap();
        assert!(tour.len() >= 4);
        assert_eq!(tour.first(), tour.last());
        assert!(follows(&tour, &[((0., 0.), (20., 0.))]));
        let ring = Edge {
            points: vec![
                Point2D::new(0., 0.),
                Point2D::new(10., 0.),
                Point2D::new(20., 0.),
            ],
            closed: true,
        };
        let reduced = simpler(&ring, 100.).points;
        assert_eq!(reduced.len(), 3);
        assert!(reduced[0] != reduced[1] && reduced[1] != reduced[2]);
    }

    #[test]
    fn a_hole_that_touches_the_outer_edge_is_still_left_out() {
        // The hole's first point sits on the outer edge.
        let touching = path(
            (0., 0., 20., 20.),
            "M0 0 L20 0 L20 20 L0 20 Z M10 0 L15 10 L10 15 L5 10 Z",
        );
        let edges = object_edges(&touching);
        assert_eq!(edges.len(), 1);
        assert!((ring_area(&edges[0].points) - 400.).abs() < 1e-6);
    }
}
