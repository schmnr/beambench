//! A guided check records a separately authorized job. Beginning or ending
//! a review must never start, stop or otherwise change the job itself.
use super::super::{Integrations, feedback};
use super::*;
use beambench_service::ops::machine;
use chrono::Utc;
use tokio::sync::broadcast;

#[derive(Default)]
pub struct State {
    armed: Value,
    current: Value,
    review: Value,
    sample: Value,
    remaining: u8,
    revision: u64,
    initialized: bool,
    observing: bool,
    epoch: u64,
}
fn now() -> i64 {
    Utc::now().timestamp_millis()
}
fn persist(review: Value, receipt: Option<(&str, &str)>) -> Result<(), String> {
    settings::storage(|data| {
        settings::save(data, "review", review);
        if let Some((key, value)) = receipt {
            settings::save(data, &format!("receipt:{key}"), json!(value))
        }
        Ok(())
    })
}

fn identity(svc: &ServiceContext) -> Result<Value, String> {
    let runtime = json!(machine::runtime_state(svc)?);
    let settings = svc.settings.lock().map_err(|e| e.to_string())?;
    let p = settings
        .machine_profiles
        .iter()
        .find(|p| Some(p.id) == settings.active_profile_id)
        .ok_or("Select a profile first")?;
    if runtime["session_state"] != "ready"
        || runtime["job_active"] != false
        || runtime["transport_kind"] == "preview"
    {
        return Err("Connect the driver and wait until ready".into());
    }
    // Match JSON.stringify property order in the desktop's offer key.
    let fields = [
        "controller_driver",
        "controller_family",
        "controller_model",
        "transport_kind",
        "product_tier",
        "evidence_state",
        "experimental_mode",
    ];
    let mut driver = json!({});
    let mut pairs = vec![];
    for field in fields {
        driver[field] = runtime[field].clone();
        pairs.push(format!("{}:{}", json!(field), runtime[field]));
    }
    let key = format!(
        "[{},{{{}}},{}]",
        json!(p.id),
        pairs.join(","),
        json!(p.preset_version)
    );
    Ok(json!({"key":key,"driver":driver,"preset":p.preset_id,"revision":p.preset_version}))
}
fn flag(review: &mut Value, name: &str) {
    if let Some(flags) = review["anomalies"].as_array_mut()
        && !flags.iter().any(|v| v == name)
    {
        flags.push(json!(name))
    }
}
fn progress(r: &mut Value, p: &Value) {
    if let Some(message) = p["error_message"].as_str().filter(|s| !s.is_empty()) {
        let msg = message.to_lowercase();
        let category = if msg.contains("timeout") || msg.contains("timed out") {
            "timeout"
        } else if ["disconnect", "broken pipe", "connection lost"]
            .iter()
            .any(|s| msg.contains(s))
        {
            "connection"
        } else if msg.contains("alarm") {
            "alarm"
        } else if ["acknowledg", "protocol", "response"]
            .iter()
            .any(|s| msg.contains(s))
        {
            "response"
        } else {
            "other"
        };
        r["errorClass"] = json!(category)
    }
    let sent = p["sent_lines"].as_u64().unwrap_or(0);
    let ack = p["acknowledged_lines"].as_u64().unwrap_or(0);
    let retries = p["resent_line_batches"].as_u64().unwrap_or(0);
    if retries > 0 {
        flag(r, "retransmission")
    }
    if ack > sent {
        flag(r, "acknowledgementsExceedSent")
    }
    if r["latest"]["sent"].as_u64().unwrap_or(0) > sent
        || r["latest"]["acknowledged"].as_u64().unwrap_or(0) > ack
    {
        flag(r, "counterReset")
    }
    if p["state"] == "completed" && sent > ack {
        flag(r, "completionWithAckGap")
    }
    if !p["planned_laser_source"].is_null() {
        r["source"] = p["planned_laser_source"].clone()
    }
    let ms = (now() - r["start"].as_i64().unwrap_or_default()).max(0);
    let next = json!({"state":p["state"],"ms":ms,"sent":sent,"acknowledged":ack,"total":p["total_lines"],"retries":retries,"elapsed":p["elapsed_secs"]});
    if r["latest"]["state"] != next["state"]
        && let Some(list) = r["transitions"].as_array_mut()
    {
        if list.len() < 20 {
            list.push(next.clone())
        } else {
            flag(r, "timelineLimited")
        }
    }
    r["latest"] = next;
    r["duration"] = json!(ms);
}

fn traffic(entries: &[Value], start: i64) -> (Value, Value) {
    let (mut sent, mut received, mut errors, mut ok, mut checked, mut mismatches) =
        (0, 0, 0, 0, 0, 0);
    let mut request = None;
    let mut delays = vec![];
    let mut sample = vec![];
    for entry in entries {
        let Some(at) = entry["timestamp"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        else {
            continue;
        };
        let ms = at.timestamp_millis() - start;
        let content = entry["content"].as_str().unwrap_or("");
        let channel = &entry["channel"];
        if entry["direction"] == "sent" {
            sent += 1;
            request = Some((ms, channel, content))
        } else {
            received += 1;
            match content
                .trim()
                .split(|c: char| !c.is_alphanumeric())
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "ok" => ok += 1,
                "error" | "alarm" | "fail" => errors += 1,
                _ => (),
            }
            if let Some((then, bus, cmd)) = request.take() {
                if ms >= then {
                    delays.push(ms - then)
                }
                let list = channel == "list";
                if !bus.is_null()
                    && bus == channel
                    && cmd.starts_with("feff")
                    && let Some(tag) = cmd.get(12..16)
                    && (list || tag.starts_with("aa"))
                {
                    checked += 1;
                    if !content.starts_with("feff")
                        || content.get(12..16) != Some(if list { "fa01" } else { tag })
                        || (list && content.get(8..10) != cmd.get(8..10))
                    {
                        mismatches += 1
                    }
                }
            }
        }
        sample.push(json!({"ms":ms,"direction":entry["direction"],"size":entry["size"],"channel":channel,"text":content.chars().take(112).collect::<String>()}));
    }
    sample.drain(..sample.len().saturating_sub(12));
    (
        json!({"sent":sent,"received":received,"errors":errors,"ok":ok,"checked":checked,"mismatches":mismatches,"adjacentTimings":delays.len(),"minMs":delays.iter().min(),"maxMs":delays.iter().max()}),
        json!(sample),
    )
}

fn observe_machine(ctx: &ServiceContext, review: &mut Value) {
    let Ok(session) = ctx.session.try_lock() else {
        return;
    };
    let Some(device) = session.as_ref() else {
        return;
    };
    let state = json!(device.session_state());
    let run = json!(device.machine_status().run_state);
    drop(session);
    let elapsed = (now() - review["start"].as_i64().unwrap_or_default()).max(0);
    if !review["machineEvents"].is_array() {
        review["machineEvents"] = json!([])
    }
    if let Some(events) = review["machineEvents"].as_array_mut() {
        if events
            .last()
            .is_some_and(|e| e["session"] == state && e["run"] == run)
        {
            return;
        }
        if events.len() < 24 {
            events.push(json!({"session":state,"run":run,"ms":elapsed}));
        } else {
            flag(review, "machineTimelineLimited");
        }
    }
    if matches!(state.as_str(), Some("alarm" | "error"))
        || matches!(run.as_str(), Some("alarm" | "door"))
    {
        flag(review, "unexpectedState");
    }
}
impl State {
    fn finish(&mut self, svc: &Arc<ServiceContext>, outcome: &str) -> Result<(), String> {
        let Some(start) = self.current["start"].as_i64() else {
            return Ok(());
        };
        let end = now();
        let mut review = self.current.take();
        review["duration"] = json!((end - start).max(0));
        review["outcome"] = json!(outcome);
        if outcome != "completed" {
            flag(&mut review, outcome)
        }
        if self.observing {
            let wire = feedback::first_use_console(svc.clone(), start, end).unwrap_or_default();
            if !wire.is_null() {
                review["lastState"] = wire["runState"].clone();
                review["lastSession"] = wire["sessionState"].clone();
                if matches!(wire["runState"].as_str(), Some("alarm" | "door"))
                    || matches!(wire["sessionState"].as_str(), Some("alarm" | "error"))
                {
                    flag(&mut review, "unexpectedState")
                }
            }
            if let Some(entries) = wire["entries"].as_array().filter(|a| !a.is_empty()) {
                let (summary, sample) = traffic(entries, start);
                if summary["errors"] != 0 {
                    flag(&mut review, "controllerError")
                }
                if summary["mismatches"] != 0 {
                    flag(&mut review, "responseTagMismatch")
                }
                review["consoleSummary"] = summary;
                self.sample = sample;
            }
        }
        self.observing = false;
        self.review = review;
        self.revision += 1;
        persist(self.review.clone(), None)
    }
    fn status(&self) -> Value {
        json!({"armed":self.armed,"current":self.current,"review":self.review,"traffic":self.review["consoleSummary"],"reading":self.observing,"revision":self.revision,"remaining":self.remaining,"diagnostic_ms":self.current["start"]})
    }
    fn report(&self, r: &Value, discovery: Value) -> Result<Value, String> {
        let mut evidence = self.review.clone();
        let observed = r["observed"].as_str().unwrap_or_default();
        if evidence.is_null()
            || !matches!(
                observed,
                "unobserved" | "matched" | "different" | "noOutput"
            )
        {
            return Err("Supply observations for a completed driver check".into());
        }
        let physical = if r["physical"].is_null() {
            json!({})
        } else {
            r["physical"].clone()
        };
        let mut concerns = evidence["outcome"] != "completed"
            || evidence["anomalies"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
            || matches!(observed, "different" | "noOutput");
        for (key, value) in physical.as_object().ok_or("Expected physical checks")? {
            if !matches!(
                key.as_str(),
                "position" | "size" | "output" | "controls" | "accessories"
            ) || !matches!(value.as_str(), Some("unobserved" | "matched" | "different"))
            {
                return Err("Invalid physical observation".into());
            }
            concerns |= value == "different";
        }
        let sent = evidence["latest"]["sent"].as_i64();
        let ack = evidence["latest"]["acknowledged"].as_i64();
        let status = if concerns || sent != ack {
            "needsReview"
        } else if observed == "matched" {
            "ownerMatch"
        } else {
            "inconclusive"
        };
        let mut console = evidence["consoleSummary"].take();
        if !console.is_object() {
            console = json!({"coverage":"unavailable"})
        } else {
            console["coverage"] = json!(if self.sample.is_null() {
                "saved-summary"
            } else {
                "job-tail-only"
            });
            if !self.sample.is_null() {
                console["checkedTags"] = console["checked"].take();
                console["tagMismatches"] = console["mismatches"].take();
                console.as_object_mut().unwrap().remove("checked");
                console.as_object_mut().unwrap().remove("mismatches");
                if r["raw"] == true {
                    console["sample"] = self.sample.clone()
                }
            }
        }
        for key in ["key", "start", "consoleSummary"] {
            evidence
                .as_object_mut()
                .ok_or("Invalid review")?
                .remove(key);
        }
        evidence["schema"] = json!("first-use-v1");
        evidence["assessment"] = json!({"status":status,"physical":physical,"verified":false});
        evidence["observed"] = json!(observed);
        evidence["console"] = console;
        evidence["expectations"] = json!({"terminal":"completed","sent":sent,"acknowledged":ack,"gap":sent.zip(ack).map(|(s,a)|s-a)});
        let linked = discovery.as_str().is_some_and(|s| !s.trim().is_empty());
        if linked {
            evidence["discovery"] = discovery
        }
        evidence["maturity"] = json!({"discoveryLinked":linked,"driverAvailable":true,"acknowledgementsObserved":ack.unwrap_or_default()>0,"ownerReportsMatch":status=="ownerMatch","productionApproved":evidence["driver"]["product_tier"]=="supported"});
        let name = evidence["driver"]["controller_driver"]
            .as_str()
            .or(evidence["driver"]["controller_model"].as_str())
            .unwrap_or("controller");
        let notes = r["notes"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Owner observation · {observed}"));
        Ok(
            json!({"kind":"connectivity","title":format!("First use · {name} · {}",evidence["outcome"].as_str().unwrap_or("interrupted")),"notes":notes,"description":evidence.to_string(),"source_context":{"source":"driver_validation","feature":"first_use"},"include_project_file":false}),
        )
    }
}

pub fn run(svc: &Arc<ServiceContext>, services: &Integrations, r: Value) -> Result<Value, String> {
    let mut s = services.session.first.lock().map_err(|e| e.to_string())?;
    if !s.initialized {
        s.review = settings::storage(|data| Ok(data["values"]["review"].clone()))?;
        s.initialized = true;
    }
    match r["kind"].as_str() {
        Some("firstUseReport") => {
            return s.report(
                &r,
                settings::storage(|data| Ok(data["values"]["discovery"].clone()))?,
            );
        }
        Some("firstUseFinish") => {
            if let Some(key) = s.review["key"].as_str() {
                let sent = r["submitted"] == true;
                persist(
                    Value::Null,
                    Some((key, if sent { "submitted" } else { "discarded" })),
                )?;
                if sent && s.remaining > 1 {
                    s.remaining -= 1;
                    s.armed = json!({"key":s.review["key"],"driver":s.review["driver"],"preset":s.review["preset"],"revision":s.review["revision"]});
                } else {
                    s.remaining = 0
                }
                s.review = Value::Null;
                s.sample = Value::Null;
                s.revision += 1;
            }
        }
        _ => match r["command"].as_str() {
            None => (),
            Some("cancel") => {
                s.armed = Value::Null;
                s.remaining = 0;
                s.finish(svc, "interrupted")?
            }
            Some(command @ ("arm" | "begin" | "decline")) => {
                if !s.review.is_null() || !s.current.is_null() {
                    return Err("Finish the previous review first".into());
                }
                let id = identity(svc)?;
                if command == "decline" {
                    persist(Value::Null, Some((id["key"].as_str().unwrap(), "declined")))?;
                    s.armed = Value::Null;
                    s.remaining = 0;
                } else {
                    if s.armed != id || r["repeat"].is_boolean() {
                        s.remaining = if r["repeat"] == true
                            && id["driver"]["product_tier"] == "experimental"
                        {
                            3
                        } else {
                            1
                        }
                    }
                    if command == "begin" {
                        let mut current = id;
                        current.as_object_mut().unwrap().extend(json!({"start":now(),"outcome":"interrupted","duration":0,"transitions":[],"anomalies":[]}).as_object().unwrap().clone());
                        persist(current.clone(), None)?;
                        s.epoch = svc.session_epoch.load(std::sync::atomic::Ordering::Acquire);
                        s.current = current;
                        s.armed = Value::Null;
                    } else {
                        s.armed = id
                    }
                }
                s.revision += 1;
            }
            _ => return Err("Use arm, begin, decline or cancel".into()),
        },
    }
    Ok(s.status())
}

pub(crate) fn observe(
    ctx: &Arc<ServiceContext>,
    services: &Arc<Integrations>,
    ms: i64,
    mut events: broadcast::Receiver<String>,
    started: bool,
) {
    {
        let Ok(mut s) = services.session.first.lock() else {
            return;
        };
        if s.current["start"] != ms || s.observing {
            return;
        }
        s.observing = true;
        if !started || s.epoch != ctx.session_epoch.load(std::sync::atomic::Ordering::Acquire) {
            let _ = s.finish(
                ctx,
                if started {
                    "interrupted"
                } else {
                    "startFailed"
                },
            );
            return;
        }
    }
    let ctx = Arc::downgrade(ctx);
    let services = Arc::downgrade(services);
    tokio::spawn(async move {
        loop {
            let event =
                tokio::time::timeout(std::time::Duration::from_millis(200), events.recv()).await;
            let (Some(ctx), Some(services)) = (ctx.upgrade(), services.upgrade()) else {
                return;
            };
            let Ok(event) = event else {
                let Ok(mut s) = services.session.first.lock() else {
                    return;
                };
                if s.current["start"] != ms || !s.observing {
                    return;
                }
                observe_machine(&ctx, &mut s.current);
                continue;
            };
            let event = match event {
                Ok(msg) => match serde_json::from_str::<Value>(&msg) {
                    Ok(e) => e,
                    Err(_) => continue,
                },
                Err(_) => json!({"type":"interrupted"}),
            };
            let p = &event["payload"];
            let outcome = match event["type"].as_str() {
                Some("job.completed") => "completed",
                Some("job.failed") => "failed",
                Some("job.tick_failed") => "tickFailed",
                Some("job.cancelled") => "cancelled",
                Some("machine.disconnected") => "disconnected",
                Some("interrupted") => "interrupted",
                Some(t) if t.starts_with("job.") && p["sent_lines"].is_number() => {
                    let Ok(mut s) = services.session.first.lock() else {
                        return;
                    };
                    if s.current["start"] != ms || !s.observing {
                        return;
                    }
                    observe_machine(&ctx, &mut s.current);
                    progress(&mut s.current, p);
                    continue;
                }
                _ => continue,
            };
            tokio::task::spawn_blocking(move || {
                let Ok(mut s) = services.session.first.lock() else {
                    return;
                };
                if s.current["start"] != ms || !s.observing {
                    return;
                }
                let p = &event["payload"];
                if p["sent_lines"].is_number() {
                    observe_machine(&ctx, &mut s.current);
                    progress(&mut s.current, p);
                }
                if let Err(err) = s.finish(&ctx, outcome) {
                    tracing::warn!("Could not save first use review: {err}")
                }
            });
            return;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_flags_gaps_and_protects_raw_samples() {
        let mut review = json!({"key":"private","start":0,"transitions":[],"anomalies":[],"outcome":"completed","driver":{"controller_model":"test"}});
        progress(
            &mut review,
            &json!({"state":"completed","sent_lines":10,"acknowledged_lines":9,"total_lines":10}),
        );
        let (summary, sample) = traffic(
            &[
                json!({"direction":"sent","content":"sample-private","timestamp":"2026-01-01T00:00:00Z"}),
            ],
            0,
        );
        review["consoleSummary"] = summary;
        let s = State {
            review,
            sample,
            ..Default::default()
        };
        let report = |raw| {
            s.report(&json!({"observed":"matched","raw":raw}), Value::Null)
                .unwrap()
        };
        let evidence: Value =
            serde_json::from_str(report(false)["description"].as_str().unwrap()).unwrap();
        assert_eq!(evidence["assessment"]["status"], "needsReview");
        assert_eq!(evidence["assessment"]["verified"], false);
        assert_eq!(evidence["anomalies"][0], "completionWithAckGap");
        assert!(evidence.get("key").is_none());
        assert!(!report(false).to_string().contains("sample-private"));
        assert!(report(true).to_string().contains("sample-private"));
        assert!(!s.status().to_string().contains("sample-private"));
    }

    #[test]
    fn a_draft_can_be_recovered_and_discarded_without_touching_a_job() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let svc = Arc::new(ServiceContext::with_settings(Default::default()));
        let host = Integrations::default();
        let draft = json!({"key":"fixture","start":now(),"anomalies":[],"transitions":[],"driver":{},"outcome":"interrupted"});
        persist(draft, None).unwrap();
        assert_eq!(
            workspace_first_use_status(svc.clone(), &host).unwrap()["review"]["outcome"],
            "interrupted"
        );
        assert_eq!(
            workspace_first_use_finish(svc.clone(), &host, false).unwrap()["review"],
            Value::Null
        );
        assert!(svc.job.lock().unwrap().is_none());
    }

    #[test]
    fn observe_only_the_matching_job_and_finish_on_disconnect() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
        let svc=Arc::new(ServiceContext::with_settings(Default::default()));
        let host=Arc::new(Integrations::default());
        let start=now();
        {
            let mut state=host.session.first.lock().unwrap();
            state.initialized=true;
            state.epoch=svc.session_epoch.load(std::sync::atomic::Ordering::Acquire);
            state.current=json!({"key":"fixture","start":start,"anomalies":[],"transitions":[],"driver":{},"outcome":"interrupted"});
        }
        observe(&svc,&host,start-1,svc.events.subscribe(),true);
        assert!(!host.session.first.lock().unwrap().observing);
        observe(&svc,&host,start,svc.events.subscribe(),true);
        svc.emit_event("job.progress",json!({"state":"running","sent_lines":3,"acknowledged_lines":1,"total_lines":9}));
        svc.emit_event("machine.disconnected",json!({}));
        tokio::time::timeout(std::time::Duration::from_secs(3),async {
            while host.session.first.lock().unwrap().observing{tokio::time::sleep(std::time::Duration::from_millis(10)).await}
        }).await.unwrap();
        let status=workspace_first_use_status(svc,&host).unwrap();
        assert_eq!(status["review"]["outcome"],"disconnected");
        assert_eq!(status["review"]["latest"]["sent"],3);
        assert!(status["diagnostic_ms"].is_null());
    });
    }
}
