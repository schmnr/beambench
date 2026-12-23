import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronRight } from '../../icons';
import { machineService } from '../../services/machineService';
import type {
  CustomGcodeBaseFlavor,
  CustomGcodeDialect,
  CustomGcodePreview,
  MachineProfile,
} from '../../types/machine';
import type { machineCapabilities } from '../../utils/machineCapabilities';
import type { ProfileFieldUpdater } from '../../utils/profileDraft';
import { Button } from '../shared/Button';
import { Select } from '../shared/Select';
import { TextArea } from '../shared/TextArea';
import { TextInput } from '../shared/TextInput';
import { Toggle } from '../shared/Toggle';

type Capabilities = ReturnType<typeof machineCapabilities>;

export const CUSTOM_GCODE_PLACEHOLDERS = [
  '{x}',
  '{y}',
  '{z}',
  '{f}',
  '{s}',
  '{p_sec}',
  '{p_ms}',
  '{s_max}',
] as const;

const ALLOWED_PLACEHOLDER_NAMES = new Set([
  'x',
  'y',
  'z',
  'f',
  's',
  'p_sec',
  'p_ms',
  's_max',
]);

const NON_GCODE_DRIVERS = new Set([
  'bsl',
  'jcz',
  'jcz_galvo',
  'jcz_lmc',
  'ezcad2',
  'ezcad2_lite',
  'ruida',
  'trocen',
  'topwisdom',
  'lihuiyu',
  'lihuiyu_m2_nano',
  'xtool_v2',
  'xtool_d1',
  'xtool_d1_pro',
  'xtool_m1',
  'aliencell_wifi',
  'aliencell',
]);

/**
 * Custom G-Code Dialect is strictly for G-code gantry profiles.
 * Hidden on galvo, Ruida, Lihuiyu, xTool V2/D1/M1, and Aliencell profiles.
 */
export function shouldShowCustomGcodeDialect(
  profile: Pick<MachineProfile, 'firmware_type' | 'galvo'>,
  features: Capabilities,
): boolean {
  if (features.galvo || features.ruida || features.lihuiyu || features.xtoolV2) {
    return false;
  }
  const driver = features.driver?.trim().toLowerCase();
  const firmware = profile.firmware_type?.trim().toLowerCase();
  if (driver && NON_GCODE_DRIVERS.has(driver)) {
    return false;
  }
  if (firmware && NON_GCODE_DRIVERS.has(firmware)) {
    return false;
  }
  return true;
}

export function presetCustomGcodeDialect(
  flavor: CustomGcodeBaseFlavor,
  enabled = true,
): CustomGcodeDialect {
  switch (flavor) {
    case 'marlin':
      return {
        enabled,
        base_flavor: 'marlin',
        job_header: 'G90\nG21\nM5',
        job_footer: 'M5\nM400',
        laser_on: 'M3 S{s}',
        laser_off: 'M5',
        rapid_move: 'G0 X{x} Y{y}',
        linear_move: 'G1 X{x} Y{y} S{s} F{f}',
        dwell: 'G4 P{p_ms}',
        air_on: 'M8',
        air_off: 'M9',
        allow_live_streaming: false,
      };
    case 'smoothieware':
      return {
        enabled,
        base_flavor: 'smoothieware',
        job_header: 'G90\nG21\nM5',
        job_footer: 'M5\nM400',
        laser_on: 'M3',
        laser_off: 'M5',
        rapid_move: 'G0 X{x} Y{y}',
        linear_move: 'G1 X{x} Y{y} S{s} F{f}',
        dwell: 'G4 P{p_sec}',
        air_on: 'M8',
        air_off: 'M9',
        allow_live_streaming: false,
      };
    case 'grbl':
    default:
      return {
        enabled,
        base_flavor: 'grbl',
        job_header: 'G90\nG21\nM5',
        job_footer: 'M5',
        laser_on: 'M4 S{s}',
        laser_off: 'M5',
        rapid_move: 'G0 X{x} Y{y}',
        linear_move: 'G1 X{x} Y{y} S{s} F{f}',
        dwell: 'G4 P{p_sec}',
        air_on: 'M8',
        air_off: 'M9',
        allow_live_streaming: false,
      };
  }
}

function validatePlaceholders(field: string, value: string, errors: string[]): void {
  let i = 0;
  while (i < value.length) {
    const ch = value[i];
    if (ch === '{') {
      const close = value.indexOf('}', i + 1);
      const nextOpen = value.indexOf('{', i + 1);
      if (close === -1 || (nextOpen !== -1 && nextOpen < close)) {
        errors.push(`${field}: unclosed '{' placeholder`);
        return;
      }
      const name = value.slice(i + 1, close);
      if (!name) {
        errors.push(`${field}: empty '{}' placeholder`);
      } else if (!ALLOWED_PLACEHOLDER_NAMES.has(name)) {
        errors.push(`${field}: unknown placeholder '{${name}}'`);
      }
      i = close + 1;
      continue;
    }
    if (ch === '}') {
      errors.push(`${field}: unmatched '}' character`);
      return;
    }
    i += 1;
  }
}

function renderTemplateLocally(
  template: string,
  values: { x?: string; y?: string; z?: string; f?: string; s?: string; p_sec?: string; p_ms?: string; s_max: string },
): string[] {
  if (!template.trim()) return [];
  const replaced = template.replace(/\{([a-z_]+)\}/g, (match, name: string) => {
    switch (name) {
      case 'x':
        return values.x ?? '0.000';
      case 'y':
        return values.y ?? '0.000';
      case 'z':
        return values.z ?? '0.000';
      case 'f':
        return values.f ?? '0';
      case 's':
        return values.s ?? '0';
      case 'p_sec':
        return values.p_sec ?? '0.000';
      case 'p_ms':
        return values.p_ms ?? '0';
      case 's_max':
        return values.s_max;
      default:
        return match;
    }
  });
  return replaced
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean);
}

// Mirror the controller validator. Comments alone cannot turn off a laser.
function hasLaserOffCommand(value: string) {
  return value.split('\n').some((line) => {
    let comment = false;
    for (const ch of line) {
      if (ch === '(') comment = true;
      else if (ch === ')') comment = false;
      else if (!comment && ch === ';') break;
      else if (!comment && /[a-zA-Z]/.test(ch)) return true;
    }
    return false;
  });
}

/** Immediate local validation + sample preview used before the async backend preview resolves. */
export function buildLocalCustomGcodePreview(
  dialect: CustomGcodeDialect,
  sValueMax = 1000,
): CustomGcodePreview {
  const errors: string[] = [];
  if (!hasLaserOffCommand(dialect.laser_off)) {
    errors.push('laser_off template is mandatory and cannot be empty');
  }
  if (!dialect.rapid_move.trim()) {
    errors.push('rapid_move template cannot be empty');
  }
  if (!dialect.linear_move.trim()) {
    errors.push('linear_move template cannot be empty');
  }

  const fields: [string, string][] = [
    ['job_header', dialect.job_header],
    ['job_footer', dialect.job_footer],
    ['laser_on', dialect.laser_on],
    ['laser_off', dialect.laser_off],
    ['rapid_move', dialect.rapid_move],
    ['linear_move', dialect.linear_move],
    ['dwell', dialect.dwell],
    ['air_on', dialect.air_on],
    ['air_off', dialect.air_off],
  ];
  for (const [name, value] of fields) {
    validatePlaceholders(name, value, errors);
  }
  if (dialect.rapid_move.trim() && (!dialect.rapid_move.includes('{x}') || !dialect.rapid_move.includes('{y}'))) {
    errors.push('rapid_move template must contain both {x} and {y}');
  }
  if (dialect.linear_move.trim() && (!dialect.linear_move.includes('{x}') || !dialect.linear_move.includes('{y}'))) {
    errors.push('linear_move template must contain both {x} and {y}');
  }

  if (errors.length > 0) {
    return { valid: false, lines: [], errors };
  }

  const sMax = Math.max(1, Math.round(sValueMax || 1000));
  const halfS = String(Math.round(sMax * 0.5));
  const sMaxStr = String(sMax);
  const lines: string[] = [];
  const pushDedupOff = () => {
    const offLines = renderTemplateLocally(dialect.laser_off, { s: '0', s_max: sMaxStr });
    if (offLines.length === 1 && lines[lines.length - 1] === offLines[0]) return;
    lines.push(...offLines);
  };

  lines.push(...renderTemplateLocally(dialect.job_header, { s: '0', s_max: sMaxStr }));
  pushDedupOff();
  if (dialect.air_on.trim()) {
    lines.push(...renderTemplateLocally(dialect.air_on, { s: '0', s_max: sMaxStr }));
  }
  lines.push(
    ...renderTemplateLocally(dialect.rapid_move, {
      x: '10.000',
      y: '10.000',
      f: '1200',
      s: '0',
      s_max: sMaxStr,
    }),
  );
  lines.push(
    ...renderTemplateLocally(dialect.laser_on, {
      x: '10.000',
      y: '10.000',
      f: '1200',
      s: halfS,
      s_max: sMaxStr,
    }),
  );
  lines.push(
    ...renderTemplateLocally(dialect.linear_move, {
      x: '20.000',
      y: '10.000',
      f: '1200',
      s: halfS,
      s_max: sMaxStr,
    }),
  );
  lines.push(
    ...renderTemplateLocally(dialect.linear_move, {
      x: '20.000',
      y: '20.000',
      f: '1200',
      s: halfS,
      s_max: sMaxStr,
    }),
  );
  lines.push(...renderTemplateLocally(dialect.laser_off, { s: '0', s_max: sMaxStr }));
  if (dialect.air_off.trim()) {
    lines.push(...renderTemplateLocally(dialect.air_off, { s: '0', s_max: sMaxStr }));
  }
  lines.push(...renderTemplateLocally(dialect.job_footer, { s: '0', s_max: sMaxStr }));
  const finish = lines[lines.length - 1]?.trim().toUpperCase() === 'M400';
  if (finish) lines.pop();
  pushDedupOff();
  if (finish) lines.push('M400');

  return { valid: true, lines, errors: [] };
}

interface CustomGcodeDialectEditorProps {
  profile: MachineProfile;
  features: Capabilities;
  updateField: ProfileFieldUpdater;
}

export function CustomGcodeDialectEditor({
  profile,
  features,
  updateField,
}: CustomGcodeDialectEditorProps) {
  const { t } = useTranslation();
  const visible = shouldShowCustomGcodeDialect(profile, features);
  const dialect = profile.custom_gcode_dialect ?? null;
  const enabled = dialect?.enabled === true;
  const [expanded, setExpanded] = useState<boolean>(enabled);
  const [remotePreview, setRemotePreview] = useState<{
    dialect: CustomGcodeDialect;
    max: number;
    result: CustomGcodePreview;
  } | null>(null);

  const effectiveDialect = useMemo<CustomGcodeDialect>(
    () => dialect ?? presetCustomGcodeDialect(features.gcodeFlavor ?? 'grbl', false),
    [dialect, features.gcodeFlavor],
  );
  const sValueMax = profile.s_value_max ?? 1000;

  const localPreview = useMemo(
    () => buildLocalCustomGcodePreview(effectiveDialect, sValueMax),
    [effectiveDialect, sValueMax],
  );

  useEffect(() => {
    if (!visible || !enabled) {
      setRemotePreview(null);
      return;
    }
    let cancelled = false;
    machineService
      .previewCustomGcodeDialect(effectiveDialect, sValueMax)
      .then((result) => {
        if (
          !cancelled &&
          result &&
          typeof result === 'object' &&
          Array.isArray(result.lines) &&
          Array.isArray(result.errors)
        ) {
          setRemotePreview({ dialect: effectiveDialect, max: sValueMax, result });
        }
      })
      .catch(() => {
        if (!cancelled) {
          setRemotePreview(null);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [visible, enabled, effectiveDialect, sValueMax]);

  if (!visible) {
    return null;
  }

  const preview = localPreview.valid && remotePreview?.dialect === effectiveDialect && remotePreview.max === sValueMax
    ? remotePreview.result : localPreview;
  const laserOffEmpty = enabled && !hasLaserOffCommand(effectiveDialect.laser_off);
  const compatible = effectiveDialect.base_flavor === features.gcodeFlavor;
  const live = compatible && preview.valid && effectiveDialect.allow_live_streaming;

  const patchDialect = (patch: Partial<CustomGcodeDialect>) => {
    updateField('custom_gcode_dialect', {
      ...effectiveDialect,
      ...patch,
    });
  };

  const handleToggleEnabled = (nextEnabled: boolean) => {
    if (nextEnabled) {
      setExpanded(true);
      if (!dialect) {
        updateField('custom_gcode_dialect', presetCustomGcodeDialect(features.gcodeFlavor ?? 'grbl'));
        return;
      }
    }
    patchDialect({ enabled: nextEnabled });
  };

  const handleLoadFlavorPreset = (flavor: CustomGcodeBaseFlavor) => {
    const preset = presetCustomGcodeDialect(flavor, true);
    updateField('custom_gcode_dialect', {
      ...preset,
      allow_live_streaming: false,
    });
  };

  const flavorOptions = [
    { value: 'grbl', label: 'GRBL' },
    { value: 'marlin', label: 'Marlin' },
    { value: 'smoothieware', label: 'Smoothieware' },
  ];

  return (
    <div
      className="mt-1 rounded-bb-control border border-bb-border/70 bg-bb-surface/50"
      data-testid="custom-gcode-dialect-section"
    >
      <Button
        tone="quiet"
        type="button"
        aria-expanded={expanded}
        data-testid="custom-gcode-dialect-toggle"
        onClick={() => setExpanded((open) => !open)}
        className="flex w-full items-center justify-between gap-2 px-2.5 py-1.5 text-left text-label font-medium text-bb-text-muted transition-colors hover:bg-bb-hover hover:text-bb-text"
      >
        <span className="flex items-center gap-1.5">
          {expanded ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
          {t('dialog.device_settings.custom_gcode.title')}
        </span>
        {enabled && (
          <span
            className={`rounded-bb-control px-1.5 py-0.5 text-hint font-medium ${
              live
                ? 'bg-bb-warning-bg text-bb-warning-fg'
                : 'bg-bb-accent/15 text-bb-accent'
            }`}
            data-testid="custom-gcode-mode-badge"
          >
            {live
              ? t('dialog.device_settings.custom_gcode.badge_live_sync')
              : t('dialog.device_settings.custom_gcode.badge_export_only')}
          </span>
        )}
      </Button>

      {expanded && (
        <div
          className="space-y-2 border-t border-bb-border/70 px-2.5 py-2"
          data-testid="custom-gcode-dialect-fields"
        >
          <p className="text-hint text-bb-text-muted">
            {t('dialog.device_settings.custom_gcode.description')}
          </p>

          <Toggle
            label={t('dialog.device_settings.custom_gcode.enable')}
            checked={enabled}
            testId="custom-gcode-enabled-toggle"
            onChange={handleToggleEnabled}
          />

          {enabled && (
            <div className="space-y-2 pt-1">
              <div className="flex items-end gap-2">
                <div className="min-w-0 flex-1">
                  <Select
                    label={t('dialog.device_settings.custom_gcode.base_flavor')}
                    value={effectiveDialect.base_flavor}
                    options={flavorOptions}
                    onChange={(value) =>
                      patchDialect({ base_flavor: value as CustomGcodeBaseFlavor, allow_live_streaming: false })
                    }
                  />
                </div>
                <Button
                  type="button"
                  size="compact"
                  data-testid="custom-gcode-load-preset-btn"
                  onClick={() => handleLoadFlavorPreset(effectiveDialect.base_flavor)}
                >
                  {t('dialog.device_settings.custom_gcode.load_preset')}
                </Button>
              </div>

              <div className="text-hint text-bb-text-muted">
                <span>{t('dialog.device_settings.custom_gcode.placeholders_hint')} </span>
                <code className="font-mono text-hint text-bb-text">
                  {CUSTOM_GCODE_PLACEHOLDERS.join(' ')}
                </code>
              </div>

              <TextArea
                label={t('dialog.device_settings.custom_gcode.job_header')}
                value={effectiveDialect.job_header}
                onChange={(value) => patchDialect({ job_header: value })}
                monospace
                rows={2}
              />
              <TextArea
                label={t('dialog.device_settings.custom_gcode.job_footer')}
                value={effectiveDialect.job_footer}
                onChange={(value) => patchDialect({ job_footer: value })}
                monospace
                rows={2}
              />

              <TextInput
                label={t('dialog.device_settings.custom_gcode.laser_on')}
                value={effectiveDialect.laser_on}
                onChange={(value) => patchDialect({ laser_on: value })}
                inputWidthClassName="w-44 font-mono"
                data-testid="custom-gcode-laser-on-input"
              />
              <TextInput
                label={t('dialog.device_settings.custom_gcode.laser_off')}
                value={effectiveDialect.laser_off}
                onChange={(value) => patchDialect({ laser_off: value })}
                inputWidthClassName="w-44 font-mono"
                required
                data-testid="custom-gcode-laser-off-input"
              />

              {laserOffEmpty && (
                <div
                  role="alert"
                  data-testid="custom-gcode-laser-off-error"
                  className="rounded-bb-control border border-bb-danger/50 bg-bb-danger/10 px-2 py-1.5 text-hint text-bb-danger"
                >
                  {t('dialog.device_settings.custom_gcode.laser_off_required')}
                </div>
              )}

              <TextInput
                label={t('dialog.device_settings.custom_gcode.rapid_move')}
                value={effectiveDialect.rapid_move}
                onChange={(value) => patchDialect({ rapid_move: value })}
                inputWidthClassName="w-44 font-mono"
                required
                data-testid="custom-gcode-rapid-move-input"
              />
              <TextInput
                label={t('dialog.device_settings.custom_gcode.linear_move')}
                value={effectiveDialect.linear_move}
                onChange={(value) => patchDialect({ linear_move: value })}
                inputWidthClassName="w-44 font-mono"
                required
                data-testid="custom-gcode-linear-move-input"
              />
              <TextInput
                label={t('dialog.device_settings.custom_gcode.dwell')}
                value={effectiveDialect.dwell}
                onChange={(value) => patchDialect({ dwell: value })}
                inputWidthClassName="w-44 font-mono"
                data-testid="custom-gcode-dwell-input"
              />
              <TextInput
                label={t('dialog.device_settings.custom_gcode.air_on')}
                value={effectiveDialect.air_on}
                onChange={(value) => patchDialect({ air_on: value })}
                inputWidthClassName="w-44 font-mono"
                data-testid="custom-gcode-air-on-input"
              />
              <TextInput
                label={t('dialog.device_settings.custom_gcode.air_off')}
                value={effectiveDialect.air_off}
                onChange={(value) => patchDialect({ air_off: value })}
                inputWidthClassName="w-44 font-mono"
                data-testid="custom-gcode-air-off-input"
              />

              {preview.errors.length > 0 && (
                <div
                  role="alert"
                  data-testid="custom-gcode-validation-errors"
                  className="space-y-0.5 rounded-bb-control border border-bb-danger/50 bg-bb-danger/10 px-2 py-1.5 text-hint text-bb-danger"
                >
                  {preview.errors.map((err) => (
                    <div key={err}>{err}</div>
                  ))}
                </div>
              )}

              <div className="space-y-1">
                <div className="text-hint font-medium text-bb-text-muted">
                  {t('dialog.device_settings.custom_gcode.preview_title')}
                </div>
                <pre
                  data-testid="custom-gcode-preview"
                  className="max-h-40 overflow-auto rounded-bb-control border border-bb-border/70 bg-bb-input px-2 py-1.5 font-mono text-hint leading-relaxed text-bb-text"
                >
                  {preview.valid && preview.lines.length > 0
                    ? preview.lines.join('\n')
                    : t('dialog.device_settings.custom_gcode.preview_unavailable')}
                </pre>
              </div>

              <div className="rounded-bb-control border border-bb-warning-fg/30 bg-bb-warning-bg/30 px-2 py-1.5">
                <div className="mb-1 flex items-center gap-1.5">
                  <span className="rounded-bb-control bg-bb-warning-bg px-1.5 py-0.5 text-hint font-semibold text-bb-warning-fg">
                    {t('dialog.device_settings.custom_gcode.caution_badge')}
                  </span>
                </div>
                <Toggle
                  label={t('dialog.device_settings.custom_gcode.allow_live_streaming')}
                  checked={effectiveDialect.allow_live_streaming}
                  disabled={!effectiveDialect.allow_live_streaming && (!compatible || !preview.valid)}
                  testId="custom-gcode-allow-live-toggle"
                  onChange={(checked) => patchDialect({ allow_live_streaming: checked })}
                />
                <p className="mt-1 text-hint text-bb-text-muted">
                  {!compatible && <>{t('common.machine_unsupported')} · </>}
                  {live
                    ? t('dialog.device_settings.custom_gcode.live_streaming_help')
                    : t('dialog.device_settings.custom_gcode.export_only_help')}
                </p>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
