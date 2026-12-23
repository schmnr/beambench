//! Multi-lens slot management for BSL and JCZ galvo machine profiles.
//!
//! Galvo operators frequently swap F-Theta lenses (for example 70 mm, 110 mm,
//! 175 mm, 200 mm, or 300 mm) on one physical laser head. Each lens carries
//! its own field dimensions, mirror axis orientation, correction file / BSL
//! area profile, mirror-to-surface distance, and framing pointer calibration.
//!
//! All mutations fail closed when:
//! - the target profile is missing or is not a BSL or JCZ galvo profile,
//! - any job or BSL/JCZ framing loop is currently active, or
//! - any slot parameter falls outside validated finite bounds.

use beambench_common::machine::SessionState;
use beambench_core::galvo::{GalvoLensSlot, GalvoProfileSettings};
use beambench_core::{MachineProfile, MachineProfileId};
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::events;
use crate::persist::persist_settings_to_disk;
use crate::runtime::MachineSessionHandle;

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

fn is_galvo_lens_profile(profile: &MachineProfile) -> bool {
    if profile.galvo.is_none() {
        return false;
    }
    let fw = profile.firmware_type.as_str();
    fw.eq_ignore_ascii_case("bsl")
        || fw.eq_ignore_ascii_case("jcz")
        || fw.eq_ignore_ascii_case("jcz_galvo")
        || fw.eq_ignore_ascii_case("jcz_lmc")
}

fn ensure_not_busy_or_framing(ctx: &ServiceContext) -> ServiceResult<()> {
    if ctx.job.try_lock().map(|job| job.is_some()).unwrap_or(true) {
        return Err(ServiceError::invalid_state(
            "Stop framing or wait for the active job to finish before changing lens slots.",
        ));
    }
    let mut session = ctx.session.try_lock().map_err(|_| {
        ServiceError::busy(
            "The laser is busy. Stop framing or wait for the active operation to finish before changing lens slots.",
        )
    })?;
    match session.as_mut() {
        Some(MachineSessionHandle::Bsl(board)) => {
            if board.has_active_operation() {
                return Err(ServiceError::invalid_state(
                    "Stop framing or wait for the active job to finish before changing lens slots.",
                ));
            }
        }
        Some(MachineSessionHandle::Jcz(jcz))
            if !matches!(
                jcz.session_state(),
                SessionState::Ready | SessionState::Disconnected
            ) =>
        {
            return Err(ServiceError::invalid_state(
                "Stop framing or wait for the active job to finish before changing lens slots.",
            ));
        }
        _ => {}
    }
    Ok(())
}

fn normalize_optional_path(path: Option<String>) -> Option<String> {
    path.and_then(|raw| {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

fn normalize_slot(mut slot: GalvoLensSlot) -> GalvoLensSlot {
    slot.id = slot.id.trim().to_owned();
    slot.name = slot.name.trim().to_owned();
    slot.cor_file_path = normalize_optional_path(slot.cor_file_path);
    slot.bsl_area_profile = normalize_optional_path(slot.bsl_area_profile);
    slot
}

fn apply_slot_to_profile(profile: &mut MachineProfile, slot: &GalvoLensSlot) {
    if let Some(galvo) = profile.galvo.as_mut() {
        galvo.apply_lens_slot(slot);
    }
    profile.bed_width_mm = slot.field_width_mm;
    profile.bed_height_mm = slot.field_height_mm;
    profile.swap_xy = slot.swap_xy;
}

fn sync_active_galvo_runtime(
    ctx: &ServiceContext,
    profile: &MachineProfile,
    galvo: &GalvoProfileSettings,
) -> ServiceResult<()> {
    if let Ok(mut session) = ctx.session.lock()
        && let Some(MachineSessionHandle::Jcz(jcz)) = session.as_mut()
    {
        jcz.update_lens_settings(galvo);
    }
    super::machine::refresh_bsl_session(ctx);
    let _ =
        super::machine::sync_open_project_workspace_from_profile(ctx, profile, "galvo_lens_slot")?;
    super::planning::invalidate_plan_cache(ctx)?;
    Ok(())
}

/// Upsert one F-Theta lens slot on a BSL or JCZ galvo profile.
///
/// If this is the first slot on the profile, it is activated automatically and
/// synced onto the live galvo settings and bed dimensions. If updating the
/// currently active slot, its values are synced onto the live galvo settings,
/// bed dimensions, connected idle runtime session, and plan cache.
pub fn save_galvo_lens_slot(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    slot: GalvoLensSlot,
) -> ServiceResult<MachineProfile> {
    ensure_not_busy_or_framing(ctx)?;
    let slot = normalize_slot(slot);
    slot.validate()
        .map_err(|error| ServiceError::invalid_input(error.to_string()))?;

    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let mut next = settings.clone();
    let is_active_profile = next.active_profile_id == Some(profile_id);
    let profile = next
        .machine_profiles
        .iter_mut()
        .find(|p| p.id == profile_id)
        .ok_or_else(|| ServiceError::not_found("Profile not found"))?;
    if !is_galvo_lens_profile(profile) {
        return Err(ServiceError::invalid_state(
            "Multi-lens slots apply to BSL and JCZ galvo profiles only.",
        ));
    }

    let galvo = profile
        .galvo
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Choose a galvo laser profile."))?;

    let was_empty = galvo.lens_slots.is_empty();
    if let Some(existing) = galvo
        .lens_slots
        .iter_mut()
        .find(|candidate| candidate.id == slot.id)
    {
        *existing = slot.clone();
    } else {
        galvo.lens_slots.push(slot.clone());
        if was_empty && galvo.active_lens_slot_id.is_none() {
            galvo.active_lens_slot_id = Some(slot.id.clone());
        }
    }

    let slot_is_active = galvo.active_lens_slot_id.as_deref() == Some(slot.id.as_str());
    if slot_is_active {
        apply_slot_to_profile(profile, &slot);
    }

    profile
        .galvo
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_state("Choose a galvo laser profile."))?
        .validate()
        .map_err(|error| ServiceError::invalid_input(error.to_string()))?;

    let updated_galvo = profile.galvo.clone().unwrap();
    let result = profile.clone();
    *settings = next;
    drop(settings);
    drop(settings_edit);

    if is_active_profile && slot_is_active {
        sync_active_galvo_runtime(ctx, &result, &updated_galvo)?;
    }
    persist_settings_to_disk(ctx);
    ctx.emit_event(
        "profile.saved",
        json!({
            "profile": events::profile_summary(&result),
        }),
    );
    Ok(result)
}

/// Switch the active F-Theta lens slot on a BSL or JCZ galvo profile.
///
/// Before activating `slot_id`, live field/orientation/correction/pointer
/// values are snapshotted back into the previously active slot (if any) so
/// recent calibration edits are never lost. Refuses while any job or BSL/JCZ
/// framing operation is active.
pub fn select_galvo_lens_slot(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    slot_id: &str,
) -> ServiceResult<MachineProfile> {
    ensure_not_busy_or_framing(ctx)?;
    let target_id = slot_id.trim();
    if target_id.is_empty() {
        return Err(ServiceError::invalid_input(
            "Lens slot identifier cannot be empty.",
        ));
    }

    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let mut next = settings.clone();
    let is_active_profile = next.active_profile_id == Some(profile_id);
    let profile = next
        .machine_profiles
        .iter_mut()
        .find(|p| p.id == profile_id)
        .ok_or_else(|| ServiceError::not_found("Profile not found"))?;
    if !is_galvo_lens_profile(profile) {
        return Err(ServiceError::invalid_state(
            "Multi-lens slots apply to BSL and JCZ galvo profiles only.",
        ));
    }

    let galvo = profile
        .galvo
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Choose a galvo laser profile."))?;

    let target_slot = galvo
        .lens_slots
        .iter()
        .find(|slot| slot.id == target_id)
        .cloned()
        .ok_or_else(|| ServiceError::not_found(format!("Lens slot '{target_id}' not found")))?;

    if let Some(prev_id) = galvo.active_lens_slot_id.clone()
        && prev_id != target_id
        && let Some(prev_idx) = galvo.lens_slots.iter().position(|s| s.id == prev_id)
    {
        let mut candidate = galvo.lens_slots[prev_idx].clone();
        galvo.snapshot_live_into_slot(&mut candidate);
        if candidate.validate().is_ok() {
            galvo.lens_slots[prev_idx] = candidate;
        }
    }

    galvo.active_lens_slot_id = Some(target_slot.id.clone());
    apply_slot_to_profile(profile, &target_slot);

    profile
        .galvo
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_state("Choose a galvo laser profile."))?
        .validate()
        .map_err(|error| ServiceError::invalid_input(error.to_string()))?;

    let updated_galvo = profile.galvo.clone().unwrap();
    let result = profile.clone();
    *settings = next;
    drop(settings);
    drop(settings_edit);

    if is_active_profile {
        sync_active_galvo_runtime(ctx, &result, &updated_galvo)?;
    }
    persist_settings_to_disk(ctx);
    ctx.emit_event(
        "profile.saved",
        json!({
            "profile": events::profile_summary(&result),
        }),
    );
    Ok(result)
}

/// Delete one lens slot from a BSL or JCZ galvo profile.
///
/// Refuses while any job or framing loop is active. If the deleted slot was
/// active, switches cleanly to the first remaining slot (applying its values),
/// or clears `active_lens_slot_id` without disturbing live field values when
/// no slots remain.
pub fn delete_galvo_lens_slot(
    ctx: &ServiceContext,
    profile_id: MachineProfileId,
    slot_id: &str,
) -> ServiceResult<MachineProfile> {
    ensure_not_busy_or_framing(ctx)?;
    let target_id = slot_id.trim();
    if target_id.is_empty() {
        return Err(ServiceError::invalid_input(
            "Lens slot identifier cannot be empty.",
        ));
    }

    let settings_edit = ctx.lock_settings_edits();
    let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
    let mut next = settings.clone();
    let is_active_profile = next.active_profile_id == Some(profile_id);
    let profile = next
        .machine_profiles
        .iter_mut()
        .find(|p| p.id == profile_id)
        .ok_or_else(|| ServiceError::not_found("Profile not found"))?;
    if !is_galvo_lens_profile(profile) {
        return Err(ServiceError::invalid_state(
            "Multi-lens slots apply to BSL and JCZ galvo profiles only.",
        ));
    }

    let galvo = profile
        .galvo
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Choose a galvo laser profile."))?;

    let Some(idx) = galvo
        .lens_slots
        .iter()
        .position(|slot| slot.id == target_id)
    else {
        return Err(ServiceError::not_found(format!(
            "Lens slot '{target_id}' not found"
        )));
    };
    galvo.lens_slots.remove(idx);

    let mut live_changed = false;
    if galvo.active_lens_slot_id.as_deref() == Some(target_id) {
        if let Some(replacement) = galvo.lens_slots.first().cloned() {
            galvo.active_lens_slot_id = Some(replacement.id.clone());
            apply_slot_to_profile(profile, &replacement);
            live_changed = true;
        } else {
            galvo.active_lens_slot_id = None;
        }
    }

    profile
        .galvo
        .as_ref()
        .ok_or_else(|| ServiceError::invalid_state("Choose a galvo laser profile."))?
        .validate()
        .map_err(|error| ServiceError::invalid_input(error.to_string()))?;

    let updated_galvo = profile.galvo.clone().unwrap();
    let result = profile.clone();
    *settings = next;
    drop(settings);
    drop(settings_edit);

    if is_active_profile && live_changed {
        sync_active_galvo_runtime(ctx, &result, &updated_galvo)?;
    }
    persist_settings_to_disk(ctx);
    ctx.emit_event(
        "profile.saved",
        json!({
            "profile": events::profile_summary(&result),
        }),
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use beambench_common::geometry::{Bounds, Point2D};
    use beambench_core::galvo::{GalvoSource, GalvoSourceKind};
    use beambench_core::{AppSettings, Project};
    use beambench_planner::{ExecutionPlan, build_frame_plan};

    use crate::jcz_runtime::JczIdentifiedBoard;
    use crate::jcz_runtime::test_support::{SharedBoard, virtual_device};
    use crate::runtime::ActiveJobHandle;

    fn sample_plan() -> ExecutionPlan {
        build_frame_plan(
            &Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            0.0,
            6000.0,
        )
    }

    fn jcz_profile() -> MachineProfile {
        let galvo = GalvoProfileSettings {
            field_width_mm: 110.0,
            field_height_mm: 110.0,
            swap_xy: false,
            flip_x: false,
            flip_y: false,
            pointer_offset_x_mm: 0.5,
            pointer_offset_y_mm: -0.25,
            pointer_scale_x_pct: 100.0,
            pointer_scale_y_pct: 100.0,
            correction_file: Some("/cal/initial.cor".to_owned()),
            sources: vec![GalvoSource {
                id: "fiber".to_owned(),
                name: "Fiber".to_owned(),
                kind: GalvoSourceKind::Fiber,
                ..GalvoSource::default()
            }],
            ..GalvoProfileSettings::default()
        };
        galvo.validate().unwrap();
        MachineProfile {
            id: MachineProfileId::new(),
            name: "JCZ Test Fiber".to_owned(),
            firmware_type: "jcz".to_owned(),
            bed_width_mm: 110.0,
            bed_height_mm: 110.0,
            galvo: Some(galvo),
            ..MachineProfile::default()
        }
    }

    fn bsl_profile() -> MachineProfile {
        let mut profile = jcz_profile();
        profile.name = "BSL Test Galvo".to_owned();
        profile.firmware_type = "bsl".to_owned();
        profile.galvo.as_mut().unwrap().g3_area_profile = Some("/data/g3/110.json".to_owned());
        profile
    }

    fn slot_110() -> GalvoLensSlot {
        GalvoLensSlot {
            id: "slot-110".to_owned(),
            name: "110 mm F-Theta".to_owned(),
            focal_length_mm: Some(110.0),
            field_width_mm: 110.0,
            field_height_mm: 110.0,
            swap_xy: false,
            flip_x: false,
            flip_y: false,
            cor_file_path: Some("/cal/110.cor".to_owned()),
            bsl_area_profile: Some("/data/g3/110.json".to_owned()),
            mirror_distance_mm: Some(190.0),
            pointer_offset_mm: [1.0, -1.5],
            pointer_scale_pct: [101.0, 99.0],
        }
    }

    fn slot_300() -> GalvoLensSlot {
        GalvoLensSlot {
            id: "slot-300".to_owned(),
            name: "300 mm F-Theta".to_owned(),
            focal_length_mm: Some(300.0),
            field_width_mm: 300.0,
            field_height_mm: 300.0,
            swap_xy: true,
            flip_x: true,
            flip_y: true,
            cor_file_path: Some("/cal/300.cor".to_owned()),
            bsl_area_profile: Some("/data/g3/300.json".to_owned()),
            mirror_distance_mm: Some(460.0),
            pointer_offset_mm: [-2.5, 3.25],
            pointer_scale_pct: [97.5, 103.5],
        }
    }

    fn ctx_with_active_profile(profile: MachineProfile) -> ServiceContext {
        let id = profile.id;
        let settings = AppSettings {
            machine_profiles: vec![profile],
            active_profile_id: Some(id),
            ..AppSettings::default()
        };
        ServiceContext::with_settings(settings)
    }

    #[test]
    fn save_select_and_delete_round_trip_with_live_snapshot_and_bed_sync() {
        let profile = jcz_profile();
        let pid = profile.id;
        let ctx = ctx_with_active_profile(profile);

        // Bind a project so workspace sync is verified too.
        let mut project = Project::new("Lens Test");
        project.machine_profile_id = Some(pid);
        *ctx.project.lock().unwrap() = Some(project);
        *ctx.plan_cache.lock().unwrap() = Some(Arc::new(sample_plan()));

        // Saving the first slot automatically activates it and syncs live fields + bed + cache.
        let after_first = save_galvo_lens_slot(&ctx, pid, slot_110()).unwrap();
        let g1 = after_first.galvo.as_ref().unwrap();
        assert_eq!(g1.lens_slots.len(), 1);
        assert_eq!(g1.active_lens_slot_id.as_deref(), Some("slot-110"));
        assert_eq!(after_first.bed_width_mm, 110.0);
        assert_eq!(after_first.bed_height_mm, 110.0);
        assert_eq!(g1.pointer_offset_x_mm, 1.0);
        assert_eq!(g1.pointer_offset_y_mm, -1.5);
        assert_eq!(g1.correction_file.as_deref(), Some("/cal/110.cor"));
        assert!(ctx.plan_cache.lock().unwrap().is_none());

        // Saving a second slot keeps the first slot active until selected.
        let after_second = save_galvo_lens_slot(&ctx, pid, slot_300()).unwrap();
        let g2 = after_second.galvo.as_ref().unwrap();
        assert_eq!(g2.lens_slots.len(), 2);
        assert_eq!(g2.active_lens_slot_id.as_deref(), Some("slot-110"));
        assert_eq!(after_second.bed_width_mm, 110.0);

        // Simulate a live pointer tweak (e.g. from Red-Dot Alignment Wizard) while slot-110 is active.
        {
            let mut settings = ctx.settings.lock().unwrap();
            let g = settings.machine_profiles[0].galvo.as_mut().unwrap();
            g.pointer_offset_x_mm = 4.25;
            g.pointer_offset_y_mm = -3.75;
            g.pointer_scale_x_pct = 104.0;
        }
        *ctx.plan_cache.lock().unwrap() = Some(Arc::new(sample_plan()));

        // Selecting slot-300 must snapshot live values back into slot-110 first, then apply slot-300.
        let after_switch = select_galvo_lens_slot(&ctx, pid, "slot-300").unwrap();
        let g3 = after_switch.galvo.as_ref().unwrap();
        assert_eq!(g3.active_lens_slot_id.as_deref(), Some("slot-300"));
        assert_eq!(after_switch.bed_width_mm, 300.0);
        assert_eq!(after_switch.bed_height_mm, 300.0);
        assert!(after_switch.swap_xy);
        assert!(g3.swap_xy && g3.flip_x && g3.flip_y);
        assert_eq!(g3.correction_file.as_deref(), Some("/cal/300.cor"));
        assert_eq!(g3.g3_area_profile.as_deref(), Some("/data/g3/300.json"));
        assert_eq!(g3.mirror_distance_mm, Some(460.0));
        assert_eq!(g3.pointer_offset_x_mm, -2.5);
        assert_eq!(g3.pointer_offset_y_mm, 3.25);
        assert_eq!(g3.pointer_scale_x_pct, 97.5);
        assert_eq!(g3.pointer_scale_y_pct, 103.5);
        assert!(ctx.plan_cache.lock().unwrap().is_none());

        // Project workspace bed dimensions synced to 300 x 300 mm.
        let proj = ctx.project.lock().unwrap();
        assert_eq!(proj.as_ref().unwrap().workspace.bed_width_mm, 300.0);
        assert_eq!(proj.as_ref().unwrap().workspace.bed_height_mm, 300.0);
        drop(proj);

        // Verify slot-110 retained the snapshotted live pointer tweak!
        let snapshotted_110 = g3.lens_slots.iter().find(|s| s.id == "slot-110").unwrap();
        assert_eq!(snapshotted_110.pointer_offset_mm, [4.25, -3.75]);
        assert_eq!(snapshotted_110.pointer_scale_pct, [104.0, 99.0]);

        // Deleting the active slot (slot-300) switches cleanly to remaining slot-110.
        let after_delete_active = delete_galvo_lens_slot(&ctx, pid, "slot-300").unwrap();
        let g4 = after_delete_active.galvo.as_ref().unwrap();
        assert_eq!(g4.lens_slots.len(), 1);
        assert_eq!(g4.active_lens_slot_id.as_deref(), Some("slot-110"));
        assert_eq!(after_delete_active.bed_width_mm, 110.0);
        assert_eq!(g4.pointer_offset_x_mm, 4.25);
        assert_eq!(g4.pointer_offset_y_mm, -3.75);

        // Deleting the last slot clears active_lens_slot_id without losing current live field values.
        let after_delete_last = delete_galvo_lens_slot(&ctx, pid, "slot-110").unwrap();
        let g5 = after_delete_last.galvo.as_ref().unwrap();
        assert!(g5.lens_slots.is_empty());
        assert_eq!(g5.active_lens_slot_id, None);
        assert_eq!(g5.field_width_mm, 110.0);
        assert_eq!(g5.pointer_offset_x_mm, 4.25);
        assert_eq!(after_delete_last.bed_width_mm, 110.0);
    }

    #[test]
    fn updates_connected_idle_jcz_runtime_session_on_lens_switch() {
        let profile = jcz_profile();
        let pid = profile.id;
        let galvo_settings = profile.galvo.clone().unwrap();
        let ctx = ctx_with_active_profile(profile);

        let jcz =
            JczIdentifiedBoard::identify(SharedBoard::new(), virtual_device(), galvo_settings)
                .unwrap()
                .into_session(true, None)
                .unwrap();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Jcz(jcz));

        save_galvo_lens_slot(&ctx, pid, slot_110()).unwrap();
        save_galvo_lens_slot(&ctx, pid, slot_300()).unwrap();
        select_galvo_lens_slot(&ctx, pid, "slot-300").unwrap();

        let guard = ctx.session.lock().unwrap();
        let Some(MachineSessionHandle::Jcz(jcz)) = guard.as_ref() else {
            panic!("expected connected JCZ runtime session");
        };
        assert_eq!(jcz.settings().field_width_mm, 300.0);
        assert_eq!(jcz.settings().field_height_mm, 300.0);
        assert!(jcz.settings().swap_xy);
        assert_eq!(jcz.settings().pointer_offset_x_mm, -2.5);
        assert_eq!(jcz.settings().pointer_offset_y_mm, 3.25);
        assert_eq!(jcz.settings().pointer_scale_x_pct, 97.5);
        assert_eq!(jcz.settings().pointer_scale_y_pct, 103.5);
        assert_eq!(
            jcz.settings().correction_file.as_deref(),
            Some("/cal/300.cor")
        );
    }

    #[test]
    fn supports_bsl_profiles_and_rejects_non_galvo_profiles() {
        let bsl = bsl_profile();
        let bsl_id = bsl.id;
        let grbl = MachineProfile::default();
        let grbl_id = grbl.id;
        let mut xtool = MachineProfile {
            firmware_type: "xtool_v2".to_owned(),
            ..MachineProfile::default()
        };
        xtool.galvo = Some(GalvoProfileSettings::default());
        let xtool_id = xtool.id;

        let ctx = ServiceContext::with_settings(AppSettings {
            machine_profiles: vec![bsl, grbl, xtool],
            active_profile_id: Some(bsl_id),
            ..AppSettings::default()
        });

        let saved_bsl = save_galvo_lens_slot(&ctx, bsl_id, slot_110()).unwrap();
        assert_eq!(
            saved_bsl.galvo.as_ref().unwrap().g3_area_profile.as_deref(),
            Some("/data/g3/110.json")
        );

        assert!(save_galvo_lens_slot(&ctx, grbl_id, slot_110()).is_err());
        assert!(select_galvo_lens_slot(&ctx, grbl_id, "slot-110").is_err());
        assert!(delete_galvo_lens_slot(&ctx, grbl_id, "slot-110").is_err());
        assert!(save_galvo_lens_slot(&ctx, xtool_id, slot_110()).is_err());
    }

    #[test]
    fn rejects_invalid_bounds_and_unknown_slot_fail_closed() {
        let profile = jcz_profile();
        let pid = profile.id;
        let ctx = ctx_with_active_profile(profile);

        // Blank name
        let mut bad = slot_110();
        bad.name = "   ".to_owned();
        assert!(save_galvo_lens_slot(&ctx, pid, bad).is_err());

        // Out-of-bounds field
        let mut bad = slot_110();
        bad.field_width_mm = 1500.0;
        assert!(save_galvo_lens_slot(&ctx, pid, bad).is_err());

        let mut bad = slot_110();
        bad.field_height_mm = 5.0;
        assert!(save_galvo_lens_slot(&ctx, pid, bad).is_err());

        // Pointer offset > 25 mm
        let mut bad = slot_110();
        bad.pointer_offset_mm = [26.0, 0.0];
        assert!(save_galvo_lens_slot(&ctx, pid, bad).is_err());

        // Pointer scale outside 50..=150
        let mut bad = slot_110();
        bad.pointer_scale_pct = [100.0, 151.0];
        assert!(save_galvo_lens_slot(&ctx, pid, bad).is_err());

        // Non-positive focal length
        let mut bad = slot_110();
        bad.focal_length_mm = Some(-10.0);
        assert!(save_galvo_lens_slot(&ctx, pid, bad).is_err());

        // Unknown slot select & delete
        assert!(select_galvo_lens_slot(&ctx, pid, "does-not-exist").is_err());
        assert!(delete_galvo_lens_slot(&ctx, pid, "does-not-exist").is_err());

        // Profile remained untouched
        let stored = &ctx.settings.lock().unwrap().machine_profiles[0];
        assert!(stored.galvo.as_ref().unwrap().lens_slots.is_empty());
    }

    #[test]
    fn rejects_save_select_and_delete_while_job_or_framing_is_active() {
        let profile = jcz_profile();
        let pid = profile.id;
        let ctx = ctx_with_active_profile(profile);

        save_galvo_lens_slot(&ctx, pid, slot_110()).unwrap();
        save_galvo_lens_slot(&ctx, pid, slot_300()).unwrap();

        // Install an active job/framing handle in ctx.job.
        let grbl_job =
            beambench_streamer::JobController::prepare(&sample_plan(), &Default::default())
                .unwrap();
        *ctx.job.lock().unwrap() = Some(ActiveJobHandle::Grbl(grbl_job));

        assert!(save_galvo_lens_slot(&ctx, pid, slot_300()).is_err());
        assert!(select_galvo_lens_slot(&ctx, pid, "slot-300").is_err());
        assert!(delete_galvo_lens_slot(&ctx, pid, "slot-300").is_err());

        // Still on slot-110
        let stored = &ctx.settings.lock().unwrap().machine_profiles[0];
        assert_eq!(
            stored
                .galvo
                .as_ref()
                .unwrap()
                .active_lens_slot_id
                .as_deref(),
            Some("slot-110")
        );
    }
}
