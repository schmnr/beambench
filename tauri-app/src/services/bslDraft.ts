import type { BslSetupDraft, GalvoConfigImportReport, GalvoProfileSource } from '../types/machine';

export function mergeBslDraft(
  draft: BslSetupDraft | null, report: GalvoConfigImportReport, corWarning: (file: string) => string,
): BslSetupDraft {
  const imported = report.config;
  const baseGalvo = draft?.galvo ?? {
    field_width_mm: imported.field_width_mm,
    field_height_mm: imported.field_height_mm,
    swap_xy: false,
    flip_x: false,
    flip_y: false,
    pointer_offset_x_mm: 0,
    pointer_offset_y_mm: 0,
    sources: [],
    timing: {},
  };
  const nextSources: GalvoProfileSource[] = [...baseGalvo.sources];
  if (imported.source_kind) {
    const existingIndex = nextSources.findIndex((s) => s.kind === imported.source_kind);
    const minKhz = imported.frequency_khz_min ?? (imported.source_kind === 'fiber' ? 20 : 1);
    const maxKhz = imported.frequency_khz_max ?? (imported.source_kind === 'co2' ? 100 : 200);
    const defKhz = Math.min(maxKhz, Math.max(minKhz, imported.default_frequency_khz ?? 30));
    const mopaWidths =
      imported.source_kind === 'fiber' && imported.mopa_pulse_width_capable
        ? [1, 2, 4, 6, 9, 13, 20, 30, 45, 55, 60, 80, 100, 150, 200, 250]
        : [];
    if (existingIndex >= 0) {
      const cur = nextSources[existingIndex];
      nextSources[existingIndex] = {
        ...cur,
        frequency_khz_min: imported.frequency_khz_min ?? cur.frequency_khz_min,
        frequency_khz_max: imported.frequency_khz_max ?? cur.frequency_khz_max,
        default_frequency_khz: imported.default_frequency_khz ?? cur.default_frequency_khz,
        pulse_widths_ns:
          imported.source_kind === 'fiber' && imported.mopa_pulse_width_capable != null
            ? (imported.mopa_pulse_width_capable
                ? (cur.pulse_widths_ns?.length ? cur.pulse_widths_ns : mopaWidths)
                : [])
            : cur.pulse_widths_ns,
      };
    } else {
      const defaultName =
        imported.source_kind === 'co2'
          ? 'CO2'
          : imported.source_kind === 'uv'
            ? 'UV'
            : 'Fiber';
      nextSources.push({
        id: `source-${nextSources.length + 1}`,
        name: defaultName,
        kind: imported.source_kind,
        max_power_percent: 100,
        frequency_khz_min: minKhz,
        frequency_khz_max: maxKhz,
        default_frequency_khz: defKhz,
        pulse_widths_ns: mopaWidths,
      });
    }
  }
  const nextTiming = { ...(baseGalvo.timing ?? {}) };
  if (imported.timing.jump_speed_mm_min != null) nextTiming.jump_speed_mm_min = imported.timing.jump_speed_mm_min;
  if (imported.timing.jump_delay_short_us != null) nextTiming.jump_delay_short_us = imported.timing.jump_delay_short_us;
  if (imported.timing.jump_delay_long_us != null) nextTiming.jump_delay_long_us = imported.timing.jump_delay_long_us;
  if (imported.timing.jump_delay_long_distance_mm != null) nextTiming.jump_delay_long_distance_mm = imported.timing.jump_delay_long_distance_mm;
  if (imported.timing.laser_on_delay_us != null) nextTiming.laser_on_delay_us = imported.timing.laser_on_delay_us;
  if (imported.timing.laser_off_delay_us != null) nextTiming.laser_off_delay_us = imported.timing.laser_off_delay_us;
  if (imported.timing.mark_end_delay_us != null) nextTiming.mark_end_delay_us = imported.timing.mark_end_delay_us;
  if (imported.timing.polygon_delay_us != null) nextTiming.polygon_delay_us = imported.timing.polygon_delay_us;

  const nextWarnings = [...(draft?.warnings ?? []), ...report.warnings];
  if (imported.referenced_cor_file) {
    nextWarnings.push(
      corWarning(imported.referenced_cor_file),
    );
  }

  return {
    schema_version: draft?.schema_version ?? 1,
    ...(draft ?? {}),
    galvo: {
      ...baseGalvo,
      field_width_mm: imported.field_width_mm,
      field_height_mm: imported.field_height_mm,
      swap_xy: imported.swap_xy ?? baseGalvo.swap_xy,
      flip_x: imported.flip_x ?? baseGalvo.flip_x,
      flip_y: imported.flip_y ?? baseGalvo.flip_y,
      pointer_offset_x_mm: imported.pointer_offset_x_mm ?? baseGalvo.pointer_offset_x_mm,
      pointer_offset_y_mm: imported.pointer_offset_y_mm ?? baseGalvo.pointer_offset_y_mm,
      timing: nextTiming,
      sources: nextSources,
    },
    provenance: [
      ...(draft?.provenance ?? []),
      ...report.fields.map((entry) => ({
        field: entry.field,
        file: report.file_name,
        key: entry.source_key,
        kind: 'copied' as const,
      })),
    ],
    unresolved: draft?.unresolved ?? [],
    warnings: nextWarnings,
  };
}
