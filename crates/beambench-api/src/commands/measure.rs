use beambench_common::geometry::Point2D as Point;
use beambench_core::{
    ObjectData, ShapeKind,
    vector::{
        convert::object_to_world_vecpath_resolved, flatten::flatten_vecpath, offset::signed_area,
    },
};
use beambench_service::ServiceContext;
use serde_json::{Value, json};
use std::sync::Arc;

type Segment = (Point, Point);
fn projection(point: Point, (a, b): Segment) -> Point {
    let (x, y) = (b.x - a.x, b.y - a.y);
    let d = x * x + y * y;
    if d == 0.0 {
        return a;
    }
    let t = (((point.x - a.x) * x + (point.y - a.y) * y) / d).clamp(0., 1.);
    Point {
        x: a.x + x * t,
        y: a.y + y * t,
    }
}

fn nearest((a, b): Segment, (c, d): Segment) -> Segment {
    let (x, y, u, v) = (b.x - a.x, b.y - a.y, d.x - c.x, d.y - c.y);
    let det = x * v - y * u;
    if det != 0.0 {
        let t = ((c.x - a.x) * v - (c.y - a.y) * u) / det;
        let s = ((c.x - a.x) * y - (c.y - a.y) * x) / det;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&s) {
            let p = Point {
                x: a.x + x * t,
                y: a.y + y * t,
            };
            return (p, p);
        }
    }
    [
        (a, projection(a, (c, d))),
        (b, projection(b, (c, d))),
        (projection(c, (a, b)), c),
        (projection(d, (a, b)), d),
    ]
    .into_iter()
    .min_by(|(p, q), (r, s)| p.distance_to(q).total_cmp(&r.distance_to(s)))
    .unwrap()
}

/// Measure linear distance (2 XY points), angle (4 points), ellipse radius, objects or gap (2 IDs). Units are mm. Curves use a 0.01 mm tolerance.
pub fn measure_artwork(
    svc: Arc<ServiceContext>,
    mode: String,
    points: Option<Vec<[f64; 2]>>,
    object_ids: Option<Vec<uuid::Uuid>>,
) -> Result<Value, String> {
    let points = points.unwrap_or_default();
    match (mode.as_str(),points.as_slice()){
        ("linear",[[x,y],[u,v]])=>return Ok(json!({"length_mm":(u-x).hypot(v-y),"dx_mm":u-x,"dy_mm":v-y,"angle_deg":(v-y).atan2(u-x).to_degrees()})),
        ("angle",[[x,y],[u,v],[a,b],[c,d]])=>{
            let angle=((v-y).atan2(u-x)-(d-b).atan2(c-a)).to_degrees().abs();
            return Ok(json!({"angle_deg":angle.min(360.0-angle)}))
        }
        ("objects"|"radius"|"gap",_)=>{}
        _=>return Err("Use linear with two points, angle with four, or objects, radius or gap with object IDs".into())
    }
    let ids = object_ids.unwrap_or_default();
    if ids.is_empty()
        || (mode == "gap" && (ids.len() != 2 || ids[0] == ids[1]))
        || (mode == "radius" && ids.len() != 1)
    {
        return Err("Check the number of distinct objects".into());
    }
    let project = beambench_service::ops::planning::current_project(&svc).map_err(String::from)?;
    let mut groups = Vec::new();
    let mut metrics = Vec::new();
    for id in ids {
        let obj = project
            .objects
            .iter()
            .find(|o| *o.id.as_uuid() == id)
            .ok_or("Unknown object ID")?;
        if mode == "radius" {
            if !matches!(
                obj.data,
                ObjectData::Shape {
                    kind: ShapeKind::Ellipse,
                    ..
                }
            ) {
                return Err("Choose an ellipse".into());
            }
            let t = &obj.transform;
            return Ok(
                json!({"radius_x_mm":obj.bounds.width()*t.a.hypot(t.b)/2.0,"radius_y_mm":obj.bounds.height()*t.c.hypot(t.d)/2.0}),
            );
        }
        let mut segments = Vec::new();
        let mut area = None;
        let bounds = obj.world_bounds();
        if let Some(path) = object_to_world_vecpath_resolved(obj, &project) {
            for line in flatten_vecpath(&path, 0.01) {
                let p = &line.points;
                if p.len() < 2 {
                    continue;
                }
                segments.extend(p.windows(2).map(|w| (w[0], w[1])));
                if line.closed {
                    *area.get_or_insert(0.0) += signed_area(p);
                    segments.push((p[p.len() - 1], p[0]));
                }
            }
        } else {
            let (a, b) = (bounds.min, bounds.max);
            let p = [a, Point { x: b.x, y: a.y }, b, Point { x: a.x, y: b.y }, a];
            segments.extend(p.windows(2).map(|w| (w[0], w[1])));
        }
        let length: f64 = segments.iter().map(|(a, b)| a.distance_to(b)).sum();
        metrics.push(json!({"id":id,"bounds":bounds,"perimeter_mm":length,"area_mm2":area.map(f64::abs),"bounds_only":area.is_none() && !matches!(obj.data,ObjectData::VectorPath{..})}));
        groups.push(segments);
    }
    if mode == "gap" {
        let (a, b) = groups[0]
            .iter()
            .flat_map(|a| groups[1].iter().map(move |b| nearest(*a, *b)))
            .min_by(|(p, q), (r, s)| p.distance_to(q).total_cmp(&r.distance_to(s)))
            .ok_or("Missing geometry")?;
        return Ok(json!({"length_mm":a.distance_to(&b),"start":a,"end":b}));
    }
    Ok(json!(metrics))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gap_includes_intersections_and_midpoints() {
        let p = |x, y| Point { x, y };
        let horizontal = (p(0., 1.), p(8., 1.));
        let (a, b) = nearest(horizontal, (p(3., 0.), p(3., 4.)));
        assert_eq!(a.distance_to(&b), 0.);
        let (a, b) = nearest(horizontal, (p(3., 4.), p(3., 6.)));
        assert_eq!(a.distance_to(&b), 3.);
    }
}
