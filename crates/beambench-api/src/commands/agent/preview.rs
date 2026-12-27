//! A pull-based timeline. Advancing the cursor never sends machine commands.
use super::super::Integrations;
use super::*;
use beambench_service::ops::{planning, project};
use std::time::Instant;
pub struct Timeline {
    plan: beambench_preview::PreviewData,
    display: Value,
    marking: Value,
    id: Uuid,
    revision: String,
    profile: Value,
    options: Value,
    stats: Value,
    entries: Vec<(f64, Value)>,
    duration: f64,
    time: f64,
    speed: f64,
    travel: bool,
    playing: Option<Instant>,
}
fn options(services: &Integrations, state: &Value) -> Result<Value, String> {
    let mut o = services
        .session
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .prefs["job_options"]
        .clone();
    if o["cut_selected_graphics"] == true || o["use_selection_origin"] == true {
        if state["selected_ids"].as_array().is_none_or(Vec::is_empty) {
            return Err("Select artwork before previewing with selection options".into());
        }
        o["selected_object_ids"] = state["selected_ids"].clone();
    }
    Ok(o)
}
fn profile(svc: &ServiceContext) -> Result<Value, String> {
    let settings = svc.settings.lock().map_err(|e| e.to_string())?;
    Ok(json!(
        settings
            .machine_profiles
            .iter()
            .find(|p| Some(p.id) == settings.active_profile_id)
    ))
}
pub fn generate(
    svc: &ServiceContext,
    services: &Integrations,
    state: &Value,
) -> Result<Value, String> {
    let options = options(services, state)?;
    let args = serde_json::from_value(options.clone()).map_err(|e| e.to_string())?;
    let profile = profile(svc)?;
    let revision = planning::revision_hash(&project::require_project(svc)?)?;
    let plan = planning::generate_preview_with_options(svc, &args)?;
    let (entries, duration) = segments(&plan);
    let project = project::require_project(svc)?;
    let marking = editor::calculate(
        json!({"kind":"marking","project":{"layers":project.layers},"profile":profile,"plan":plan}),
    )?;
    let mut t = Timeline {
        display: json!({"visible":true,"power":false,"progress":true,"overscan":false,"invert":false,"color_by_source":false,"source":null}),
        marking,
        id: Uuid::new_v4(),
        revision,
        profile,
        options,
        stats: json!(plan.stats),
        plan,
        entries,
        duration,
        time: duration,
        speed: 1.,
        travel: true,
        playing: None,
    };
    let result = t.seek(&Value::Null)?;
    *services.session.preview.lock().map_err(|e| e.to_string())? = Some(t);
    Ok(result)
}
// Mirror canvas/previewTimeline.ts. Scale the complete nominal timeline
// once, including framing and all travel even when its display is hidden.
fn segments(plan: &beambench_preview::PreviewData) -> (Vec<(f64, Value)>, f64) {
    use beambench_common::Point2D;
    const RAPID: f64 = 10_000.;
    fn length(points: &[Point2D]) -> f64 {
        points
            .windows(2)
            .map(|w| {
                let x = w[1].x - w[0].x;
                let y = w[1].y - w[0].y;
                (x * x + y * y).sqrt()
            })
            .sum()
    }
    fn seconds(distance: f64, speed: f64) -> f64 {
        if speed > 0. {
            distance / speed * 60.
        } else {
            0.
        }
    }
    let mut ordered = Vec::new();
    for p in &plan.travel_moves {
        ordered.push((
            Some(p.sequence),
            seconds(length(&[p.from, p.to]), RAPID),
            json!({"kind":"travel","sequence":p.sequence,"from":p.from,"to":p.to}),
        ));
    }
    if let Some(f) = &plan.frame
        && f.path.len() >= 2
    {
        let speed = if f.speed_mm_min > 0. {
            f.speed_mm_min
        } else {
            RAPID
        };
        ordered.push((
            None,
            seconds(length(&f.path), speed),
            json!({"kind":"frame","speed_mm_min":speed,"start":f.path.first(),"end":f.path.last()}),
        ));
    }
    for l in &plan.layers {
        for p in &l.vector_paths {
            let distance = p
                .wobble
                .as_ref()
                .map_or_else(|| length(&p.points), |w| w.distance);
            let secs = p.dot_time_ms.map_or_else(
                || seconds(distance, p.speed_mm_min),
                |ms| seconds(distance, RAPID) + p.points.len() as f64 * (ms / 1000.),
            );
            for sequence in std::iter::once(&p.sequence).chain(&p.repeats) {
                ordered.push((Some(*sequence),secs,json!({"kind":"vector","sequence":sequence,"layer_id":l.layer_id,"start":p.points.first(),"end":p.points.last(),"points":p.points.len(),"power_percent":p.power_percent,"speed_mm_min":p.speed_mm_min})));
            }
        }
        for p in &l.raster_regions {
            let span = if matches!(p.scan_axis, beambench_planner::ScanAxis::Vertical) {
                p.bounds.height()
            } else {
                p.bounds.width()
            };
            let overscan = 2. * p.overscan_mm;
            let secs = if p.duration_secs > 0. {
                p.duration_secs
            } else {
                seconds(
                    p.line_count as f64 * ((span - overscan).max(0.) + overscan),
                    p.speed_mm_min,
                )
            };
            ordered.push((Some(p.sequence),secs,json!({"kind":"raster","sequence":p.sequence,"layer_id":l.layer_id,"bounds":p.bounds,"lines":p.line_count,"speed_mm_min":p.speed_mm_min})));
        }
    }
    ordered.sort_by_key(|e| e.0);
    let total = ordered.iter().fold(0., |acc, e| acc + e.1);
    let estimate = plan.stats.estimated_duration_secs;
    let scale = if total > 0. && estimate > 0. {
        estimate / total
    } else {
        1.
    };
    let mut elapsed = 0.;
    let entries = ordered
        .into_iter()
        .map(|(_, secs, mut item)| {
            let at = elapsed * scale;
            elapsed += secs;
            item["start_seconds"] = json!(at);
            item["end_seconds"] = json!(elapsed * scale);
            (at, item)
        })
        .collect();
    (entries, elapsed * scale)
}
impl Timeline {
    fn seek(&mut self, r: &Value) -> Result<Value, String> {
        if !r["display"].is_null() {
            let mut next = self.display.clone();
            for (key, value) in r["display"].as_object().ok_or("Expected display options")? {
                match key.as_str() {
                    "visible" | "power" | "progress" | "overscan" | "invert"
                    | "color_by_source"
                        if value.is_boolean() => {}
                    "source"
                        if value.is_null()
                            || matches!(
                                value.as_str(),
                                Some("fiber" | "diode" | "uv" | "co2" | "unknown")
                            ) => {}
                    _ => return Err(format!("Invalid preview display setting {key}")),
                }
                next[key] = value.clone();
            }
            self.display = next;
        }
        let now = Instant::now();
        if let Some(start) = self.playing {
            self.time = (self.time + (now - start).as_secs_f64() * self.speed).min(self.duration);
            self.playing = (self.time < self.duration).then_some(now)
        }
        if let Some(speed) = r["speed"].as_f64() {
            if speed <= 0. {
                return Err("Expected positive speed".into());
            }
            self.speed = speed
        }
        if let Some(travel) = r["travel"].as_bool() {
            self.travel = travel
        }
        if let Some(secs) = r["seconds"].as_f64() {
            self.playing = None;
            self.time = secs.clamp(0., self.duration)
        }
        if matches!(
            r["transport"].as_str(),
            Some("previous" | "next" | "start" | "end")
        ) {
            self.playing = None;
        }
        match r["transport"].as_str() {
            None => (),
            Some("play") => {
                if self.time == self.duration {
                    self.time = 0.
                }
                self.playing = Some(now)
            }
            Some("pause") => self.playing = None,
            Some("start") => self.time = 0.,
            Some("end") => {
                self.time = self.duration;
                self.playing = None
            }
            Some("next") => {
                self.time = self
                    .entries
                    .iter()
                    .find(|(s, _)| *s > self.time + 0.001)
                    .map_or(self.duration, |e| e.0)
            }
            Some("previous") => {
                self.time = self
                    .entries
                    .iter()
                    .rev()
                    .find(|(s, _)| *s < self.time - 0.001)
                    .map_or(0., |e| e.0)
            }
            _ => return Err("Use play, pause, next, previous, start or end".into()),
        }
        let item = self
            .entries
            .iter()
            .rev()
            .find(|(s, _)| *s <= self.time)
            .map(|e| &e.1);
        Ok(
            json!({"id":self.id,"display":self.display,"marking":self.marking,"warnings":self.plan.warnings,"seconds":self.time,"duration":self.duration,"playing":self.playing.is_some(),"travel":self.travel,"speed":self.speed,"stats":self.stats,"current":item,"timing_model":"desktop","estimated_timing":true,"job_options":self.options}),
        )
    }
}
pub(super) fn frame(
    svc: &ServiceContext,
    services: &Integrations,
    project: &beambench_core::Project,
    state: &Value,
) -> Result<Option<(beambench_preview::PreviewData, Value)>, String> {
    let mut slot = services.session.preview.lock().map_err(|e| e.to_string())?;
    let Some(t) = slot.as_mut() else {
        return Ok(None);
    };
    if t.display["visible"] != true
        || t.revision != planning::revision_hash(project)?
        || t.profile != profile(svc)?
        || options(services, state).ok().as_ref() != Some(&t.options)
    {
        return Ok(None);
    }
    let mut view = t.seek(&Value::Null)?;
    view["galvo"] = t.profile["galvo"].clone();
    Ok(Some((t.plan.clone(), view)))
}
pub fn run(svc: Arc<ServiceContext>, services: &Integrations, r: Value) -> Result<Value, String> {
    let _guard = svc
        .design_transaction_lock
        .try_lock()
        .map_err(|_| "Another design operation is running")?;
    let state = workspace_state(svc.clone(), services)?;
    if r["id"] == "new" {
        generate(&svc, services, &state)?;
    }
    let mut slot = services.session.preview.lock().map_err(|e| e.to_string())?;
    let t = slot.as_mut().ok_or("Use id new to create a preview")?;
    if (r["id"] != "new" && r["id"] != json!(t.id))
        || t.revision != planning::revision_hash(&project::require_project(&svc)?)?
        || t.options != options(services, &state)?
        || t.profile != profile(&svc)?
    {
        return Err("Preview changed. Use id new to regenerate it.".into());
    }
    t.seek(&r)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calibrated_boundaries_match_the_desktop_timeline() {
        let a = json!({"x":0,"y":0});
        let b = json!({"x":3,"y":4});
        let bounds = json!({"min":a,"max":b});
        let plan:beambench_preview::PreviewData=serde_json::from_value(json!({
            "plan_id":Uuid::new_v4(),"revision_hash":"test","bounds":bounds,
            "frame":{"path":[a,b],"speed_mm_min":500,"power_percent":0},
            "travel_moves":[{"from":a,"to":b,"sequence":2}],
            "stats":{"total_distance_mm":50,"travel_distance_mm":5,"burn_distance_mm":45,
                "estimated_duration_secs":42,"segment_count":6,"raster_line_count":3},
            "layers":[{"layer_id":"cut","vector_paths":[
                {"sequence":1,"repeats":[4],"points":[b,a],"closed":false,"speed_mm_min":60,"power_percent":5,
                 "wobble":{"radius":1,"per_loop":4,"count":12,"distance":12.75,"reflected":false}},
                {"sequence":3,"points":[a,b],"closed":false,"speed_mm_min":600,"power_percent":5,"dot_time_ms":40}
            ],"raster_regions":[
                {"sequence":0,"line_count":2,"line_interval_mm":0.1,"bounds":bounds,"direction_mode":"bidirectional",
                 "power_mode":"binary","speed_mm_min":600,"fill_density":1,"duration_secs":3.2},
                {"sequence":5,"line_count":1,"line_interval_mm":0.1,"bounds":bounds,"direction_mode":"bidirectional",
                 "power_mode":"binary","speed_mm_min":60,"fill_density":1,"scan_axis":"vertical","overscan_mm":0.5}
            ]}],"warnings":[],"failed_entries":[]
        })).unwrap();
        let rt = rquickjs::Runtime::new().unwrap();
        let vm = rquickjs::Context::full(&rt).unwrap();
        let reference = vm.with(|ctx| {
            ctx.eval::<(), _>(include_str!(concat!(env!("OUT_DIR"), "/timeline.js")))
                .unwrap();
            let calc: rquickjs::Function = ctx.globals().get("previewSegments").unwrap();
            let out: String = calc.call((serde_json::to_string(&plan).unwrap(),)).unwrap();
            serde_json::from_str::<Vec<Value>>(&out).unwrap()
        });
        let (entries, duration) = segments(&plan);
        assert_eq!(entries.len(), 7);
        assert_eq!(entries.len(), reference.len());
        assert!((duration - 42.).abs() < 1e-10);
        for ((start, entry), expected) in entries.into_iter().zip(reference) {
            assert_eq!(entry["kind"], expected["type"]);
            assert_eq!(entry["sequence"], expected["sequence"]);
            assert!((start - expected["startTime"].as_f64().unwrap()).abs() < 1e-10);
            assert!(
                (entry["end_seconds"].as_f64().unwrap() - expected["endTime"].as_f64().unwrap())
                    .abs()
                    < 1e-10
            );
        }
    }
}
