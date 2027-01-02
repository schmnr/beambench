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

#[tokio::test]
async fn existing_workspace_owns_live_state_and_calculations() {
    let (svc, p, id, layer) = fixture();
    let services = Integrations {
        workspace: Some(Arc::new(|request| {
            if request["kind"] == "assist" && request["task"] == "list" {
                return Ok(json!({"desktop_calculation":"value in mm"}));
            }
            Ok(request)
        })),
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
        workspace_assist(svc.clone(), &services, "list".into(), None)
            .await
            .unwrap()["desktop_calculation"],
        r#"{"task":"desktop_calculation","input":{...}} — value in mm"#
    );
    assert_eq!(
        workspace_assist(svc, &services, "desktop_calculation".into(), None)
            .await
            .unwrap()["kind"],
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

#[test]
fn native_selection_edit_undo_and_preview_reject_stale_input() {
    let (svc, id, object, layer) = fixture();
    svc.project.lock().unwrap().as_mut().unwrap().objects[0]
        .transform
        .tx = 20.;
    let services = &Integrations::default();
    workspace_select(svc.clone(), services, id, vec![object], Some(layer)).unwrap();
    let duplicate = || {
        workspace_action(
            svc.clone(),
            services,
            Some(id),
            vec![object],
            "edit.duplicate".into(),
        )
    };
    assert_eq!(duplicate().unwrap()["object_count"], 2);
    assert!(duplicate().is_err());
    let drag = || {
        workspace_canvas(
            svc.clone(),
            services,
            id,
            "rect".into(),
            "drag".into(),
            Some(vec![[1., 2.], [10., 6.]]),
            None,
            None,
            None,
            None,
            None,
        )
    };
    let state = drag().unwrap();
    assert_eq!(state["selection_bounds_mm"]["w"], 9.);
    assert_eq!(state["tool"], "rect");
    let preview = |key: &str| {
        workspace_preview(
            svc.clone(),
            services,
            key.into(),
            Some("end".into()),
            None,
            None,
            None,
            None,
        )
    };
    let t = preview("new").unwrap();
    assert_eq!(t["seconds"], t["duration"]);
    let ids = serde_json::from_value(state["selected_ids"].clone()).unwrap();
    assert_eq!(
        workspace_action(svc.clone(), services, Some(id), ids, "edit.undo".into()).unwrap()["object_count"],
        2
    );
    assert!(preview(t["id"].as_str().unwrap()).is_err());
    assert!(svc.job.lock().unwrap().is_none());
}

#[test]
fn readout_is_scoped_to_host_and_ui_keeps_interactive_tools() {
    let (svc, id, _, _) = fixture();
    let host = Integrations::default();
    let read = |h: &Integrations| workspace_measure(svc.clone(), h, None, None, None).unwrap();
    let result = workspace_measure(
        svc.clone(),
        &host,
        Some("linear".into()),
        Some(vec![[0., 0.], [3., 4.]]),
        None,
    )
    .unwrap();
    assert_eq!(result["lengthMm"], 5.);
    assert_eq!(read(&host)["result"], result);
    assert_eq!(read(&Integrations::default()), Value::Null);
    let ui = Integrations {
        workspace: Some(Arc::new(Ok)),
        ..Default::default()
    };
    assert_eq!(read(&ui)["kind"], "measure");
    assert_eq!(
        workspace_action(svc.clone(), &ui, Some(id), vec![], "app.preferences".into()).unwrap()["kind"],
        "action"
    );
    assert_eq!(
        workspace_first_use_status(svc.clone(), &ui).unwrap()["kind"],
        "firstUse"
    );
    assert_eq!(
        workspace_status(svc.clone(), &ui).unwrap()["kind"],
        "preferences"
    );
    assert_eq!(
        workspace_live_camera(svc, &ui, Some(false), None, None).unwrap()["kind"],
        "live"
    );
}

#[test]
fn remembered_choices_and_legacy_backups_survive_handoff() {
    let _guard = crate::test_support::PersistTestGuard::new();
    let (svc, _, _, _) = fixture();
    let host = &Integrations::default();
    let legacy = json!({"grbl":[{"id":"old","settings":{}}],"ruida":[]});
    sync_editor_choices(json!({"backups":legacy,"text_defaults":{"legacy_field":1,"bold":true}}))
        .unwrap();
    assert!(
        workspace_backups(host).unwrap()["grbl"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["id"] == "old")
    );
    let p=settings::preferences(&svc,host,json!({"text_defaults":{"on_path":true},"thumbnail_size":88,"recent_fonts":["A","A","B"],"job_options":{"cut_selected_graphics":true}})).unwrap();
    assert_eq!(p["text_defaults"]["on_path"], false);
    assert_eq!(p["text_defaults"]["bold"], true);
    assert_eq!(p["thumbnail_size"], 96);
    assert_eq!(p["recent_fonts"], json!(["A", "B"]));
    assert!(
        settings::preferences(&svc, host, json!({"jog_mm":7,"job_options":{"bad":true}})).is_err()
    );
    assert_eq!(workspace_status(svc.clone(), host).unwrap()["jog_mm"], 10);
    assert!(
        workspace_preview(
            svc.clone(),
            host,
            "new".into(),
            None,
            None,
            None,
            None,
            None
        )
        .is_err()
    );
    workspace_live_camera(svc, host, Some(false), Some(1.), Some(0.)).unwrap();
    let pending = sync_editor_choices(json!({"thumbnail_size":128})).unwrap();
    assert_eq!(pending["thumbnail_size"], 96);
    let mut echo = pending;
    echo["tone"] = json!({"exposure":1,"shadows":0});
    assert_eq!(sync_editor_choices(echo).unwrap(), json!({}));
    assert!(sync_editor_choices(json!({"agent_permissions":"full"})).is_err());
}

#[test]
fn isolated_drag_and_select_all_stay_inside_the_current_group() {
    let (svc, id, child, _) = fixture();
    let host = Integrations::default();
    let group = {
        let mut doc = svc.project.lock().unwrap();
        let p = doc.as_mut().unwrap();
        let mut g = p.objects[0].clone();
        let mut outside = g.clone();
        outside.id = beambench_core::ObjectId::new();
        g.data = ObjectData::Group {
            children: vec![g.id],
        };
        g.id = beambench_core::ObjectId::new();
        let key = *g.id.as_uuid();
        p.objects.extend([outside, g]);
        key
    };
    workspace_canvas(
        svc.clone(),
        &host,
        id,
        "select".into(),
        "isolate".into(),
        None,
        Some(vec![group]),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let state = workspace_canvas(
        svc.clone(),
        &host,
        id,
        "select".into(),
        "drag".into(),
        Some(vec![[-10., -10.], [40., 40.]]),
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(state["selected_ids"], json!([child]));
    let all =
        workspace_action(svc, &host, Some(id), vec![child], "edit.select_all".into()).unwrap();
    assert_eq!(all["selected_ids"], json!([child]));
}

#[test]
fn clipboard_preserves_images_when_switching_projects() {
    let (svc, id, obj, _) = fixture();
    let host = Integrations::default();
    let mut destination = Project::new("Destination");
    let target = *destination.metadata.project_id.as_uuid();
    let asset = beambench_core::Asset::new(
        "pixel.png",
        beambench_core::AssetMediaType::Png,
        1,
        Some(1),
        Some(1),
    );
    let original = asset.id;
    destination.add_asset(asset.clone(), vec![2]);
    {
        let mut doc = svc.project.lock().unwrap();
        let p = doc.as_mut().unwrap();
        p.add_asset(asset, vec![1]);
        p.objects[0].data = ObjectData::RasterImage {
            asset_key: original.to_string(),
            original_width_px: 1,
            original_height_px: 1,
            adjustments: None,
            masks: vec![],
        };
    }
    workspace_select(svc.clone(), &host, id, vec![obj], None).unwrap();
    workspace_action(svc.clone(), &host, Some(id), vec![obj], "edit.copy".into()).unwrap();
    *svc.project.lock().unwrap() = Some(destination);
    workspace_action(
        svc.clone(),
        &host,
        Some(target),
        vec![],
        "edit.paste".into(),
    )
    .unwrap();
    let doc = svc.project.lock().unwrap();
    let p = doc.as_ref().unwrap();
    let ObjectData::RasterImage { asset_key, .. } = &p.objects[0].data else {
        panic!()
    };
    let pasted = p
        .assets
        .iter()
        .find(|asset| asset.id.to_string() == *asset_key)
        .unwrap();
    assert_eq!(p.get_asset_data(pasted.id), Some([1].as_slice()));
    assert_eq!(p.get_asset_data(original), Some([2].as_slice()));
}

#[test]
fn first_pedal_press_uses_live_workspace_and_never_falls_back_to_all() {
    let (svc, p, id, layer) = fixture();
    let services = Integrations::default();
    {
        let mut state = services.session.settings.lock().unwrap();
        state.prefs["job_options"] = json!({"cut_selected_graphics":true,"use_selection_origin":true,"pause_between_layers":true});
    }
    assert!(pedal_options(&services.session, &svc).is_err());
    workspace_select(svc.clone(), &services, p, vec![id], Some(layer)).unwrap();
    let opts = pedal_options(&services.session, &svc).unwrap();
    assert!(opts.cut_selected_graphics && opts.use_selection_origin && opts.pause_between_layers);
    assert_eq!(opts.selected_object_ids, vec![id.to_string()]);
    svc.project
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .objects
        .clear();
    assert!(pedal_options(&services.session, &svc).is_err());
}

#[test]
fn shortcut_checks_and_qr_helpers_match_the_desktop() {
    let (ctx, ..) = fixture();
    let commands = workspace_shortcuts(ctx.clone(), None).unwrap();
    assert!(commands["commands"].as_array().unwrap().len() > 10);
    let double = json!({"edit.undo":"Ctrl+Q","edit.redo":"Ctrl+Q"});
    assert!(workspace_shortcuts(ctx, Some(double)).is_err());
    let wifi = setup::qr("qr_wifi", &json!({"ssid":"A,B","password":"a;b"})).unwrap();
    assert_eq!(wifi["payload"], r"WIFI:T:WPA;S:A\,B;P:a\;b;;");
    let vcard = setup::qr("qr_contact", &json!({"name":"Jess","phone":"123"})).unwrap();
    assert_eq!(
        vcard["payload"],
        "BEGIN:VCARD\nVERSION:3.0\nFN:Jess\nTEL:123\nEND:VCARD"
    );
}

#[test]
fn canvas_uses_shape_edges_snap_points_and_editable_nodes() {
    let (svc, id, path, _) = fixture();
    let host = Integrations::default();
    let gesture = |tool: &str, command: &str, points: Vec<[f64; 2]>, opts: Value| {
        workspace_canvas(
            svc.clone(),
            &host,
            id,
            tool.into(),
            command.into(),
            Some(points),
            None,
            None,
            None,
            None,
            Some(opts),
        )
        .unwrap()
    };
    let drag = vec![[20., 20.], [60., 60.]];
    gesture("ellipse", "preview", drag.clone(), Value::Null);
    assert_eq!(
        workspace_state(svc.clone(), &host).unwrap()["object_count"],
        1
    );
    gesture("ellipse", "drag", drag, Value::Null);
    assert!(gesture("select", "hover", vec![[20.1, 20.1]], Value::Null)["bounds_hit"].is_null());
    assert!(gesture("select", "hover", vec![[40., 20.]], Value::Null)["bounds_hit"].is_string());
    let node = json!({"object_id":path});
    let first = gesture("node", "click", vec![[-5., 0.]], node.clone());
    assert_eq!(first["paths"][0]["nodes"][0]["position"]["x"], -5.);
    gesture("node", "drag", vec![[-5., 0.], [-7., 1.]], node.clone());
    let second = gesture("node", "click", vec![[-7., 1.]], node);
    assert_eq!(second["paths"][0]["nodes"][0]["position"]["x"], -7.);
    let before = workspace_state(svc.clone(), &host).unwrap()["object_count"]
        .as_u64()
        .unwrap();
    gesture("line", "drag", vec![[90., 90.], [100., 90.]], Value::Null);
    gesture(
        "polyline",
        "drag",
        vec![[100.01, 90.], [110., 100.], [120., 100.]],
        Value::Null,
    );
    assert_eq!(
        workspace_state(svc.clone(), &host).unwrap()["object_count"],
        before + 1
    );
    host.session.settings.lock().unwrap().view["snap_to_grid"] = json!(true);
    let rect = gesture(
        "rect",
        "drag",
        vec![[1.23, 4.56], [11.27, 19.94]],
        Value::Null,
    );
    assert_ne!(rect["selection_bounds_mm"]["w"], 11.27 - 1.23);
    let result = gesture("anchor", "apply", vec![], json!({"anchor":"top_left"}));
    assert_eq!(result["selection_bounds_mm"]["minX"], 0.);
}

#[tokio::test]
async fn headless_playback_renders_different_start_and_end_images() {
    let (svc, id, ..) = fixture();
    svc.project
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .objects
        .clear();
    let host = Arc::new(Integrations::default());
    workspace_canvas(
        svc.clone(),
        &host,
        id,
        "rect".into(),
        "drag".into(),
        Some(vec![[10., 10.], [90., 60.]]),
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let file = tempfile::tempdir().unwrap();
    let mut key = "new".to_string();
    let mut saved = Vec::new();
    for command in ["start", "end"] {
        let frame = workspace_preview(
            svc.clone(),
            &host,
            key.clone(),
            Some(command.into()),
            None,
            None,
            Some(false),
            None,
        )
        .unwrap();
        key = frame["id"].as_str().unwrap().to_owned();
        let path = file.path().join(format!("{command}.png"));
        canvas::render(
            svc.clone(),
            host.clone(),
            path.clone(),
            beambench_common::CameraOverlayRenderView::Fit,
            true,
            (800, 500),
            None,
        )
        .await
        .unwrap();
        saved.push(std::fs::read(path).unwrap());
    }
    assert!(
        saved[0] != saved[1],
        "Playback did not change the rendered image"
    );
}

#[tokio::test]
async fn a_late_outline_update_cannot_resurrect_a_finished_preview() {
    let (svc, _, object, _) = fixture();
    let services = Integrations::default();
    let session = &services.session;
    let id = Uuid::new_v4();
    let watch = framing::BslWatch(session.clone(), id);
    framing::follow(
        &svc,
        &services,
        id,
        true,
        "rectangular".into(),
        vec![],
        None,
    );
    assert!(session.follow.lock().unwrap().is_some());
    drop(watch);
    framing::revise_bsl(&svc, session, id, "hull".into(), vec![object.to_string()]);
    assert!(session.follow.lock().unwrap().is_none());
}
