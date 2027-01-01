//! A review uses an owned planning snapshot. No review option is a Start option.
use super::*;
use beambench_core::LayerId;
use serde_json::Value;

fn output_info(project: &Project) -> Value {
    let mut counts = HashMap::new();
    for o in &project.objects {
        *counts.entry(o.layer_id).or_insert(0usize) += 1;
    }
    let mut layers = Vec::new();
    let mut ids = Vec::new();
    for l in &project.layers {
        let Some(count) = counts.get(&l.id) else {
            continue;
        };
        ids.push(l.id);
        let excluded = if l.is_tool_layer {
            Some("tool_layer")
        } else if !l.enabled {
            Some("layer_disabled")
        } else if !l.entries.iter().any(|e| e.output_enabled) {
            Some("entries_disabled")
        } else {
            None
        };
        layers.push(json!({"id":l.id,"name":l.name,"object_count":count,"excluded":excluded}));
    }
    json!({"layers":layers,"entries":crate::ops::design::output_entries(project,&ids)})
}

pub(super) fn empty_plan(project: &Project, report: &mut PreflightReport) {
    report.outcome = PreflightOutcome::Fail;
    report
        .checks
        .retain(|c| !matches!(c.detail, Some(PreflightDetail::PlanBounds { .. })));
    let info = output_info(project);
    let excluded: Vec<_> = info["layers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| !l["excluded"].is_null())
        .map(|l| {
            format!(
                "{} ({} objects, {})",
                l["name"].as_str().unwrap_or(""),
                l["object_count"],
                l["excluded"].as_str().unwrap_or("")
            )
        })
        .collect();
    let mut message = String::from(
        "No output segments. Bounds are not applicable. Check selection and output switches.",
    );
    if !excluded.is_empty() {
        message.push_str(&format!(" Excluded: {}", excluded.join(", ")));
    }
    report.checks.push(PreflightCheck {
        category: "plan".into(),
        description: "Artwork eligible for output".into(),
        passed: false,
        message,
        detail: None,
    });
}

// Omit the random plan UUID and build time. Include the actual paths so a
// change to the work origin cannot silently move a previously reviewed job.
pub(super) fn fingerprint(
    snapshot: &PreflightPlan,
    options: &planning::SessionJobOptions,
    report: &PreflightReport,
    session: u64,
    stop: u64,
    production: &Value,
) -> ServiceResult<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let (plan, project, profile, _) = snapshot;
    let mut hash = Sha256::new();
    serde_json::to_writer(
        &mut hash,
        &(
            planning::hash_document(project, true)?,
            profile,
            options,
            &plan.segments,
            &plan.layer_order,
            &report.outcome,
            &report.advisories,
            session,
            stop,
            production,
        ),
    )
    .map_err(|e| ServiceError::internal(e.to_string()))?;
    Ok(hash.finalize().into())
}

pub(super) fn consume(ctx: &ServiceContext, id: uuid::Uuid) -> ServiceResult<[u8; 32]> {
    let mut latest = ctx
        .job_review
        .lock()
        .map_err(|e| lock_err("job_review", e))?;
    if let Some((key, hash)) = *latest
        && key == id
    {
        *latest = None;
        return Ok(hash);
    }
    Err(ServiceError::conflict(
        "Review was replaced, already used or unavailable. Check job status before another review.",
    ))
}

// Layer output switches alone cannot say whether the current selection
// actually produced any paths. Report the entries present in the final plan.
fn plan_info(plan: &ExecutionPlan) -> Value {
    use beambench_planner::PlanSegment;
    let mut by_entry = std::collections::BTreeMap::new();
    for segment in &plan.segments {
        let key = match segment {
            PlanSegment::Vector {
                layer_id,
                cut_entry_id,
                ..
            }
            | PlanSegment::Raster {
                layer_id,
                cut_entry_id,
                ..
            }
            | PlanSegment::Dot {
                layer_id,
                cut_entry_id,
                ..
            }
            | PlanSegment::GalvoPath {
                layer_id,
                cut_entry_id,
                ..
            } => (layer_id, Some(cut_entry_id)),
            PlanSegment::OffsetFill { layer_id, .. } => (layer_id, None),
            PlanSegment::Travel { .. } | PlanSegment::Frame { .. } => continue,
        };
        *by_entry.entry(key).or_insert(0usize) += 1;
    }
    let entries = by_entry
        .into_iter()
        .map(
            |((layer, entry), count)| json!({"layer_id":layer, "entry_id":entry, "segments":count}),
        )
        .collect::<Vec<_>>();
    json!({
        "segments":plan.segments.len(), "entries":entries, "layer_order":plan.layer_order,
        "bounds_mm":(!plan.segments.is_empty()).then_some(plan.bounds)
    })
}

/// Capture settings, selection and checks together. Drop the executable plan.
pub fn review_job(
    ctx: &ServiceContext,
    options: &planning::SessionJobOptions,
    include: &[LayerId],
    production: &Value,
) -> ServiceResult<Value> {
    let session = ctx.session_epoch.load(Ordering::Acquire);
    let stop = ctx.emergency_stop_generation.load(Ordering::Acquire);
    planning::sync_current_position(ctx)?;
    let mut project = planning::current_project(ctx)?;
    let profile = active_profile(ctx)?;
    let live = output_info(&project);
    let revision = planning::revision_hash(&project)?;
    for id in include {
        let layer = project
            .find_layer_mut(*id)
            .ok_or_else(|| ServiceError::invalid_input(format!("Review layer not found: {id}")))?;
        if layer.is_tool_layer {
            return Err(ServiceError::invalid_input(
                "Cannot include a tool layer for output review",
            ));
        }
        layer.enabled = true;
    }
    let mut review = json!({
        "review_only":!include.is_empty(),"included_for_review":include,
        "project_id":project.metadata.project_id,"revision":revision, "production":production,
        "profile":{"id":profile.id,"name":profile.name,"door_check_disabled":profile.galvo.as_ref().map(|g|g.cover_check_disabled)},
        "options":options,"live_output":live,
        "units":{"segments":"planner paths including travel","speed_mm_min":"mm/min","speed_mm_s":"mm/s"},
        "operator_checks":["Verify material and settings, placement and surface focus","Verify enclosure, exhaust and supervision with emergency stop accessible"]
    });
    if !include.is_empty() {
        review["review_output"] = output_info(&project);
    }
    let tool_check = check_tool_layers(&project);
    let (report, snapshot) = match planning::plan_snapshot(ctx, options, project, profile) {
        Ok(snapshot) => run_preflight_for_snapshot(ctx, snapshot, options, !include.is_empty())?,
        Err(error) => {
            let mut checks = vec![PreflightCheck {
                category: "plan".into(),
                description: "Plan generation".into(),
                passed: false,
                message: error.to_string(),
                detail: None,
            }];
            checks.extend(tool_check);
            (
                PreflightReport {
                    outcome: PreflightOutcome::Fail,
                    checks,
                    advisories: vec![],
                },
                None,
            )
        }
    };
    if let Some((plan, ..)) = &snapshot {
        review["plan"] = plan_info(plan);
    }
    review["advisory_count"] = json!(report.advisories.len());
    review["check_count"] = json!(report.checks.len());
    review["start_effects"] = json!({"motion":true, "laser":true});
    let mut result = json!(report);
    result["review_only"] = json!(!include.is_empty());
    if !include.is_empty() {
        result["notice"] = json!("Copy only. Run job check on the live output before starting.");
    } else {
        let mut next = None;
        if report.outcome != PreflightOutcome::Fail
            && let Some(snapshot) = snapshot.as_ref()
            && !production.is_null()
            && session == ctx.session_epoch.load(Ordering::Acquire)
            && stop == ctx.emergency_stop_generation.load(Ordering::Acquire)
        {
            let id = uuid::Uuid::new_v4();
            next = Some((
                id,
                fingerprint(snapshot, options, &report, session, stop, production)?,
            ));
            review["review_id"] = json!(id);
        }
        *ctx.job_review
            .lock()
            .map_err(|e| lock_err("job_review", e))? = next;
    }
    result["review"] = review;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_core::{Layer, ObjectData, OperationType, ProjectObject, ShapeKind};
    #[test]
    fn empty_plan_names_disabled_parent_and_counts_artwork() {
        let mut p = Project::new("empty");
        let mut layer = Layer::new("Hidden passes", OperationType::Fill);
        layer.enabled = false;
        p.add_object(ProjectObject::new(
            "square",
            layer.id,
            Bounds::new(Point2D::zero(), Point2D::new(1., 1.)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 1.,
                height: 1.,
                corner_radius: 0.,
            },
        ));
        p.layers.push(layer);
        let mut report = PreflightReport {
            outcome: PreflightOutcome::Pass,
            checks: vec![],
            advisories: vec![],
        };
        empty_plan(&p, &mut report);
        assert_eq!(report.outcome, PreflightOutcome::Fail);
        assert!(report.checks[0].message.contains("Hidden passes"));
        assert_eq!(output_info(&p)["layers"][0]["object_count"], 1);
        assert_eq!(output_info(&p)["entries"][0]["effective_output"], false);
    }
}
