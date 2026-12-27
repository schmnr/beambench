//! A pull-based timeline. Advancing the cursor never sends machine commands.
use super::super::Integrations;
use super::*;
use beambench_service::ops::{planning, project};
use std::time::Instant;
pub struct Timeline {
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
    let mut ordered = vec![];
    for l in plan.layers {
        for p in l.vector_paths {
            let distance = p
                .points
                .windows(2)
                .map(|w| w[0].distance_to(&w[1]))
                .sum::<f64>();
            let secs = p
                .dot_time_ms
                .map_or(distance * 60. / p.speed_mm_min.max(1.), |ms| {
                    ms * p.points.len() as f64 / 1000.
                });
            ordered.push((p.sequence,secs,json!({"kind":"vector","sequence":p.sequence,"layer_id":l.layer_id,"start":p.points.first(),"end":p.points.last(),"points":p.points.len(),"power_percent":p.power_percent,"speed_mm_min":p.speed_mm_min})));
        }
        for p in l.raster_regions {
            let secs = p.line_count as f64 * (p.bounds.width() + 2. * p.overscan_mm) * 60.
                / p.speed_mm_min.max(1.);
            ordered.push((p.sequence,secs,json!({"kind":"raster","sequence":p.sequence,"layer_id":l.layer_id,"bounds":p.bounds,"lines":p.line_count,"speed_mm_min":p.speed_mm_min})));
        }
    }
    for p in plan.travel_moves {
        ordered.push((
            p.sequence,
            p.from.distance_to(&p.to) / 100.,
            json!({"kind":"travel","sequence":p.sequence,"from":p.from,"to":p.to}),
        ));
    }
    ordered.sort_by_key(|e| e.0);
    let total = ordered.iter().map(|(_, s, _)| s.max(0.000001)).sum::<f64>();
    let duration = plan.stats.estimated_duration_secs.max(0.);
    let mut elapsed = 0.;
    let entries = ordered
        .into_iter()
        .map(|(_, secs, item)| {
            let at = elapsed;
            elapsed += secs.max(0.000001) * duration / total;
            (at, item)
        })
        .collect();
    let mut t = Timeline {
        id: Uuid::new_v4(),
        revision,
        profile,
        options,
        stats: json!(plan.stats),
        entries,
        duration,
        time: 0.,
        speed: 1.,
        travel: true,
        playing: None,
    };
    let result = t.seek(&Value::Null)?;
    *services.session.preview.lock().map_err(|e| e.to_string())? = Some(t);
    Ok(result)
}
impl Timeline {
    fn seek(&mut self, r: &Value) -> Result<Value, String> {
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
            self.time = secs.clamp(0., self.duration)
        }
        let show = |entry: &&(f64, Value)| self.travel || entry.1["kind"] != "travel";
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
                    .filter(show)
                    .find(|(s, _)| *s > self.time)
                    .map_or(self.duration, |e| e.0)
            }
            Some("previous") => {
                self.time = self
                    .entries
                    .iter()
                    .rev()
                    .filter(show)
                    .find(|(s, _)| *s < self.time)
                    .map_or(0., |e| e.0)
            }
            _ => return Err("Use play, pause, next, previous, start or end".into()),
        }
        let item = self
            .entries
            .iter()
            .rev()
            .filter(show)
            .find(|(s, _)| *s <= self.time)
            .map(|e| &e.1);
        Ok(
            json!({"id":self.id,"seconds":self.time,"duration":self.duration,"playing":self.playing.is_some(),"travel":self.travel,"speed":self.speed,"stats":self.stats,"current":item,"estimated_timing":true,"job_options":self.options}),
        )
    }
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
