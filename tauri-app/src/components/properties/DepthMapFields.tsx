import {
  depthFocusTravelMm, depthPassRange, DEPTH_LAYERS_MAX, MAX_FOCUS_STEP_MM, MAX_FOCUS_TRAVEL_MM,
} from '../../types/rasterSettings';
import { jobSource } from '../../utils/galvoSource';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { AppSettings } from '../../types/commands';
import type { GalvoProfileSource } from '../../types/machine';
import type { DepthCleanup, RasterSettings } from '../../types/project';
import { NumberInput } from '../shared/NumberInput';
import { Toggle } from '../shared/Toggle';
import { INSPECTOR_HELP_TEXT_CLASS } from '../shared/panelAppearance';
import { DialogNotice } from '../shared/DialogPrimitives';
import { Field } from '../shared/Field';
import { Select } from '../shared/Select';
import { MopaWidthInput, NULLABLE_NUMBER_CLASS } from './GalvoCutFields';
import {
  displaySpeedToMmMin,
  speedInputValue,
  speedStepForUnit,
  speedUnitLabel,
} from '../../utils/speedUnits';
import { labelWithUnit, lengthStep, lengthUnitLabel, displayLineInterval, lineIntervalToMm } from '../../utils/lengthUnits';

const MAX_CLEANUP_SPEED_MM_MIN = 600_000;

// Mirror DepthCleanup::default() in crates/beambench-core/src/layer.rs.
export function defaultDepthCleanup(): DepthCleanup {
  return {
    every_n_passes: 2,
    whole_image: false,
    speed_mm_min: 180_000,
    power_percent: 25,
    frequency_khz: null,
    pulse_width_ns: null,
    line_interval_mm: 0.03,
  };
}

/**
 * The settings of a sliced depth engraving: how many passes the picture is
 * cut into, where to start, and the optional cleanup pass between them.
 */
export function DepthMapFields({
  settings,
  source,
  numericWidth,
  gantry,
  displayUnit,
  speedTimeUnit,
  fieldWidthClassName,
  focus,
  onChange,
}: {
  settings: RasterSettings;
  /** The laser source this entry resolves to, when the active machine knows it. */
  source: GalvoProfileSource | undefined;
  numericWidth?: { layerFrequency?: number | null; layerWidth?: number | null };
  gantry?: Pick<DepthCleanup, 'speed_mm_min' | 'line_interval_mm' | 'power_percent'>;
  displayUnit: AppSettings['display_unit'];
  speedTimeUnit: AppSettings['speed_time_unit'];
  /** Width of the number boxes, to line up with the rows around the block. */
  fieldWidthClassName?: string;
  /**
   * On a galvo laser: whether its focus lift can move during a job, and how
   * far the layer's own focus step per round already lowers the focus, in mm.
   */
  focus?: { available: boolean; roundTravelMm: number };
  onChange: (settings: RasterSettings) => void;
}) {
  const { t } = useTranslation();
  const { total, start } = depthPassRange(settings);
  const focusStep = settings.depth_focus_step_mm ?? 0;
  const focusTravel = depthFocusTravelMm(settings) + (focus?.roundTravelMm ?? 0);
  const focusTooFar = !!focus?.available && focusTravel > MAX_FOCUS_TRAVEL_MM + 1e-9;
  const focusLength = (mm: number) => `${displayLineInterval(mm, displayUnit)} ${lengthUnitLabel(displayUnit)}`;
  const cleanup = settings.depth_cleanup ?? null;
  const setCleanup = (patch: Partial<DepthCleanup>) => {
    if (cleanup) onChange({ ...settings, depth_cleanup: { ...cleanup, ...patch } });
  };

  return (
    <>
      <p className={`m-0 ${INSPECTOR_HELP_TEXT_CLASS}`}>{t('panels.sub_layer_stack.depth_hint')}</p>
      <NumberInput
        commit="blur"
        inputWidthClassName={fieldWidthClassName}
        label={t('panels.sub_layer_stack.depth_passes')}
        value={total}
        onChange={(value) => {
          const depth_layers = Math.min(DEPTH_LAYERS_MAX, Math.max(1, Math.round(value)));
          onChange({ ...settings, depth_layers, depth_start_layer: Math.min(start, depth_layers) });
        }}
        min={1}
        max={DEPTH_LAYERS_MAX}
        step={1}
      />
      <NumberInput
        commit="blur"
        inputWidthClassName={fieldWidthClassName}
        label={t('panels.sub_layer_stack.depth_start_pass')}
        value={start}
        onChange={(value) =>
          onChange({ ...settings, depth_start_layer: Math.min(total, Math.max(1, Math.round(value))) })
        }
        min={1}
        max={total}
        step={1}
      />
      <NumberInput
        commit="blur"
        inputWidthClassName={fieldWidthClassName}
        label={t('panels.sub_layer_stack.depth_angle_increment')}
        value={settings.angle_increment_deg}
        onChange={(angle_increment_deg) => onChange({ ...settings, angle_increment_deg })}
        min={0}
        max={360}
        step={1}
      />
      {focus && (focus.available || focusStep > 0) && (
        <>
          <NumberInput
            commit="blur"
            inputWidthClassName={fieldWidthClassName}
            label={labelWithUnit(t('panels.sub_layer_stack.depth_focus_step'), lengthUnitLabel(displayUnit))}
            value={displayLineInterval(focusStep, displayUnit)}
            onChange={(value) => onChange({
              ...settings,
              depth_focus_step_mm: value <= 0 ? 0 : lineIntervalToMm(value, displayUnit, 0.001, MAX_FOCUS_STEP_MM),
            })}
            min={0}
            max={displayLineInterval(MAX_FOCUS_STEP_MM, displayUnit)}
            step={lengthStep(displayUnit, 0.005, 0.0002)}
            testId="depth-focus-step"
          />
          {focusStep > 0 && (
            <p
              className={`m-0 text-hint ${focusTooFar ? 'text-bb-warning-fg' : 'text-bb-text-muted'}`}
              data-testid="depth-focus-step-hint"
            >
              {!focus.available ? t('panels.sub_layer_stack.focus_step_unavailable_hint')
                : focusTooFar
                  ? t('panels.sub_layer_stack.depth_focus_step_too_far_hint', {
                    total: focusLength(focusTravel), limit: focusLength(MAX_FOCUS_TRAVEL_MM),
                  })
                  : t('panels.sub_layer_stack.depth_focus_step_hint', {
                    step: focusLength(focusStep), total: focusLength(depthFocusTravelMm(settings)),
                  })}
            </p>
          )}
        </>
      )}
      <Toggle
        label={t('dialog.adjust_image.negative_image')}
        checked={settings.invert}
        onChange={(invert) => onChange({ ...settings, invert })}
      />
      <Toggle
        label={t('panels.sub_layer_stack.depth_cleanup_enable')}
        checked={cleanup !== null}
        onChange={(enabled) => {
          const defaults = defaultDepthCleanup();
          // Never initialize a gantry with a galvo's cleanup feed rate.
          if (gantry) {
            defaults.speed_mm_min = Math.max(1, gantry.speed_mm_min);
            defaults.line_interval_mm = gantry.line_interval_mm;
            defaults.power_percent = Math.min(defaults.power_percent, Math.max(1, gantry.power_percent));
          }
          onChange({ ...settings, depth_cleanup: enabled ? defaults : null });
        }}
      />
      {cleanup && (
        <>
          <NumberInput
            commit="blur"
            inputWidthClassName={fieldWidthClassName}
            label={t('panels.sub_layer_stack.depth_cleanup_every')}
            value={cleanup.every_n_passes}
            onChange={(value) => setCleanup({ every_n_passes: Math.max(1, Math.round(value)) })}
            min={1}
            max={DEPTH_LAYERS_MAX}
            step={1}
          />
          <Toggle
            label={t('panels.sub_layer_stack.depth_cleanup_whole_image')}
            checked={cleanup.whole_image}
            onChange={(whole_image) => setCleanup({ whole_image })}
          />
          {cleanup.whole_image && (
            <DialogNotice tone="warning" role="status">
              {t('panels.sub_layer_stack.depth_cleanup_background')}
            </DialogNotice>
          )}
          <NumberInput
            commit="blur"
            inputWidthClassName={fieldWidthClassName}
            label={labelWithUnit(
              t('panels.sub_layer_stack.depth_cleanup_speed'),
              speedUnitLabel(displayUnit, speedTimeUnit),
            )}
            value={speedInputValue(cleanup.speed_mm_min, displayUnit, speedTimeUnit)}
            onChange={(value) =>
              setCleanup({
                speed_mm_min: Math.min(
                  MAX_CLEANUP_SPEED_MM_MIN,
                  Math.max(1, displaySpeedToMmMin(value, displayUnit, speedTimeUnit)),
                ),
              })
            }
            min={speedInputValue(1, displayUnit, speedTimeUnit)}
            max={speedInputValue(MAX_CLEANUP_SPEED_MM_MIN, displayUnit, speedTimeUnit)}
            step={speedStepForUnit(displayUnit, speedTimeUnit)}
          />
          <NumberInput
            commit="blur"
            inputWidthClassName={fieldWidthClassName}
            label={t('panels.sub_layer_stack.depth_cleanup_power')}
            value={cleanup.power_percent}
            onChange={(value) => setCleanup({ power_percent: Math.min(100, Math.max(1, value)) })}
            min={1}
            max={100}
            step={1}
          />
          {!gantry && (
            <>
              <CleanupFrequency
                fieldWidthClassName={fieldWidthClassName}
                saved={cleanup.frequency_khz ?? null}
                source={jobSource(source)}
                onChange={(frequency_khz) => setCleanup({ frequency_khz })}
              />
              {numericWidth ? (
                <MopaWidthInput
                  label={t('panels.sub_layer_stack.depth_cleanup_pulse_width')}
                  saved={cleanup.pulse_width_ns}
                  inheritedWidth={numericWidth.layerWidth ?? source?.pulse_widths_ns?.[0]}
                  placeholder={t('panels.sub_layer_stack.depth_cleanup_same_as_layer')}
                  frequency={cleanup.frequency_khz ?? numericWidth.layerFrequency ?? source?.default_frequency_khz}
                  fieldWidthClassName={fieldWidthClassName}
                  onChange={(pulse_width_ns) => setCleanup({ pulse_width_ns })}
                />
              ) : (
                <CleanupPulseWidth
                  saved={cleanup.pulse_width_ns ?? null}
                  source={source}
                  onChange={(pulse_width_ns) => setCleanup({ pulse_width_ns })}
                />
              )}
            </>
          )}
          <NumberInput
            commit="blur"
            inputWidthClassName={fieldWidthClassName}
            label={labelWithUnit(
              t('panels.sub_layer_stack.depth_cleanup_line_interval'),
              lengthUnitLabel(displayUnit),
            )}
            value={displayLineInterval(cleanup.line_interval_mm, displayUnit)}
            onChange={(value) => setCleanup({ line_interval_mm: lineIntervalToMm(value, displayUnit, 0.005, gantry ? 10 : 1) })}
            min={displayLineInterval(0.005, displayUnit)}
            max={displayLineInterval(gantry ? 10 : 1, displayUnit)}
            step={lengthStep(displayUnit, 0.005, 0.0002)}
          />
        </>
      )}
    </>
  );
}

/** Empty means the cleanup pass uses the layer's own frequency. */
function CleanupFrequency({
  saved,
  source,
  onChange,
  fieldWidthClassName = 'w-24',
}: {
  fieldWidthClassName?: string;
  saved: number | null;
  source: GalvoProfileSource | undefined;
  onChange: (frequency_khz: number | null) => void;
}) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState<string | null>(null);
  useEffect(() => setDraft(null), [saved]);

  const commit = () => {
    if (draft === null) return;
    setDraft(null);
    const text = draft.trim();
    let next: number | null = null;
    if (text !== '') {
      next = Number(text);
      if (!Number.isFinite(next) || next <= 0) return;
      if (source?.frequency_khz_min !== undefined) next = Math.max(source.frequency_khz_min, next);
      if (source?.frequency_khz_max !== undefined) next = Math.min(source.frequency_khz_max, next);
    }
    if (next !== saved) onChange(next);
  };

  return (
    <Field label={t('panels.sub_layer_stack.depth_cleanup_frequency')}>
      <input type="number"
        className={`${NULLABLE_NUMBER_CLASS} ${fieldWidthClassName}`}
        value={draft ?? (saved === null ? '' : String(saved))}
        min={source?.frequency_khz_min}
        max={source?.frequency_khz_max}
        step="any"
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === 'Enter') commit();
        }}
      />
    </Field>
  );
}

/** Offered only for a source whose pulse width can be changed. */
function CleanupPulseWidth({
  saved,
  source,
  onChange,
}: {
  saved: number | null;
  source: GalvoProfileSource | undefined;
  onChange: (pulse_width_ns: number | null) => void;
}) {
  const { t } = useTranslation();
  const widths = source?.pulse_widths_ns ?? [];
  // Keep a saved width selectable so it can be seen and cleared.
  const offered = saved !== null && !widths.includes(saved) ? [saved, ...widths] : widths;
  if (offered.length === 0) return null;

  const value = saved === null ? '' : String(saved);
  return (
    <Select
      label={t('panels.sub_layer_stack.depth_cleanup_pulse_width')}
      value={value}
      options={[
        { value: '', label: t('panels.sub_layer_stack.depth_cleanup_same_as_layer') },
        ...offered.map((width) => ({ value: String(width), label: String(width) })),
      ]}
      onChange={(next) => onChange(next === '' ? null : Number(next))}
    />
  );
}
