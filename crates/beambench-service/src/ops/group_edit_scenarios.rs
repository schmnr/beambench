//! A group is only a frame around its members. The canvas, the planner and
//! the output read each member's own position, visibility, layer and power,
//! so an edit aimed at a group must reach its members, and an edit made inside
//! a group must leave the group's frame around its artwork.
//!
//! These scenarios drive the same service calls the desktop screens make. The
//! last one is the guard: every edit in its table has to keep each group's
//! frame fitted to its members. Add new object edits to that table.

use std::sync::Arc;

use beambench_common::{Bounds, Point2D, Transform2D};
use beambench_core::object::LayerRef;
use beambench_core::{
    Layer, ObjectData, ObjectId, OperationType, Project, ProjectObject, ShapeKind,
};

use crate::ServiceContext;
use crate::ops::project::{self as project_ops, UpdateObjectInput};
use crate::ops::workflows::project::{self as desktop, BoundsEntry};

struct Scene {
    svc: Arc<ServiceContext>,
    /// Leaf directly inside `outer`.
    a: ObjectId,
    /// Leaf inside `inner`.
    b: ObjectId,
    /// Group nested inside `outer`.
    inner: ObjectId,
    outer: ObjectId,
    /// Leaf outside every group.
    loose: ObjectId,
    layer: LayerRef,
    other_layer: LayerRef,
    image_layer: LayerRef,
}

fn bounds(min: (f64, f64), max: (f64, f64)) -> Bounds {
    Bounds::new(Point2D::new(min.0, min.1), Point2D::new(max.0, max.1))
}

fn add_rect(project: &mut Project, layer: LayerRef, name: &str, frame: Bounds) -> ObjectId {
    project
        .add_object(ProjectObject::new(
            name,
            layer,
            frame,
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: frame.width(),
                height: frame.height(),
                corner_radius: 0.0,
            },
        ))
        .id
}

fn add_group(
    project: &mut Project,
    layer: LayerRef,
    name: &str,
    children: Vec<ObjectId>,
    frame: Bounds,
) -> ObjectId {
    project
        .add_object(ProjectObject::new(
            name,
            layer,
            frame,
            ObjectData::Group { children },
        ))
        .id
}

/// outer (0,0)-(40,40) holds `a` (0,0)-(10,10) and inner, which holds
/// `b` (20,20)-(40,40). `loose` (100,100)-(110,110) is ungrouped.
fn scene() -> Scene {
    let svc = Arc::new(ServiceContext::new());
    let mut project = Project::new("groups");
    let layer = project.ensure_default_layer();
    let other_layer = project
        .add_layer(Layer::new("Other", OperationType::Line))
        .id;
    let image_layer = project
        .add_layer(Layer::new("Image", OperationType::Image))
        .id;
    let a = add_rect(&mut project, layer, "a", bounds((0.0, 0.0), (10.0, 10.0)));
    let b = add_rect(&mut project, layer, "b", bounds((20.0, 20.0), (40.0, 40.0)));
    let inner = add_group(
        &mut project,
        layer,
        "inner",
        vec![b],
        bounds((20.0, 20.0), (40.0, 40.0)),
    );
    let outer = add_group(
        &mut project,
        layer,
        "outer",
        vec![a, inner],
        bounds((0.0, 0.0), (40.0, 40.0)),
    );
    let loose = add_rect(
        &mut project,
        layer,
        "loose",
        bounds((100.0, 100.0), (110.0, 110.0)),
    );
    *svc.project.lock().unwrap() = Some(project);
    Scene {
        svc,
        a,
        b,
        inner,
        outer,
        loose,
        layer,
        other_layer,
        image_layer,
    }
}

impl Scene {
    fn object(&self, id: ObjectId) -> ProjectObject {
        self.svc
            .project
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .find_object(id)
            .unwrap_or_else(|| panic!("object {id} is gone"))
            .clone()
    }

    fn frame(&self, id: ObjectId) -> ((f64, f64), (f64, f64)) {
        let frame = self.object(id).bounds;
        ((frame.min.x, frame.min.y), (frame.max.x, frame.max.y))
    }

    fn ids(&self, ids: &[ObjectId]) -> Vec<String> {
        ids.iter().map(ToString::to_string).collect()
    }

    fn members(&self) -> [ObjectId; 4] {
        [self.outer, self.a, self.inner, self.b]
    }

    fn update(&self, id: ObjectId, input: UpdateObjectInput) {
        project_ops::update_object(&self.svc, id, input).unwrap();
    }
}

fn boxed(object: &ProjectObject) -> Bounds {
    let center = Point2D::new(
        (object.bounds.min.x + object.bounds.max.x) / 2.0,
        (object.bounds.min.y + object.bounds.max.y) / 2.0,
    );
    let corners = [
        object.bounds.min,
        Point2D::new(object.bounds.max.x, object.bounds.min.y),
        object.bounds.max,
        Point2D::new(object.bounds.min.x, object.bounds.max.y),
    ]
    .map(|corner| object.transform.apply_around_center(&corner, &center));
    let xs = corners.map(|corner| corner.x);
    let ys = corners.map(|corner| corner.y);
    Bounds::new(
        Point2D::new(
            xs.iter().copied().fold(f64::INFINITY, f64::min),
            ys.iter().copied().fold(f64::INFINITY, f64::min),
        ),
        Point2D::new(
            xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        ),
    )
}

/// Every group's frame is the plain box around the artwork inside it.
fn assert_group_frames_fit(project: &Project, after: &str) {
    for group in &project.objects {
        let ObjectData::Group { children } = &group.data else {
            continue;
        };
        let fitted = children
            .iter()
            .filter_map(|child| project.find_object(*child))
            .map(boxed)
            .reduce(|frame, member| frame.union(&member));
        let Some(fitted) = fitted else {
            continue;
        };
        for (actual, expected) in [
            (group.bounds.min.x, fitted.min.x),
            (group.bounds.min.y, fitted.min.y),
            (group.bounds.max.x, fitted.max.x),
            (group.bounds.max.y, fitted.max.y),
        ] {
            assert!(
                (actual - expected).abs() < 1e-6,
                "after {after}: the frame of group '{}' is {:?} but its artwork occupies {:?}",
                group.name,
                group.bounds,
                fitted,
            );
        }
        assert_eq!(
            group.transform,
            Transform2D::identity(),
            "after {after}: group '{}' must stay a plain frame",
            group.name,
        );
    }
}

#[test]
fn transform_panel_size_edit_on_a_group_resizes_its_artwork() {
    // Properties > Transformation W/H/Scale with one group selected.
    let s = scene();
    s.update(
        s.outer,
        UpdateObjectInput {
            bounds: Some(bounds((0.0, 0.0), (20.0, 20.0))),
            ..Default::default()
        },
    );

    assert_eq!(s.frame(s.outer), ((0.0, 0.0), (20.0, 20.0)));
    assert_eq!(s.frame(s.a), ((0.0, 0.0), (5.0, 5.0)));
    assert_eq!(s.frame(s.inner), ((10.0, 10.0), (20.0, 20.0)));
    assert_eq!(s.frame(s.b), ((10.0, 10.0), (20.0, 20.0)));
    match s.object(s.a).data {
        ObjectData::Shape { width, height, .. } => assert_eq!((width, height), (5.0, 5.0)),
        other => panic!("unexpected data: {other:?}"),
    }

    project_ops::undo_project(&s.svc).unwrap();
    assert_eq!(s.frame(s.a), ((0.0, 0.0), (10.0, 10.0)));
    assert_eq!(s.frame(s.b), ((20.0, 20.0), (40.0, 40.0)));
}

#[test]
fn transform_panel_size_edit_on_a_mixed_selection_resizes_grouped_artwork() {
    // Properties > Transformation W/H/Scale with a group and a loose object.
    let s = scene();
    desktop::update_object_bounds_batch(
        &s.svc,
        vec![
            BoundsEntry {
                id: s.outer.to_string(),
                bounds: bounds((0.0, 0.0), (20.0, 20.0)),
            },
            BoundsEntry {
                id: s.loose.to_string(),
                bounds: bounds((50.0, 50.0), (55.0, 55.0)),
            },
        ],
    )
    .unwrap();

    assert_eq!(s.frame(s.a), ((0.0, 0.0), (5.0, 5.0)));
    assert_eq!(s.frame(s.b), ((10.0, 10.0), (20.0, 20.0)));
    assert_eq!(s.frame(s.loose), ((50.0, 50.0), (55.0, 55.0)));
}

#[test]
fn hiding_a_group_hides_the_artwork_that_would_be_burned() {
    // Outliner eye on a group.
    let s = scene();
    s.update(
        s.outer,
        UpdateObjectInput {
            visible: Some(false),
            ..Default::default()
        },
    );
    for id in s.members() {
        assert!(
            !s.object(id).visible,
            "{} is still visible",
            s.object(id).name
        );
    }
    assert!(s.object(s.loose).visible);

    // Properties eye and the multi-selection Visible checkbox.
    desktop::set_objects_visible(&s.svc, s.ids(&[s.outer]), true).unwrap();
    for id in s.members() {
        assert!(
            s.object(id).visible,
            "{} is still hidden",
            s.object(id).name
        );
    }
    desktop::set_objects_visible(&s.svc, s.ids(&[s.outer, s.loose]), false).unwrap();
    for id in [s.a, s.b, s.loose] {
        assert!(!s.object(id).visible);
    }
}

#[test]
fn power_priority_and_lock_set_on_a_group_reach_its_artwork() {
    let s = scene();
    s.update(
        s.outer,
        UpdateObjectInput {
            power_scale: Some(0.4),
            priority: Some(7),
            locked: Some(true),
            ..Default::default()
        },
    );
    for id in s.members() {
        let object = s.object(id);
        assert_eq!(object.power_scale, 0.4, "{} power", object.name);
        assert_eq!(object.priority, 7, "{} priority", object.name);
        assert!(object.locked, "{} lock", object.name);
    }
    let loose = s.object(s.loose);
    assert_eq!(
        (loose.power_scale, loose.priority, loose.locked),
        (1.0, 0, false)
    );
}

#[test]
fn menu_lock_on_a_group_locks_its_artwork() {
    // Edit menu, right-click menu and shortcut pass only the selected group.
    let s = scene();
    desktop::lock_objects(&s.svc, s.ids(&[s.outer])).unwrap();
    for id in s.members() {
        assert!(s.object(id).locked);
    }
    desktop::unlock_objects(&s.svc, s.ids(&[s.outer])).unwrap();
    for id in s.members() {
        assert!(!s.object(id).locked);
    }
}

#[test]
fn changing_a_groups_layer_moves_its_artwork_to_that_layer() {
    // Properties layer list and the layer palette's "move selection here".
    let s = scene();
    desktop::reassign_layer(&s.svc, s.ids(&[s.outer]), s.other_layer.to_string()).unwrap();
    for id in s.members() {
        assert_eq!(
            s.object(id).layer_id,
            s.other_layer,
            "{}",
            s.object(id).name
        );
    }
    assert_eq!(s.object(s.loose).layer_id, s.layer);
}

#[test]
fn a_group_cannot_take_vector_artwork_onto_an_image_layer() {
    let s = scene();
    let error =
        desktop::reassign_layer(&s.svc, s.ids(&[s.outer]), s.image_layer.to_string()).unwrap_err();
    assert!(
        error.contains("Image layers hold only raster objects"),
        "{error}"
    );
    for id in s.members() {
        assert_eq!(s.object(id).layer_id, s.layer);
    }
}

#[test]
fn editing_artwork_inside_a_group_refits_the_frames_around_it() {
    // Double-click into the group, then resize or move one member.
    let s = scene();
    s.update(
        s.b,
        UpdateObjectInput {
            bounds: Some(bounds((20.0, 20.0), (60.0, 50.0))),
            ..Default::default()
        },
    );
    assert_eq!(s.frame(s.inner), ((20.0, 20.0), (60.0, 50.0)));
    assert_eq!(s.frame(s.outer), ((0.0, 0.0), (60.0, 50.0)));

    desktop::nudge_objects(&s.svc, s.ids(&[s.a]), -5.0, -5.0).unwrap();
    assert_eq!(s.frame(s.outer), ((-5.0, -5.0), (60.0, 50.0)));

    project_ops::undo_project(&s.svc).unwrap();
    assert_eq!(s.frame(s.outer), ((0.0, 0.0), (60.0, 50.0)));
}

/// The guard. Each entry is one object edit a screen can make. After every
/// one of them, each group's frame must still fit its artwork.
#[test]
fn every_object_edit_keeps_group_frames_fitted_to_their_artwork() {
    type Edit = fn(&Scene) -> Result<(), String>;
    let edits: [(&str, Edit); 22] = [
        ("nudge a group", |s| {
            desktop::nudge_objects(&s.svc, s.ids(&[s.outer]), 3.0, 4.0)
        }),
        ("nudge a group listed with its members", |s| {
            desktop::nudge_objects(&s.svc, s.ids(&s.members()), 3.0, 4.0)
        }),
        ("nudge a member", |s| {
            desktop::nudge_objects(&s.svc, s.ids(&[s.b]), 9.0, 0.0)
        }),
        ("move a group to a position", |s| {
            desktop::move_objects_to(&s.svc, s.ids(&[s.outer]), 12.0, 15.0)
        }),
        ("move a member to a position", |s| {
            desktop::move_objects_to(&s.svc, s.ids(&[s.a]), -20.0, 15.0)
        }),
        ("resize a group", |s| {
            desktop::update_object_bounds_batch(
                &s.svc,
                vec![BoundsEntry {
                    id: s.outer.to_string(),
                    bounds: bounds((0.0, 0.0), (80.0, 20.0)),
                }],
            )
        }),
        ("resize a nested group", |s| {
            desktop::update_object_bounds_batch(
                &s.svc,
                vec![BoundsEntry {
                    id: s.inner.to_string(),
                    bounds: bounds((20.0, 20.0), (25.0, 90.0)),
                }],
            )
        }),
        ("resize a member in a batch", |s| {
            desktop::update_object_bounds_batch(
                &s.svc,
                vec![BoundsEntry {
                    id: s.b.to_string(),
                    bounds: bounds((-30.0, 20.0), (40.0, 45.0)),
                }],
            )
        }),
        ("resize a group from the Transformation panel", |s| {
            s.update(
                s.outer,
                UpdateObjectInput {
                    bounds: Some(bounds((5.0, 5.0), (25.0, 65.0))),
                    ..Default::default()
                },
            );
            Ok(())
        }),
        ("resize a member from the Transformation panel", |s| {
            s.update(
                s.a,
                UpdateObjectInput {
                    bounds: Some(bounds((-10.0, -10.0), (10.0, 10.0))),
                    ..Default::default()
                },
            );
            Ok(())
        }),
        ("transform a member", |s| {
            s.update(
                s.b,
                UpdateObjectInput {
                    transform: Some(Transform2D::rotate(0.5)),
                    ..Default::default()
                },
            );
            Ok(())
        }),
        ("resize a member shape", |s| {
            desktop::resize_shape_object(
                &s.svc,
                s.b.to_string(),
                bounds((20.0, 20.0), (70.0, 30.0)),
            )
            .map(|_| ())
        }),
        ("rotate a group", |s| {
            desktop::rotate_objects(&s.svc, s.ids(&[s.outer]), 30.0, None, None)
        }),
        ("rotate a member", |s| {
            desktop::rotate_objects(&s.svc, s.ids(&[s.b]), 45.0, None, None)
        }),
        ("flip a group", |s| {
            desktop::flip_objects(&s.svc, s.ids(&[s.outer]), true, None, None)
        }),
        ("shear a group", |s| {
            desktop::shear_objects(&s.svc, s.ids(&[s.outer]), 0.5, 0.0, Some(20.0), Some(20.0))
        }),
        ("shear a group listed with its members", |s| {
            desktop::shear_objects(
                &s.svc,
                s.ids(&s.members()),
                0.0,
                0.3,
                Some(20.0),
                Some(20.0),
            )
        }),
        ("shear a member", |s| {
            desktop::shear_objects(&s.svc, s.ids(&[s.b]), 0.5, 0.0, Some(30.0), Some(30.0))
        }),
        ("align a group with a loose object", |s| {
            desktop::align_objects(&s.svc, s.ids(&[s.outer, s.loose]), "left".into(), None)
                .map(|_| ())
        }),
        ("duplicate a group", |s| {
            desktop::duplicate_objects(&s.svc, s.ids(&[s.outer])).map(|_| ())
        }),
        ("delete a member", |s| {
            desktop::remove_objects(&s.svc, s.ids(&[s.a])).map(|_| ())
        }),
        ("hide a group", |s| {
            desktop::set_objects_visible(&s.svc, s.ids(&[s.outer]), false)
        }),
    ];

    for (name, edit) in edits {
        let s = scene();
        edit(&s).unwrap_or_else(|error| panic!("{name} failed: {error}"));
        assert_group_frames_fit(s.svc.project.lock().unwrap().as_ref().unwrap(), name);

        project_ops::undo_project(&s.svc).unwrap_or_else(|error| panic!("undo {name}: {error}"));
        let guard = s.svc.project.lock().unwrap();
        let project = guard.as_ref().unwrap();
        assert_group_frames_fit(project, &format!("undoing {name}"));
        assert_eq!(
            project.find_object(s.b).unwrap().bounds,
            bounds((20.0, 20.0), (40.0, 40.0)),
            "undoing {name} must restore the artwork",
        );
    }
}
