import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronRight } from '../../icons';
import { sourceDisplayName, sourceLabels } from '../../canvas/previewSources';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { useAppStore } from '../../stores/appStore';
import type { MachineProfile } from '../../types/machine';
import type { PreviewData } from '../../types/preview';
import type { CutEntryTemplate, Layer, ProjectObject } from '../../types/project';
import { depthPassRange, effectiveLineIntervalMm } from '../../types/rasterSettings';
import { displayLineInterval, lengthUnitLabel, mmToDisplay } from '../../utils/lengthUnits';
import { fillAngles } from '../../utils/fillAngles';
import { machineCapabilities } from '../../utils/machineCapabilities';
import { markingRows, pinSource, khz, ns } from '../../utils/marking';
import { formatSpeedForDisplay, speedUnitLabel } from '../../utils/speedUnits';

const DISPLAY_UNIT_MM = 'mm';

export function MarkingSettings({ entry, profile }: { entry: CutEntryTemplate; profile: MachineProfile }) {
  const { t } = useTranslation();
  const unit = useAppStore(s => s.settings?.display_unit);
  const time = useSpeedTimeUnit(profile);
  const source = machineCapabilities(profile).source(entry.galvo);
  const settings = profile.galvo ? pinSource(entry, profile).galvo : undefined;
  const raster = entry.raster_settings;
  const fill = entry.operation === 'fill' && raster ? fillAngles(raster) : null;
  const depth = entry.operation === 'image' && raster?.mode === 'depth_map';
  const cleanup = depth && raster.depth_cleanup;
  const passes = depth ? depthPassRange(raster).remaining
    : entry.vector_settings?.passes ?? raster?.passes ?? 1;
  const power = entry.power_percent + '%';
  const speed = (value: number) => formatSpeedForDisplay(value, unit, time) + ' ' + speedUnitLabel(unit, time);
  const length = (mm: number) => Number(mmToDisplay(mm, unit).toFixed(5)) + ' ' + lengthUnitLabel(unit);
  const interval = fill ? length(effectiveLineIntervalMm(raster)) : null;
  const offset = entry.z_offset_mm ? 'Z ' + length(entry.z_offset_mm) : null;
  const cleanupFrequency = profile.galvo && cleanup ? cleanup.frequency_khz ?? settings?.frequency_khz : null;
  const cleanupWidth = profile.galvo && cleanup ? cleanup.pulse_width_ns ?? settings?.pulse_width_ns : null;
  const inherited = t('dialog.preview.source_default');
  const frequency = settings?.frequency_khz;
  const width = settings?.pulse_width_ns;
  return (
    <span className="break-words text-label">
      {profile.galvo && <>
        <strong>{source ? sourceDisplayName(source, t) || t(sourceLabels[source.kind]) : t('dialog.preview.source_unknown')}</strong>
        {!entry.galvo?.source_id && ' (' + inherited + ')'} · {' '}
      </>}
      {speed(entry.speed_mm_min)} · {power} · {t('panels.sub_layer_stack.passes')} {passes}
      {frequency != null && <> · {khz(frequency)}{entry.galvo?.frequency_khz == null && ' (' + inherited + ')'}</>}
      {width != null && <> · {ns(width)}{entry.galvo?.pulse_width_ns == null && ' (' + inherited + ')'}</>}
      {interval && <> · {interval}</>}
      {fill && <> · {fill.sequence} · {t('marking.sweeps', { total: fill.sweeps })}</>}
      {offset && <> · {offset}</>}
      {cleanup && <span className="block">{t('panels.sub_layer_stack.depth_cleanup_every')} {cleanup.every_n_passes} · {' '}
        {speed(cleanup.speed_mm_min)} · {cleanup.power_percent}%
        {cleanupFrequency != null && <> · {khz(cleanupFrequency)}</>}
        {cleanupWidth != null && <> · {ns(cleanupWidth)}</>}
      </span>}
    </span>
  );
}

export function MarkingSummary({ layers, profile, preview, objects, g3FocusTest = false }: {
  g3FocusTest?: boolean;
  layers: Layer[]; profile: MachineProfile; preview?: PreviewData; objects?: ProjectObject[];
}) {
  const { t } = useTranslation();
  const unit = useAppStore(s => s.settings?.display_unit);
  const rows = useMemo(() => {
    const used = objects && new Set(objects.filter(o => o.visible !== false).map(o => o.layer_id));
    const relevant = (entry: CutEntryTemplate) => entry.operation === 'fill' &&
      (entry.raster_settings?.crosshatch || (entry.raster_settings?.angle_passes ?? 1) > 1);
    if (!profile.galvo && !layers.some(layer => layer.entries.some(relevant))) return [];
    const entries = markingRows(layers, preview, used);
    return profile.galvo ? entries : entries.filter(({ entry }) => relevant(entry));
  }, [layers, preview, objects, profile.galvo]);
  if (!rows.length) return null;
  const features = machineCapabilities(profile);
  const names = new Set<string>();
  const hidden = new Set<string>();
  const offsets = new Set<number>();
  for (const { layer, entry } of rows) {
    const source = features.source(entry.galvo);
    names.add(source ? sourceDisplayName(source, t) || t(sourceLabels[source.kind]) : t('dialog.preview.source_unknown'));
    if (layer.visible === false) hidden.add(layer.name);
    offsets.add(entry.z_offset_mm ?? 0);
  }
  return (
    <div className={'min-w-0 rounded-bb-control bg-bb-track px-2.5 py-1.5 text-label' + (preview ? ' mx-3 mb-2' : '')}
      data-testid="marking-summary">
      <details className="group" open={!!preview && rows.length === 1}>
        <summary className="flex cursor-pointer list-none items-start gap-1.5 break-words font-medium text-bb-text-soft hover:text-bb-text [&::-webkit-details-marker]:hidden">
          <ChevronRight size={12} aria-hidden className="mt-0.5 shrink-0 text-bb-text-muted transition-transform motion-reduce:transition-none group-open:rotate-90" />
          <span className="min-w-0">
          {features.galvo ? <>{t('panels.machine.laser.planned_source')} · {' '}
            <strong className="text-bb-text">{[...names].join(' / ')}</strong></> : t('marking.angles')}
          </span>
        </summary>
        <div className="max-h-32 overflow-auto">
          {rows.map(({ layer, entry }) => (
            <div key={layer.id + entry.id} className="break-words py-1">
              <span className="text-bb-text-muted">{layer.name} · </span>
              {features.galvo && (layer.global_passes ?? 1) > 1 && (
                <span data-testid="marking-global-passes">
                  {t('panels.sub_layer_stack.global_passes')} {layer.global_passes} · {' '}
                </span>
              )}
              {features.focusStep && (layer.global_passes ?? 1) > 1 && (layer.focus_step_mm ?? 0) > 0 && (
                <span data-testid="marking-focus-step">
                  {t('panels.sub_layer_stack.focus_step')}{' '}
                  {displayLineInterval(layer.focus_step_mm ?? 0, unit ?? DISPLAY_UNIT_MM)} {lengthUnitLabel(unit)} · {' '}
                </span>
              )}
              <MarkingSettings entry={entry} profile={profile} />
            </div>
          ))}
        </div>
      </details>
      {hidden.size > 0 && <p className="text-bb-warning-fg">{t('marking.hidden')} · {[...hidden].join(', ')}</p>}
      {features.bsl && !g3FocusTest && offsets.size > 1 && <p className="text-bb-warning-fg">{t('marking.offsets')}</p>}
    </div>
  );
}
