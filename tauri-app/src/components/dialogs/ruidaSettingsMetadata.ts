/**
 * Ruida EEPROM machine settings helpers: bitmask/enum encoding, axis step
 * length calibration math, staged diff calculation, rolling pre-write JSON
 * backup storage, and JSON / `.lbset` import parsing.
 */

import type { RuidaSettingValue } from '../../types/machine';

export const RETURN_POSITION_MASK = 0xc000;
export const RETURN_POSITION_ORIGIN = 0x0000;
export const RETURN_POSITION_NONE = 0x4000;
export const RETURN_POSITION_ABSOLUTE_ORIGIN = 0x8000;

export const RETURN_MODE_ORIGIN = 'origin' as const;
export const RETURN_MODE_NONE = 'no_return' as const;
export const RETURN_MODE_ABSOLUTE = 'absolute_origin' as const;
export type RuidaReturnPositionMode =
  | typeof RETURN_MODE_ORIGIN
  | typeof RETURN_MODE_NONE
  | typeof RETURN_MODE_ABSOLUTE;

export interface RuidaBitDefinition {
  bit: number;
  labelKey: string;
}

export const RUIDA_AXIS_CONTROL_BITS: readonly RuidaBitDefinition[] = [
  { bit: 0, labelKey: 'dialog.device_settings.ruida_editor.bit_dir_polarity' },
  { bit: 1, labelKey: 'dialog.device_settings.ruida_editor.bit_limit_polarity' },
  { bit: 2, labelKey: 'dialog.device_settings.ruida_editor.bit_keypad_polarity' },
  { bit: 7, labelKey: 'dialog.device_settings.ruida_editor.bit_auto_home' },
];

export const RUIDA_PARAM_LABEL_KEYS: Readonly<Record<string, string>> = {
  idle_speed_mm_s: 'dialog.device_settings.ruida_editor.params.idle_speed_mm_s',
  idle_accel_mm_s2: 'dialog.device_settings.ruida_editor.params.idle_accel_mm_s2',
  start_speed_mm_s: 'dialog.device_settings.ruida_editor.params.start_speed_mm_s',
  home_speed_mm_s: 'dialog.device_settings.ruida_editor.params.home_speed_mm_s',
  return_position: 'dialog.device_settings.ruida_editor.params.return_position',
  x_step_length_um: 'dialog.device_settings.ruida_editor.params.x_step_length_um',
  y_step_length_um: 'dialog.device_settings.ruida_editor.params.y_step_length_um',
  x_max_travel_mm: 'dialog.device_settings.ruida_editor.params.x_max_travel_mm',
  y_max_travel_mm: 'dialog.device_settings.ruida_editor.params.y_max_travel_mm',
  x_axis_control: 'dialog.device_settings.ruida_editor.params.x_axis_control',
  y_axis_control: 'dialog.device_settings.ruida_editor.params.y_axis_control',
  laser1_min_power_pct: 'dialog.device_settings.ruida_editor.params.laser1_min_power_pct',
  laser1_max_power_pct: 'dialog.device_settings.ruida_editor.params.laser1_max_power_pct',
};

export function extractReturnPositionMode(raw: number): RuidaReturnPositionMode {
  const bits = raw & RETURN_POSITION_MASK;
  if (bits === RETURN_POSITION_NONE) return 'no_return';
  if (bits === RETURN_POSITION_ABSOLUTE_ORIGIN) return 'absolute_origin';
  return 'origin';
}

export function applyReturnPositionMode(
  existingRaw: number,
  mode: RuidaReturnPositionMode,
): number {
  const preserved = existingRaw & ~RETURN_POSITION_MASK;
  const bits =
    mode === 'no_return'
      ? RETURN_POSITION_NONE
      : mode === 'absolute_origin'
        ? RETURN_POSITION_ABSOLUTE_ORIGIN
        : RETURN_POSITION_ORIGIN;
  return preserved | bits;
}

export function isRuidaBitSet(raw: number, bit: number): boolean {
  return (Math.trunc(raw) & (1 << bit)) !== 0;
}

export function toggleRuidaBit(raw: number, bit: number, checked: boolean): number {
  const base = Math.trunc(raw);
  const mask = 1 << bit;
  return checked ? base | mask : base & ~mask;
}

export function formatRuidaNumericDisplay(setting: RuidaSettingValue, raw: number): string {
  const val = raw / setting.scale;
  if (setting.scale === 1) return String(Math.round(val));
  return Number(val.toFixed(3)).toString();
}

export function parseDisplayToRuidaRaw(
  setting: RuidaSettingValue,
  displayText: string,
): number | null {
  const trimmed = displayText.trim();
  if (!trimmed) return null;
  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed)) return null;
  const raw = Math.round(parsed * setting.scale);
  if (!Number.isInteger(raw) || raw < setting.raw_min || raw > setting.raw_max) {
    return null;
  }
  return raw;
}

export interface RuidaStagedDiff {
  setting: RuidaSettingValue;
  oldRaw: number;
  newRaw: number | null;
  inputText: string;
}

export function computeRuidaStagedDiffs(
  liveSettings: readonly RuidaSettingValue[],
  stagedInputs: Readonly<Record<number, string>>,
): RuidaStagedDiff[] {
  const diffs: RuidaStagedDiff[] = [];
  for (const setting of liveSettings) {
    if (!(setting.address in stagedInputs)) continue;
    const rawText = stagedInputs[setting.address];
    let parsedRaw: number | null;
    if (setting.value_kind === 'number') {
      parsedRaw = parseDisplayToRuidaRaw(setting, rawText);
    } else {
      const n = Number(rawText.trim());
      parsedRaw =
        Number.isInteger(n) && n >= setting.raw_min && n <= setting.raw_max ? n : null;
      if (
        parsedRaw !== null &&
        setting.value_kind === 'return_position' &&
        (parsedRaw & RETURN_POSITION_MASK) === RETURN_POSITION_MASK
      ) {
        parsedRaw = null;
      }
    }
    if (parsedRaw !== null && parsedRaw === setting.raw_value) continue;
    diffs.push({
      setting,
      oldRaw: setting.raw_value,
      newRaw: parsedRaw,
      inputText: rawText,
    });
  }
  return diffs;
}

export const RUIDA_CALIBRATE_MIN_RATIO = 0.2;
export const RUIDA_CALIBRATE_MAX_RATIO = 5.0;
export const RUIDA_CALIBRATE_MIN_STEP_UM = 0.1;
export const RUIDA_CALIBRATE_MAX_STEP_UM = 500.0;

export type RuidaAxisCalibrationResult =
  | { ok: true; newStepLengthUm: number; newRaw: number; ratio: number }
  | {
      ok: false;
      reason:
        | 'invalid_current'
        | 'invalid_distance'
        | 'ratio_out_of_bounds'
        | 'step_out_of_bounds';
    };

/**
 * Compute calibrated Ruida step length (µm/pulse) from requested vs measured
 * travel. Unlike GRBL steps/mm, Ruida step length scales proportionally with
 * `measured / requested`:
 *   new_step_length_um = current_step_length_um * (measured_mm / requested_mm)
 */
export function calculateCalibratedRuidaStepLengthUm(
  currentStepLengthUm: number,
  requestedMm: number,
  measuredMm: number,
): RuidaAxisCalibrationResult {
  if (!Number.isFinite(currentStepLengthUm) || currentStepLengthUm <= 0) {
    return { ok: false, reason: 'invalid_current' };
  }
  if (
    !Number.isFinite(requestedMm) ||
    !Number.isFinite(measuredMm) ||
    requestedMm <= 0 ||
    measuredMm <= 0 ||
    requestedMm > 10_000 ||
    measuredMm > 10_000
  ) {
    return { ok: false, reason: 'invalid_distance' };
  }
  const ratio = measuredMm / requestedMm;
  if (ratio < RUIDA_CALIBRATE_MIN_RATIO || ratio > RUIDA_CALIBRATE_MAX_RATIO) {
    return { ok: false, reason: 'ratio_out_of_bounds' };
  }
  const rawStep = currentStepLengthUm * ratio;
  const roundedUm = Math.round(rawStep * 1000) / 1000;
  if (
    !Number.isFinite(roundedUm) ||
    roundedUm < RUIDA_CALIBRATE_MIN_STEP_UM ||
    roundedUm > RUIDA_CALIBRATE_MAX_STEP_UM
  ) {
    return { ok: false, reason: 'step_out_of_bounds' };
  }
  return {
    ok: true,
    newStepLengthUm: roundedUm,
    newRaw: Math.round(roundedUm * 1000),
    ratio,
  };
}

export interface RuidaBackupEntry {
  address: number;
  id: string;
  key: string;
  raw_value: number;
  display_value: number;
}

export interface RuidaBackupSnapshot {
  id: string;
  created_at: string;
  profile_id: string | null;
  profile_name: string | null;
  settings: RuidaBackupEntry[];
}

export interface RuidaExportDocument {
  format: 'beambench-ruida-settings';
  version: 1;
  exported_at: string;
  profile_name: string | null;
  settings: RuidaBackupEntry[];
}

export const RUIDA_BACKUP_STORAGE_KEY = 'beambench.ruida_settings_backups.v1';
const MAX_RUIDA_BACKUPS = 10;

export function buildRuidaExportDocument(
  settings: readonly RuidaSettingValue[],
  profileName: string | null,
  exportedAt = new Date().toISOString(),
): RuidaExportDocument {
  return {
    format: 'beambench-ruida-settings',
    version: 1,
    exported_at: exportedAt,
    profile_name: profileName,
    settings: settings.map((item) => ({
      address: item.address,
      id: item.id,
      key: item.key,
      raw_value: item.raw_value,
      display_value: item.display_value,
    })),
  };
}

export function loadRuidaBackups(strict = false): RuidaBackupSnapshot[] {
  try {
    const raw = window.localStorage.getItem(RUIDA_BACKUP_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) throw new Error('Invalid backup history');
    const backups = parsed.filter(
      (item): item is RuidaBackupSnapshot =>
        Boolean(item) &&
        typeof item === 'object' &&
        typeof item.id === 'string' &&
        typeof item.created_at === 'string' &&
        Array.isArray(item.settings),
    );
    if (strict && backups.length !== parsed.length) throw new Error('Invalid backup history');
    return backups;
  } catch (err) {
    if (strict) throw err;
    return [];
  }
}

export function saveRuidaAutoBackup(
  settings: readonly RuidaSettingValue[],
  profileId: string | null,
  profileName: string | null,
): RuidaBackupSnapshot[] {
  const snapshot: RuidaBackupSnapshot = {
    id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    created_at: new Date().toISOString(),
    profile_id: profileId,
    profile_name: profileName,
    settings: settings.map((item) => ({
      address: item.address,
      id: item.id,
      key: item.key,
      raw_value: item.raw_value,
      display_value: item.display_value,
    })),
  };
  const next = [snapshot, ...loadRuidaBackups(true)].slice(0, MAX_RUIDA_BACKUPS);
  const encoded = JSON.stringify(next);
  window.localStorage.setItem(RUIDA_BACKUP_STORAGE_KEY, encoded);
  if (window.localStorage.getItem(RUIDA_BACKUP_STORAGE_KEY) !== encoded) {
    throw new Error('Backup could not be verified');
  }
  window.dispatchEvent(new Event('beambench:editor-choices'));
  return next;
}

export type RuidaImportParseResult =
  | { ok: true; rawByAddress: Record<number, number>; skippedCount: number }
  | { ok: false; error: 'invalid_format' | 'no_allowlisted_settings' };

function parseHexAddress(rawId: unknown): number | null {
  if (typeof rawId === 'number' && Number.isInteger(rawId) && rawId >= 0 && rawId <= 0xffff) {
    return rawId;
  }
  if (typeof rawId !== 'string') return null;
  const trimmed = rawId.trim();
  if (!/^0x[0-9a-f]+$/i.test(trimmed)) return null;
  const parsed = Number.parseInt(trimmed.slice(2), 16);
  return Number.isInteger(parsed) && parsed >= 0 && parsed <= 0xffff ? parsed : null;
}

function coerceImportedRaw(
  spec: RuidaSettingValue,
  rawCandidate: unknown,
  isExplicitRaw: boolean,
): number | null {
  let num: number;
  if (typeof rawCandidate === 'number') {
    num = rawCandidate;
  } else if (typeof rawCandidate === 'string' && rawCandidate.trim() !== '') {
    const trimmed = rawCandidate.trim();
    num = /^0x[0-9a-f]+$/i.test(trimmed) ? Number.parseInt(trimmed.slice(2), 16) : Number(trimmed);
  } else {
    return null;
  }
  if (!Number.isFinite(num)) return null;

  const candidateRaw = isExplicitRaw
    ? Math.round(num)
    : spec.value_kind === 'number'
      ? Math.round(num * spec.scale)
      : Math.round(num);

  if (
    Number.isInteger(candidateRaw) &&
    candidateRaw >= spec.raw_min &&
    candidateRaw <= spec.raw_max
  ) {
    if (
      spec.value_kind === 'return_position' &&
      (candidateRaw & RETURN_POSITION_MASK) === RETURN_POSITION_MASK
    ) {
      return null;
    }
    return candidateRaw;
  }
  return null;
}

/**
 * Parse Ruida settings strictly against the currently allowlisted register set
 * from:
 * 1. Beam Bench JSON export (`{ format: "beambench-ruida-settings", settings: [...] }`)
 * 2. `.lbset` JSON (`{ Settings: [{ ID: "0x0005", Value: 200 }] }` or top-level array)
 * 3. Flat hex-keyed JSON maps (`{ "0x0005": 200 }`)
 *
 * Unknown/unallowlisted addresses are safely skipped rather than staged.
 */
export function parseRuidaSettingsImport(
  text: string,
  allowlistedSettings: readonly RuidaSettingValue[],
): RuidaImportParseResult {
  const cleaned = text.replace(/^\uFEFF/, '').trim();
  if (!cleaned) return { ok: false, error: 'invalid_format' };

  let parsed: unknown;
  try {
    parsed = JSON.parse(cleaned);
  } catch {
    return { ok: false, error: 'invalid_format' };
  }

  const byAddress = new Map<number, RuidaSettingValue>();
  const byKey = new Map<string, RuidaSettingValue>();
  for (const spec of allowlistedSettings) {
    byAddress.set(spec.address, spec);
    byKey.set(spec.key, spec);
  }

  const rawByAddress: Record<number, number> = {};
  let skippedCount = 0;

  const consumeEntryObject = (record: Record<string, unknown>) => {
    const addr =
      parseHexAddress(record.address ?? record.ID ?? record.id) ??
      (typeof record.key === 'string' ? byKey.get(record.key)?.address ?? null : null);
    if (addr === null) {
      skippedCount += 1;
      return;
    }
    const spec = byAddress.get(addr);
    if (!spec) {
      skippedCount += 1;
      return;
    }
    const hasExplicitRaw = record.raw_value !== undefined;
    const raw = hasExplicitRaw
      ? coerceImportedRaw(spec, record.raw_value, true)
      : coerceImportedRaw(spec, record.Value ?? record.value ?? record.display_value, false);
    if (raw === null) {
      skippedCount += 1;
      return;
    }
    rawByAddress[spec.address] = raw;
  };

  const consumeArray = (items: unknown[]) => {
    for (const item of items) {
      if (!item || typeof item !== 'object' || Array.isArray(item)) {
        skippedCount += 1;
        continue;
      }
      consumeEntryObject(item as Record<string, unknown>);
    }
  };

  const consumeMap = (map: Record<string, unknown>) => {
    for (const [k, v] of Object.entries(map)) {
      const addr = parseHexAddress(k) ?? byKey.get(k)?.address ?? null;
      if (addr === null) {
        skippedCount += 1;
        continue;
      }
      const spec = byAddress.get(addr);
      if (!spec) {
        skippedCount += 1;
        continue;
      }
      const raw = coerceImportedRaw(spec, v, false);
      if (raw === null) {
        skippedCount += 1;
        continue;
      }
      rawByAddress[spec.address] = raw;
    }
  };

  if (Array.isArray(parsed)) {
    consumeArray(parsed);
  } else if (parsed && typeof parsed === 'object') {
    const obj = parsed as Record<string, unknown>;
    if (Array.isArray(obj.Settings)) {
      consumeArray(obj.Settings);
    } else if (Array.isArray(obj.settings)) {
      consumeArray(obj.settings);
    } else if (obj.settings && typeof obj.settings === 'object' && !Array.isArray(obj.settings)) {
      consumeMap(obj.settings as Record<string, unknown>);
    } else {
      consumeMap(obj);
    }
  } else {
    return { ok: false, error: 'invalid_format' };
  }

  if (Object.keys(rawByAddress).length === 0) {
    return { ok: false, error: 'no_allowlisted_settings' };
  }
  return { ok: true, rawByAddress, skippedCount };
}
