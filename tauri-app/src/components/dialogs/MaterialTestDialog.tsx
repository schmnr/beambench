import { testPenControls } from '../../commands/testPenControls';
import { draftControls, inRange } from '../../commands/dialogControl';
import { ToolButton } from '../shared/ToolButton';
import { Download, FolderOpen, Save, Trash2, Upload } from '../../icons';
import { maxPulseWidthNs, numericMopaWidth } from '../../utils/galvoSource';
import { pinSource } from '../../utils/marking';
import { machineCapabilities } from '../../utils/machineCapabilities';
import { fillAngles } from '../../utils/fillAngles';
import { FillAngles } from '../properties/FillAngles';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { useMachineStore } from '../../stores/machineStore';
import { useAppStore } from '../../stores/appStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { NumberInput } from '../shared/NumberInput';
import { NumberStepper } from '../shared/NumberStepper';
import { Toggle } from '../shared/Toggle';
import { Select } from '../shared/Select';
import { TextInput } from '../shared/TextInput';
import { Tooltip } from '../shared/Tooltip';
import { DIALOG_TONE, DialogNotice, DialogSection } from '../shared/DialogPrimitives';
import {
  QUALITY_TEST_FIELD_GRID,
  QualityTestShell,
  useQualityTestSettingsPersistence,
} from './QualityTestShell';
import { qualityTestService } from '../../services/qualityTestService';
import {
  DEFAULT_MATERIAL_TEST_SETTINGS,
  DEFAULT_QUALITY_TEST_SETTINGS,
  type MaterialTestAxis,
  type MaterialTestAxisParam,
  type MaterialTestRecipe,
  type MaterialTestSettings,
  type QualityTestRequest,
} from '../../types/machine';
import type { CutEntry, GalvoEntrySettings, OperationType } from '../../types/project';
import { GalvoEntryControls } from '../properties/GalvoEntryControls';
import { MaterialTestGalvoPresets } from './MaterialTestGalvoPresets';
import {
  axisParamAvailable,
  axisRangeFor,
  fitPulseAxis,
  pulseWidths,
  usesRaster,
  fitMaterialSettingsToMachine,
  galvoTestSource,
} from './galvoTestDefaults';
import { defaultRasterSettings, defaultVectorSettings } from '../../types/cutEntryDefaults';
import {
  displaySpeedToMmMin,
  speedInputValue,
  speedMmMinToDisplay,
  speedStepForUnit,
  speedUnitLabel,
} from '../../utils/speedUnits';
import {
  mmToDisplay,
  displayToMm,
  displayLineInterval,
  GALVO_MIN_INTERVAL_MM,
  lineIntervalToMm,
  roundDisplayLength,
  lengthStep,
  lengthUnitLabel,
  labelWithUnit,
} from '../../utils/lengthUnits';

interface MaterialTestDialogProps {
  onClose: () => void;
}

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}


function usesVector(operation: OperationType): boolean {
  return (
    operation === 'line' ||
    operation === 'cut' ||
    operation === 'score' ||
    operation === 'offset_fill'
  );
}

function normalizeEntryForOperation(entry: CutEntry, operation: OperationType): CutEntry {
  return {
    ...entry,
    operation,
    raster_settings: usesRaster(operation)
      ? (entry.raster_settings ?? defaultRasterSettings())
      : null,
    vector_settings: usesVector(operation)
      ? (entry.vector_settings ?? defaultVectorSettings())
      : null,
  };
}

function normalizeMaterialSettings(
  raw: Partial<MaterialTestSettings> | undefined,
): MaterialTestSettings {
  const defaults = DEFAULT_MATERIAL_TEST_SETTINGS;
  const next = {
    ...clone(defaults),
    ...(raw ?? {}),
    x_axis: { ...defaults.x_axis, ...(raw?.x_axis ?? {}) },
    y_axis: { ...defaults.y_axis, ...(raw?.y_axis ?? {}) },
    sample_entry: { ...clone(defaults.sample_entry), ...(raw?.sample_entry ?? {}) },
    text_entry: { ...clone(defaults.text_entry), ...(raw?.text_entry ?? {}) },
    border_entry: { ...clone(defaults.border_entry), ...(raw?.border_entry ?? {}) },
  };
  next.sample_entry = normalizeEntryForOperation(next.sample_entry, next.sample_entry.operation);
  next.text_entry = normalizeEntryForOperation(next.text_entry, 'line');
  next.border_entry = normalizeEntryForOperation(next.border_entry, 'line');
  return next;
}

function axisDisplayValue(
  axis: MaterialTestAxis,
  field: 'min' | 'max',
  displayUnit: 'mm' | 'inches',
  speedTimeUnit: 'minutes' | 'seconds',
): number {
  if (axis.param === 'speed') {
    return speedInputValue(axis[field], displayUnit, speedTimeUnit);
  }
  if (axis.param === 'interval') {
    return displayLineInterval(axis[field], displayUnit);
  }
  return axis[field];
}

function axisValueFromDisplay(
  axis: MaterialTestAxis,
  value: number,
  displayUnit: 'mm' | 'inches',
  speedTimeUnit: 'minutes' | 'seconds',
  minInterval: number,
): number {
  if (axis.param === 'speed') {
    return displaySpeedToMmMin(value, displayUnit, speedTimeUnit);
  }
  if (axis.param === 'passes') {
    return Math.max(1, Math.round(value));
  }
  if (axis.param === 'interval') {
    return lineIntervalToMm(value, displayUnit, minInterval);
  }
  if (axis.param === 'frequency') {
    return Math.max(0.1, value);
  }
  if (axis.param === 'pulse_width') return value;
  return Math.max(0, Math.min(100, value));
}

function axisValueLabel(
  label: string,
  axis: MaterialTestAxis,
  displayUnit: 'mm' | 'inches',
  speedLabel: string,
): string {
  if (axis.param === 'speed') {
    return labelWithUnit(label, speedLabel);
  }
  if (axis.param === 'interval') {
    return labelWithUnit(label, lengthUnitLabel(displayUnit));
  }
  return label;
}

function AxisNumberField({
  label,
  value,
  onChange,
  min,
  max,
  step,
  choices,
  clampOnBlur,
  wholeWidth,
}: {
  label: string;
  value: number;
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  choices?: number[];
  clampOnBlur?: boolean;
  wholeWidth?: boolean;
}) {
  // Keep a leading zero while the operator types a fractional interval.
  const [draft, setDraft] = useState<string | null>(null);
  useEffect(() => setDraft(null), [value, label]);
  // The label may be cut short in a narrow column; its tooltip shows it whole.
  const visibleLabel = (
    <Tooltip label={label}>
      <span className="block truncate text-bb-text-muted" aria-hidden={choices ? true : undefined}>
        {label}
      </span>
    </Tooltip>
  );
  if (choices) {
    return (
      <div className="min-w-0 space-y-1 text-label">
        {visibleLabel}
        <Select
          label={label}
          hideLabel
          value={String(value)}
          options={choices.map((width) => ({ value: String(width), label: String(width) }))}
          onChange={(next) => onChange(Number(next))}
          selectClassName="w-full"
        />
      </div>
    );
  }
  return (
    <label className="min-w-0 space-y-1 text-label">
      {visibleLabel}
      <NumberStepper
        value={draft ?? value}
        onChange={(e) => {
          if (wholeWidth && e.target.dataset.stepping !== 'true') {
            setDraft(e.target.value);
          } else if (!clampOnBlur && min && min < 1 && Number(e.target.value) < min) {
            setDraft(e.target.value);
          } else {
            setDraft(null);
            onChange(Number(e.target.value));
          }
        }}
        onKeyDown={event => {
          if (!wholeWidth) return;
          if (event.key === 'Enter') event.currentTarget.blur();
          if (event.key === 'Escape') setDraft(null);
        }}
        onBlur={() => {
          if (wholeWidth && draft !== null) {
            if (draft !== '') onChange(Number(draft));
            setDraft(null);
            return;
          }
          if (draft !== null) {
            if (draft !== '' && min !== undefined) onChange(min);
            setDraft(null);
          }
          if (clampOnBlur && min !== undefined && max !== undefined) {
            onChange(Math.max(min, Math.min(max, value)));
          }
        }}
        min={min}
        max={max}
        step={step}
        containerClassName="w-full"
        className="h-bb-control w-full min-w-0 rounded-bb-control border border-bb-control-border bg-bb-input px-2 text-right text-label tabular-nums text-bb-text transition-colors hover:border-bb-text-muted"
      />
    </label>
  );
}

export function MaterialTestDialog({ onClose }: MaterialTestDialogProps) {
  const { t } = useTranslation();
  const profiles = useMachineStore((s) => s.profiles);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const saveProfile = useMachineStore((s) => s.saveProfile);
  const push = useNotificationStore((s) => s.push);
  const appSettings = useAppStore((s) => s.settings);
  const displayUnit = appSettings?.display_unit === 'inches' ? 'inches' : 'mm';
  const speedTimeUnit = useSpeedTimeUnit();
  const speedLabel = speedUnitLabel(displayUnit, speedTimeUnit);
  const speedStep = speedStepForUnit(displayUnit, speedTimeUnit);
  const minDisplaySpeed = speedMmMinToDisplay(1, displayUnit, speedTimeUnit);
  const axisOptions: Array<{ value: MaterialTestAxisParam; label: string }> = [
    { value: 'speed', label: t('dialog.material_test.axis_speed') },
    { value: 'power', label: t('dialog.material_test.axis_power') },
    { value: 'interval', label: t('dialog.material_test.axis_interval') },
    { value: 'passes', label: t('dialog.material_test.axis_passes') },
  ];
  const galvoAxisOptions: Array<{ value: MaterialTestAxisParam; label: string }> = [
    { value: 'frequency', label: t('dialog.preview.galvo_frequency') },
    { value: 'pulse_width', label: t('dialog.preview.galvo_pulse_width') },
  ];
  const operationOptions: Array<{ value: OperationType; label: string }> = [
    { value: 'fill', label: t('dialog.material_test.operation_fill') },
    { value: 'line', label: t('dialog.material_test.operation_line') },
    { value: 'cut', label: t('dialog.material_test.operation_cut') },
    { value: 'score', label: t('dialog.material_test.operation_score') },
    { value: 'offset_fill', label: t('dialog.material_test.operation_offset_fill') },
  ];

  const activeProfile = useMemo(
    () => profiles.find((p) => p.id === activeProfileId) ?? null,
    [profiles, activeProfileId],
  );
  const galvo = activeProfile?.galvo ?? null;
  const isBslGalvo = !!galvo && activeProfile?.firmware_type?.toLowerCase() === 'bsl';
  const persisted = useMemo(() => {
    const initial = normalizeMaterialSettings(activeProfile?.quality_test_settings?.material);
    const defaults = DEFAULT_MATERIAL_TEST_SETTINGS;
    // Leave room for the axis labels on short lenses. Keep custom grids and
    // imported recipes at their requested dimensions.
    if (galvo && Math.min(galvo.field_width_mm, galvo.field_height_mm) <= 70 &&
        initial.cell_w_mm === defaults.cell_w_mm && initial.cell_h_mm === defaults.cell_h_mm &&
        initial.cell_spacing_mm === defaults.cell_spacing_mm &&
        initial.x_axis.count === defaults.x_axis.count && initial.y_axis.count === defaults.y_axis.count &&
        initial.x_axis.param === defaults.x_axis.param && initial.y_axis.param === defaults.y_axis.param &&
        !initial.sample_entry.galvo && !activeProfile?.quality_test_settings?.active_material_recipe_id) {
      initial.cell_w_mm = 6;
      initial.cell_h_mm = 6;
      initial.cell_spacing_mm = 2;
    }
    return fitMaterialSettingsToMachine(initial, galvo);
  }, [activeProfile, galvo]);
  const recipes = activeProfile?.quality_test_settings?.material_recipes ?? [];

  const [settings, setSettings] = useState<MaterialTestSettings>(persisted);
  const fineFill = galvo && settings.sample_entry.operation === 'fill';
  const minInterval = fineFill ? GALVO_MIN_INTERVAL_MM : 0.01;
  const intervalStep = fineFill ? lengthStep(displayUnit, 0.0001, 0.000004) : lengthStep(displayUnit, 0.01, 0.001);
  const [selectedRecipeId, setSelectedRecipeId] = useState(
    activeProfile?.quality_test_settings?.active_material_recipe_id ?? '',
  );
  const [recipeName, setRecipeName] = useState('');
  const [axisMessage, setAxisMessage] = useState<string | null>(null);

  const lastProfileIdRef = useRef(activeProfileId);
  useEffect(() => {
    if (lastProfileIdRef.current !== activeProfileId) {
      lastProfileIdRef.current = activeProfileId;
      setSettings(persisted);
      setSelectedRecipeId(activeProfile?.quality_test_settings?.active_material_recipe_id ?? '');
      setRecipeName('');
      setAxisMessage(null);
    }
  }, [activeProfileId, activeProfile, persisted]);
  useQualityTestSettingsPersistence('material', settings);

  const buildRequest = (): QualityTestRequest =>
    ({ kind: 'material', ...settings, label_units: galvo ? [displayUnit, speedTimeUnit] : undefined }) as QualityTestRequest;

  const update = <K extends keyof MaterialTestSettings>(key: K, value: MaterialTestSettings[K]) =>
    setSettings((s) => ({ ...s, [key]: value }));

  const updateAxis = (axisKey: 'x_axis' | 'y_axis', patch: Partial<MaterialTestAxis>) => {
    setSettings((s) => ({
      ...s,
      [axisKey]: fitPulseAxis({
        ...s[axisKey],
        ...patch,
        count:
          patch.count === undefined
            ? s[axisKey].count
            : Math.max(1, Math.min(10, Math.round(patch.count))),
      }, galvoTestSource(galvo, s.sample_entry.galvo), galvo),
    }));
  };

  const source = galvoTestSource(galvo, settings.sample_entry.galvo);
  const numericWidth = numericMopaWidth(galvo, source);
  const [widthError, setWidthError] = useState<string | null>(null);
  const axes = [settings.x_axis, settings.y_axis];
  const frequencyAxis = axes.find(a => a.param === 'frequency');
  const widthAxis = axes.find(a => a.param === 'pulse_width');
  // A one-cell axis uses its midpoint, and ranges can run in either direction.
  const sweepFrequency = frequencyAxis && (frequencyAxis.count === 1
    ? (frequencyAxis.min + frequencyAxis.max) / 2
    : Math.max(frequencyAxis.min, frequencyAxis.max));
  const baseFrequency = settings.sample_entry.galvo?.frequency_khz ?? source?.default_frequency_khz;
  const widthLimit = maxPulseWidthNs(sweepFrequency ?? baseFrequency);
  // Labels and borders use the base pen rather than the axis values.
  const usesBasePen = settings.enable_text || settings.enable_border;
  const fixedWidthFrequency = !widthAxis && sweepFrequency != null
    ? Math.max(sweepFrequency, usesBasePen ? baseFrequency ?? 0 : 0)
    : undefined;

  // Another source has its own frequency range and pulse widths: a side that
  // varies one of them follows the new source when available.
  const setSampleGalvo = (next: GalvoEntrySettings) => {
    setSettings((s) =>
      fitMaterialSettingsToMachine(
        (['x_axis', 'y_axis'] as const).reduce(
          (acc, key) => {
            const param = acc[key].param;
            const nextSource = galvoTestSource(galvo, next);
            const sourceChanged = nextSource?.id !== galvoTestSource(galvo, s.sample_entry.galvo)?.id;
            return sourceChanged && (param === 'frequency' || param === 'pulse_width') &&
              axisParamAvailable(param, nextSource)
              ? { ...acc, [key]: { ...acc[key], ...axisRangeFor(param, true, nextSource) } }
              : acc;
          },
          { ...s, sample_entry: { ...s.sample_entry, galvo: next } },
        ),
        galvo,
      ),
    );
  };

  const updateSampleEntry = (patch: Partial<CutEntry>) => {
    setSettings((s) => ({ ...s, sample_entry: { ...s.sample_entry, ...patch } }));
  };

  const updateTextEntry = (patch: Partial<CutEntry>) => {
    setSettings((s) => ({ ...s, text_entry: { ...s.text_entry, ...patch } }));
  };

  const updateBorderEntry = (patch: Partial<CutEntry>) => {
    setSettings((s) => ({ ...s, border_entry: { ...s.border_entry, ...patch } }));
  };

  const setOperation = (operation: OperationType) => {
    const next = fitMaterialSettingsToMachine({
      ...settings,
      sample_entry: normalizeEntryForOperation(settings.sample_entry, operation),
    }, galvo);
    const changed = (['x_axis', 'y_axis'] as const).find((key) => next[key].param !== settings[key].param);
    const label = changed && axisOptions.find((option) => option.value === next[changed].param)?.label;
    setAxisMessage(label ? t('dialog.material_test.interval_axis_disabled', { axis: label }) : null);
    setSettings(next);
  };

  const persistQualityTestSettings = async (
    material_recipes: MaterialTestRecipe[],
    active_material_recipe_id: string | null,
  ) => {
    if (!activeProfile) return;
    const current = activeProfile.quality_test_settings ?? DEFAULT_QUALITY_TEST_SETTINGS;
    await saveProfile({
      ...activeProfile,
      quality_test_settings: {
        ...current,
        material: settings,
        material_recipes,
        active_material_recipe_id,
      },
    });
  };

  const compatible = (sample: CutEntry) => {
    const features = machineCapabilities(activeProfile);
    if (features.acceptsRecipe(sample.galvo) && (!galvo || features.source(sample.galvo))) return true;
    push([sample.galvo?.source_id, t('common.machine_unsupported')].filter(Boolean).join(' · '), 'warning');
    return false;
  };

  const saveRecipe = async () => {
    if (!compatible(settings.sample_entry)) return;
    const id = selectedRecipeId || crypto.randomUUID();
    const name =
      recipeName.trim() || recipes.find((r) => r.id === id)?.name || t('dialog.material_test.recipe_default', { index: recipes.length + 1 });
    const saved = clone(settings);
    saved.sample_entry = pinSource(saved.sample_entry, activeProfile);
    if (galvo) saved.label_units = [displayUnit, speedTimeUnit];
    const recipe: MaterialTestRecipe = { id, name, settings: saved };
    const next = [...recipes.filter((r) => r.id !== id), recipe];
    await persistQualityTestSettings(next, id);
    setSelectedRecipeId(id);
    setRecipeName(name);
    push(t('dialog.material_test.recipe_saved'), 'success');
  };

  const loadRecipe = () => {
    const recipe = recipes.find((r) => r.id === selectedRecipeId);
    if (!recipe || !compatible(recipe.settings.sample_entry)) return;
    setSettings(fitMaterialSettingsToMachine(normalizeMaterialSettings(recipe.settings), galvo));
    setRecipeName(recipe.name);
    push(t('dialog.material_test.recipe_loaded', { name: recipe.name }), 'info');
  };

  const deleteRecipe = async () => {
    if (!selectedRecipeId) return;
    const next = recipes.filter((r) => r.id !== selectedRecipeId);
    await persistQualityTestSettings(next, null);
    setSelectedRecipeId('');
    setRecipeName('');
    push(t('dialog.material_test.recipe_deleted'), 'success');
  };

  const exportRecipes = async () => {
    const path = await qualityTestService.exportRecipes(recipes);
    if (path) push(t('dialog.material_test.recipes_exported', { path }), 'success');
  };

  const importRecipes = async () => {
    const imported = await qualityTestService.importRecipes();
    if (!imported?.length || !imported.every(r => compatible(r.settings.sample_entry))) return;
    const byId = new Map(recipes.map((r) => [r.id, r]));
    for (const recipe of imported) byId.set(recipe.id, recipe);
    const next = [...byId.values()];
    await persistQualityTestSettings(next, imported[0].id);
    setSelectedRecipeId(imported[0].id);
    setSettings(fitMaterialSettingsToMachine(normalizeMaterialSettings(imported[0].settings), galvo));
    setRecipeName(imported[0].name);
    push(t('dialog.material_test.recipes_imported'), 'success');
  };

  const onPresetApplied = (entry: CutEntry) => {
    if (galvo && entry.galvo) setSampleGalvo(entry.galvo);
    setSettings((s) => ({
      ...s,
      sample_entry: normalizeEntryForOperation(
        {
          ...s.sample_entry,
          speed_mm_min: entry.speed_mm_min,
          power_percent: entry.power_percent,
          raster_settings: entry.raster_settings ?? s.sample_entry.raster_settings,
        },
        s.sample_entry.operation,
      ),
      y_axis:
        s.y_axis.param === 'speed'
          ? {
              ...s.y_axis,
              min: Math.max(1, Math.round(entry.speed_mm_min * 0.5)),
              max: Math.max(1, Math.round(entry.speed_mm_min * 1.5)),
            }
          : s.y_axis,
      x_axis:
        s.x_axis.param === 'power'
          ? {
              ...s.x_axis,
              min: Math.max(0, Math.round(entry.power_percent - 30)),
              max: Math.min(100, Math.round(entry.power_percent + 20)),
            }
          : s.x_axis,
    }));
  };

  const axisChoices = (other: MaterialTestAxis) => [...axisOptions, ...(galvo ? galvoAxisOptions : [])]
    .map(o => o.value).filter(param => param !== other.param && (param !== 'interval' || usesRaster(settings.sample_entry.operation))
      && axisParamAvailable(param, source));
  const changeAxis = (key: 'x_axis' | 'y_axis', param: MaterialTestAxisParam) => {
    setAxisMessage(null);
    updateAxis(key, { param, ...axisRangeFor(param, !!galvo, source) });
  };

  const renderAxisEditor = (axisKey: 'x_axis' | 'y_axis', label: string) => {
    const axis = settings[axisKey];
    const intervalDisabled = !usesRaster(settings.sample_entry.operation);
    const min =
      axis.param === 'speed'
        ? minDisplaySpeed
        : axis.param === 'interval'
          ? displayLineInterval(minInterval, displayUnit)
          : axis.param === 'passes'
            ? 1
            : axis.param === 'frequency'
              ? (source?.frequency_khz_min ?? 20)
              : axis.param === 'pulse_width'
                ? 1
                : 0;
    const max =
      axis.param === 'power'
        ? 100
        : axis.param === 'frequency'
          ? (source?.frequency_khz_max ?? 100)
          : axis.param === 'pulse_width' && numericWidth ? widthLimit : undefined;
    const step =
      axis.param === 'speed'
        ? speedStep
        : axis.param === 'interval'
          ? intervalStep
          : axis.param === 'passes' || axis.param === 'pulse_width'
            ? 1
            : 5;
    return (
      <DialogSection title={label}>
        <div className="space-y-2">
          <Select
            label={t('dialog.material_test.param')}
            testId={`qt-material-${axisKey}-param`}
            value={axis.param}
            onChange={(value) => {
              changeAxis(axisKey, value as MaterialTestAxisParam);
            }}
            selectClassName="min-w-0 flex-1"
            options={[...axisOptions, ...(galvo ? galvoAxisOptions : [])].map((option) => ({
              value: option.value,
              label: option.label,
              disabled:
                option.value === settings[axisKey === 'x_axis' ? 'y_axis' : 'x_axis'].param ||
                (option.value === 'interval' && intervalDisabled) ||
                !axisParamAvailable(option.value, source),
            }))}
          />
          <div className="grid grid-cols-3 gap-2">
            <AxisNumberField
              label={t('dialog.material_test.count')}
              value={axis.count}
              onChange={(v) => updateAxis(axisKey, { count: v })}
              min={1}
              max={10}
              step={1}
            />
            <AxisNumberField
              label={axisValueLabel(t('dialog.material_test.min'), axis, displayUnit, speedLabel)}
              value={axisDisplayValue(axis, 'min', displayUnit, speedTimeUnit)}
              onChange={(v) =>
                updateAxis(axisKey, {
                  min: axisValueFromDisplay(axis, v, displayUnit, speedTimeUnit, minInterval),
                })
              }
              choices={axis.param === 'pulse_width' && !numericWidth ? pulseWidths(source) : undefined}
              wholeWidth={axis.param === 'pulse_width' && numericWidth}
              clampOnBlur={axis.param === 'frequency'}
              min={min}
              max={max}
              step={step}
            />
            <AxisNumberField
              label={axisValueLabel(t('dialog.material_test.max'), axis, displayUnit, speedLabel)}
              value={axisDisplayValue(axis, 'max', displayUnit, speedTimeUnit)}
              onChange={(v) =>
                updateAxis(axisKey, {
                  max: axisValueFromDisplay(axis, v, displayUnit, speedTimeUnit, minInterval),
                })
              }
              choices={axis.param === 'pulse_width' && !numericWidth ? pulseWidths(source) : undefined}
              wholeWidth={axis.param === 'pulse_width' && numericWidth}
              clampOnBlur={axis.param === 'frequency'}
              min={min}
              max={max}
              step={step}
            />
          </div>
        </div>
      </DialogSection>
    );
  };

  const raster = settings.sample_entry.raster_settings;
  const samplePasses =
    settings.sample_entry.raster_settings?.passes ??
    settings.sample_entry.vector_settings?.passes ??
    1;

  const axisValue = (axis: MaterialTestAxis, v: number) => {
    switch (axis.param) {
      case 'power': return inRange(v, 0, 100);
      case 'frequency': return inRange(v, source?.frequency_khz_min ?? 20, source?.frequency_khz_max ?? 100);
      case 'pulse_width':
        if (!numericWidth && !pulseWidths(source).includes(v)) throw new Error('Unsupported pulse width.');
        return inRange(v, 1, numericWidth ? widthLimit : Infinity, true);
      case 'passes': return inRange(v, 1, Infinity, true);
      case 'interval': return inRange(v, minInterval, Infinity);
      case 'speed': return inRange(v, 1, Infinity);
    }
  };
  const angles = raster && settings.sample_entry.operation === 'fill' ? fillAngles(raster) : null;
  const setAngles = (count: number, increment: number) => {
    if (!raster) return;
    updateSampleEntry({ raster_settings: { ...raster, angle_passes: count, angle_increment_deg: increment,
      crosshatch: count === 2 && increment === 90 } });
  };
  const materialControls = {
    ...draftControls({
      ...settings, selectedRecipeId, recipeName, recipes: recipes.map(({ id, name }) => ({ id, name })),
      xParam: settings.x_axis.param, xCount: settings.x_axis.count, xMin: settings.x_axis.min, xMax: settings.x_axis.max,
      yParam: settings.y_axis.param, yCount: settings.y_axis.count, yMin: settings.y_axis.min, yMax: settings.y_axis.max,
      operation: settings.sample_entry.operation, speed: settings.sample_entry.speed_mm_min, power: settings.sample_entry.power_percent,
      angleCount: angles?.count ?? 1, angleIncrement: angles?.increment ?? 90,
      passes: samplePasses, interval: raster?.line_interval_mm ?? 0, angle: raster?.scan_angle ?? 0,
      textSpeed: settings.text_entry.speed_mm_min, textPower: settings.text_entry.power_percent,
      borderSpeed: settings.border_entry.speed_mm_min, borderPower: settings.border_entry.power_percent,
    }, {
      recipeName: setRecipeName, selectedRecipeId: id => {
        setSelectedRecipeId(id);
        setRecipeName(recipes.find(r => r.id === id)?.name ?? '');
      },
      xParam: v => changeAxis('x_axis', v), yParam: v => changeAxis('y_axis', v),
      xCount: v => updateAxis('x_axis', { count: inRange(v, 1, 10, true) }),
      yCount: v => updateAxis('y_axis', { count: inRange(v, 1, 10, true) }),
      xMin: v => updateAxis('x_axis', { min: axisValue(settings.x_axis, v) }), xMax: v => updateAxis('x_axis', { max: axisValue(settings.x_axis, v) }),
      yMin: v => updateAxis('y_axis', { min: axisValue(settings.y_axis, v) }), yMax: v => updateAxis('y_axis', { max: axisValue(settings.y_axis, v) }),
      operation: setOperation, speed: v => updateSampleEntry({ speed_mm_min: Math.max(1, v) }),
      power: v => updateSampleEntry({ power_percent: inRange(v, 0, 100) }),
      passes: v => {
        const passes = Math.max(1, Math.round(v));
        updateSampleEntry({
          raster_settings: raster ? { ...raster, passes } : null,
          vector_settings: settings.sample_entry.vector_settings ? { ...settings.sample_entry.vector_settings, passes } : null,
        });
      },
      interval: raster ? v => {
        const mm = Math.max(minInterval, v);
        updateSampleEntry({ raster_settings: { ...raster, line_interval_mm: mm, dpi: Math.max(1, Math.round(25.4 / mm)) } });
      } : undefined,
      angleCount: angles ? v => {
        const count = inRange(v, 1, 36, true);
        const even = Math.abs(angles.increment - 180 / angles.count) <= 0.0005;
        setAngles(count, count > 1 && (angles.count === 1 || even) ? Number((180 / count).toFixed(3)) : angles.increment);
      } : undefined,
      angleIncrement: angles && angles.count > 1 ? v => setAngles(angles.count, inRange(v, 0.001, 359.999)) : undefined,
      angle: raster && settings.sample_entry.operation === 'fill' ? v => updateSampleEntry({ raster_settings: { ...raster, scan_angle: inRange(v, 0, 360) } }) : undefined,
      cell_w_mm: v => update('cell_w_mm', Math.max(1, v)), cell_h_mm: v => update('cell_h_mm', Math.max(1, v)),
      cell_spacing_mm: v => update('cell_spacing_mm', Math.max(0, v)),
      enable_text: v => update('enable_text', v), enable_border: v => update('enable_border', v),
      textSpeed: v => updateTextEntry({ speed_mm_min: Math.max(1, v) }), textPower: v => updateTextEntry({ power_percent: inRange(v, 0, 100) }),
      borderSpeed: v => updateBorderEntry({ speed_mm_min: Math.max(1, v) }), borderPower: v => updateBorderEntry({ power_percent: inRange(v, 0, 100) }),
      absolute_center_enabled: v => update('absolute_center_enabled', v),
      x_center_mm: v => update('x_center_mm', v), y_center_mm: v => update('y_center_mm', v),
    }, undefined, {
      selectedRecipeId: ['', ...recipes.map(r => r.id)], xParam: axisChoices(settings.y_axis), yParam: axisChoices(settings.x_axis),
      operation: operationOptions.map(o => o.value),
    }),
    actions: {
      save_recipe: activeProfile ? saveRecipe : undefined, load_recipe: selectedRecipeId ? loadRecipe : undefined,
      delete_recipe: selectedRecipeId ? deleteRecipe : undefined,
    },
  };

  return (
    <QualityTestShell
      onPresetApplied={onPresetApplied}
      controls={testPenControls(materialControls, galvo, settings.sample_entry.galvo, setSampleGalvo)}
      title={t('dialog.material_test.title')}
      toolKind="material"
      outputActionsGateReason={() => {
        if (!source) return null;
        if (widthError && (!widthAxis || usesBasePen)) return widthError;
        if (numericWidth && widthAxis && [widthAxis.min, widthAxis.max].some(
          v => !Number.isInteger(v) || v < 1 || v > widthLimit,
        )) {
          return t('dialog.preview.galvo_width_range', { max: widthLimit });
        }
        const { frequency_khz_min: min = 20, frequency_khz_max: max = 100 } = source;
        return [settings.x_axis, settings.y_axis].some((axis) => axis.param === 'frequency' &&
          [axis.min, axis.max].some((v) => !(min <= v && v <= max)))
          ? [galvoAxisOptions[0].label, [min, max].join('–')].join(' ')
          : null;
      }}
      buildRequest={buildRequest}
      onClose={onClose}
    >

      <div className="rounded-bb-control border border-bb-border p-2 space-y-2">
        <div className="flex items-center gap-2">
          <div className="min-w-0 flex-1">
            <Select
              label={t('file_dialogs.filter_material_test_recipes')}
              hideLabel
              truncateLabel
              testId="qt-material-recipe-select"
              value={selectedRecipeId}
              onChange={(value) => {
                setSelectedRecipeId(value);
                setRecipeName(recipes.find((r) => r.id === value)?.name ?? '');
              }}
              selectClassName="min-w-0 flex-1"
              options={[
                { value: '', label: t('dialog.material_test.custom_recipe') },
                ...recipes.map((recipe) => ({ value: recipe.id, label: recipe.name })),
              ]}
            />
          </div>
          <ToolButton label={t('dialog.material_test.load')} icon={<FolderOpen size={16} aria-hidden />}
            data-testid="qt-material-recipe-load" disabled={!selectedRecipeId} onClick={loadRecipe} />
          <ToolButton label={t('dialog.material_test.delete')} icon={<Trash2 size={16} aria-hidden />}
            data-testid="qt-material-recipe-delete" disabled={!selectedRecipeId} onClick={() => void deleteRecipe()} />
        </div>
        <div className="flex items-center gap-2">
          <div className="min-w-0 flex-1">
            <TextInput
              label={t('dialog.material_test.recipe_name')}
              data-testid="qt-material-recipe-name"
              value={recipeName}
              onChange={setRecipeName}
              placeholder={t('dialog.material_test.recipe_name')}
              inputWidthClassName="min-w-0 flex-1"
            />
          </div>
          <ToolButton label={t('dialog.material_test.save_recipe')} icon={<Save size={16} aria-hidden />}
            data-testid="qt-material-recipe-save" onClick={() => void saveRecipe()} />
          <ToolButton label={t('dialog.material_test.import')} icon={<Upload size={16} aria-hidden />}
            data-testid="qt-material-recipe-import" onClick={() => void importRecipes()} />
          <ToolButton label={t('dialog.material_test.export')} icon={<Download size={16} aria-hidden />}
            data-testid="qt-material-recipe-export" onClick={() => void exportRecipes()} />
        </div>
      </div>

      {axisMessage && (
        <DialogNotice tone={DIALOG_TONE.warning} testId="qt-material-axis-message">
          {axisMessage}
        </DialogNotice>
      )}

      {galvo && (
        <MaterialTestGalvoPresets
          galvo={galvo}
          profileMaxPower={activeProfile?.max_power_percent}
          settings={settings}
          onApply={(next) => {
            setAxisMessage(null);
            setSettings(next);
          }}
        />
      )}

      <div className={QUALITY_TEST_FIELD_GRID}>
        {renderAxisEditor('x_axis', t('dialog.material_test.x_axis'))}
        {renderAxisEditor('y_axis', t('dialog.material_test.y_axis'))}
      </div>

      {galvo && (
        <div className="rounded-bb-control border border-bb-border p-2" data-testid="qt-material-galvo">
          <GalvoEntryControls
            bsl={isBslGalvo}
            profile={galvo}
            settings={settings.sample_entry.galvo}
            widthFrequencyKhz={fixedWidthFrequency}
            onWidthError={setWidthError}
            onChange={setSampleGalvo}
          />
        </div>
      )}

      <div className={QUALITY_TEST_FIELD_GRID}>
        <Select
          label={t('dialog.material_test.operation')}
          testId="qt-material-operation"
          value={settings.sample_entry.operation}
          onChange={(value) => setOperation(value as OperationType)}
          options={operationOptions}
        />
        <NumberInput
          label={t('dialog.material_test.base_speed', { unit: speedLabel })}
          value={speedInputValue(settings.sample_entry.speed_mm_min, displayUnit, speedTimeUnit)}
          onChange={(v) =>
            updateSampleEntry({ speed_mm_min: displaySpeedToMmMin(v, displayUnit, speedTimeUnit) })
          }
          min={minDisplaySpeed}
          step={speedStep}
        />
        <NumberInput
          label={t('dialog.material_test.base_power')}
          value={settings.sample_entry.power_percent}
          onChange={(v) => updateSampleEntry({ power_percent: v })}
          min={0}
          max={100}
          step={5}
        />
        <NumberInput
          label={t('dialog.material_test.base_passes')}
          value={samplePasses}
          onChange={(v) => {
            const passes = Math.max(1, Math.round(v));
            updateSampleEntry({
              raster_settings: settings.sample_entry.raster_settings
                ? { ...settings.sample_entry.raster_settings, passes }
                : null,
              vector_settings: settings.sample_entry.vector_settings
                ? { ...settings.sample_entry.vector_settings, passes }
                : null,
            });
          }}
          min={1}
          step={1}
        />
        {raster && (
          <NumberInput
            label={labelWithUnit(t('dialog.material_test.base_interval'), lengthUnitLabel(displayUnit))}
            value={displayLineInterval(raster.line_interval_mm, displayUnit)}
            commit={galvo ? 'blur' : 'change'}
            onChange={(v) => {
              const mm = lineIntervalToMm(v, displayUnit, minInterval);
              updateSampleEntry({
                raster_settings: {
                  ...raster,
                  line_interval_mm: mm,
                  dpi: Math.max(1, Math.round(25.4 / mm)),
                },
              });
            }}
            min={displayLineInterval(minInterval, displayUnit)}
            step={intervalStep}
          />
        )}
        {raster && settings.sample_entry.operation === 'fill' && <>
          <NumberInput commit="blur" label={t('panels.sub_layer_stack.scan_angle_degrees_symbol')}
            min={0} max={360} value={raster.scan_angle}
            onChange={scan_angle => updateSampleEntry({ raster_settings: { ...raster, scan_angle } })} />
          <FillAngles raster={raster} onChange={raster_settings => updateSampleEntry({ raster_settings })} />
        </>}
        <NumberInput
          label={labelWithUnit(t('dialog.material_test.cell_width'), lengthUnitLabel(displayUnit))}
          value={roundDisplayLength(mmToDisplay(settings.cell_w_mm, displayUnit), displayUnit)}
          onChange={(v) => update('cell_w_mm', displayToMm(v, displayUnit))}
          min={mmToDisplay(1, displayUnit)}
          step={lengthStep(displayUnit, 1, 0.05)}
        />
        <NumberInput
          label={labelWithUnit(t('dialog.material_test.cell_height'), lengthUnitLabel(displayUnit))}
          value={roundDisplayLength(mmToDisplay(settings.cell_h_mm, displayUnit), displayUnit)}
          onChange={(v) => update('cell_h_mm', displayToMm(v, displayUnit))}
          min={mmToDisplay(1, displayUnit)}
          step={lengthStep(displayUnit, 1, 0.05)}
        />
        <NumberInput
          label={labelWithUnit(t('dialog.material_test.cell_spacing'), lengthUnitLabel(displayUnit))}
          value={roundDisplayLength(mmToDisplay(settings.cell_spacing_mm, displayUnit), displayUnit)}
          onChange={(v) => update('cell_spacing_mm', displayToMm(v, displayUnit))}
          min={mmToDisplay(0, displayUnit)}
          step={lengthStep(displayUnit, 1, 0.05)}
        />
      </div>

      <div className={`${QUALITY_TEST_FIELD_GRID} border-t border-bb-border pt-2`}>
        <Toggle
          label={t('dialog.material_test.text_labels')}
          checked={settings.enable_text}
          onChange={(v) => update('enable_text', v)}
        />
        <Toggle
          label={t('dialog.material_test.border')}
          checked={settings.enable_border}
          onChange={(v) => update('enable_border', v)}
        />
        {settings.enable_text && (
          <>
            <NumberInput
              label={labelWithUnit(t('dialog.material_test.text_speed'), speedUnitLabel(displayUnit, speedTimeUnit))}
              value={speedInputValue(settings.text_entry.speed_mm_min, displayUnit, speedTimeUnit)}
              onChange={(v) => updateTextEntry({ speed_mm_min: displaySpeedToMmMin(v, displayUnit, speedTimeUnit) })}
              min={minDisplaySpeed}
              step={speedStep}
            />
            <NumberInput
              label={t('dialog.material_test.text_power')}
              value={settings.text_entry.power_percent}
              onChange={(v) => updateTextEntry({ power_percent: v })}
              min={0}
              max={100}
              step={5}
            />
          </>
        )}
        {settings.enable_border && (
          <>
            <NumberInput
              label={labelWithUnit(t('dialog.material_test.border_speed'), speedUnitLabel(displayUnit, speedTimeUnit))}
              value={speedInputValue(settings.border_entry.speed_mm_min, displayUnit, speedTimeUnit)}
              onChange={(v) => updateBorderEntry({ speed_mm_min: displaySpeedToMmMin(v, displayUnit, speedTimeUnit) })}
              min={minDisplaySpeed}
              step={speedStep}
            />
            <NumberInput
              label={t('dialog.material_test.border_power')}
              value={settings.border_entry.power_percent}
              onChange={(v) => updateBorderEntry({ power_percent: v })}
              min={0}
              max={100}
              step={5}
            />
          </>
        )}
      </div>

      <div className="border-t border-bb-border pt-2 space-y-2">
        <Toggle
          label={t('dialog.material_test.use_absolute_center')}
          checked={settings.absolute_center_enabled}
          onChange={(v) => update('absolute_center_enabled', v)}
        />
        {settings.absolute_center_enabled && (
          <div className={QUALITY_TEST_FIELD_GRID}>
            <NumberInput
              label={labelWithUnit(t('dialog.material_test.center_x'), lengthUnitLabel(displayUnit))}
              value={roundDisplayLength(mmToDisplay(settings.x_center_mm, displayUnit), displayUnit)}
              onChange={(v) => update('x_center_mm', displayToMm(v, displayUnit))}
              step={lengthStep(displayUnit, 1, 0.05)}
            />
            <NumberInput
              label={labelWithUnit(t('dialog.material_test.center_y'), lengthUnitLabel(displayUnit))}
              value={roundDisplayLength(mmToDisplay(settings.y_center_mm, displayUnit), displayUnit)}
              onChange={(v) => update('y_center_mm', displayToMm(v, displayUnit))}
              step={lengthStep(displayUnit, 1, 0.05)}
            />
          </div>
        )}
      </div>
    </QualityTestShell>
  );
}
