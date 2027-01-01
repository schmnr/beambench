//! Record operator-labelled input readings on the connected, idle laser.
use super::{BslStatusSession, InputReading};
use crate::{ServiceContext, ServiceError, ServiceResult, runtime::MachineSessionHandle};
use beambench_common::machine::SessionState;
use beambench_core::{MachineProfile, MachineProfileId};
use beambench_galvo::bsl::{
    cover::{DoorInput, FocusGuard},
    sdk,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CoverPosition {
    Closed,
    Open,
    Reclosed,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Comparison {
    id: Uuid,
    profile_id: MachineProfileId,
    controller_sha256: String,
    input_bit: u8,
    /// Stable pairs in closed, open and reclosed order. An incomplete record
    /// supersedes the previous comparison as soon as a new trial begins.
    masks: Vec<u32>,
}

impl Comparison {
    fn observed_cover(&self) -> Option<DoorInput> {
        DoorInput::from_comparison(&self.controller_sha256, self.input_bit, &self.masks)
    }

    fn matches(&self, profile: MachineProfileId, fingerprint: &str, bit: u8) -> bool {
        self.profile_id == profile && self.input_bit == bit && self.controller_sha256 == fingerprint
    }

    fn save(&self, path: &Path) -> ServiceResult<()> {
        let encoded =
            serde_json::to_string(self).map_err(|e| ServiceError::persistence(e.to_string()))?;
        crate::persist::write_json_atomic(path, &encoded).map_err(ServiceError::persistence)
    }
}

fn configured_bit(profile: &MachineProfile) -> ServiceResult<u8> {
    profile
        .galvo
        .as_ref()
        .filter(|_| profile.firmware_type.eq_ignore_ascii_case("bsl"))
        .and_then(|g| g.cover_input_bit)
        .filter(|bit| *bit < 32)
        .ok_or_else(|| {
            ServiceError::invalid_input("The selected galvo profile has no configured cover input.")
        })
}

fn record_path(profile: MachineProfileId, fingerprint: &str) -> ServiceResult<PathBuf> {
    if fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ServiceError::machine(
            "The controller identity is unavailable.",
        ));
    }
    let dir = crate::persist::config_dir()
        .ok_or_else(|| ServiceError::persistence("The observation folder is unavailable."))?;
    Ok(dir
        .join("g3-cover")
        .join(format!("{profile}-{fingerprint}.json")))
}

#[derive(Serialize)]
pub struct CoverObservation {
    pub comparison_id: Uuid,
    #[serde(flatten)]
    pub reading: InputReading,
}

pub fn observe_cover(
    ctx: &ServiceContext,
    position: CoverPosition,
    input_bit: u8,
    comparison_id: Option<Uuid>,
) -> ServiceResult<CoverObservation> {
    let profile = crate::ops::machine::active_profile(ctx)?;
    let bit = configured_bit(&profile)?;
    if bit != input_bit {
        return Err(ServiceError::invalid_state(
            "The galvo profile cover input changed. Restart the comparison.",
        ));
    }
    let mut handle = ctx
        .session
        .lock()
        .map_err(|e| ServiceError::invalid_state(e.to_string()))?;
    let Some(MachineSessionHandle::Bsl(board)) = handle.as_mut() else {
        return Err(ServiceError::invalid_state(
            "Connect to the laser before comparing cover positions.",
        ));
    };
    board.observe_cover_with(profile.id, bit, position, comparison_id, |port| {
        sdk::read_cover_at(Some(port))
    })
}

impl BslStatusSession {
    fn observe_cover_with(
        &mut self,
        profile: MachineProfileId,
        bit: u8,
        position: CoverPosition,
        comparison_id: Option<Uuid>,
        read: impl FnOnce(&str) -> Result<sdk::CoverReading, String>,
    ) -> ServiceResult<CoverObservation> {
        let expected_id = if position == CoverPosition::Closed {
            None
        } else {
            Some(
                self.cover_trial
                    .as_ref()
                    .ok_or_else(|| {
                        ServiceError::invalid_state(
                            "The comparison lost continuity. Start with the cover closed.",
                        )
                    })?
                    .id,
            )
        };
        if expected_id != comparison_id {
            return Err(ServiceError::invalid_state(
                "The comparison lost continuity. Use the current comparison.",
            ));
        }
        let previous_mask = self.previous_inputs.take();
        let pending = self.cover_trial.take();
        self.reap_wait();
        if self.state().0 != SessionState::Ready {
            return Err(ServiceError::invalid_state(
                "The laser must be idle to compare cover positions.",
            ));
        }
        self.board = None;
        let sample = read(&self.port_path).map_err(ServiceError::machine)?;
        self.board = Some(sample.board);
        self.last_read = Instant::now();
        let path = record_path(profile, &sample.controller_sha256)?;
        let mut trial = match position {
            CoverPosition::Closed => Comparison {
                id: Uuid::new_v4(),
                profile_id: profile,
                controller_sha256: sample.controller_sha256,
                input_bit: bit,
                masks: Vec::with_capacity(3),
            },
            CoverPosition::Open | CoverPosition::Reclosed => {
                let expected = if position == CoverPosition::Open {
                    1
                } else {
                    2
                };
                pending
                    .filter(|p| {
                        p.matches(profile, &sample.controller_sha256, bit)
                            && p.masks.len() == expected
                            && p.masks.last().copied() == previous_mask
                    })
                    .ok_or_else(|| {
                        ServiceError::invalid_state(
                            "The comparison lost continuity. Start with the cover closed.",
                        )
                    })?
            }
        };
        trial.masks.push(sample.input_mask);
        trial.save(&path)?;
        let comparison_id = trial.id;
        if position != CoverPosition::Reclosed {
            self.cover_trial = Some(trial);
        }
        self.previous_inputs = Some(sample.input_mask);
        Ok(CoverObservation {
            comparison_id,
            reading: InputReading {
                input_mask: sample.input_mask,
                previous_mask,
            },
        })
    }

    /// Bind setup to the current connection. Each operation checks
    /// the live controller and idle state before issuing its commands.
    pub(super) fn focus_preflight(&self, profile: &MachineProfile) -> ServiceResult<FocusGuard> {
        if self.state().0 != SessionState::Ready
            || self.marking_started
            || self.wait.is_some()
            || self.other_machine
            || profile.rotary_enabled
            || profile.galvo.as_ref().is_none_or(|g| g.other_bsl_machine)
        {
            return Err(ServiceError::invalid_state(
                "Focus requires an idle, flat G3.",
            ));
        }
        self.connection
            .as_ref()
            .and_then(|connection| FocusGuard::standalone(connection.controller_fingerprint()))
            .ok_or_else(|| ServiceError::invalid_state("Invalid focus controller identity."))
    }

    pub(crate) fn cover_preflight(
        &self,
        profile: &MachineProfile,
    ) -> ServiceResult<(String, DoorInput)> {
        if self.state().0 != SessionState::Ready {
            return Err(ServiceError::invalid_state(
                "The laser must be idle to check its cover input.",
            ));
        }
        if profile
            .galvo
            .as_ref()
            .is_some_and(|g| g.cover_check_disabled)
        {
            let sample =
                sdk::read_cover_at(Some(&self.port_path)).map_err(ServiceError::machine)?;
            return unchecked_door(&sample);
        }
        let bit = configured_bit(profile)?;
        let sample = sdk::read_cover_at(Some(&self.port_path)).map_err(ServiceError::machine)?;
        let alarm_high = profile.galvo.as_ref().and_then(|g| g.cover_alarm_high);
        door_preflight(profile.id, bit, alarm_high, &sample)
    }
}

/// The owner turned the door check off. The job is still tied to the
/// controller that was read, and no input level can stop it.
fn unchecked_door(sample: &sdk::CoverReading) -> ServiceResult<(String, DoorInput)> {
    DoorInput::controller_only(&sample.controller_sha256)
        .map(|input| {
            (
                "The door check is off for this machine. The job will run with the door open."
                    .to_owned(),
                input,
            )
        })
        .ok_or_else(|| ServiceError::invalid_state("Invalid controller identity."))
}

fn door_preflight(
    profile: MachineProfileId,
    bit: u8,
    alarm_high: Option<bool>,
    sample: &sdk::CoverReading,
) -> ServiceResult<(String, DoorInput)> {
    if let Some(active_high) = alarm_high {
        let input = DoorInput::from_alarm(&sample.controller_sha256, bit, active_high).ok_or_else(
            || ServiceError::invalid_state("Invalid door input or controller identity."),
        )?;
        let port = bit + 1;
        let level = if active_high { "high" } else { "low" };
        if !input.matches_input(sample.input_mask) {
            return Err(ServiceError::invalid_state(format!(
                "Door alarm active on IN{port} (active {level})."
            )));
        }
        return Ok((
            format!("Door alarm inactive on IN{port} (active {level})."),
            input,
        ));
    }

    // Older profiles may only have a measured input polarity.
    let status = compare_saved(profile, bit, sample)?;
    match status
        .observed
        .filter(|input| input.matches_input(sample.input_mask))
    {
        Some(input) => Ok((status.message, input)),
        None => Err(ServiceError::invalid_state(status.message)),
    }
}

#[derive(Debug, Serialize)]
pub struct CoverInputStatus {
    pub input_mask: u32,
    pub input_bit: u8,
    pub matches_observed_closed: Option<bool>,
    pub door_alarm_active: Option<bool>,
    pub message: String,
    #[serde(skip)]
    observed: Option<DoorInput>,
}

impl CoverInputStatus {
    fn permits_marking(&self) -> bool {
        self.door_alarm_active != Some(true)
            && self
                .observed
                .as_ref()
                .is_some_and(|cover| cover.matches_input(self.input_mask))
    }

    fn apply_door_alarm(&mut self, alarm_high: bool) {
        let high = self.input_mask & (1u32 << self.input_bit) != 0;
        let active = high == alarm_high;
        self.door_alarm_active = Some(active);
        let alarm = if active { "active" } else { "inactive" };
        let level = if alarm_high { "high" } else { "low" };
        self.message = format!(
            "Door alarm {alarm} (configured active {level}). {}",
            self.message
        );
    }

    /// The observation is bound to this profile's controller and configured input.
    pub fn verified_closed_cover(&self) -> ServiceResult<&DoorInput> {
        self.observed
            .as_ref()
            .filter(|_| self.permits_marking())
            .ok_or_else(|| ServiceError::invalid_state(self.message.clone()))
    }
}

/// Read through the connected board without starting or advancing a calibration trial.
pub fn session_cover(
    ctx: &ServiceContext,
    expected: Option<MachineProfileId>,
) -> ServiceResult<serde_json::Value> {
    let profile = crate::ops::machine::active_profile(ctx)?;
    if expected.is_some_and(|id| id != profile.id) {
        return Err(ServiceError::invalid_state(
            "The requested profile does not match the active host profile.",
        ));
    }
    let handle = ctx
        .session
        .lock()
        .map_err(|e| ServiceError::invalid_state(e.to_string()))?;
    let Some(MachineSessionHandle::Bsl(board)) = handle.as_ref() else {
        return Err(ServiceError::invalid_state(
            "Connect to the BSL controller on this host before reading its door input.",
        ));
    };
    if board.state().0 != SessionState::Ready {
        return Err(ServiceError::invalid_state(
            "The laser must be idle to check its cover input.",
        ));
    }
    let status = inspect_cover(&profile, Some(&board.port_path))?;
    let mut output = serde_json::json!(status);
    output["profile_id"] = serde_json::json!(profile.id);
    output["cover_check_disabled"] = serde_json::json!(
        profile
            .galvo
            .as_ref()
            .is_some_and(|g| g.cover_check_disabled)
    );
    output["input_name"] = serde_json::json!(format!("IN{}", status.input_bit + 1));
    Ok(output)
}

pub fn inspect_cover(
    profile: &MachineProfile,
    port: Option<&str>,
) -> ServiceResult<CoverInputStatus> {
    let bit = configured_bit(profile)?;
    let sample = sdk::read_cover_at(port).map_err(ServiceError::machine)?;
    let mut status = compare_saved(profile.id, bit, &sample)?;
    if let Some(alarm_high) = profile.galvo.as_ref().and_then(|g| g.cover_alarm_high) {
        status.apply_door_alarm(alarm_high);
    }
    Ok(status)
}

fn compare_saved(
    profile: MachineProfileId,
    bit: u8,
    sample: &sdk::CoverReading,
) -> ServiceResult<CoverInputStatus> {
    let path = record_path(profile, &sample.controller_sha256)?;
    let high = sample.input_mask & (1u32 << bit) != 0;
    let level = if high { "high" } else { "low" };
    let port = bit + 1;
    let raw = format!("IN{port} is {level}.");
    let result = |observed: Option<DoorInput>, message| {
        Ok(CoverInputStatus {
            input_mask: sample.input_mask,
            input_bit: bit,
            door_alarm_active: None,
            matches_observed_closed: observed
                .as_ref()
                .map(|c| c.matches_input(sample.input_mask)),
            observed,
            message,
        })
    };
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return result(
                None,
                format!(
                    "{raw} Compare the closed, open and closed-again positions on this laser to identify its closed level."
                ),
            );
        }
        Err(e) => {
            return Err(ServiceError::persistence(format!(
                "Reading the cover observation failed: {e}"
            )));
        }
    };
    if file
        .metadata()
        .map_err(|e| ServiceError::persistence(e.to_string()))?
        .len()
        > 4096
    {
        return Err(ServiceError::persistence(
            "The cover observation is too large.",
        ));
    }
    let record: Comparison = serde_json::from_reader(file)
        .map_err(|e| ServiceError::persistence(format!("Invalid cover observation: {e}")))?;
    let same_input = record.matches(profile, &sample.controller_sha256, bit);
    if same_input && record.masks.len() < 3 {
        return result(
            None,
            format!("{raw} The three-position cover comparison is incomplete."),
        );
    }
    if let [closed, open, reclosed] = record.masks.as_slice()
        && same_input
        && closed == open
        && open == reclosed
    {
        return result(
            None,
            format!(
                "{raw} All 32 input levels were identical with the cover closed, open and closed again. Beam Bench could not verify a cover signal on IN{port}."
            ),
        );
    }
    let Some(observed) = same_input.then(|| record.observed_cover()).flatten() else {
        return result(
            None,
            format!(
                "{raw} The saved comparison did not isolate this cover input. Repeat all three positions."
            ),
        );
    };
    let matching = observed.matches_input(sample.input_mask);
    let position = if matching { "closed" } else { "open" };
    result(
        Some(observed),
        format!("{raw} This matches the level observed with the cover {position}."),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_galvo::bsl::sdk::{BoardStatus, ListState};

    fn idle() -> BoardStatus {
        BoardStatus {
            connected: true,
            cache_ready: true,
            free_4k_blocks: 255,
            list_state: Some(ListState::Idle),
        }
    }
    fn sample(mask: u32, other: bool) -> sdk::CoverReading {
        sdk::CoverReading {
            input_mask: mask,
            controller_sha256: if other { "b" } else { "a" }.repeat(64),
            board: idle(),
        }
    }
    #[test]
    fn only_jobs_enforce_alarm_polarity() {
        for active_high in [false, true] {
            for high in [false, true] {
                let mask = if high { 1 << 7 } else { 0 };
                let reading = sample(mask, false);
                let focus = FocusGuard::standalone(&reading.controller_sha256).unwrap();
                assert_eq!(focus.controller_fingerprint(), reading.controller_sha256);
                assert!(focus.matches_input(mask ^ 1));
                assert!(focus.matches_input(mask ^ (1 << 7)));
                let marking =
                    door_preflight(MachineProfileId::new(), 7, Some(active_high), &reading);
                assert_eq!(marking.is_ok(), high != active_high);
            }
        }
        assert!(FocusGuard::standalone("").is_none());
    }

    #[test]
    fn bsl_cover_preflight_matches_only_the_same_board_profile_input_and_complete_comparison() {
        for (bit, closed) in [(7, 0xffff_ffff_u32), (31, 0)] {
            let profile = MachineProfileId::new();
            let mut session = BslStatusSession::from_board("bsl".into(), idle()).unwrap();
            let open = closed ^ (1u32 << bit);
            let assess = |p, b, mask, other| {
                let result = compare_saved(p, b, &sample(mask, other)).unwrap();
                assert_eq!(
                    result.verified_closed_cover().is_ok(),
                    result.matches_observed_closed == Some(true)
                );
                result.matches_observed_closed
            };
            assert_eq!(assess(profile, bit, closed, false), None);
            let mut id = None;
            for (position, mask) in [
                (CoverPosition::Closed, closed),
                (CoverPosition::Open, open),
                (CoverPosition::Reclosed, closed),
            ] {
                if position == CoverPosition::Open {
                    assert!(
                        session
                            .observe_cover_with(
                                profile,
                                bit,
                                position,
                                Some(Uuid::new_v4()),
                                |_| panic!("a superseded trial must not read the controller")
                            )
                            .is_err()
                    );
                }
                let reply = session
                    .observe_cover_with(profile, bit, position, id, |port| {
                        assert_eq!(port, "bsl");
                        Ok(sample(mask, false))
                    })
                    .unwrap();
                id = Some(reply.comparison_id);
                assert_eq!(
                    assess(profile, bit, closed, false),
                    (position == CoverPosition::Reclosed).then_some(true)
                );
            }
            assert_eq!(assess(profile, bit, open, false), Some(false));
            assert_eq!(assess(profile, bit, closed ^ 1, false), Some(true));
            assert_eq!(assess(profile, bit, closed, true), None);
            assert_eq!(assess(MachineProfileId::new(), bit, closed, false), None);
            assert_eq!(assess(profile, bit - 1, closed, false), None);
            let retry = session
                .observe_cover_with(profile, bit, CoverPosition::Closed, None, |_| {
                    Ok(sample(closed, false))
                })
                .unwrap();
            assert_eq!(assess(profile, bit, closed, false), None);
            assert!(
                session
                    .observe_cover_with(
                        profile,
                        bit,
                        CoverPosition::Open,
                        Some(retry.comparison_id),
                        |_| Ok(sample(open, true))
                    )
                    .is_err()
            );
            assert!(
                session
                    .observe_cover_with(
                        profile,
                        bit,
                        CoverPosition::Reclosed,
                        Some(retry.comparison_id),
                        |_| Ok(sample(closed, false))
                    )
                    .is_err()
            );
            assert_eq!(assess(profile, bit, closed, false), None);
        }
    }

    #[test]
    fn bsl_cover_preflight_reports_identical_observations_independently_of_the_live_level() {
        let profile = MachineProfileId::new();
        let bit = 7;
        let sample = sample(0, false);
        let record = Comparison {
            id: Uuid::new_v4(),
            profile_id: profile,
            controller_sha256: sample.controller_sha256.clone(),
            input_bit: bit,
            masks: vec![u32::MAX; 3],
        };
        let path = record_path(profile, &sample.controller_sha256).unwrap();
        record.save(&path).unwrap();
        let status = compare_saved(profile, bit, &sample).unwrap();
        assert!(status.message.starts_with("IN8 is low."));
        assert!(
            status
                .message
                .contains("All 32 input levels were identical")
        );
        assert_eq!(status.matches_observed_closed, None);
        assert!(status.verified_closed_cover().is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn bsl_cover_preflight_distinguishes_the_configured_alarm_from_the_observed_position() {
        let profile = MachineProfileId::new();
        let bit = 7;
        let controller = sample(u32::MAX, false);
        let path = record_path(profile, &controller.controller_sha256).unwrap();
        for alarm_high in [false, true] {
            let mut unknown = compare_saved(profile, bit, &controller).unwrap();
            unknown.apply_door_alarm(alarm_high);
            assert_eq!(unknown.door_alarm_active, Some(alarm_high));
            assert_eq!(unknown.matches_observed_closed, None);
            assert!(unknown.verified_closed_cover().is_err());
        }
        let high = 1 << bit;
        Comparison {
            id: Uuid::new_v4(),
            profile_id: profile,
            controller_sha256: controller.controller_sha256,
            input_bit: bit,
            masks: vec![high, 0, high],
        }
        .save(&path)
        .unwrap();
        for (mask, alarm_high, allowed) in [
            (high, false, true),
            (high, true, false),
            (0, true, false),
            (0, false, false),
        ] {
            let mut status = compare_saved(profile, bit, &sample(mask, false)).unwrap();
            status.apply_door_alarm(alarm_high);
            assert_eq!(status.verified_closed_cover().is_ok(), allowed);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn bsl_cover_preflight_with_the_door_check_off_accepts_every_input_level() {
        for word in [0, u32::MAX, u32::MAX ^ (1 << 7)] {
            let (message, binding) = unchecked_door(&sample(word, false)).unwrap();
            assert!(message.contains("door check is off"), "{message}");
            assert_eq!(binding.controller_fingerprint(), "a".repeat(64));
            assert!(binding.matches_input(word) && binding.matches_input(!word));
        }
        let mut unidentified = sample(0, false);
        unidentified.controller_sha256 = "unknown".to_owned();
        assert!(unchecked_door(&unidentified).is_err());
    }

    #[test]
    fn bsl_cover_preflight_uses_configured_alarm_without_loading_position_history() {
        let profile = MachineProfileId::new();
        let bit = 7;
        let path = record_path(profile, &sample(0, false).controller_sha256).unwrap();
        for has_history in [false, true] {
            if has_history {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, "invalid diagnostic record").unwrap();
            }
            for active_high in [false, true] {
                for input_high in [false, true] {
                    let word = if input_high {
                        u32::MAX
                    } else {
                        u32::MAX ^ (1 << bit)
                    };
                    let result =
                        door_preflight(profile, bit, Some(active_high), &sample(word, false));
                    assert_eq!(result.is_ok(), input_high != active_high);
                    if let Ok((_, monitor)) = result {
                        assert!(monitor.matches_input(word));
                        assert!(!monitor.matches_input(word ^ (1 << bit)));
                    }
                }
            }
            assert!(door_preflight(profile, bit, None, &sample(0, false)).is_err());
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn bsl_cover_preflight_rejects_no_change_extra_changes_and_an_unstable_return() {
        let mut record = Comparison {
            id: Uuid::new_v4(),
            profile_id: MachineProfileId::new(),
            controller_sha256: "a".repeat(64),
            input_bit: 7,
            masks: vec![],
        };
        for masks in [
            [255, 255, 255],
            [255, 126, 255],
            [255, 127, 126],
            [255, 254, 255],
        ] {
            record.masks = masks.to_vec();
            assert!(record.observed_cover().is_none());
        }
    }
}
