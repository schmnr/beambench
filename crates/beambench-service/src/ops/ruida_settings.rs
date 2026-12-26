//! Curated, allowlisted Ruida EEPROM machine settings read & write operations.
//!
//! Writes are strictly fail-closed:
//! - Only allowed when a Ruida session is connected and idle (`Ready`).
//! - Refused while any job is active.
//! - Every item in a batch is validated against the curated allowlist and its
//!   safe value bounds before the first register is transmitted.
//! - Each written register is read back from the controller to confirm persistence.

use beambench_common::SessionState;
pub use beambench_ruida::RuidaSettingValue;
use beambench_ruida::validate_ruida_setting_write;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::runtime::MachineSessionHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuidaSettingWriteItem {
    pub address: u16,
    pub raw_value: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuidaSettingsWriteResult {
    #[serde(default)]
    pub written: Vec<RuidaSettingValue>,
    #[serde(default)]
    pub total_written: usize,
}

fn lock_err(name: &str, err: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {err}"))
}

pub fn read_ruida_settings(ctx: &ServiceContext) -> ServiceResult<Vec<RuidaSettingValue>> {
    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    match session {
        MachineSessionHandle::Ruida(ruida) => ruida.read_settings().map_err(ServiceError::machine),
        _ => Err(ServiceError::invalid_state(
            "Ruida machine settings are only available for connected Ruida controllers",
        )),
    }
}

pub fn write_ruida_settings(
    ctx: &ServiceContext,
    writes: Vec<RuidaSettingWriteItem>,
) -> ServiceResult<RuidaSettingsWriteResult> {
    write_ruida_settings_checked(ctx, writes, None)
}

pub type BeforeWrite<'a> = &'a dyn Fn(&[RuidaSettingValue]) -> ServiceResult<()>;

/// Snapshot the actual connected controller while holding the same session lock as the write.
pub fn write_ruida_settings_checked(
    ctx: &ServiceContext,
    writes: Vec<RuidaSettingWriteItem>,
    backup: Option<BeforeWrite<'_>>,
) -> ServiceResult<RuidaSettingsWriteResult> {
    if writes.is_empty() {
        return Err(ServiceError::invalid_input(
            "At least one Ruida setting change is required",
        ));
    }

    // Fail-closed pre-validation of the entire batch before touching hardware.
    let mut validated_specs = Vec::with_capacity(writes.len());
    for item in &writes {
        let spec = validate_ruida_setting_write(item.address, item.raw_value)
            .map_err(|error| ServiceError::invalid_input(error.to_string()))?;
        validated_specs.push((spec, item.raw_value));
    }

    let job_lock = ctx.job.lock().map_err(|e| lock_err("job", e))?;
    if job_lock.is_some() {
        return Err(ServiceError::invalid_state(
            "Cannot write Ruida machine settings while a job is active",
        ));
    }

    let mut session_lock = ctx.session.lock().map_err(|e| lock_err("session", e))?;
    let session = session_lock
        .as_mut()
        .ok_or_else(|| ServiceError::invalid_state("Not connected"))?;
    let MachineSessionHandle::Ruida(ruida) = session else {
        return Err(ServiceError::invalid_state(
            "Ruida machine settings are only available for connected Ruida controllers",
        ));
    };
    if ruida.session_state() != SessionState::Ready {
        return Err(ServiceError::invalid_state(
            "Ruida machine settings can only be written while the controller is idle and ready",
        ));
    }

    use beambench_ruida::{MEMORY_LASER1_MAX_POWER as MAX, MEMORY_LASER1_MIN_POWER as MIN};
    let mut addresses = std::collections::HashSet::new();
    if writes.iter().any(|w| !addresses.insert(w.address)) {
        return Err(ServiceError::invalid_input(
            "Duplicate Ruida register in settings batch",
        ));
    }
    if let Some(save) = backup {
        save(&ruida.read_settings().map_err(ServiceError::machine)?)?;
    }
    if addresses.contains(&MIN) || addresses.contains(&MAX) {
        let current = ruida.read_settings().map_err(ServiceError::machine)?;
        let read = |address| {
            current
                .iter()
                .find(|s| s.address == address)
                .map(|s| s.raw_value)
                .ok_or_else(|| ServiceError::invalid_state("Missing laser power limit"))
        };
        let target = |address, old| {
            writes
                .iter()
                .find(|w| w.address == address)
                .map_or(old, |w| w.raw_value)
        };
        let old_max = read(MAX)?;
        let min = target(MIN, read(MIN)?);
        let max = target(MAX, old_max);
        if min > max || max > 100 {
            return Err(ServiceError::invalid_input(
                "Laser 1 minimum power must not exceed maximum power (0–100%).",
            ));
        }
        // Widen the range first, so even an interrupted batch stays valid.
        let last = if min > old_max { MIN } else { MAX };
        validated_specs.sort_by_key(|(spec, _)| spec.address == last);
    }
    let mut written = Vec::with_capacity(validated_specs.len());
    for (spec, raw_value) in validated_specs {
        let confirmed = ruida
            .write_setting(spec.address, raw_value)
            .map_err(ServiceError::machine)?;
        written.push(RuidaSettingValue::from_spec(spec, confirmed));
    }
    let total_written = written.len();
    drop(session_lock);
    drop(job_lock);

    ctx.emit_event(
        "machine.ruida_settings.written",
        json!({
            "total_written": total_written,
            "addresses": written.iter().map(|entry| entry.id.clone()).collect::<Vec<_>>(),
        }),
    );

    Ok(RuidaSettingsWriteResult {
        written,
        total_written,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_ruida::{
        MEMORY_IDLE_SPEED, MEMORY_LASER1_MAX_POWER, MEMORY_X_STEP_LENGTH, RUIDA_SETTING_ALLOWLIST,
        RuidaUsbTransport, RuidaVirtualUsbPort,
    };

    use crate::ruida_runtime::RuidaRuntimeSession;

    fn ctx_with_usb_ruida() -> ServiceContext {
        let port = RuidaVirtualUsbPort::rdc6442s();
        let transport = RuidaUsbTransport::new(port);
        let session =
            RuidaRuntimeSession::connect_usb(transport, "/dev/ttyUSB0".to_string()).unwrap();
        let ctx = ServiceContext::new();
        *ctx.session.lock().unwrap() = Some(MachineSessionHandle::Ruida(session));
        ctx
    }

    #[test]
    fn read_and_write_ruida_settings_confirm_allowlisted_writes_and_reject_unsafe_ones() {
        let ctx = ctx_with_usb_ruida();
        let settings = read_ruida_settings(&ctx).unwrap();
        assert_eq!(settings.len(), RUIDA_SETTING_ALLOWLIST.len());

        let result = write_ruida_settings(
            &ctx,
            vec![
                RuidaSettingWriteItem {
                    address: MEMORY_IDLE_SPEED,
                    raw_value: 250_000,
                },
                RuidaSettingWriteItem {
                    address: MEMORY_X_STEP_LENGTH,
                    raw_value: 8_125,
                },
            ],
        )
        .unwrap();
        assert_eq!(result.total_written, 2);
        assert_eq!(result.written[0].raw_value, 250_000);
        assert_eq!(result.written[1].raw_value, 8_125);

        let reread = read_ruida_settings(&ctx).unwrap();
        assert_eq!(
            reread
                .iter()
                .find(|s| s.address == MEMORY_IDLE_SPEED)
                .unwrap()
                .raw_value,
            250_000
        );
        assert_eq!(
            reread
                .iter()
                .find(|s| s.address == MEMORY_X_STEP_LENGTH)
                .unwrap()
                .raw_value,
            8_125
        );

        // Batch containing one valid and one unallowlisted register must fail
        // closed without writing the valid register either.
        let err = write_ruida_settings(
            &ctx,
            vec![
                RuidaSettingWriteItem {
                    address: MEMORY_LASER1_MAX_POWER,
                    raw_value: 85,
                },
                RuidaSettingWriteItem {
                    address: 0x057E,
                    raw_value: 1,
                },
            ],
        )
        .unwrap_err();
        assert!(err.to_string().contains("allowlist"));
        let after_refused = read_ruida_settings(&ctx).unwrap();
        assert_eq!(
            after_refused
                .iter()
                .find(|s| s.address == MEMORY_LASER1_MAX_POWER)
                .unwrap()
                .raw_value,
            100
        );
    }

    #[test]
    fn power_limits_are_prevalidated_and_ordered_before_writing() {
        let ctx = ctx_with_usb_ruida();
        let item = |address, raw_value| RuidaSettingWriteItem { address, raw_value };
        let min = beambench_ruida::MEMORY_LASER1_MIN_POWER;
        let max = MEMORY_LASER1_MAX_POWER;
        assert!(
            write_ruida_settings(
                &ctx,
                vec![
                    item(MEMORY_IDLE_SPEED, 123000),
                    item(min, 45),
                    item(max, 44)
                ]
            )
            .is_err()
        );
        assert_eq!(
            read_ruida_settings(&ctx)
                .unwrap()
                .iter()
                .find(|s| s.address == MEMORY_IDLE_SPEED)
                .unwrap()
                .raw_value,
            200000
        );
        write_ruida_settings(&ctx, vec![item(max, 30), item(min, 20)]).unwrap();
        write_ruida_settings(&ctx, vec![item(min, 60), item(max, 80)]).unwrap();
        assert!(write_ruida_settings(&ctx, vec![item(max, 10)]).is_err());
    }

    #[test]
    fn read_and_write_ruida_settings_refuse_disconnected_session() {
        let ctx = ServiceContext::new();
        assert!(read_ruida_settings(&ctx).is_err());
        assert!(
            write_ruida_settings(
                &ctx,
                vec![RuidaSettingWriteItem {
                    address: MEMORY_IDLE_SPEED,
                    raw_value: 200_000,
                }],
            )
            .is_err()
        );
    }
}
