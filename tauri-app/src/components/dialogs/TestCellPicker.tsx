import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useMaterialStore } from '../../stores/materialStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useProjectStore } from '../../stores/projectStore';
import type { QualityTestPreviewResponse } from '../../services/qualityTestService';
import type { MachineProfile } from '../../types/machine';
import { machineCapabilities } from '../../utils/machineCapabilities';
import { pinSource } from '../../utils/marking';
import { withMaterialEntries } from '../../utils/materialPresets';
import { MarkingSettings } from '../machine/MarkingSummary';

export function TestCellPicker({ response, profile }: {
  response: QualityTestPreviewResponse; profile: MachineProfile;
}) {
  const { t } = useTranslation();
  const [index, setIndex] = useState(0);
  const [name, setName] = useState('');
  const [material, setMaterial] = useState('');
  const [busy, setBusy] = useState(false);
  const save = useMaterialStore(s => s.savePreset);
  const height = useProjectStore(s => s.project?.material_height_mm);
  const columns = response.cellColumns;
  const ids = response.cellLayerIds;
  if (!columns || !ids?.length || !response.layers) return null;
  const layers = new Map(response.layers.map(layer => [layer.id, layer]));
  const cells = ids.map(id => layers.get(id)?.entries[0]);
  const selected = cells[index];
  if (!selected) return null;
  const entry = pinSource(selected, profile);
  const features = machineCapabilities(profile);
  const source = features.source(entry.galvo);
  const valid = source && features.acceptsRecipe(entry.galvo) && entry.power_percent > 0 &&
    entry.power_percent <= Math.min(source.max_power_percent ?? 100, profile.max_power_percent ?? 100);
  const signatures = cells.map(cell => {
    if (!cell) return null;
    const pinned = pinSource(cell, profile);
    return JSON.stringify([cell.speed_mm_min, cell.power_percent, pinned.galvo, cell.raster_settings, cell.vector_settings]);
  });
  const duplicate = new Set(signatures).size < signatures.length;
  const label = (i: number) => String.fromCharCode(65 + Math.floor(i / columns)) + (1 + i % columns);
  const defaultName = [profile.name, label(index), source?.name || source?.id, entry.power_percent + '%'].filter(Boolean).join(' · ');
  const saveCell = async () => {
    if (!valid || busy) return;
    setBusy(true);
    try {
      const saved = await save(withMaterialEntries({
        id: crypto.randomUUID(), name: name.trim() || defaultName,
        material: material.trim() || t('panels.machine.material_library.custom_material'),
        device_profile: profile.name, thickness_mm: height ?? 0,
        operation: entry.operation, speed_mm_min: entry.speed_mm_min, power_percent: entry.power_percent,
        passes: entry.vector_settings?.passes ?? entry.raster_settings?.passes ?? 1,
        notes: '', category: '',
      }, [entry]));
      if (saved) useNotificationStore.getState().push(t('marking.saved'), 'success');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mb-3 space-y-2 rounded border border-bb-border p-3 text-xs">
      <p>{t('marking.pick')}</p>
      <div className="grid gap-1 overflow-x-auto" style={{ gridTemplateColumns: 'repeat(' + columns + ', minmax(2rem, 1fr))' }}>
        {ids.map((id, i) => (
          <button type="button" key={id} aria-pressed={index === i} disabled={!cells[i] || busy}
            onClick={() => setIndex(i)}
            className={'rounded border py-1 ' + (index === i
              ? 'border-bb-accent bg-bb-accent text-bb-on-accent' : 'border-bb-border hover:bg-bb-hover')}>
            {label(i)}
          </button>
        ))}
      </div>
      <MarkingSettings entry={entry} profile={profile} />
      {duplicate && <p className="text-bb-warning-fg">{t('marking.duplicates')}</p>}
      {!valid && <p className="text-bb-warning-fg">{t('common.machine_unsupported')}</p>}
      <div className="flex flex-wrap gap-2">
        <label className="flex flex-1 flex-col gap-1">
          {t('panels.machine.material_library.name')}
          <input className="rounded border border-bb-border bg-bb-input p-1" value={name}
            placeholder={defaultName} onChange={event => setName(event.target.value)} />
        </label>
        <label className="flex flex-1 flex-col gap-1">
          {t('panels.machine.material_library.material')}
          <input className="rounded border border-bb-border bg-bb-input p-1" value={material}
            placeholder={t('panels.machine.material_library.custom_material')} onChange={event => setMaterial(event.target.value)} />
        </label>
      </div>
      <button type="button" disabled={!valid || busy} onClick={() => void saveCell()}
        className="rounded border border-bb-border px-2 py-1 hover:bg-bb-hover disabled:opacity-50">
        {t('marking.save')}
      </button>
    </div>
  );
}
