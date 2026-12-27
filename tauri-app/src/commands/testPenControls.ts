import type { GalvoProfileSettings } from '../types/machine';
import type { GalvoEntrySettings } from '../types/project';
import { acceptsPulseWidth, jobSource, numericMopaWidth } from '../utils/galvoSource';
import { draftControls, inRange, type DialogControls } from './dialogControl';

/** Use the same profile limits as the visible galvo source, frequency and pulse controls. */
export function testPenControls(
  controls: DialogControls, profile: GalvoProfileSettings | null | undefined,
  settings: GalvoEntrySettings | null | undefined, update: (pen: GalvoEntrySettings) => void,
): DialogControls {
  if (!profile?.sources.length) return controls;
  const sourceId = settings?.source_id ?? profile.sources[0].id;
  const sourceFor = (id: string) => jobSource(profile.sources.find(s => s.id === id));
  const source = sourceFor(sourceId);
  const widths = source?.pulse_widths_ns ?? [];
  const numeric = numericMopaWidth(profile, source);
  const pen = draftControls({
    source_id: sourceId, frequency_khz: settings?.frequency_khz ?? source?.default_frequency_khz ?? 0,
    pulse_width_ns: settings?.pulse_width_ns ?? widths[0] ?? 0,
  }, {
    source_id: id => {
      const next = sourceFor(id);
      if (!next) throw new Error('Unknown source.');
      const value = { ...settings, source_id: id };
      const frequency = value.frequency_khz;
      if (frequency != null && (frequency < (next.frequency_khz_min ?? 0) || frequency > (next.frequency_khz_max ?? Infinity))) {
        value.frequency_khz = null;
      }
      if (value.pulse_width_ns != null && !acceptsPulseWidth(profile, next, value.pulse_width_ns, value.frequency_khz)) {
        value.pulse_width_ns = null;
      }
      update(value);
    },
    frequency_khz: source && source.frequency_khz_max != null ? v => {
      const frequency = inRange(v, source.frequency_khz_min ?? 0, source.frequency_khz_max ?? Infinity);
      if (settings?.pulse_width_ns != null && !acceptsPulseWidth(profile, source, settings.pulse_width_ns, frequency)) {
        throw new Error('Frequency is incompatible with this pulse width.');
      }
      update({ ...settings, frequency_khz: frequency });
    } : undefined,
    pulse_width_ns: source && (numeric || widths.length) ? width => {
      if (!acceptsPulseWidth(profile, source, width, settings?.frequency_khz)) throw new Error('Unsupported pulse width.');
      update({ ...settings, pulse_width_ns: width });
    } : undefined,
  }, undefined, { source_id: profile.sources.map(s => s.id), pulse_width_ns: numeric ? undefined : widths });
  return {
    ...controls, state: { ...Object(controls.state), ...Object(pen.state) },
    editable: [...(controls.editable ?? []), ...(pen.editable ?? [])],
    choices: { ...controls.choices, ...pen.choices },
    change: (key, value) => pen.editable?.includes(key) ? pen.change?.(key, value) : controls.change?.(key, value),
  };
}
