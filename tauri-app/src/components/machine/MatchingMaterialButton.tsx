import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { invoke } from '@tauri-apps/api/core';
import { createPortal } from 'react-dom';
import { useMachineStore } from '../../stores/machineStore';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogButton, DialogFooter, DialogNotice } from '../shared/DialogPrimitives';
import { useProjectStore } from '../../stores/projectStore';
import { usePreviewStore } from '../../stores/previewStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { getDocumentGeneration } from '../../stores/documentGeneration';
import { wrapBackendError } from '../../i18n/errors';
import { Button } from '../shared/Button';
import type { MaterialPreset } from '../../types/material';
import type { MachineProfile } from '../../types/machine';

interface Values {
  speed: number;
  power: number;
  minimum: number;
  passes: number;
  frequency: number | null;
  width: number | null;
}

interface Review {
  revision: string;
  skipped: number;
  changes: { customized: boolean; layer: string; number: number; preset: string; previous: Values; next: Values }[];
}

function describeValues(values: Values, compare: Values, inherited: string) {
  return [
    values.speed + ' mm/min', values.minimum + '–' + values.power + '%', '×' + values.passes,
    (values.frequency != null || compare.frequency != null) && (values.frequency ?? inherited) + ' kHz',
    (values.width != null || compare.width != null) && (values.width ?? inherited) + ' ns',
  ].filter(Boolean).join(' · ');
}

export function MatchingMaterialButton({ group, projectId, profile, thickness }: {
  group: MaterialPreset[];
  projectId: string;
  profile: MachineProfile;
  thickness: string;
}) {
  const { t } = useTranslation();
  const [checked, setChecked] = useState<boolean[]>([]);
  const [busy, setBusy] = useState(false);
  const [review, setReview] = useState<(Review & {generation: number}) | null>(null);
  const remote = useRemoteHostStore(s => s.enabled);
  if (remote || !group[0]?.material.trim() || group.some(p => p.thickness_mm !== group[0].thickness_mm)) return null;

  async function apply() {
    if (busy) return;
    const generation = review?.generation ?? getDocumentGeneration();
    const current = () => generation === getDocumentGeneration() &&
      !useRemoteHostStore.getState().enabled && useMachineStore.getState().activeProfileId === profile.id;
    if (!current()) { setReview(null); return; }
    const request = { ids: group.map(p => p.id), projectId, profileId: profile.id };
    function run(reviewed: string | null) {
      return invoke<Review>('apply_matching_material', { ...request, reviewed,
        selected: reviewed ? checked.flatMap((include, index) => include ? [index] : []) : null,
      });
    }
    const notify = useNotificationStore.getState().push;
    setBusy(true);
    try {
      if (!review) {
        const preview = await run(null);
        if (!current()) return;
        if (!preview.changes.length) notify(t('panels.machine.material_library.no_matches'), 'info');
        else {
          setChecked(preview.changes.map((change) => change.customized === false));
          setReview({...preview, generation});
        }
        return;
      }
      await run(review.revision);
      setReview(null);
      if (!current()) return;
      await useProjectStore.getState().loadProject();
      if (!current()) return;
      const project = useProjectStore.getState().project;
      if (project) useProjectStore.setState({project: {...project, dirty: true}});
      usePreviewStore.getState().invalidate();
      notify(t('notifications.material_preset_applied'), 'success');
    } catch (e) {
      setReview(null);
      notify(wrapBackendError(String(e)), 'error');
    } finally {
      setBusy(false);
    }
  }
  const close = () => setReview(null);
  const title = t('panels.machine.material_library.apply_matching');
  const inherited = t('dialog.preview.source_default');
  return <>
    <Button disabled={busy} onClick={() => void apply()}>{title}</Button>
    {review && createPortal(
      <MovableResizableDialogFrame title={title} titleId="material-match-title" testId="material-match-review"
        initialWidth={620} initialHeight={520} minWidth={360} minHeight={280}
        onRequestClose={busy ? undefined : close}
        footer={<DialogFooter>
          <DialogButton disabled={busy} onClick={close}>{t('common.cancel')}</DialogButton>
          <DialogButton tone={DIALOG_TONE.primary} disabled={busy || !checked.some(Boolean)} onClick={() => void apply()}>{t('common.apply')}</DialogButton>
        </DialogFooter>}>
        <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4 text-label text-bb-text">
          <p>{[profile.name, group[0].material, thickness].filter(Boolean).join(' · ')}</p>
          <DialogNotice tone={DIALOG_TONE.warning}>{t('panels.machine.material_library.check_changes')}</DialogNotice>
          <p>{t('panels.machine.material_library.skipped_entries')} · {review.skipped}</p>
          {review.changes.map(({layer, number, preset, previous, next}, index) =>
            <div className="space-y-1 break-words border-b border-bb-border pb-2" key={index}>
              <label className="flex items-center gap-2">
                <input type="checkbox" checked={checked[index]} disabled={busy}
                  onChange={(event) => {
                    const nextChecked = event.currentTarget.checked;
                    setChecked((values) => values.map((value, i) => i === index ? nextChecked : value));
                  }} />
                <strong>{layer} #{number} · {preset}</strong>
              </label>
              <p className="text-bb-text-muted">{describeValues(previous, next, inherited)}</p>
              <p>→ {describeValues(next, previous, inherited)}</p>
            </div>)}
        </div>
      </MovableResizableDialogFrame>, document.body)}
  </>;
}
