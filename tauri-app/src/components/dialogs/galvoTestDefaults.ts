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
  return settings?.source_id
    ? galvo.sources.find((source) => source.id === settings.source_id)
    : galvo.sources[0];
}

/** Whether a side of the grid can vary this setting on the chosen source. */
export function axisParamAvailable(
  param: MaterialTestAxisParam,
  source: GalvoProfileSource | undefined,
): boolean {
  if (param === 'frequency') return !!source;
  if (param === 'pulse_width') return (source?.pulse_widths_ns?.length ?? 0) > 0;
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

/**
 * Fit saved Material Test settings to the active machine. A galvo profile
 * whose test was never set up starts from galvo speeds. A side the machine
 * cannot vary becomes Speed.
 */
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
  const fit = (axis: MaterialTestAxis): MaterialTestAxis =>
    axisParamAvailable(axis.param, source)
      ? axis
      : { ...axis, param: 'speed', ...axisRangeFor('speed', !!galvo, source) };
  const x_axis = fit(next.x_axis);
  const y_axis = fit(next.y_axis);
  return x_axis === next.x_axis && y_axis === next.y_axis ? next : { ...next, x_axis, y_axis };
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
