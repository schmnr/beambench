/**
 * GRBL 1.1 ($0-$132) & Extended ($133+) machine settings metadata, bitmask
 * helpers, axis calibration math, auto-backup storage, and JSON/.lbset import.
 */

export type GrblSettingGroupId =
  | 'laser_spindle'
  | 'motion_speeds'
  | 'steps_per_mm'
  | 'homing_limits'
  | 'step_dir_polarity'
  | 'extended';

export type GrblSettingKind = 'number' | 'boolean' | 'bitmask';

export interface GrblBitDefinition {
  bit: number;
  labelKey: string;
}

export interface GrblSettingMetadata {
  id: number;
  key: string;
  group: GrblSettingGroupId;
  kind: GrblSettingKind;
  labelKey: string;
  unit?: string;
  bits?: readonly GrblBitDefinition[];
  calibratableAxis?: 'X' | 'Y' | 'Z';
}

export const GRBL_GROUP_ORDER: readonly GrblSettingGroupId[] = [
  'laser_spindle',
  'motion_speeds',
  'steps_per_mm',
  'homing_limits',
  'step_dir_polarity',
  'extended',
] as const;

export const GRBL_GROUP_TITLE_KEYS: Record<GrblSettingGroupId, string> = {
  laser_spindle: 'dialog.device_settings.grbl_editor.group_laser_spindle',
  motion_speeds: 'dialog.device_settings.grbl_editor.group_motion_speeds',
  steps_per_mm: 'dialog.device_settings.grbl_editor.group_steps_per_mm',
  homing_limits: 'dialog.device_settings.grbl_editor.group_homing_limits',
  step_dir_polarity: 'dialog.device_settings.grbl_editor.group_step_dir_polarity',
  extended: 'dialog.device_settings.grbl_editor.group_extended',
};

const XYZ_BITS: readonly GrblBitDefinition[] = [
  { bit: 0, labelKey: 'dialog.device_settings.grbl_editor.bit_x' },
  { bit: 1, labelKey: 'dialog.device_settings.grbl_editor.bit_y' },
  { bit: 2, labelKey: 'dialog.device_settings.grbl_editor.bit_z' },
];

const STATUS_REPORT_BITS: readonly GrblBitDefinition[] = [
  { bit: 0, labelKey: 'dialog.device_settings.grbl_editor.bit_mpos' },
  { bit: 1, labelKey: 'dialog.device_settings.grbl_editor.bit_buffer' },
];

const P = (id: number) => `dialog.device_settings.grbl_editor.params.p${id}`;

export const GRBL_STANDARD_SETTINGS: Readonly<Record<number, GrblSettingMetadata>> = {
  // Laser & Spindle
  30: { id: 30, key: '$30', group: 'laser_spindle', kind: 'number', labelKey: P(30) },
  31: { id: 31, key: '$31', group: 'laser_spindle', kind: 'number', labelKey: P(31) },
  32: { id: 32, key: '$32', group: 'laser_spindle', kind: 'boolean', labelKey: P(32) },

  // Motion & Speeds
  11: { id: 11, key: '$11', group: 'motion_speeds', kind: 'number', labelKey: P(11), unit: 'mm' },
  12: { id: 12, key: '$12', group: 'motion_speeds', kind: 'number', labelKey: P(12), unit: 'mm' },
  110: { id: 110, key: '$110', group: 'motion_speeds', kind: 'number', labelKey: P(110), unit: 'mm/min' },
  111: { id: 111, key: '$111', group: 'motion_speeds', kind: 'number', labelKey: P(111), unit: 'mm/min' },
  112: { id: 112, key: '$112', group: 'motion_speeds', kind: 'number', labelKey: P(112), unit: 'mm/min' },
  120: { id: 120, key: '$120', group: 'motion_speeds', kind: 'number', labelKey: P(120), unit: 'mm/s²' },
  121: { id: 121, key: '$121', group: 'motion_speeds', kind: 'number', labelKey: P(121), unit: 'mm/s²' },
  122: { id: 122, key: '$122', group: 'motion_speeds', kind: 'number', labelKey: P(122), unit: 'mm/s²' },
  130: { id: 130, key: '$130', group: 'motion_speeds', kind: 'number', labelKey: P(130), unit: 'mm' },
  131: { id: 131, key: '$131', group: 'motion_speeds', kind: 'number', labelKey: P(131), unit: 'mm' },
  132: { id: 132, key: '$132', group: 'motion_speeds', kind: 'number', labelKey: P(132), unit: 'mm' },

  // Steps/mm
  100: {
    id: 100,
    key: '$100',
    group: 'steps_per_mm',
    kind: 'number',
    labelKey: P(100),
    unit: 'steps/mm',
    calibratableAxis: 'X',
  },
  101: {
    id: 101,
    key: '$101',
    group: 'steps_per_mm',
    kind: 'number',
    labelKey: P(101),
    unit: 'steps/mm',
    calibratableAxis: 'Y',
  },
  102: {
    id: 102,
    key: '$102',
    group: 'steps_per_mm',
    kind: 'number',
    labelKey: P(102),
    unit: 'steps/mm',
    calibratableAxis: 'Z',
  },

  // Homing & Limits
  20: { id: 20, key: '$20', group: 'homing_limits', kind: 'boolean', labelKey: P(20) },
  21: { id: 21, key: '$21', group: 'homing_limits', kind: 'boolean', labelKey: P(21) },
  22: { id: 22, key: '$22', group: 'homing_limits', kind: 'boolean', labelKey: P(22) },
  23: { id: 23, key: '$23', group: 'homing_limits', kind: 'bitmask', labelKey: P(23), bits: XYZ_BITS },
  24: { id: 24, key: '$24', group: 'homing_limits', kind: 'number', labelKey: P(24), unit: 'mm/min' },
  25: { id: 25, key: '$25', group: 'homing_limits', kind: 'number', labelKey: P(25), unit: 'mm/min' },
  26: { id: 26, key: '$26', group: 'homing_limits', kind: 'number', labelKey: P(26), unit: 'ms' },
  27: { id: 27, key: '$27', group: 'homing_limits', kind: 'number', labelKey: P(27), unit: 'mm' },

  // Step/Dir Polarity & Signals
  0: { id: 0, key: '$0', group: 'step_dir_polarity', kind: 'number', labelKey: P(0), unit: 'µs' },
  1: { id: 1, key: '$1', group: 'step_dir_polarity', kind: 'number', labelKey: P(1), unit: 'ms' },
  2: { id: 2, key: '$2', group: 'step_dir_polarity', kind: 'bitmask', labelKey: P(2), bits: XYZ_BITS },
  3: { id: 3, key: '$3', group: 'step_dir_polarity', kind: 'bitmask', labelKey: P(3), bits: XYZ_BITS },
  4: { id: 4, key: '$4', group: 'step_dir_polarity', kind: 'boolean', labelKey: P(4) },
  5: { id: 5, key: '$5', group: 'step_dir_polarity', kind: 'boolean', labelKey: P(5) },
  6: { id: 6, key: '$6', group: 'step_dir_polarity', kind: 'boolean', labelKey: P(6) },
  10: {
    id: 10,
    key: '$10',
    group: 'step_dir_polarity',
    kind: 'bitmask',
    labelKey: P(10),
    bits: STATUS_REPORT_BITS,
  },
  13: { id: 13, key: '$13', group: 'step_dir_polarity', kind: 'boolean', labelKey: P(13) },
};

const MAX_GRBL_SETTING_ID = 0xffff;

export function parseGrblKeyNumber(key: string): number | null {
  const trimmed = key.trim();
  const digits = trimmed.startsWith('$') ? trimmed.slice(1) : trimmed;
  if (!/^\d+$/.test(digits)) return null;
  const parsed = Number(digits);
  if (!Number.isInteger(parsed) || parsed < 0 || parsed > MAX_GRBL_SETTING_ID) return null;
  return parsed;
}

export function getGrblSettingMetadata(key: string): GrblSettingMetadata {
  const id = parseGrblKeyNumber(key);
  if (id !== null && GRBL_STANDARD_SETTINGS[id]) {
    return GRBL_STANDARD_SETTINGS[id];
  }
  const normalizedId = id ?? 99999;
  return {
    id: normalizedId,
    key,
    group: 'extended',
    kind: 'number',
    labelKey: 'dialog.device_settings.grbl_editor.extended_param',
  };
}

export function toggleBitmaskBit(currentValue: string, bit: number, checked: boolean): string {
  const parsed = Number(currentValue.trim());
  const base = Number.isFinite(parsed) && parsed >= 0 ? Math.trunc(parsed) : 0;
  const mask = 1 << bit;
  const next = checked ? base | mask : base & ~mask;
  return String(next);
}

export function isBitmaskBitSet(currentValue: string, bit: number): boolean {
  const parsed = Number(currentValue.trim());
  if (!Number.isFinite(parsed) || parsed < 0) return false;
  return (Math.trunc(parsed) & (1 << bit)) !== 0;
}

export function sameGrblNumericValue(a: string, b: string): boolean {
  const trimmedA = a.trim();
  const trimmedB = b.trim();
  if (trimmedA === trimmedB) return true;
  if (trimmedA === '' || trimmedB === '') return false;
  const numA = Number(trimmedA);
  const numB = Number(trimmedB);
  return Number.isFinite(numA) && Number.isFinite(numB) && numA === numB;
}

export interface GrblStagedDiff {
  key: string;
  id: number;
  oldValue: string;
  newValue: string;
  numericValue: number | null;
}

export function computeStagedDiffs(
  liveSettings: Record<string, string>,
  stagedValues: Record<string, string>,
): GrblStagedDiff[] {
  const diffs: GrblStagedDiff[] = [];
  for (const [key, newValue] of Object.entries(stagedValues)) {
    const oldValue = liveSettings[key] ?? '';
    if (sameGrblNumericValue(oldValue, newValue)) continue;
    const id = parseGrblKeyNumber(key);
    if (id === null) continue;
    const trimmed = newValue.trim();
    const parsed = trimmed === '' ? Number.NaN : Number(trimmed);
    diffs.push({
      key,
      id,
      oldValue,
      newValue: trimmed,
      numericValue: Number.isFinite(parsed) ? parsed : null,
    });
  }
  return diffs.sort((a, b) => a.id - b.id);
}

export const CALIBRATE_MIN_RATIO = 0.2;
export const CALIBRATE_MAX_RATIO = 5.0;
export const CALIBRATE_MIN_STEPS_PER_MM = 1;
export const CALIBRATE_MAX_STEPS_PER_MM = 100_000;

export type AxisCalibrationResult =
  | { ok: true; newStepsPerMm: number; ratio: number }
  | { ok: false; reason: 'invalid_current' | 'invalid_distance' | 'ratio_out_of_bounds' | 'steps_out_of_bounds' };

/**
 * Compute new GRBL steps/mm ($100/$101/$102) from requested vs measured travel
 * with fail-closed sanity bounds so a typo cannot send wild step rates to EEPROM.
 */
export function calculateCalibratedStepsPerMm(
  currentStepsPerMm: number,
  requestedMm: number,
  measuredMm: number,
): AxisCalibrationResult {
  if (!Number.isFinite(currentStepsPerMm) || currentStepsPerMm <= 0) {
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
  const ratio = requestedMm / measuredMm;
  if (ratio < CALIBRATE_MIN_RATIO || ratio > CALIBRATE_MAX_RATIO) {
    return { ok: false, reason: 'ratio_out_of_bounds' };
  }
  const raw = currentStepsPerMm * ratio;
  const rounded = Math.round(raw * 1000) / 1000;
  if (
    !Number.isFinite(rounded) ||
    rounded < CALIBRATE_MIN_STEPS_PER_MM ||
    rounded > CALIBRATE_MAX_STEPS_PER_MM
  ) {
    return { ok: false, reason: 'steps_out_of_bounds' };
  }
  return { ok: true, newStepsPerMm: rounded, ratio };
}

export interface GrblBackupSnapshot {
  id: string;
  created_at: string;
  profile_id: string | null;
  profile_name: string | null;
  settings: Record<string, string>;
}

export interface GrblExportDocument {
  format: 'beambench-grbl-settings';
  version: 1;
  exported_at: string;
  profile_name: string | null;
  settings: Record<string, string>;
}

export const GRBL_BACKUP_STORAGE_KEY = 'beambench.grbl_settings_backups.v1';
const MAX_GRBL_BACKUPS = 10;

export function buildGrblExportDocument(
  settings: Record<string, string>,
  profileName: string | null,
  exportedAt = new Date().toISOString(),
): GrblExportDocument {
  const sortedEntries = Object.entries(settings).sort(([a], [b]) => {
    const numA = parseGrblKeyNumber(a) ?? Number.MAX_SAFE_INTEGER;
    const numB = parseGrblKeyNumber(b) ?? Number.MAX_SAFE_INTEGER;
    return numA - numB;
  });
  return {
    format: 'beambench-grbl-settings',
    version: 1,
    exported_at: exportedAt,
    profile_name: profileName,
    settings: Object.fromEntries(sortedEntries),
  };
}

export function loadGrblBackups(strict = false): GrblBackupSnapshot[] {
  try {
    const raw = window.localStorage.getItem(GRBL_BACKUP_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) throw new Error('Invalid backup history');
    const backups = parsed.filter(
      (item): item is GrblBackupSnapshot =>
        Boolean(item) &&
        typeof item === 'object' &&
        typeof item.id === 'string' &&
        typeof item.created_at === 'string' &&
        Boolean(item.settings) &&
        typeof item.settings === 'object',
    );
    if (strict && backups.length !== parsed.length) throw new Error('Invalid backup history');
    return backups;
  } catch (err) {
    if (strict) throw err;
    return [];
  }
}

export function saveGrblAutoBackup(
  settings: Record<string, string>,
  profileId: string | null,
  profileName: string | null,
): GrblBackupSnapshot[] {
  const snapshot: GrblBackupSnapshot = {
    id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    created_at: new Date().toISOString(),
    profile_id: profileId,
    profile_name: profileName,
    settings: { ...settings },
  };
  const next = [snapshot, ...loadGrblBackups(true)].slice(0, MAX_GRBL_BACKUPS);
  const encoded = JSON.stringify(next);
  window.localStorage.setItem(GRBL_BACKUP_STORAGE_KEY, encoded);
  if (window.localStorage.getItem(GRBL_BACKUP_STORAGE_KEY) !== encoded) {
    throw new Error('Backup could not be verified');
  }
  window.dispatchEvent(new Event('beambench:editor-choices'));
  return next;
}

export type GrblImportParseResult =
  | { ok: true; settings: Record<string, string>; skippedCount: number }
  | { ok: false; error: 'invalid_format' | 'no_grbl_settings' };

function extractNumericSetting(rawKey: unknown, rawValue: unknown): [string, string] | null {
  if (typeof rawKey !== 'string' && typeof rawKey !== 'number') return null;
  const keyStr = typeof rawKey === 'number' ? `$${rawKey}` : rawKey.trim();
  // Reject hexadecimal register IDs (e.g., DSP .lbset files using "0x...").
  if (/^0x/i.test(keyStr)) return null;
  const id = parseGrblKeyNumber(keyStr);
  if (id === null) return null;

  let numVal: number;
  if (typeof rawValue === 'boolean') {
    numVal = rawValue ? 1 : 0;
  } else if (typeof rawValue === 'number') {
    numVal = rawValue;
  } else if (typeof rawValue === 'string' && rawValue.trim() !== '') {
    numVal = Number(rawValue.trim());
  } else {
    return null;
  }
  if (!Number.isFinite(numVal)) return null;
  return [`$${id}`, String(numVal)];
}

/**
 * Parse GRBL settings from:
 * 1. Beam Bench JSON export (`{ format: "beambench-grbl-settings", settings: { ... } }`)
 * 2. `.lbset` / structured array exports (`[{ ID: "$30", Value: 1000 }]` or `{ Settings: [...] }`)
 * 3. Flat JSON maps (`{ "$30": 1000, "$32": 1 }`)
 * 4. Plain GRBL `$$` text lines (`$30=1000`)
 */
export function parseGrblSettingsImport(text: string): GrblImportParseResult {
  const cleaned = text.replace(/^\uFEFF/, '').trim();
  if (!cleaned) return { ok: false, error: 'invalid_format' };

  const settings: Record<string, string> = {};
  let skippedCount = 0;

  // Try JSON first.
  if (cleaned.startsWith('{') || cleaned.startsWith('[')) {
    let parsed: unknown;
    try {
      parsed = JSON.parse(cleaned);
    } catch {
      return { ok: false, error: 'invalid_format' };
    }

    const consumeArray = (items: unknown[]) => {
      for (const item of items) {
        if (!item || typeof item !== 'object') {
          skippedCount += 1;
          continue;
        }
        const record = item as Record<string, unknown>;
        const rawKey = record.ID ?? record.id ?? record.key ?? record.Key;
        const rawValue = record.Value ?? record.value;
        const entry = extractNumericSetting(rawKey, rawValue);
        if (entry) {
          settings[entry[0]] = entry[1];
        } else {
          skippedCount += 1;
        }
      }
    };

    const consumeMap = (map: Record<string, unknown>) => {
      for (const [k, v] of Object.entries(map)) {
        const entry = extractNumericSetting(k, v);
        if (entry) {
          settings[entry[0]] = entry[1];
        } else {
          skippedCount += 1;
        }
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
  } else {
    // Plain GRBL `$$` text format: `$N=V` per line.
    let sawAnyLine = false;
    for (const rawLine of cleaned.split(/\r?\n/)) {
      const line = rawLine.trim();
      if (!line || line.startsWith(';') || line.startsWith('#')) continue;
      sawAnyLine = true;
      const eqIndex = line.indexOf('=');
      if (eqIndex <= 0) {
        skippedCount += 1;
        continue;
      }
      const keyPart = line.slice(0, eqIndex).trim();
      const valPart = line.slice(eqIndex + 1).trim();
      const entry = extractNumericSetting(keyPart, valPart);
      if (entry) {
        settings[entry[0]] = entry[1];
      } else {
        skippedCount += 1;
      }
    }
    if (!sawAnyLine) return { ok: false, error: 'invalid_format' };
  }

  if (Object.keys(settings).length === 0) {
    return { ok: false, error: 'no_grbl_settings' };
  }
  return { ok: true, settings, skippedCount };
}
