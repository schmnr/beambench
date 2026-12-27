use super::*;
use crate::commands::Integrations;
use beambench_common::{Bounds, Point2D};
use beambench_core::{Layer, ObjectData, OperationType, Project, ProjectObject};

fn fixture() -> (Arc<ServiceContext>, Uuid, Uuid, Uuid) {
    let svc = Arc::new(ServiceContext::with_settings(Default::default()));
    let mut p = Project::new("Selection");
    let layer = Layer::new_single_entry("Cut", OperationType::Line);
    let obj = ProjectObject::new(
        "Path",
        layer.id,
        Bounds::new(Point2D::new(-5., 0.), Point2D::new(5., 10.)),
        ObjectData::VectorPath {
            path_data: "M-5 0 L5 10".into(),
            closed: false,
            ruler_guide_axis: None,
        },
    );
    let ids = (
        *p.metadata.project_id.as_uuid(),
        *obj.id.as_uuid(),
        *layer.id.as_uuid(),
    );
    p.layers.push(layer);
    p.objects.push(obj);
    *svc.project.lock().unwrap() = Some(p);
    (svc, ids.0, ids.1, ids.2)
}

#[test]
fn selection_tracks_this_document_and_drops_deleted_objects() {
    let (svc, p, id, layer) = fixture();
    let local = &Integrations::default();
    let select = |project, object, layer| {
        workspace_select(svc.clone(), local, project, vec![object], Some(layer))
    };
    assert!(select(Uuid::new_v4(), id, layer).is_err());
    assert!(select(p, Uuid::new_v4(), layer).is_err());
    assert!(select(p, id, Uuid::new_v4()).is_err());
    let s = select(p, id, layer).unwrap();
    assert_eq!(s["selected_ids"], json!([id]));
    assert_eq!(s["layer_id"], json!(layer));
    assert_eq!(s["selection_bounds_mm"]["w"], 10.);
    svc.project
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .objects
        .clear();
    let s = workspace_state(svc, local).unwrap();
    assert_eq!(s["selected_ids"], json!([]));
    assert!(s["selection_bounds_mm"].is_null());
}

#[test]
fn planning_respects_locks_and_leaves_the_original_untouched() {
    let (svc, _, id, layer) = fixture();
    let data = json!({"object_id":id});
    let plan = design::artwork_fit(&svc, &data).unwrap();
    assert_eq!(plan["entries"][0]["bounds"]["min"]["x"], 0.);
    let recipe = design::material(&svc, &json!({"layer_id":layer}), false).unwrap();
    assert_eq!(recipe["name"], "Cut");
    assert!(recipe["entries"][0].get("id").is_none());
    {
        let mut doc = svc.project.lock().unwrap();
        let obj = &mut doc.as_mut().unwrap().objects[0];
        assert_eq!(obj.bounds.min.x, -5.);
        obj.locked = true;
    }
    assert!(design::artwork_fit(&svc, &data).unwrap()["entries"].is_null());
}

#[test]
fn existing_workspace_owns_live_state_and_calculations() {
    let (svc, p, id, layer) = fixture();
    let services = Integrations {
        workspace: Some(Arc::new(Ok)),
        ..Default::default()
    };
    assert_eq!(
        workspace_state(svc.clone(), &services).unwrap()["kind"],
        "state"
    );
    assert_eq!(
        workspace_select(svc.clone(), &services, p, vec![id], Some(layer)).unwrap()["kind"],
        "select"
    );
    assert_eq!(
        workspace_assist(svc, &services, "list".into(), None).unwrap()["kind"],
        "assist"
    );
}

#[test]
fn controller_documents_round_trip_without_writing() {
    let grbl = json!({"$30":"1000","$100":"80"});
    let doc = controller::calculate("grbl_export", &json!({"settings":grbl})).unwrap();
    let parsed = controller::calculate(
        "grbl_import",
        &json!({"text":doc.to_string(),"settings":{"$30":"500","$100":"80"}}),
    )
    .unwrap();
    assert_eq!(parsed["values"], json!([[30, 1000.0]]));
    let ruida = json!([{"address":123,"key":"x","value_kind":"number","scale":1000,"raw_value":90,"raw_min":1,"raw_max":10000}]);
    let doc = controller::calculate("ruida_export", &json!({"settings":ruida})).unwrap();
    let parsed = controller::calculate(
        "ruida_import",
        &json!({"text":doc.to_string(),"settings":ruida}),
    )
    .unwrap();
    assert_eq!(parsed["rawByAddress"]["123"], 90);
    assert_eq!(parsed["changes"], json!([]));
    assert!(controller::calculate("write_grbl_settings", &json!({})).is_err());
}

#[test]
fn calibrations_follow_controller_units_and_check_the_grid() {
    let input = json!({"current":10,"requested":10,"measured":9});
    assert_eq!(
        controller::calculate("ruida_calibrate", &input).unwrap()["newStepLengthUm"],
        9.
    );
    assert_eq!(
        controller::calculate("grbl_calibrate", &input).unwrap()["newStepsPerMm"],
        11.111
    );
    let text = (-1..=1)
        .flat_map(|x| (-1..=1).map(move |y| format!("{x} {y} {} {y}", x + 1)))
        .collect::<Vec<_>>()
        .join("\n");
    let mut input = json!({"lens":{"offset_x_mm":0,"offset_y_mm":0,"rotation_deg":0,"work_area_mm":100},"center":{"x":0,"y":0},"text":text});
    let result = controller::alignment(&input).unwrap();
    assert_eq!(result["allowed"], true);
    assert_eq!(result["correction"]["offset_x_mm"], -1.);
    input["text"] = json!("0 0 0 0");
    assert!(controller::alignment(&input).is_err());
}

#[test]
fn setup_preserves_other_sources_and_prior_warnings() {
    let data = json!({"draft":{"schema_version":1,"warnings":["check"],"galvo":{"sources":[{"kind":"co2"}],"flip_y":true}},
        "report":{"format":"seacad_bslcfg","file_name":"test.cfg","config":{"field_width_mm":100,"field_height_mm":100,"timing":{},"source_kind":"fiber","mopa_pulse_width_capable":true}}});
    let draft = setup::merge(&data).unwrap();
    assert_eq!(draft["warnings"][0], "check");
    assert_eq!(draft["galvo"]["flip_y"], true);
    assert_eq!(draft["galvo"]["sources"][1]["pulse_widths_ns"][0], 1);
    assert_eq!(draft["galvo"]["sources"][0]["kind"], "co2");
    let events = setup::events(&json!({"text":"ms,direction,length\n1,out,32\n2,in,5"})).unwrap();
    assert_eq!(events["bytes"], 37);
    assert_eq!(events["inbound"], 1);
    assert!(setup::events(&json!({"text":"ms,direction,length\n2,out,32\n1,in,5"})).is_err());
}
