import { testPenControls } from '../../commands/testPenControls';
import { draftControls, inRange } from '../../commands/dialogControl';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { useMachineStore } from '../../stores/machineStore';
import { useAppStore } from '../../stores/appStore';
import { NumberInput } from '../shared/NumberInput';
import { NumberStepper } from '../shared/NumberStepper';
import {
  QUALITY_TEST_FIELD_GRID,
  QualityTestShell,
  useQualityTestSettingsPersistence,
} from './QualityTestShell';
import {
  mmToDisplay,
  displayToMm,
  displayLineInterval,
  GALVO_MIN_INTERVAL_MM,
  roundDisplayLength,
  lengthStep,
  lengthUnitLabel,
  labelWithUnit,
} from '../../utils/lengthUnits';
import {
  speedInputValue,
  displaySpeedToMmMin,
  speedStepForUnit,
  speedUnitLabel,
} from '../../utils/speedUnits';
import type { DisplayUnit } from '../../utils/lengthUnits';
import { GalvoEntryControls } from '../properties/GalvoEntryControls';
import type { CutEntry } from '../../types/project';
import { fitIntervalSettingsToMachine } from './galvoTestDefaults';
import {
  DEFAULT_INTERVAL_TEST_SETTINGS,
  type IntervalTestSettings,
  type QualityTestRequest,
} from '../../types/machine';

interface IntervalTestDialogProps {
  onClose: () => void;
}

function intervalToDpi(intervalMm: number): number | null {
  return intervalMm > 0 ? Math.round(25.4 / intervalMm) : null;
}

function RasterIntervalInput({
  label,
  value,
  dpiUnit,
  minInterval,
  displayUnit,
  onChange,
}: {
  label: string;
  value: number;
  dpiUnit: string;
  minInterval: number;
  displayUnit: DisplayUnit;
  onChange: (value: number) => void;
}) {
  const dpi = intervalToDpi(value);
  const fieldLabel = labelWithUnit(label, lengthUnitLabel(displayUnit));
  return (
    <label className="grid grid-cols-[1fr_auto] items-start gap-x-3 text-label">
      <span className="pt-1.5 text-bb-text-muted">{fieldLabel}</span>
      <span className="flex flex-col items-end gap-1">
        <NumberStepper
          aria-label={fieldLabel}
          value={displayLineInterval(value, displayUnit)}
          onChange={(e) => onChange(displayToMm(Number(e.target.value), displayUnit))}
          min={displayLineInterval(minInterval, displayUnit)}
          onBlur={() => { if (value < minInterval) onChange(minInterval); }}
          step={minInterval < 0.01 ? lengthStep(displayUnit, 0.0001, 0.000004) : lengthStep(displayUnit, 0.01, 0.001)}
          className="h-bb-control w-24 rounded-bb-control border border-bb-control-border bg-bb-input px-2 text-right text-label tabular-nums text-bb-text transition-colors hover:border-bb-text-muted"
        />
        <span className="text-hint leading-none text-bb-text-dim">
          {dpi === null ? '--' : dpi} {dpiUnit}
        </span>
      </span>
    </label>
  );
}

function normalizeIntervalSettings(raw: Partial<IntervalTestSettings> | undefined): IntervalTestSettings {
  return {
    ...DEFAULT_INTERVAL_TEST_SETTINGS,
    ...(raw ?? {}),
  };
}

export function IntervalTestDialog({ onClose }: IntervalTestDialogProps) {
  const { t } = useTranslation();
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const speedTimeUnit = useSpeedTimeUnit();
  const activeProfile = useMemo(
    () => profiles.find((p) => p.id === activeProfileId) ?? null,
    [profiles, activeProfileId],
  );
  const galvo = activeProfile?.galvo ?? null;
  const minInterval = galvo ? GALVO_MIN_INTERVAL_MM : 0.01;
  const persisted = useMemo(
    () =>
      fitIntervalSettingsToMachine(
        normalizeIntervalSettings(activeProfile?.quality_test_settings?.interval),
        activeProfile?.galvo,
      ),
    [activeProfile],
  );

  const [settings, setSettings] = useState<IntervalTestSettings>(persisted);
  // Re-seed when active profile changes — see MaterialTestDialog for rationale.
  const lastProfileIdRef = useRef(activeProfileId);
  useEffect(() => {
    if (lastProfileIdRef.current !== activeProfileId) {
      lastProfileIdRef.current = activeProfileId;
      setSettings(persisted);
    }
  }, [activeProfileId, persisted]);
  useQualityTestSettingsPersistence('interval', settings);

  const buildRequest = (): QualityTestRequest =>
    ({ kind: 'interval', ...settings } as QualityTestRequest);

  const update = <K extends keyof IntervalTestSettings>(key: K, value: IntervalTestSettings[K]) =>
    setSettings((s) => ({ ...s, [key]: value }));

  /** Center the interval sweep around the preset's line interval. */
  const onPresetApplied = (entry: CutEntry) => {
    const interval = entry.raster_settings?.line_interval_mm;
    setSettings((s) => ({
      ...s,
      ...(galvo && entry.galvo ? { galvo: entry.galvo } : {}),
      speed_mm_min: Math.max(1, entry.speed_mm_min),
      power_percent: Math.max(0, Math.min(100, entry.power_percent)),
      ...(interval == null || !(interval > 0)
        ? {}
        : {
            interval_min_mm: Math.max(minInterval, +(interval * 0.5).toFixed(4)),
            interval_max_mm: Math.max(minInterval, +(interval * 1.5).toFixed(4)),
          }),
    }));
  };

  const [widthError, setWidthError] = useState<string | null>(null);
  const dpiUnit = t('dialog.interval_test.dpi_unit');

  return (
    <QualityTestShell
      onPresetApplied={onPresetApplied}
      controls={testPenControls(draftControls(settings, {
        interval_min_mm: v => update('interval_min_mm', Math.max(minInterval, v)),
        interval_max_mm: v => update('interval_max_mm', Math.max(minInterval, v)),
        speed_mm_min: v => update('speed_mm_min', Math.max(1, v)),
        power_percent: v => update('power_percent', inRange(v, 0, 100)),
        steps: v => update('steps', inRange(v, 2, 20, true)),
        cell_w_mm: v => update('cell_w_mm', Math.max(1, v)), cell_h_mm: v => update('cell_h_mm', Math.max(1, v)),
        cell_spacing_mm: v => update('cell_spacing_mm', Math.max(0, v)),
      }), galvo, settings.galvo, next => update('galvo', next))}
      title={t('dialog.interval_test.title')}
      toolKind="interval"
      outputActionsGateReason={() => widthError}
      buildRequest={buildRequest}
      onClose={onClose}
    >
      {galvo && (
        <div className="mb-2 rounded-bb-control border border-bb-border p-2" data-testid="qt-interval-galvo">
          <GalvoEntryControls
            bsl={activeProfile?.firmware_type?.toLowerCase() === 'bsl'}
            profile={galvo}
            settings={settings.galvo}
            onWidthError={setWidthError}
            onChange={(next) => update('galvo', next)}
          />
        </div>
      )}
      <div className={QUALITY_TEST_FIELD_GRID}>
        <RasterIntervalInput minInterval={minInterval} label={t('dialog.interval_test.min_interval')} dpiUnit={dpiUnit} displayUnit={displayUnit} value={settings.interval_min_mm} onChange={(v) => update('interval_min_mm', v)} />
        <RasterIntervalInput minInterval={minInterval} label={t('dialog.interval_test.max_interval')} dpiUnit={dpiUnit} displayUnit={displayUnit} value={settings.interval_max_mm} onChange={(v) => update('interval_max_mm', v)} />
        <NumberInput label={labelWithUnit(t('dialog.interval_test.speed'), speedUnitLabel(displayUnit, speedTimeUnit))} value={speedInputValue(settings.speed_mm_min, displayUnit, speedTimeUnit)} onChange={(v) => update('speed_mm_min', Math.max(1, displaySpeedToMmMin(v, displayUnit, speedTimeUnit)))} min={speedInputValue(1, displayUnit, speedTimeUnit)} step={speedStepForUnit(displayUnit, speedTimeUnit)} />
        <NumberInput label={t('dialog.interval_test.power')} value={settings.power_percent} onChange={(v) => update('power_percent', Math.max(0, Math.min(100, v)))} min={0} max={100} step={1} />
        <NumberInput label={t('dialog.interval_test.samples')} value={settings.steps} onChange={(v) => update('steps', Math.max(2, Math.round(v)))} min={2} max={20} step={1} />
        <NumberInput label={labelWithUnit(t('dialog.interval_test.cell_w'), lengthUnitLabel(displayUnit))} value={roundDisplayLength(mmToDisplay(settings.cell_w_mm, displayUnit), displayUnit)} onChange={(v) => update('cell_w_mm', displayToMm(v, displayUnit))} min={mmToDisplay(1, displayUnit)} step={lengthStep(displayUnit, 1, 0.05)} />
        <NumberInput label={labelWithUnit(t('dialog.interval_test.cell_h'), lengthUnitLabel(displayUnit))} value={roundDisplayLength(mmToDisplay(settings.cell_h_mm, displayUnit), displayUnit)} onChange={(v) => update('cell_h_mm', displayToMm(v, displayUnit))} min={mmToDisplay(1, displayUnit)} step={lengthStep(displayUnit, 1, 0.05)} />
        <NumberInput label={labelWithUnit(t('dialog.interval_test.cell_spacing'), lengthUnitLabel(displayUnit))} value={roundDisplayLength(mmToDisplay(settings.cell_spacing_mm, displayUnit), displayUnit)} onChange={(v) => update('cell_spacing_mm', displayToMm(v, displayUnit))} min={mmToDisplay(0, displayUnit)} step={lengthStep(displayUnit, 1, 0.05)} />
      </div>
    </QualityTestShell>
  );
}
