import { jobSource, numericMopaWidth } from '../../utils/galvoSource';
import {
  DEFAULT_INTERVAL_TEST_SETTINGS,
  DEFAULT_MATERIAL_TEST_SETTINGS,
  type GalvoProfileSettings,
  type GalvoProfileSource,
  type IntervalTestSettings,
  type MaterialTestAxis,
  type MaterialTestAxisParam,
  type MaterialTestSettings,
} from '../../types/machine';
import type { GalvoEntrySettings } from '../../types/project';

// Starting values for a galvo laser, in mm/min: 500 to 3000 mm/s for the
// squares and 1000 mm/s for labels and border. A gantry's 300 to 3000 mm/min
// would crawl across a galvo field.
const GALVO_SPEED_MIN = 30_000;
const GALVO_SPEED_MAX = 180_000;
const GALVO_LABEL_SPEED = 60_000;
const GALVO_LABEL_POWER = 30;

/** The source a test marks with: the one its settings name, or the profile's first. */
export function galvoTestSource(
  galvo: GalvoProfileSettings | null | undefined,
  settings: GalvoEntrySettings | null | undefined,
): GalvoProfileSource | undefined {
  if (!galvo) return undefined;
  return jobSource(settings?.source_id
    ? galvo.sources.find((source) => source.id === settings.source_id)
    : galvo.sources[0]);
}

/** Whether a side of the grid can vary this setting on the chosen source. */
export function axisParamAvailable(
  param: MaterialTestAxisParam,
  source: GalvoProfileSource | undefined,
): boolean {
  if (param === 'frequency') return !!source && (source.frequency_khz_min ?? 20) < (source.frequency_khz_max ?? 100);
  if (param === 'pulse_width') return new Set(source?.pulse_widths_ns).size > 1;
  return true;
}

/** A sensible range for a side that was just switched to another setting. */
export function axisRangeFor(
  param: MaterialTestAxisParam,
  galvo: boolean,
  source: GalvoProfileSource | undefined,
): Pick<MaterialTestAxis, 'min' | 'max'> {
  switch (param) {
    case 'speed':
      return galvo ? { min: GALVO_SPEED_MIN, max: GALVO_SPEED_MAX } : { min: 300, max: 3000 };
    case 'power':
      return { min: 10, max: 100 };
    case 'interval':
      return { min: 0.05, max: 0.3 };
    case 'passes':
      return { min: 1, max: 5 };
    case 'frequency':
      return { min: source?.frequency_khz_min ?? 20, max: source?.frequency_khz_max ?? 100 };
    case 'pulse_width': {
      const widths = source?.pulse_widths_ns ?? [];
      return widths.length
        ? { min: Math.min(...widths), max: Math.max(...widths) }
        : { min: 1, max: 1 };
    }
  }
}

function isGantryDefaultAxes(settings: MaterialTestSettings): boolean {
  const { x_axis: x, y_axis: y } = DEFAULT_MATERIAL_TEST_SETTINGS;
  const same = (a: MaterialTestAxis, b: MaterialTestAxis) =>
    a.param === b.param && a.min === b.min && a.max === b.max;
  return same(settings.x_axis, x) && same(settings.y_axis, y) && !settings.sample_entry.galvo;
}

export function usesRaster(operation: MaterialTestSettings['sample_entry']['operation']): boolean {
  return operation === 'fill' || operation === 'image' || operation === 'offset_fill';
}

export function pulseWidths(source?: GalvoProfileSource): number[] {
  return [...new Set(source?.pulse_widths_ns)].sort((a, b) => a - b);
}

export function fitPulseAxis(axis: MaterialTestAxis, source?: GalvoProfileSource, galvo?: GalvoProfileSettings | null): MaterialTestAxis {
  if (axis.param !== 'pulse_width') return axis;
  if (numericMopaWidth(galvo, source)) {
    if (![axis.min, axis.max].every(v => Number.isInteger(v) && v >= 1 && v <= 65535)) return axis;
    const steps = Math.abs(axis.max - axis.min) + 1;
    return { ...axis, count: Math.min(axis.count, steps) };
  }
  const widths = pulseWidths(source);
  const min = widths.includes(axis.min) ? axis.min : widths[0];
  const max = widths.includes(axis.max) ? axis.max : widths[widths.length - 1];
  const steps = Math.abs(widths.indexOf(min) - widths.indexOf(max)) + 1;
  return { ...axis, min, max, count: Math.min(steps, axis.count) };
}

/** Preserve supported axes and give every replacement a range in its own units. */
export function fitMaterialSettingsToMachine(
  settings: MaterialTestSettings,
  galvo: GalvoProfileSettings | null | undefined,
): MaterialTestSettings {
  let next = settings;
  if (galvo && isGantryDefaultAxes(settings)) {
    next = {
      ...settings,
      y_axis: { ...settings.y_axis, min: GALVO_SPEED_MIN, max: GALVO_SPEED_MAX },
      sample_entry: { ...settings.sample_entry, speed_mm_min: GALVO_LABEL_SPEED },
      text_entry: {
        ...settings.text_entry,
        speed_mm_min: GALVO_LABEL_SPEED,
        power_percent: GALVO_LABEL_POWER,
      },
      border_entry: {
        ...settings.border_entry,
        speed_mm_min: GALVO_LABEL_SPEED,
        power_percent: GALVO_LABEL_POWER,
      },
    };
  }
  const source = galvoTestSource(galvo, next.sample_entry.galvo);
  const fit = (axis: MaterialTestAxis, other: MaterialTestAxisParam): MaterialTestAxis => {
    if (axis.param === other || !axisParamAvailable(axis.param, source) ||
        (axis.param === 'interval' && !usesRaster(next.sample_entry.operation))) {
      const param = other === 'speed' ? 'power' : 'speed';
      return { ...axis, param, ...axisRangeFor(param, !!galvo, source) };
    }
    if (axis.param === 'frequency' && source) {
      const clamp = (v: number) => Math.min(source.frequency_khz_max ?? 100, Math.max(source.frequency_khz_min ?? 20, v));
      return { ...axis, min: clamp(axis.min), max: clamp(axis.max) };
    }
    return fitPulseAxis(axis, source, galvo);
  };
  // Older recipes could store an interval as the second speed range.
  // Reset both ranges when we cannot tell which one had the original units.
  if (next.x_axis.param === 'speed' && next.y_axis.param === 'speed') {
    next = { ...next, y_axis: { ...next.y_axis, ...axisRangeFor('speed', !!galvo, source) } };
  }
  const x_axis = fit(next.x_axis, next.y_axis.param);
  const y_axis = fit(next.y_axis, x_axis.param);
  return { ...next, x_axis, y_axis };
}

/** A galvo profile whose Interval Test was never set up starts from galvo speeds. */
export function fitIntervalSettingsToMachine(
  settings: IntervalTestSettings,
  galvo: GalvoProfileSettings | null | undefined,
): IntervalTestSettings {
  const defaults = DEFAULT_INTERVAL_TEST_SETTINGS;
  if (
    galvo &&
    !settings.galvo &&
    settings.speed_mm_min === defaults.speed_mm_min &&
    settings.power_percent === defaults.power_percent
  ) {
    return { ...settings, speed_mm_min: GALVO_LABEL_SPEED, power_percent: GALVO_LABEL_POWER };
  }
  return settings;
}
