import { numericMopaWidth } from '../../utils/galvoSource';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { projectUsesGalvoSettings, sourceDisplayName, sourceLabels } from '../../canvas/previewSources';
import { GalvoEntryControls } from './GalvoEntryControls';
import { GcodeSourceControl } from './GcodeSourceControl';
import { LaserTubeControl, SecondTubePowerFields } from './LaserTubeFields';
import { formatGcodeSourceLabel, isMultiSourceGcodeProfile, resolveEntryGcodeSource } from '../../utils/gcodeSource';
import { useId, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent, ReactNode } from 'react';
import { PerforationFields } from './PerforationFields';
import { CutQualityFields, OvercutField } from './CutQualityFields';
import { FillAngles } from './FillAngles';
import { DepthMapFields } from './DepthMapFields';
import { useTranslation } from 'react-i18next';
import { ArrowDown, ArrowUp, Info, Plus, RotateCcw, Trash2, Wind } from '../../icons';
import { usePanelHost } from '../../panels';
import { useProjectStore } from '../../stores/projectStore';
import { machineCapabilities } from '../../utils/machineCapabilities';
import { layerAirAssist } from '../../utils/airAssist';
import { useMachineStore } from '../../stores/machineStore';
import { useAppStore } from '../../stores/appStore';
import type {
  CutEntry,
  FillGroupingMode,
  LayerPowerMode,
  OffsetFillGroupingMode,
  OperationType,
  ProjectObject,
  RasterMode,
} from '../../types/project';
import type { MachineProfile } from '../../types/machine';
import { NumberInput } from '../shared/NumberInput';
import { CommitRangeInput } from '../shared/CommitRangeInput';
import { Toggle } from '../shared/Toggle';
import { ToggleSwitch } from '../shared/ToggleSwitch';
import { IconToggleButton } from '../shared/IconToggleButton';
import { IconButton } from '../shared/IconButton';
import { Select } from '../shared/Select';
import type { SelectOption } from '../shared/Select';
import { Section } from '../shared/Panel';
import { CUT_BLOCK_SECTION_CLASS } from '../shared/panelAppearance';
import { Button } from '../shared/Button';
import { EmptyState } from '../shared/EmptyState';
import { Tooltip } from '../shared/Tooltip';
import {
  depthFocusTravelMm, effectiveLineIntervalMm, MAX_FOCUS_STEP_MM, MAX_FOCUS_TRAVEL_MM,
} from '../../types/rasterSettings';
// M4: defaults moved to a dedicated module with a SYNC-WITH-RUST contract; the user-facing
// Reset to Defaults action routes through the backend (projectStore.resetCutEntryToDefaults).
import { defaultRasterSettings, defaultVectorSettings } from '../../types/cutEntryDefaults';
import {
  displaySpeedToMmMin,
  formatSpeedForDisplay,
  speedInputValue,
  speedStepForUnit,
  speedUnitLabel,
} from '../../utils/speedUnits';
import { GALVO_MIN_INTERVAL_MM, displayLineInterval, lineIntervalToMm, mmToDisplay, displayToMm, roundDisplayLength, lengthStep, lengthUnitLabel, labelWithUnit } from '../../utils/lengthUnits';

const OPERATION_TOOL = 'tool' as const;
const OPERATION_IMAGE = 'image' as const;
const OPERATION_FILL = 'fill' as const;
const OPERATION_OFFSET_FILL = 'offset_fill' as const;
const OPERATION_CUT = 'cut' as const;
const OPERATION_SCORE = 'score' as const;
const OPERATION_LINE = 'line' as const;
const DISPLAY_UNIT_INCHES = 'inches' as const;
const DISPLAY_UNIT_MM = 'mm' as const;
const GROUP_ALL_SHAPES = 'all_shapes_at_once' as const;
const GROUPS_TOGETHER = 'groups_together' as const;
const SHAPES_INDIVIDUALLY = 'shapes_individually' as const;
const RASTER_MODE_GRAYSCALE = 'grayscale' as const;
const RASTER_MODE_THRESHOLD = 'threshold' as const;
const RASTER_MODE_FLOYD_STEINBERG = 'floyd_steinberg' as const;
const RASTER_MODE_ORDERED_DITHER = 'ordered_dither' as const;
const RASTER_MODE_STUCKI = 'stucki' as const;
const RASTER_MODE_JARVIS = 'jarvis' as const;
const RASTER_MODE_SIERRA = 'sierra' as const;
const RASTER_MODE_ATKINSON = 'atkinson' as const;
const RASTER_MODE_HALFTONE = 'halftone' as const;
const RASTER_MODE_NEWSPRINT = 'newsprint' as const;
const RASTER_MODE_SKETCH = 'sketch' as const;
const RASTER_MODE_DEPTH_MAP = 'depth_map' as const;
const MAX_PASSES = 50;
/** Matches the planner's limit. */
const MAX_GLOBAL_PASSES = 500;
const MAX_SUB_LAYERS = 11;
/** Mockup 5.2: the number box beside each core field label is 118 px wide. */
const CORE_FIELD_WIDTH = 'w-[118px]';
/** Largest dot width correction a sub-layer can ask for. */
const MAX_DOT_WIDTH_CORRECTION_MM = 1;
const SLIDER_STEP_ANY = 'any' as const;
const POWER_MODE_INHERIT = 'inherit' as const;
const POWER_MODE_DYNAMIC_M4 = 'dynamic_m4' as const;
const POWER_MODE_CONSTANT_M3 = 'constant_m3' as const;
const GROUPING_OPTIONS = [
  { value: GROUP_ALL_SHAPES, labelKey: 'panels.sub_layer_stack.group_all_shapes' },
  { value: GROUPS_TOGETHER, labelKey: 'panels.sub_layer_stack.group_groups_together' },
  { value: SHAPES_INDIVIDUALLY, labelKey: 'panels.sub_layer_stack.group_shapes_individually' },
] as const;

const commitOnBlur = 'blur';
const commitOnChange = 'change';

function modeLabel(operation: OperationType, t: (key: string) => string): string {
  switch (operation) {
    case OPERATION_TOOL:
      return t('panels.sub_layer_stack.operation_tool');
    case OPERATION_IMAGE:
      return t('panels.sub_layer_stack.operation_image');
    case OPERATION_FILL:
      return t('panels.sub_layer_stack.operation_fill');
    case OPERATION_OFFSET_FILL:
      return t('panels.sub_layer_stack.operation_offset_fill');
    case OPERATION_CUT:
    case OPERATION_SCORE:
    case OPERATION_LINE:
    default:
      return t('panels.sub_layer_stack.operation_line');
  }
}

function usesLineSurface(operation: OperationType): boolean {
  return operation === OPERATION_LINE || operation === OPERATION_CUT || operation === OPERATION_SCORE;
}

function displayModeValue(operation: OperationType): OperationType {
  return usesLineSurface(operation) ? OPERATION_LINE : operation;
}

function layerHasRasterObjects(layerId: string, objects: ProjectObject[]): boolean {
  return objects.some((object) => object.layer_id === layerId && object.data.type === 'raster_image');
}

function profileUsesDspMinPower(profile: MachineProfile | null): boolean {
  const firmware = profile?.firmware_type.trim().toLowerCase() ?? '';
  return ['dsp', 'ruida', 'trocen', 'topwisdom'].some((token) => firmware.includes(token));
}

function buildOperationPatch(entry: CutEntry, operation: OperationType) {
  let raster_settings =
    operation === OPERATION_IMAGE || operation === OPERATION_FILL || operation === OPERATION_OFFSET_FILL
      ? (entry.raster_settings ?? defaultRasterSettings())
      : null;
  // Only an image entry shows the mode and the depth settings, so 3D Sliced
  // does not follow the entry to an operation where it could not be seen.
  if (raster_settings?.mode === RASTER_MODE_DEPTH_MAP && operation !== OPERATION_IMAGE) {
    raster_settings = { ...raster_settings, mode: defaultRasterSettings().mode };
  }
  const vector_settings =
    operation === OPERATION_LINE || operation === OPERATION_CUT || operation === OPERATION_SCORE || operation === OPERATION_OFFSET_FILL
      ? (entry.vector_settings ?? defaultVectorSettings())
      : null;
  return {
    operation,
    raster_settings,
    vector_settings,
  };
}

function getPasses(entry: CutEntry): number {
  return entry.vector_settings?.passes ?? entry.raster_settings?.passes ?? 1;
}

function buildPassesPatch(entry: CutEntry, passes: number) {
  const usesRasterPasses = entry.operation === OPERATION_IMAGE || entry.operation === OPERATION_FILL;
  const canVector = usesLineSurface(entry.operation) || entry.operation === OPERATION_OFFSET_FILL;
  return {
    raster_settings: usesRasterPasses
      ? { ...(entry.raster_settings ?? defaultRasterSettings()), passes }
      : entry.raster_settings,
    vector_settings: canVector
      ? { ...(entry.vector_settings ?? defaultVectorSettings()), passes }
      : entry.vector_settings,
  };
}

/** Lines per inch (DPI for an image) of a line interval, to one decimal. */
function lineIntervalToLinesPerInch(lineIntervalMm: number): number {
  return lineIntervalMm > 0 ? Math.round(254 / lineIntervalMm) / 10 : 0;
}

/** The line interval of a lines-per-inch value, kept inside what Line Interval allows. */
function linesPerInchToLineInterval(linesPerInch: number, minIntervalMm: number): number {
  if (!(linesPerInch > 0)) return defaultRasterSettings().line_interval_mm;
  // Six decimals keeps 254 at 0.1 mm instead of 0.09999999999999999.
  return Math.min(10, Math.max(minIntervalMm, Number((25.4 / linesPerInch).toFixed(6))));
}

/** The same spacing as Line Interval, as lines per inch. Editing either sets the other. */
function LinesPerInchInput({ label, lineIntervalMm, minIntervalMm = 0.01, disabled = false, onChange }: {
  label: string;
  lineIntervalMm: number;
  minIntervalMm?: number;
  disabled?: boolean;
  onChange: (lineIntervalMm: number) => void;
}) {
  return (
    <NumberInput commit="blur"
      label={label}
      value={lineIntervalToLinesPerInch(lineIntervalMm)}
      onChange={(linesPerInch) => onChange(linesPerInchToLineInterval(linesPerInch, minIntervalMm))}
      min={2.54}
      max={25.4 / minIntervalMm}
      step={1}
      disabled={disabled}
      inputWidthClassName={CORE_FIELD_WIDTH}
    />
  );
}

function buildLineIntervalPatch(entry: CutEntry, lineIntervalMm: number) {
  const normalized = lineIntervalMm > 0 ? lineIntervalMm : defaultRasterSettings().line_interval_mm;
  return {
    raster_settings: {
      ...(entry.raster_settings ?? defaultRasterSettings()),
      line_interval_mm: normalized,
      dpi: normalized > 0 ? Math.round(25.4 / normalized) : 254,
    },
  };
}

function OffsetFillModeGraphic() {
  return (
    <svg
      width="64"
      height="64"
      viewBox="0 0 64 64"
      className="shrink-0 text-bb-text"
      aria-hidden="true"
      data-testid="offset-fill-mode-graphic"
    >
      <circle cx="28" cy="28" r="20" fill="none" stroke="currentColor" strokeWidth="2" opacity="0.9" />
      <circle cx="28" cy="28" r="13" fill="none" stroke="currentColor" strokeWidth="2" opacity="0.75" />
      <circle cx="28" cy="28" r="6" fill="none" stroke="currentColor" strokeWidth="2" opacity="0.6" />
      <path
        d="M49 43c-1 4-3 7-7 10"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
      />
      <path
        d="M44 49l-2 4 5-1"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <circle cx="28" cy="28" r="2.5" fill="currentColor" />
    </svg>
  );
}

interface ModeBlockProps {
  /** The wide layout slot (`index.css` places direct children of `.bb-bottom-cut-settings`). */
  cutControl: 'advanced' | 'vector';
  title: string;
  testId: string;
  /** Leave out the Section (the wide layout lays the rows straight into its column). */
  flat?: boolean;
  children: ReactNode;
}

/**
 * A mode block of the cut settings: a Section with the mode's heading inside the
 * wrapper that carries `data-cut-control`, so the wrapper stays a direct child
 * of the wide layout's grid.
 */
/** The wide bottom dock's column for a mode block (index.css targets these). */
const CUT_CONTROL_ADVANCED = 'advanced' as const;
const CUT_CONTROL_VECTOR = 'vector' as const;

function ModeBlock({ cutControl, title, testId, flat = false, children }: ModeBlockProps) {
  return (
    <div data-cut-control={cutControl} data-testid={testId} className={flat ? 'flex flex-col gap-2' : 'min-w-0'}>
      {flat ? children : <Section title={title} className={CUT_BLOCK_SECTION_CLASS}>{children}</Section>}
    </div>
  );
}

interface SubLayerModeControlProps {
  layerId: string;
  entryId: string | null;
  className?: string;
}

export function SubLayerModeControl({ layerId, entryId, className = '' }: SubLayerModeControlProps) {
  const { t } = useTranslation();
  const layer = useProjectStore((s) => s.project?.layers.find((candidate) => candidate.id === layerId) ?? null);
  const projectObjects = useProjectStore((s) => s.project?.objects ?? []);
  const updateCutEntry = useProjectStore((s) => s.updateCutEntry);
  const entry = layer?.entries.find((candidate) => candidate.id === entryId) ?? null;

  if (!layer || !entry) return null;

  const modeOptions: Array<{ value: OperationType; label: string }> = [
    { value: OPERATION_LINE, label: t('panels.sub_layer_stack.operation_line') },
    { value: OPERATION_FILL, label: t('panels.sub_layer_stack.operation_fill') },
    { value: OPERATION_OFFSET_FILL, label: t('panels.sub_layer_stack.operation_offset_fill') },
  ];
  if (layerHasRasterObjects(layerId, projectObjects) || entry.operation === OPERATION_IMAGE) {
    modeOptions.push({ value: OPERATION_IMAGE, label: t('panels.sub_layer_stack.operation_image') });
  }

  return (
    <div className={`min-w-0 ${className}`} data-testid="sub-layer-mode-control">
      <Select
        label={t('panels.sub_layer_stack.mode')}
        value={displayModeValue(entry.operation)}
        options={modeOptions}
        onChange={(value) => {
          void updateCutEntry(
            layer.id,
            entry.id,
            buildOperationPatch(entry, value as OperationType),
          );
        }}
        selectClassName="min-w-[170px]"
      />
    </div>
  );
}

interface SubLayerStackProps {
  layerId: string;
  activeEntryId?: string | null;
  onActiveEntryChange?: (entryId: string | null) => void;
  showAirAssist?: boolean;
}

export function SubLayerStack({ layerId, activeEntryId, onActiveEntryChange, showAirAssist = true }: SubLayerStackProps) {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const layer = useProjectStore((s) => s.project?.layers.find((candidate) => candidate.id === layerId) ?? null);
  const airAssist = useMachineStore(layerAirAssist);
  const activeProfile = useMachineStore((s) =>
    (s.profiles ?? []).find((profile) => profile.id === s.activeProfileId) ?? null,
  );
  const runtimeModel = useMachineStore(s => s.connectionPreview ? null : s.runtimeControllerModel);
  const features = machineCapabilities(activeProfile, runtimeModel);
  // Laser sources belong to galvo machines. Other users see the selector only
  // in a project that already carries galvo settings.
  const showGalvoSource = useProjectStore((s) =>
    Boolean(activeProfile?.galvo) || projectUsesGalvoSettings(s.project?.layers ?? []),
  );
  const showGcodeSource = isMultiSourceGcodeProfile(activeProfile);
  const addCutEntry = useProjectStore((s) => s.addCutEntry);
  const removeCutEntry = useProjectStore((s) => s.removeCutEntry);
  const reorderCutEntry = useProjectStore((s) => s.reorderCutEntry);
  const updateCutEntry = useProjectStore((s) => s.updateCutEntry);
  const updateLayer = useProjectStore((s) => s.updateLayer);
  const resetCutEntryToDefaults = useProjectStore((s) => s.resetCutEntryToDefaults);
  const appSettings = useAppStore((s) => s.settings);
  const displayUnit = appSettings?.display_unit === DISPLAY_UNIT_INCHES ? DISPLAY_UNIT_INCHES : DISPLAY_UNIT_MM;
  const speedTimeUnit = useSpeedTimeUnit();
  const speedLabel = speedUnitLabel(displayUnit, speedTimeUnit);
  const alternateTimeUnit = speedTimeUnit === 'seconds' ? 'minutes' : 'seconds';
  const speedStep = speedStepForUnit(displayUnit, speedTimeUnit);
  const profileMaxSpeed = activeProfile?.max_speed_mm_min;
  const hasProfileSpeedLimit = profileMaxSpeed !== undefined && Number.isFinite(profileMaxSpeed) && profileMaxSpeed > 0;
  const maxSpeed = hasProfileSpeedLimit ? profileMaxSpeed : 50000;
  const minSpeed = Math.min(1, maxSpeed);
  const maxDisplaySpeed = speedInputValue(maxSpeed, displayUnit, speedTimeUnit);
  const minDisplaySpeed = speedInputValue(minSpeed, displayUnit, speedTimeUnit);
  const [expandedEntryId, setExpandedEntryId] = useState<string | null>(null);
  const tabIdBase = useId();
  const tabRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const offsetFillUnsupportedHelp = t('panels.sub_layer_stack.offset_fill_unsupported_help');
  const unsupported = t('common.machine_unsupported');
  /**
   * Raster methods in their fixed order. Grayscale and 3D Sliced show only where the
   * machine has them or the entry already uses them, then disabled with the suffix.
   */
  const rasterModeOptions = (mode: RasterMode): SelectOption[] => [
    ...(features.grayscale || mode === RASTER_MODE_GRAYSCALE
      ? [{
        value: RASTER_MODE_GRAYSCALE,
        label: t('panels.sub_layer_stack.raster_mode_grayscale'),
        disabled: !features.grayscale,
        secondary: features.grayscale ? undefined : unsupported,
      }]
      : []),
    { value: RASTER_MODE_THRESHOLD, label: t('panels.sub_layer_stack.raster_mode_threshold') },
    { value: RASTER_MODE_FLOYD_STEINBERG, label: t('panels.sub_layer_stack.raster_mode_floyd_steinberg') },
    { value: RASTER_MODE_ORDERED_DITHER, label: t('panels.sub_layer_stack.raster_mode_ordered_dither') },
    { value: RASTER_MODE_STUCKI, label: t('panels.sub_layer_stack.raster_mode_stucki') },
    { value: RASTER_MODE_JARVIS, label: t('panels.sub_layer_stack.raster_mode_jarvis') },
    { value: RASTER_MODE_SIERRA, label: t('panels.sub_layer_stack.raster_mode_sierra') },
    { value: RASTER_MODE_ATKINSON, label: t('panels.sub_layer_stack.raster_mode_atkinson') },
    { value: RASTER_MODE_HALFTONE, label: t('panels.sub_layer_stack.raster_mode_halftone') },
    { value: RASTER_MODE_NEWSPRINT, label: t('panels.sub_layer_stack.raster_mode_newsprint') },
    { value: RASTER_MODE_SKETCH, label: t('panels.sub_layer_stack.raster_mode_sketch') },
    ...(features.depthMap || mode === RASTER_MODE_DEPTH_MAP
      ? [{
        value: RASTER_MODE_DEPTH_MAP,
        label: t('panels.sub_layer_stack.raster_mode_depth_map'),
        disabled: !features.depthMap,
        secondary: features.depthMap ? undefined : unsupported,
      }]
      : []),
  ];

  const expandedId = useMemo(() => {
    if (!layer) return null;
    const entries = layer.entries ?? [];
    const requestedEntryId = activeEntryId ?? expandedEntryId;
    if (requestedEntryId && entries.some((entry) => entry.id === requestedEntryId)) {
      return requestedEntryId;
    }
    return entries[0]?.id ?? null;
  }, [activeEntryId, expandedEntryId, layer]);

  const setActiveEntry = (entryId: string | null) => {
    setExpandedEntryId(entryId);
    onActiveEntryChange?.(entryId);
  };

  if (!layer) {
    return null;
  }

  if (layer.is_tool_layer) {
    return (
      <div data-testid="tool-layer-settings-placeholder">
        <EmptyState title={t('panels.sub_layer_stack.tool_layer')} />
      </div>
    );
  }

  const entries = layer.entries;
  const sourceName = (entry: typeof entries[number]) => {
    const source = features.source(entry.galvo);
    return source ? sourceDisplayName(source, t) || t(sourceLabels[source.kind]) : entry.galvo?.source_id || t('common.unknown');
  };
  const gcodeSourceTabName = (entry: typeof entries[number]) => {
    const resolved = resolveEntryGcodeSource(activeProfile, entry.gcode_source_id);
    if (resolved.source) return formatGcodeSourceLabel(resolved.source);
    return entry.gcode_source_id || t('common.unknown');
  };
  const tabId = (index: number) => `${tabIdBase}-tab-${index}`;
  const panelId = `${tabIdBase}-panel`;
  const addEntry = () => void addCutEntry(layer.id, entries.length > 0 ? entries[entries.length - 1]?.id ?? null : null);
  const atMaxEntries = entries.length >= MAX_SUB_LAYERS;
  const addTitle = t('panels.sub_layer_stack.add_sub_layer_title');
  // A disabled button gets no mouse events, so it explains itself with a native title.
  const maxTitle = atMaxEntries ? t('panels.sub_layer_stack.max_sub_layers_title') : undefined;
  /** Tabs: Left/Right move to the previous/next sub-layer (wrapping), Home/End to the ends. */
  const onTabKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    const last = entries.length - 1;
    const next =
      event.key === 'ArrowRight' ? (index === last ? 0 : index + 1)
        : event.key === 'ArrowLeft' ? (index === 0 ? last : index - 1)
          : event.key === 'Home' ? 0
            : event.key === 'End' ? last
              : null;
    if (next === null) return;
    // Kept away from the window so arrow keys do not also nudge the selection on the canvas.
    event.preventDefault();
    event.stopPropagation();
    setActiveEntry(entries[next].id);
    tabRefs.current[next]?.focus();
  };
  // Global passes repeat the whole stack on galvo machines. Shown once there
  // is a stack to repeat, and always while the value is in effect.
  const globalPasses = layer.global_passes ?? 1;
  // A focus step lowers the focus after each round, so it lives with them.
  const focusStep = layer.focus_step_mm ?? 0;
  const showFocusStep = features.galvo && (features.focusStep || focusStep > 0);
  const showGlobalPasses = features.galvo && (entries.length > 1 || globalPasses > 1 || showFocusStep);
  const roundFocusTravel = focusStep * (globalPasses - 1);
  // A sliced depth sub-layer may lower the focus further, pass by pass.
  const focusTravel = roundFocusTravel + Math.max(0, ...entries
    .filter((entry) => entry.output_enabled !== false && entry.raster_settings?.mode === RASTER_MODE_DEPTH_MAP)
    .map((entry) => depthFocusTravelMm(entry.raster_settings)));
  const focusLength = (mm: number) => `${displayLineInterval(mm, displayUnit)} ${lengthUnitLabel(displayUnit)}`;
  return (
    <div className={orientation === 'wide' ? 'flex flex-col gap-2' : 'bb-side-stack flex min-w-0 flex-col gap-2'}>
      {entries.length > 1 && (
        <div className="text-hint text-bb-text-muted">{t('panels.sub_layer_stack.order_hint')}</div>
      )}
      {showGlobalPasses && (
        <div className="flex flex-col gap-1" data-cut-control="global-passes">
          <NumberInput commit="blur"
            label={t('panels.sub_layer_stack.global_passes')}
            value={globalPasses}
            min={1} max={MAX_GLOBAL_PASSES} step={1}
            inputWidthClassName={CORE_FIELD_WIDTH}
            testId="sub-layer-global-passes"
            onChange={(value) => void updateLayer(layer.id, {
              global_passes: Math.min(MAX_GLOBAL_PASSES, Math.max(1, Math.round(value))),
            })} />
          {globalPasses > 1 && (
            <span className="text-hint text-bb-text-muted" data-testid="sub-layer-global-passes-hint">
              {t('panels.sub_layer_stack.global_passes_hint', { total: globalPasses })}
            </span>
          )}
          {showFocusStep && (
            <>
              <NumberInput commit="blur"
                label={labelWithUnit(t('panels.sub_layer_stack.focus_step'), lengthUnitLabel(displayUnit))}
                value={displayLineInterval(focusStep, displayUnit)}
                min={0} max={displayLineInterval(MAX_FOCUS_STEP_MM, displayUnit)}
                step={lengthStep(displayUnit, 0.01, 0.0005)}
                inputWidthClassName={CORE_FIELD_WIDTH}
                testId="sub-layer-focus-step"
                onChange={(value) => void updateLayer(layer.id, {
                  focus_step_mm: value <= 0 ? 0 : lineIntervalToMm(value, displayUnit, 0.001, MAX_FOCUS_STEP_MM),
                })} />
              {focusStep > 0 && (
                <span
                  className={`text-hint ${features.focusStep && focusTravel > MAX_FOCUS_TRAVEL_MM + 1e-9
                    ? 'text-bb-warning-fg' : 'text-bb-text-muted'}`}
                  data-testid="sub-layer-focus-step-hint">
                  {!features.focusStep ? t('panels.sub_layer_stack.focus_step_unavailable_hint')
                    : globalPasses < 2 ? t('panels.sub_layer_stack.focus_step_rounds_hint')
                      : focusTravel > MAX_FOCUS_TRAVEL_MM + 1e-9
                        ? t('panels.sub_layer_stack.focus_step_too_far_hint', {
                          total: focusLength(focusTravel), limit: focusLength(MAX_FOCUS_TRAVEL_MM),
                        })
                        : t('panels.sub_layer_stack.focus_step_hint', {
                          step: focusLength(focusStep), total: focusLength(roundFocusTravel),
                        })}
                </span>
              )}
            </>
          )}
        </div>
      )}
      {entries.length > 1 && (
      <div
        role="tablist"
        aria-label={t('panels.sub_layer_stack.title')}
        className="bb-entry-tabs flex flex-wrap gap-0.5 rounded-bb-control bg-bb-track p-0.5 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]"
        data-testid="sub-layer-tabs"
      >
        {entries.map((entry, index) => {
          const selected = entry.id === expandedId;
          return (
            <button key={entry.id}
              ref={(el) => {
                tabRefs.current[index] = el;
              }}
              id={tabId(index)}
              type="button"
              role="tab"
              aria-selected={selected}
              aria-controls={selected ? panelId : undefined}
              tabIndex={selected ? 0 : -1}
              className={`h-6 whitespace-nowrap rounded-[5px] px-2 text-label transition-colors ${
                selected
                  ? 'bg-bb-raised font-semibold text-bb-text shadow-bb-raised'
                  : 'text-bb-text-muted hover:bg-bb-raised/50 hover:text-bb-text'
              }`}
              onClick={() => setActiveEntry(entry.id)}
              onKeyDown={(event) => onTabKeyDown(event, index)}
              data-testid={`sub-layer-tab-${index}`}
            >
              {index + 1}. {modeLabel(entry.operation, t)}
              {features.galvo && ` · ${sourceName(entry)}`}
              {!features.galvo && showGcodeSource && ` · ${gcodeSourceTabName(entry)}`}
            </button>
          );
        })}
      </div>
      )}
      {entries.map((entry, index) => {
        const expanded = entry.id === expandedId;
        if (!expanded) return null;
        const passes = getPasses(entry);
        const displaySpeed = speedInputValue(entry.speed_mm_min, displayUnit, speedTimeUnit);
        const fineFill = features.galvo && entry.operation === OPERATION_FILL;
        const minInterval = fineFill ? GALVO_MIN_INTERVAL_MM : 0.01;
        const lineInterval = effectiveLineIntervalMm(entry.raster_settings);
        const showsRasterSettings = entry.operation === OPERATION_IMAGE || entry.operation === OPERATION_FILL || entry.operation === OPERATION_OFFSET_FILL;
        const isOffsetFill = entry.operation === OPERATION_OFFSET_FILL;
        // A sliced depth engraving has its own pass schedule.
        const isDepthMap =
          entry.operation === OPERATION_IMAGE && entry.raster_settings?.mode === RASTER_MODE_DEPTH_MAP;
        const kerfOffset = entry.vector_settings?.kerf_offset_mm ?? 0;
        const isLineSurface = usesLineSurface(entry.operation);
        const canVector = isLineSurface || entry.operation === OPERATION_OFFSET_FILL;
        const showMinPower =
          profileUsesDspMinPower(activeProfile) ||
          (features.grayscale && entry.operation === OPERATION_IMAGE && entry.raster_settings?.mode === RASTER_MODE_GRAYSCALE);
        const entrySource = features.source(entry.galvo);
        const isBslGalvo = features.bsl;
        const numberCommit = isBslGalvo ? commitOnBlur : commitOnChange;
        const showZOffset = features.zOffset;
        const groupingMode = entry.vector_settings?.offset_fill_grouping_mode ?? GROUP_ALL_SHAPES;
        const groupingLabelId = `${tabIdBase}-grouping-${entry.id}`;
        const fillGroupingMode = entry.raster_settings?.fill_grouping_mode ?? GROUP_ALL_SHAPES;
        const fillGroupingLabelId = `${tabIdBase}-fill-grouping-${entry.id}`;
        const isPassThrough = entry.operation === OPERATION_IMAGE && Boolean(entry.raster_settings?.pass_through);
        const rasterMode = (entry.raster_settings?.mode ?? RASTER_MODE_FLOYD_STEINBERG) as RasterMode;

        return (
          <div
            key={entry.id}
            id={entries.length > 1 ? panelId : undefined}
            role={entries.length > 1 ? 'tabpanel' : undefined}
            aria-labelledby={entries.length > 1 ? tabId(index) : undefined}
            className={
              entries.length > 1
                ? `rounded-bb-panel border border-bb-border bg-bb-surface transition-opacity ${entry.output_enabled ? '' : 'opacity-55'}`
                : ''
            }
            data-testid={`sub-layer-card-${index}`}
          >
            {entries.length > 1 && (
            <div className="bb-entry-actions flex flex-wrap items-center gap-x-2 gap-y-1 px-3 py-2">
              <div className="min-w-[6rem] flex-1">
                <div className="truncate text-label font-semibold text-bb-text">
                  {index + 1} · {modeLabel(entry.operation, t)}
                </div>
                <div className="truncate text-hint text-bb-text-muted">
                  {t('panels.sub_layer_stack.summary', {
                    speed: formatSpeedForDisplay(entry.speed_mm_min, displayUnit, speedTimeUnit),
                    power: entry.power_percent,
                    passes,
                  })}
                </div>
              </div>
              <div className="flex items-center gap-px">
                <label className="mr-1.5 flex items-center gap-1.5 text-hint text-bb-text-muted">
                  {t('panels.sub_layer_stack.sub_layer_output')}
                  <ToggleSwitch
                    role="switch"
                    active={entry.output_enabled}
                    onClick={() => void updateCutEntry(layer.id, entry.id, { output_enabled: !entry.output_enabled })}
                    aria-label={t('panels.sub_layer_stack.sub_layer_output')}
                  />
                </label>
                {entries.length > 1 && (
                <>
                <IconButton
                  size="header"
                  icon={<ArrowUp size={16} />}
                  label={t('panels.layers.move_up')}
                  onClick={() => void reorderCutEntry(layer.id, entry.id, index - 1)}
                  disabled={index === 0}
                  testId={`sub-layer-up-${entry.id}`}
                />
                <IconButton
                  size="header"
                  icon={<ArrowDown size={16} />}
                  label={t('panels.layers.move_down')}
                  onClick={() => void reorderCutEntry(layer.id, entry.id, index + 1)}
                  disabled={index === entries.length - 1}
                  testId={`sub-layer-down-${entry.id}`}
                />
                </>
                )}
                <IconButton
                  size="header"
                  icon={<RotateCcw size={16} />}
                  label={t('panels.sub_layer_stack.reset_to_defaults_title')}
                  onClick={() => void resetCutEntryToDefaults(layer.id, entry.id)}
                  testId={`sub-layer-reset-${entry.id}`}
                />
                {entries.length > 1 && (
                <IconButton
                  size="header"
                  icon={<Trash2 size={16} />}
                  label={t('panels.sub_layer_stack.delete')}
                  onClick={() => void removeCutEntry(layer.id, entry.id)}
                  testId={`sub-layer-delete-${entry.id}`}
                />
                )}
              </div>
            </div>
            )}


            {expanded && (
              <div className={orientation === 'wide'
                ? `bb-bottom-cut-settings ${entries.length > 1 ? 'border-t border-bb-border px-3 py-3' : ''}`
                : entries.length > 1 ? 'bb-entry-fields flex flex-col gap-3 border-t border-bb-border px-3 py-3' : 'bb-entry-fields flex flex-col gap-3'}>
                {entries.length === 1 && (
                  <div className="flex items-center justify-end gap-2" data-cut-control="entry-output">
                    <label className="flex items-center gap-1.5 text-hint text-bb-text-muted">
                      {t('panels.sub_layer_stack.sub_layer_output')}
                      <ToggleSwitch
                        role="switch"
                        active={entry.output_enabled}
                        onClick={() => void updateCutEntry(layer.id, entry.id, { output_enabled: !entry.output_enabled })}
                        aria-label={t('panels.sub_layer_stack.sub_layer_output')}
                      />
                    </label>
                    <IconButton
                      size="header"
                      icon={<RotateCcw size={16} />}
                      label={t('panels.sub_layer_stack.reset_to_defaults_title')}
                      onClick={() => void resetCutEntryToDefaults(layer.id, entry.id)}
                      testId={`sub-layer-reset-${entry.id}`}
                    />
                  </div>
                )}
                <div data-cut-control="mode">
                  <SubLayerModeControl layerId={layer.id} entryId={entry.id} />
                </div>
                {showGalvoSource && (
                  <GalvoEntryControls
                    title={t('controller_choice.galvo_source')}
                    fieldWidthClassName={CORE_FIELD_WIDTH}
                    profile={activeProfile?.galvo}
                    bsl={isBslGalvo}
                    settings={entry.galvo}
                    wobble={usesLineSurface(entry.operation) || entry.operation === OPERATION_FILL || isDepthMap}
                    timing={features.galvoTiming}
                    waits={features.galvo && features.galvoTiming}
                    displayUnit={displayUnit}
                    speedTimeUnit={speedTimeUnit}
                    onChange={galvo => void updateCutEntry(layer.id, entry.id, { galvo })}
                  />
                )}
                {showGcodeSource && (
                  <GcodeSourceControl
                    profile={activeProfile}
                    sourceId={entry.gcode_source_id}
                    onChange={(gcode_source_id) => void updateCutEntry(layer.id, entry.id, { gcode_source_id })}
                  />
                )}
                {features.ruida && (
                  <LaserTubeControl
                    twoTubes={activeProfile?.ruida_two_tubes ?? false}
                    settings={entry.laser_tube}
                    onChange={(laser_tube) => void updateCutEntry(layer.id, entry.id, { laser_tube })}
                  />
                )}
                <div data-cut-control="speed">
                  <CommitRangeInput
                    label={t('panels.sub_layer_stack.speed_with_unit', { unit: speedLabel })}
                    value={displaySpeed}
                    onCommit={(speed) => {
                      // The displayed limit is rounded in inch/second units. Keep
                      // that endpoint exact and constrain edits in canonical units.
                      const speed_mm_min = speed >= maxDisplaySpeed
                        ? maxSpeed
                        : Math.max(minSpeed, Math.min(maxSpeed, displaySpeedToMmMin(speed, displayUnit, speedTimeUnit)));
                      return updateCutEntry(layer.id, entry.id, { speed_mm_min });
                    }}
                    min={minDisplaySpeed}
                    max={maxDisplaySpeed}
                    step={speedStep}
                    sliderStep={SLIDER_STEP_ANY}
                    inputWidthClassName={CORE_FIELD_WIDTH}
                    numberCommit={commitOnChange}
                    testId={`sub-layer-speed-slider-${entry.id}`}
                  />
                  {features.galvo && (
                    <p className="mt-1 text-right text-hint text-bb-text-muted">
                      {formatSpeedForDisplay(entry.speed_mm_min, displayUnit, alternateTimeUnit)}{' '}
                      {speedUnitLabel(displayUnit, alternateTimeUnit)}
                    </p>
                  )}
                  {hasProfileSpeedLimit && entry.speed_mm_min > maxSpeed && (
                    <p role="status" className="mt-1 text-hint text-bb-warning-fg">
                      {t('dialog.preflight.advisories.speed_limited.title')}{': '}
                      {formatSpeedForDisplay(maxSpeed, displayUnit, speedTimeUnit)}{' '}{speedLabel}
                    </p>
                  )}
                </div>
                <div data-cut-control="power" className={features.hardwareSetPower ? 'opacity-60' : undefined}>
                  <CommitRangeInput
                    label={t('panels.sub_layer_stack.power_percent')}
                    value={entry.power_percent}
                    onCommit={(power_percent) =>
                      updateCutEntry(layer.id, entry.id, {
                        power_percent,
                        ...(showMinPower && entry.power_min_percent > power_percent
                          ? { power_min_percent: power_percent }
                          : {}),
                      })
                    }
                    min={0}
                    max={100}
                    step={features.powerStep(entry.galvo)}
                    disabled={features.hardwareSetPower}
                    inputWidthClassName={CORE_FIELD_WIDTH}
                    numberCommit={numberCommit}
                    testId={`sub-layer-power-slider-${entry.id}`}
                  />
                  {features.hardwareSetPower && (
                    <div
                      role="note"
                      data-testid="hardware-panel-power-badge"
                      className="mt-1 inline-flex items-center rounded-bb-control border border-bb-border bg-bb-track px-2 py-0.5 text-hint font-medium text-bb-text-soft"
                    >
                      {t('panels.sub_layer_stack.set_power_on_machine_panel')}
                    </div>
                  )}
                </div>
                {features.layerPowerMode && (
                  <div data-cut-control="advanced">
                    <Select
                      label={t('panels.sub_layer_stack.power_mode')}
                      testId={`sub-layer-power-mode-${entry.id}`}
                      value={entry.power_mode ?? POWER_MODE_INHERIT}
                      options={[
                        { value: POWER_MODE_INHERIT, label: t('panels.sub_layer_stack.power_mode_inherit') },
                        { value: POWER_MODE_DYNAMIC_M4, label: t('panels.sub_layer_stack.power_mode_dynamic_m4') },
                        { value: POWER_MODE_CONSTANT_M3, label: t('panels.sub_layer_stack.power_mode_constant_m3') },
                      ]}
                      onChange={(value) =>
                        void updateCutEntry(layer.id, entry.id, {
                          power_mode: value === POWER_MODE_INHERIT ? null : (value as LayerPowerMode),
                        })
                      }
                      selectClassName="min-w-[170px]"
                    />
                  </div>
                )}
                {showMinPower && (
                  <div data-cut-control="advanced" className="flex items-center gap-1.5">
                    <div className="min-w-0 flex-1">
                      <NumberInput commit="blur"
                        label={t('panels.sub_layer_stack.min_power_percent')}
                        value={Math.min(entry.power_min_percent, entry.power_percent)}
                        onChange={(power_min_percent) =>
                          void updateCutEntry(layer.id, entry.id, {
                            power_min_percent: Math.max(0, Math.min(power_min_percent, entry.power_percent)),
                          })
                        }
                        min={0}
                        max={entry.power_percent}
                        step={1}
                        inputWidthClassName={CORE_FIELD_WIDTH}
                        testId={`sub-layer-min-power-${entry.id}`}
                      />
                    </div>
                    <Tooltip label={t('panels.sub_layer_stack.min_power_start_speed_tooltip')}>
                      <Button
                        tone="quiet"
                        aria-label={t('panels.sub_layer_stack.min_power_start_speed_tooltip')}
                        data-testid={`sub-layer-min-power-tooltip-${entry.id}`}
                        className="h-6 w-6 shrink-0 !px-0"
                      >
                        <Info size={14} aria-hidden />
                      </Button>
                    </Tooltip>
                  </div>
                )}
                {features.ruida && activeProfile?.ruida_two_tubes && (
                  <SecondTubePowerFields
                    entry={entry}
                    step={features.powerStep(entry.galvo)}
                    fieldWidthClassName={CORE_FIELD_WIDTH}
                    onChange={(laser_tube) => updateCutEntry(layer.id, entry.id, { laser_tube })}
                  />
                )}
                {!isDepthMap && (
                <div data-cut-control="passes">
                  <CommitRangeInput
                    label={t('panels.sub_layer_stack.passes')}
                    value={passes}
                    onCommit={(nextPasses) =>
                      updateCutEntry(layer.id, entry.id, buildPassesPatch(entry, nextPasses))
                    }
                    min={1}
                    max={MAX_PASSES}
                    step={1}
                    inputWidthClassName={CORE_FIELD_WIDTH}
                    numberCommit={commitOnChange}
                    testId={`sub-layer-passes-slider-${entry.id}`}
                  />
                </div>
                )}
                {showAirAssist && airAssist === 'toggle' && (
                <div className="flex min-h-bb-control items-center justify-between text-label" data-cut-control="air-assist">
                  <span className="text-bb-text-soft">{t('panels.sub_layer_stack.air_assist')}</span>
                  <IconToggleButton
                    active={entry.air_assist}
                    label={t('panels.sub_layer_stack.air_assist')}
                    icon={<Wind size={16} />}
                    onClick={() => void updateCutEntry(layer.id, entry.id, { air_assist: !entry.air_assist })}
                    testId={`sub-layer-air-assist-${entry.id}`}
                  />
                </div>
                )}
                {airAssist === 'clear' && entry.air_assist && (
                  <Button
                    tone="quiet"
                    className="self-start"
                    onClick={() => void updateCutEntry(layer.id, entry.id, { air_assist: false })}
                  >
                    {t('common.disable')} {t('panels.sub_layer_stack.air_assist')}
                  </Button>
                )}
                {showZOffset && (
                  <div data-cut-control="advanced" className="flex flex-col gap-1.5">
                    <NumberInput commit="blur"
                      label={labelWithUnit(isBslGalvo
                        ? t('panels.sub_layer_stack.simulated_z_offset')
                        : t('panels.sub_layer_stack.z_offset_mm'), lengthUnitLabel(displayUnit))}
                      value={roundDisplayLength(mmToDisplay(entry.z_offset_mm, displayUnit), displayUnit)}
                      onChange={(v) => void updateCutEntry(layer.id, entry.id, { z_offset_mm: displayToMm(v, displayUnit) })}
                      min={mmToDisplay(-100, displayUnit)}
                      max={mmToDisplay(100, displayUnit)}
                      step={lengthStep(displayUnit, 0.1, 0.005)}
                      inputWidthClassName={CORE_FIELD_WIDTH}
                    />
                    {!isBslGalvo && passes > 1 && (
                      <>
                        <NumberInput commit="blur"
                          label={labelWithUnit(
                            t('panels.sub_layer_stack.z_step_per_pass_mm'),
                            lengthUnitLabel(displayUnit),
                          )}
                          value={roundDisplayLength(
                            mmToDisplay(entry.z_step_per_pass_mm ?? 0, displayUnit),
                            displayUnit,
                          )}
                          onChange={(v) =>
                            void updateCutEntry(layer.id, entry.id, {
                              z_step_per_pass_mm: displayToMm(v, displayUnit),
                            })
                          }
                          min={mmToDisplay(-50, displayUnit)}
                          max={mmToDisplay(50, displayUnit)}
                          step={lengthStep(displayUnit, 0.1, 0.005)}
                          inputWidthClassName={CORE_FIELD_WIDTH}
                          testId={`sub-layer-z-step-${entry.id}`}
                        />
                        {Math.abs(entry.z_step_per_pass_mm ?? 0) > 1e-9 && (
                          <span
                            className="text-hint text-bb-text-muted"
                            data-testid={`sub-layer-z-step-hint-${entry.id}`}
                          >
                            {t('panels.sub_layer_stack.z_step_per_pass_hint', {
                              total: `${roundDisplayLength(
                                mmToDisplay((entry.z_step_per_pass_mm ?? 0) * (passes - 1), displayUnit),
                                displayUnit,
                              )} ${lengthUnitLabel(displayUnit)}`,
                              passes,
                            })}
                          </span>
                        )}
                      </>
                    )}
                  </div>
                )}

                {showsRasterSettings && !isOffsetFill && (
                  <ModeBlock cutControl={CUT_CONTROL_ADVANCED} title={t('panels.sub_layer_stack.raster')} testId={`raster-settings-${entry.id}`}>
                    {entry.operation === OPERATION_IMAGE && (
                      <>
                        <Select
                          label={t('panels.sub_layer_stack.mode')}
                          value={rasterMode}
                          options={rasterModeOptions(rasterMode)}
                          disabled={isPassThrough}
                          onChange={(value) => {
                            void updateCutEntry(layer.id, entry.id, {
                              raster_settings: {
                                ...(entry.raster_settings ?? defaultRasterSettings()),
                                mode: value as RasterMode,
                                // Start a new gantry stack with a short schedule.
                                ...(value === RASTER_MODE_DEPTH_MAP && !features.galvo &&
                                  entry.raster_settings?.depth_layers == null &&
                                  !entry.raster_settings?.depth_cleanup && !entry.raster_settings?.depth_start_layer &&
                                  { depth_layers: 4 }),
                              },
                            });
                          }}
                          selectClassName="min-w-[170px]"
                        />
                        {!isDepthMap && (
                          <Toggle
                            label={t('panels.sub_layer_stack.pass_through')}
                            checked={isPassThrough}
                            onChange={(pass_through) =>
                              void updateCutEntry(layer.id, entry.id, {
                                raster_settings: {
                                  ...(entry.raster_settings ?? defaultRasterSettings()),
                                  pass_through,
                                },
                              })
                            }
                          />
                        )}
                        {isPassThrough && (
                          <span
                            className="text-hint text-bb-text-muted"
                            data-testid={`pass-through-notice-${entry.id}`}
                          >
                            {t('panels.raster_properties.pass_through_notice')}
                          </span>
                        )}
                      </>
                    )}
                    {isDepthMap && (
                      <div data-testid={`depth-map-settings-${entry.id}`}>
                        <Section title={t('panels.sub_layer_stack.raster_mode_depth_map')} className={CUT_BLOCK_SECTION_CLASS}>
                          <DepthMapFields
                            settings={entry.raster_settings ?? defaultRasterSettings()}
                            source={entrySource}
                            numericWidth={numericMopaWidth(activeProfile?.galvo, entrySource)
                              ? { layerFrequency: entry.galvo?.frequency_khz, layerWidth: entry.galvo?.pulse_width_ns } : undefined}
                            gantry={features.galvo ? undefined : {
                              speed_mm_min: entry.speed_mm_min,
                              line_interval_mm: lineInterval,
                              power_percent: entry.power_percent,
                            }}
                            displayUnit={displayUnit}
                            speedTimeUnit={speedTimeUnit}
                            fieldWidthClassName={CORE_FIELD_WIDTH}
                            focus={features.galvo
                              ? { available: features.focusStep, roundTravelMm: roundFocusTravel }
                              : undefined}
                            onChange={(raster_settings) =>
                              void updateCutEntry(layer.id, entry.id, { raster_settings })
                            }
                          />
                        </Section>
                      </div>
                    )}
                    <NumberInput commit="blur"
                      label={labelWithUnit(t('panels.sub_layer_stack.line_interval_mm'), lengthUnitLabel(displayUnit))}
                      value={displayLineInterval(lineInterval, displayUnit)}
                      onChange={(v) =>
                        void updateCutEntry(
                          layer.id,
                          entry.id,
                          buildLineIntervalPatch(entry, lineIntervalToMm(v, displayUnit, minInterval)),
                        )
                      }
                      min={displayLineInterval(minInterval, displayUnit)}
                      max={displayLineInterval(10, displayUnit)}
                      step={fineFill ? lengthStep(displayUnit, 0.0001, 0.000004) : lengthStep(displayUnit, 0.001, 0.00004)}
                      disabled={isPassThrough}
                      inputWidthClassName={CORE_FIELD_WIDTH}
                    />
                    <LinesPerInchInput
                      label={t(entry.operation === OPERATION_IMAGE
                        ? 'dialog.adjust_image.dpi'
                        : 'panels.sub_layer_stack.lines_per_inch')}
                      lineIntervalMm={lineInterval}
                      minIntervalMm={minInterval}
                      disabled={isPassThrough}
                      onChange={(mm) => void updateCutEntry(layer.id, entry.id, buildLineIntervalPatch(entry, mm))}
                    />
                    <NumberInput commit="blur"
                      label={t('panels.sub_layer_stack.scan_angle_degrees_symbol')}
                      value={entry.raster_settings?.scan_angle ?? 0}
                      onChange={(scan_angle) =>
                        void updateCutEntry(layer.id, entry.id, {
                          raster_settings: {
                            ...(entry.raster_settings ?? defaultRasterSettings()),
                            scan_angle,
                          },
                        })
                      }
                      min={0}
                      max={360}
                      step={1}
                      inputWidthClassName={CORE_FIELD_WIDTH}
                    />
                    {entry.operation === OPERATION_FILL && (
                      <FillAngles raster={entry.raster_settings ?? defaultRasterSettings()}
                        fieldWidthClassName={CORE_FIELD_WIDTH}
                        rounds={features.galvo && !isDepthMap ? globalPasses : undefined}
                        onChange={raster_settings => void updateCutEntry(layer.id, entry.id, { raster_settings })} />
                    )}
                    {features.overscan && (!isDepthMap || features.depthMap) && (
                    <NumberInput commit="blur"
                      label={labelWithUnit(t('panels.sub_layer_stack.overscan_mm'), lengthUnitLabel(displayUnit))}
                      value={roundDisplayLength(mmToDisplay(entry.raster_settings?.overscan_mm ?? 0, displayUnit), displayUnit)}
                      onChange={(v) =>
                        void updateCutEntry(layer.id, entry.id, {
                          raster_settings: {
                            ...(entry.raster_settings ?? defaultRasterSettings()),
                            overscan_mm: displayToMm(v, displayUnit),
                          },
                        })
                      }
                      min={0}
                      max={mmToDisplay(20, displayUnit)}
                      step={lengthStep(displayUnit, 0.1, 0.005)}
                      inputWidthClassName={CORE_FIELD_WIDTH}
                    />
                    )}
                    {entry.operation === OPERATION_IMAGE && (
                    <NumberInput commit="blur"
                      label={labelWithUnit(t('panels.sub_layer_stack.dot_width_correction'), lengthUnitLabel(displayUnit))}
                      // A beam spot is a few hundredths of a millimetre, so
                      // this shows the finer decimals Line Interval does.
                      value={displayLineInterval(entry.raster_settings?.dot_width_correction_mm ?? 0, displayUnit)}
                      onChange={(v) =>
                        void updateCutEntry(layer.id, entry.id, {
                          raster_settings: {
                            ...(entry.raster_settings ?? defaultRasterSettings()),
                            dot_width_correction_mm: lineIntervalToMm(v, displayUnit, 0, MAX_DOT_WIDTH_CORRECTION_MM),
                          },
                        })
                      }
                      min={0}
                      max={displayLineInterval(MAX_DOT_WIDTH_CORRECTION_MM, displayUnit)}
                      step={lengthStep(displayUnit, 0.005, 0.0002)}
                      inputWidthClassName={CORE_FIELD_WIDTH}
                    />
                    )}
                    {features.rasterRamp &&
                      entry.operation === OPERATION_IMAGE &&
                      rasterMode === RASTER_MODE_THRESHOLD &&
                      !(entry.raster_settings?.pass_through) && (
                    <NumberInput commit="blur"
                      label={labelWithUnit(t('panels.sub_layer_stack.ramp_length'), lengthUnitLabel(displayUnit))}
                      value={roundDisplayLength(mmToDisplay(entry.raster_settings?.ramp_length_mm ?? 0, displayUnit), displayUnit)}
                      onChange={(v) =>
                        void updateCutEntry(layer.id, entry.id, {
                          raster_settings: {
                            ...(entry.raster_settings ?? defaultRasterSettings()),
                            ramp_length_mm: Math.max(0, displayToMm(v, displayUnit)),
                          },
                        })
                      }
                      min={0}
                      max={mmToDisplay(10, displayUnit)}
                      step={lengthStep(displayUnit, 0.1, 0.005)}
                      inputWidthClassName={CORE_FIELD_WIDTH}
                    />
                    )}
                    <Toggle
                      label={t('panels.sub_layer_stack.bidirectional')}
                      checked={entry.raster_settings?.bidirectional ?? true}
                      onChange={(bidirectional) =>
                        void updateCutEntry(layer.id, entry.id, {
                          raster_settings: {
                            ...(entry.raster_settings ?? defaultRasterSettings()),
                            bidirectional,
                          },
                        })
                      }
                    />
                    {entry.operation === OPERATION_FILL && (
                      <div className="flex flex-col gap-1.5" data-testid={`fill-grouping-${entry.id}`}>
                        <div id={fillGroupingLabelId} className="text-label text-bb-text-soft">
                          {t('panels.sub_layer_stack.grouping')}
                        </div>
                        <div role="radiogroup" aria-labelledby={fillGroupingLabelId} className="flex flex-col gap-1.5">
                          {GROUPING_OPTIONS.map((option) => (
                            <label key={option.value} className="flex items-center gap-2 text-label text-bb-text">
                              <input type="radio"
                                name={`fill-grouping-${entry.id}`}
                                value={option.value}
                                checked={fillGroupingMode === option.value}
                                onChange={(event) =>
                                  void updateCutEntry(layer.id, entry.id, {
                                    raster_settings: {
                                      ...(entry.raster_settings ?? defaultRasterSettings()),
                                      fill_grouping_mode: event.target.value as FillGroupingMode,
                                    },
                                  })
                                }
                                className="m-0 accent-bb-accent"
                              />
                              <span>{t(option.labelKey)}</span>
                            </label>
                          ))}
                        </div>
                      </div>
                    )}
                  </ModeBlock>
                )}

                {isOffsetFill && (
                  <ModeBlock cutControl={CUT_CONTROL_ADVANCED} title={t('panels.sub_layer_stack.operation_offset_fill')} testId={`offset-fill-settings-${entry.id}`}>
                    <div className="flex items-start gap-3">
                      <OffsetFillModeGraphic />
                      <div className="flex min-w-0 flex-1 flex-col gap-[7px]">
                        <NumberInput commit="blur"
                          label={labelWithUnit(t('panels.sub_layer_stack.line_interval_mm'), lengthUnitLabel(displayUnit))}
                          value={displayLineInterval(lineInterval, displayUnit)}
                          onChange={(v) =>
                            void updateCutEntry(
                              layer.id,
                              entry.id,
                              buildLineIntervalPatch(entry, lineIntervalToMm(v, displayUnit)),
                            )
                          }
                          min={displayLineInterval(0.01, displayUnit)}
                          max={displayLineInterval(10, displayUnit)}
                          step={lengthStep(displayUnit, 0.001, 0.00004)}
                          inputWidthClassName={CORE_FIELD_WIDTH}
                        />
                        <LinesPerInchInput
                          label={t('panels.sub_layer_stack.lines_per_inch')}
                          lineIntervalMm={lineInterval}
                          onChange={(mm) => void updateCutEntry(layer.id, entry.id, buildLineIntervalPatch(entry, mm))}
                        />
                      </div>
                    </div>
                    <div className="flex flex-col gap-1.5">
                      <div id={groupingLabelId} className="text-label text-bb-text-soft">{t('panels.sub_layer_stack.grouping')}</div>
                      <div role="radiogroup" aria-labelledby={groupingLabelId} className="flex flex-col gap-1.5">
                        {GROUPING_OPTIONS.map((option) => (
                          <label key={option.value} className="flex items-center gap-2 text-label text-bb-text">
                            <input type="radio"
                              name={`offset-fill-grouping-${entry.id}`}
                              value={option.value}
                              checked={groupingMode === option.value}
                              onChange={(event) =>
                                void updateCutEntry(layer.id, entry.id, {
                                  vector_settings: {
                                    ...(entry.vector_settings ?? defaultVectorSettings()),
                                    offset_fill_grouping_mode:
                                      event.target.value as OffsetFillGroupingMode,
                                  },
                                })
                              }
                              className="m-0 accent-bb-accent"
                            />
                            <span>{t(option.labelKey)}</span>
                          </label>
                        ))}
                      </div>
                    </div>
                    <div className="grid grid-cols-1 gap-x-3 gap-y-[7px] sm:grid-cols-2">
                      <div title={offsetFillUnsupportedHelp}>
                        <Toggle
                          label={t('panels.sub_layer_stack.bidirectional_fill')}
                          checked={false}
                          onChange={() => {}}
                          disabled
                        />
                      </div>
                      <div title={offsetFillUnsupportedHelp}>
                        <Toggle
                          label={t('panels.sub_layer_stack.cross_hatch')}
                          checked={false}
                          onChange={() => {}}
                          disabled
                        />
                      </div>
                      <div title={offsetFillUnsupportedHelp} className="sm:col-span-2">
                        <NumberInput commit="blur"
                          label={t('panels.sub_layer_stack.scan_angle_deg')}
                          value={0}
                          onChange={() => {}}
                          min={0}
                          max={360}
                          step={1}
                          disabled
                          inputWidthClassName={CORE_FIELD_WIDTH}
                        />
                      </div>
                    </div>
                  </ModeBlock>
                )}

                {canVector && (
                  <ModeBlock
                    cutControl={CUT_CONTROL_VECTOR}
                    title={t('panels.sub_layer_stack.vector')}
                    testId={`vector-settings-${entry.id}`}
                    // The wide layout places the vector rows straight into its two-row column.
                    flat={orientation === 'wide'}
                  >
                    {isLineSurface && !features.perforation && entry.vector_settings?.perforation_enabled && (
                      <Button tone="caution" wrap className="self-start"
                        onClick={() => void updateCutEntry(layer.id, entry.id, {
                          vector_settings: { ...(entry.vector_settings ?? defaultVectorSettings()), perforation_enabled: false },
                        })}>
                        {t('common.disable')} {t('panels.sub_layer_stack.perforation')} · {t('common.machine_unsupported')}
                      </Button>
                    )}
                    {isLineSurface && !features.dotMode && entry.vector_settings?.dot_mode_enabled && (
                      <Button tone="caution" wrap className="self-start"
                        onClick={() => void updateCutEntry(layer.id, entry.id, {
                          vector_settings: { ...(entry.vector_settings ?? defaultVectorSettings()), dot_mode_enabled: false },
                        })}>
                        {t('common.disable')} {t('panels.sub_layer_stack.dot_mode')} · {t('common.machine_unsupported')}
                      </Button>
                    )}
                    {isLineSurface && features.perforation && (
                      <PerforationFields
                        settings={entry.vector_settings ?? defaultVectorSettings()}
                        speedMmMin={entry.speed_mm_min}
                        displayUnit={displayUnit}
                        onChange={(vector_settings) => void updateCutEntry(layer.id, entry.id, { vector_settings })}
                      />
                    )}
                    <NumberInput commit="blur"
                      label={labelWithUnit(t('panels.sub_layer_stack.kerf_offset_mm'), lengthUnitLabel(displayUnit))}
                      value={roundDisplayLength(mmToDisplay(entry.vector_settings?.kerf_offset_mm ?? 0, displayUnit), displayUnit)}
                      onChange={(v) =>
                        void updateCutEntry(layer.id, entry.id, {
                          vector_settings: {
                            ...(entry.vector_settings ?? defaultVectorSettings()),
                            kerf_offset_mm: displayToMm(v, displayUnit),
                          },
                        })
                      }
                      min={mmToDisplay(-5, displayUnit)}
                      max={mmToDisplay(5, displayUnit)}
                      step={lengthStep(displayUnit, 0.01, 0.001)}
                      inputWidthClassName={CORE_FIELD_WIDTH}
                    />
                    {isLineSurface && kerfOffset !== 0 && (
                      <Select label={t('workshop.side')} value={kerfOffset > 0 ? '1' : '-1'}
                        options={[{ value: '1', label: t('workshop.outside') }, { value: '-1', label: t('workshop.inside') }]}
                        onChange={side => void updateCutEntry(layer.id, entry.id, {
                          vector_settings: { ...(entry.vector_settings ?? defaultVectorSettings()),
                            kerf_offset_mm: Math.abs(kerfOffset) * (side === '1' ? 1 : -1) },
                        })} />
                    )}
                    {isLineSurface && (
                      <>
                        <OvercutField
                          settings={entry.vector_settings ?? defaultVectorSettings()}
                          displayUnit={displayUnit}
                          fieldWidthClassName={CORE_FIELD_WIDTH}
                          onChange={(vector_settings) => void updateCutEntry(layer.id, entry.id, { vector_settings })}
                        />
                        <CutQualityFields
                          settings={entry.vector_settings ?? defaultVectorSettings()}
                          displayUnit={displayUnit}
                          showCutThrough={features.cutThrough}
                          showDotMode={features.dotMode}
                          fieldWidthClassName={CORE_FIELD_WIDTH}
                          onChange={(vector_settings) => void updateCutEntry(layer.id, entry.id, { vector_settings })}
                        />
                      </>
                    )}
                    {entry.operation === OPERATION_OFFSET_FILL && (
                      <>
                        <NumberInput commit="blur"
                          label={labelWithUnit(t('panels.sub_layer_stack.offset_overlap_mm'), lengthUnitLabel(displayUnit))}
                          value={roundDisplayLength(mmToDisplay(entry.vector_settings?.offset_overlap_mm ?? 0, displayUnit), displayUnit)}
                          onChange={(v) =>
                            void updateCutEntry(layer.id, entry.id, {
                              vector_settings: {
                                ...(entry.vector_settings ?? defaultVectorSettings()),
                                offset_overlap_mm: displayToMm(v, displayUnit),
                              },
                            })
                          }
                          min={0}
                          max={mmToDisplay(10, displayUnit)}
                          step={lengthStep(displayUnit, 0.01, 0.001)}
                          inputWidthClassName={CORE_FIELD_WIDTH}
                        />
                        <Toggle
                          label={t('panels.sub_layer_stack.offset_outward')}
                          checked={entry.vector_settings?.offset_outward ?? false}
                          onChange={(offset_outward) =>
                            void updateCutEntry(layer.id, entry.id, {
                              vector_settings: {
                                ...(entry.vector_settings ?? defaultVectorSettings()),
                                offset_outward,
                              },
                            })
                          }
                        />
                      </>
                    )}
                  </ModeBlock>
                )}
                {orientation === 'wide' && (
                  <Tooltip label={addTitle}>
                    <button type="button"
                      className="bb-bottom-sub-layer-button"
                      onClick={addEntry}
                      disabled={atMaxEntries}
                      aria-label={addTitle}
                      title={maxTitle}
                      data-testid="add-sub-layer"
                      data-cut-control="add-sub-layer"
                    >
                      <Plus size={16} aria-hidden />
                      <span>{t('panels.sub_layer_stack.sub_layer')}</span>
                    </button>
                  </Tooltip>
                )}
              </div>
            )}
          </div>
        );
      })}

      {orientation !== 'wide' && (
        <Tooltip label={addTitle}>
          <Button
            icon={<Plus size={16} aria-hidden />}
            className="self-start"
            onClick={addEntry}
            disabled={atMaxEntries}
            aria-label={addTitle}
            title={maxTitle}
            data-testid="add-sub-layer"
          >
            {t('panels.sub_layer_stack.sub_layer')}
          </Button>
        </Tooltip>
      )}
    </div>
  );
}
