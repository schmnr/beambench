import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import { usePreviewStore } from '../../stores/previewStore';
import type { GalvoLensSlot, GalvoProfileSettings, MachineProfile } from '../../types/machine';
import { DIALOG_TONE, DialogButton, dialogControlClassName } from '../shared/DialogPrimitives';
import { NumberInput } from '../shared/NumberInput';
import { Toggle } from '../shared/Toggle';
import { DeviceSection } from './DeviceSection';

interface QuickLensChip {
  focalMm: number;
  fieldMm: number;
}

export const COMMON_LENS_CHIPS: readonly QuickLensChip[] = [
  { focalMm: 70, fieldMm: 70 },
  { focalMm: 110, fieldMm: 110 },
  { focalMm: 175, fieldMm: 175 },
  { focalMm: 200, fieldMm: 200 },
  { focalMm: 300, fieldMm: 300 },
];

interface LensSlotDraft {
  id: string;
  name: string;
  focalLengthText: string;
  fieldWidthMm: number;
  fieldHeightMm: number;
  swapXy: boolean;
  flipX: boolean;
  flipY: boolean;
  corFilePath: string;
  bslAreaProfile: string;
  pointerOffsetX: number;
  pointerOffsetY: number;
  pointerScaleX: number;
  pointerScaleY: number;
}

function newLensId(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return `lens-${crypto.randomUUID().slice(0, 8)}`;
  }
  return `lens-${Date.now()}`;
}

function draftFromLiveGalvo(galvo: GalvoProfileSettings, defaultName: string): LensSlotDraft {
  const width = Math.min(1000, Math.max(10, galvo.field_width_mm || 110));
  const height = Math.min(1000, Math.max(10, galvo.field_height_mm || 110));
  return {
    id: newLensId(),
    name: defaultName,
    focalLengthText: String(Math.round(width)),
    fieldWidthMm: width,
    fieldHeightMm: height,
    swapXy: galvo.swap_xy,
    flipX: galvo.flip_x,
    flipY: galvo.flip_y,
    corFilePath: galvo.correction_file ?? '',
    bslAreaProfile: galvo.g3_area_profile ?? '',
    pointerOffsetX: galvo.pointer_offset_x_mm ?? 0,
    pointerOffsetY: galvo.pointer_offset_y_mm ?? 0,
    pointerScaleX: galvo.pointer_scale_x_pct ?? 100,
    pointerScaleY: galvo.pointer_scale_y_pct ?? 100,
  };
}

function draftFromSlot(slot: GalvoLensSlot): LensSlotDraft {
  return {
    id: slot.id,
    name: slot.name,
    focalLengthText: slot.focal_length_mm != null ? String(slot.focal_length_mm) : '',
    fieldWidthMm: slot.field_width_mm,
    fieldHeightMm: slot.field_height_mm,
    swapXy: slot.swap_xy,
    flipX: slot.flip_x,
    flipY: slot.flip_y,
    corFilePath: slot.cor_file_path ?? '',
    bslAreaProfile: slot.bsl_area_profile ?? '',
    pointerOffsetX: slot.pointer_offset_mm[0],
    pointerOffsetY: slot.pointer_offset_mm[1],
    pointerScaleX: slot.pointer_scale_pct[0],
    pointerScaleY: slot.pointer_scale_pct[1],
  };
}

function draftToSlot(draft: LensSlotDraft, existing?: GalvoLensSlot): GalvoLensSlot | null {
  const name = draft.name.trim();
  if (!name) return null;
  let focal: number | null = null;
  const focalRaw = draft.focalLengthText.trim();
  if (focalRaw !== '') {
    const parsed = Number(focalRaw);
    if (!Number.isFinite(parsed) || parsed <= 0) return null;
    focal = parsed;
  }
  if (
    !Number.isFinite(draft.fieldWidthMm) ||
    draft.fieldWidthMm < 10 ||
    draft.fieldWidthMm > 1000 ||
    !Number.isFinite(draft.fieldHeightMm) ||
    draft.fieldHeightMm < 10 ||
    draft.fieldHeightMm > 1000 ||
    !Number.isFinite(draft.pointerOffsetX) ||
    Math.abs(draft.pointerOffsetX) > 25 ||
    !Number.isFinite(draft.pointerOffsetY) ||
    Math.abs(draft.pointerOffsetY) > 25 ||
    !Number.isFinite(draft.pointerScaleX) ||
    draft.pointerScaleX < 50 ||
    draft.pointerScaleX > 150 ||
    !Number.isFinite(draft.pointerScaleY) ||
    draft.pointerScaleY < 50 ||
    draft.pointerScaleY > 150
  ) {
    return null;
  }
  const cor = draft.corFilePath.trim();
  const bslArea = draft.bslAreaProfile.trim();
  return {
    id: draft.id,
    name,
    focal_length_mm: focal,
    field_width_mm: draft.fieldWidthMm,
    field_height_mm: draft.fieldHeightMm,
    swap_xy: draft.swapXy,
    flip_x: draft.flipX,
    flip_y: draft.flipY,
    cor_file_path: cor ? cor : null,
    bsl_area_profile: bslArea ? bslArea : null,
    mirror_distance_mm: existing?.mirror_distance_mm ?? null,
    pointer_offset_mm: [draft.pointerOffsetX, draft.pointerOffsetY],
    pointer_scale_pct: [draft.pointerScaleX, draft.pointerScaleY],
  };
}

/**
 * Multi-Lens Slots card for Device Settings -> Machine tab, strictly for
 * BSL and JCZ galvo profiles. Allows saving, editing, deleting, and
 * 1-click switching between F-Theta lenses inside one machine profile.
 */
export function GalvoLensSlotsCard({
  profile,
  bsl,
  jcz,
}: {
  profile: MachineProfile;
  bsl: boolean;
  jcz: boolean;
}) {
  const { t } = useTranslation();
  const sessionState = useMachineStore((state) => state.sessionState);
  const jobProgress = useMachineStore((state) => state.jobProgress);
  const bslFrame = useMachineStore((state) => state.bslFrame);
  const loadProfiles = useMachineStore((state) => state.loadProfiles);

  const galvo = profile.galvo;
  const [editorMode, setEditorMode] = useState<'closed' | 'add' | 'edit'>('closed');
  const [draft, setDraft] = useState<LensSlotDraft | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState('');
  const [error, setError] = useState('');

  if (!galvo || (!bsl && !jcz)) return null;

  const slots = galvo.lens_slots ?? [];
  const activeSlotId = galvo.active_lens_slot_id ?? null;

  const isJobActive =
    jobProgress?.state === 'preparing' ||
    jobProgress?.state === 'ready_to_run' ||
    jobProgress?.state === 'running' ||
    jobProgress?.state === 'paused';
  const isFraming = bslFrame !== null || jobProgress?.continuous_frame != null;
  const operationActive =
    isJobActive || isFraming || sessionState === 'running' || sessionState === 'paused';
  const locked = operationActive || busy;

  const openAdd = () => {
    setStatus('');
    setError('');
    const width = Math.round(galvo.field_width_mm || 110);
    const defaultName = t('dialog.device_settings.galvo_lens_default_name', { mm: width });
    setDraft(draftFromLiveGalvo(galvo, defaultName));
    setEditorMode('add');
  };

  const openEdit = (slot: GalvoLensSlot) => {
    setStatus('');
    setError('');
    setDraft(draftFromSlot(slot));
    setEditorMode('edit');
  };

  const closeEditor = () => {
    setEditorMode('closed');
    setDraft(null);
    setError('');
  };

  const applyQuickChip = (chip: QuickLensChip) => {
    setDraft((current) => {
      if (!current) return current;
      return {
        ...current,
        name: t('dialog.device_settings.galvo_lens_default_name', { mm: chip.focalMm }),
        focalLengthText: String(chip.focalMm),
        fieldWidthMm: chip.fieldMm,
        fieldHeightMm: chip.fieldMm,
      };
    });
  };

  const handleSave = async () => {
    if (!draft || locked) return;
    const existing = slots.find((s) => s.id === draft.id);
    const payload = draftToSlot(draft, existing);
    if (!payload) {
      setError(t('dialog.device_settings.galvo_lens_invalid_input'));
      return;
    }
    setBusy(true);
    setStatus('');
    setError('');
    try {
      await machineService.saveGalvoLensSlot(profile.id, payload);
      await loadProfiles();
      usePreviewStore.getState().invalidate();
      setEditorMode('closed');
      setDraft(null);
      setStatus(t('dialog.device_settings.galvo_lens_saved'));
    } catch (err) {
      setError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setBusy(false);
    }
  };

  const handleActivate = async (slotId: string) => {
    if (locked || slotId === activeSlotId) return;
    setBusy(true);
    setStatus('');
    setError('');
    try {
      await machineService.selectGalvoLensSlot(profile.id, slotId);
      await loadProfiles();
      usePreviewStore.getState().invalidate();
      setStatus(t('dialog.device_settings.galvo_lens_activated'));
    } catch (err) {
      setError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (slotId: string) => {
    if (locked) return;
    setBusy(true);
    setStatus('');
    setError('');
    try {
      await machineService.deleteGalvoLensSlot(profile.id, slotId);
      await loadProfiles();
      usePreviewStore.getState().invalidate();
      if (draft?.id === slotId) {
        setEditorMode('closed');
        setDraft(null);
      }
      setStatus(t('dialog.device_settings.galvo_lens_deleted'));
    } catch (err) {
      setError(localizeBackendMessage(backendErrorMessage(err)));
    } finally {
      setBusy(false);
    }
  };

  const editingSlotValid = draft ? draftToSlot(draft, slots.find((s) => s.id === draft.id)) !== null : false;

  return (
    <DeviceSection
      testId="galvo-lens-slots-card"
      title={t('dialog.device_settings.galvo_lens_title')}
      description={t('dialog.device_settings.galvo_lens_hint')}
    >
      {operationActive && (
        <p className="text-hint text-bb-text-muted" data-testid="galvo-lens-busy-hint">
          {t('dialog.device_settings.galvo_lens_busy_hint')}
        </p>
      )}

      {slots.length === 0 && editorMode === 'closed' ? (
        <p className="text-hint text-bb-text-muted" data-testid="galvo-lens-empty">
          {t('dialog.device_settings.galvo_lens_empty')}
        </p>
      ) : (
        <div className="space-y-1.5" data-testid="galvo-lens-slot-list">
          {slots.map((slot) => {
            const isActive = slot.id === activeSlotId;
            return (
              <div
                key={slot.id}
                data-testid={`galvo-lens-slot-${slot.id}`}
                className="flex flex-wrap items-center justify-between gap-2 rounded-bb-control border border-bb-border bg-bb-surface-2 px-2.5 py-2"
              >
                <div className="min-w-0 flex-1 space-y-0.5">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="truncate text-label font-medium text-bb-text">
                      {slot.name}
                    </span>
                    {slot.focal_length_mm != null && (
                      <span
                        data-testid={`galvo-lens-focal-${slot.id}`}
                        className="rounded-bb-control bg-bb-track px-1.5 py-0.5 text-hint text-bb-text-soft tabular-nums"
                      >
                        {`${slot.focal_length_mm} mm`}
                      </span>
                    )}
                    {isActive && (
                      <span
                        data-testid={`galvo-lens-active-badge-${slot.id}`}
                        className="rounded-bb-control bg-bb-accent/15 px-1.5 py-0.5 text-hint font-medium text-bb-accent"
                      >
                        {t('dialog.device_settings.galvo_lens_active_badge')}
                      </span>
                    )}
                  </div>
                  <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-hint text-bb-text-muted tabular-nums">
                    <span>{`${slot.field_width_mm} × ${slot.field_height_mm} mm`}</span>
                    {(slot.cor_file_path || slot.bsl_area_profile) && (
                      <span className="truncate">
                        {t('dialog.device_settings.galvo_lens_correction_badge')}
                      </span>
                    )}
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-1.5">
                  {!isActive && (
                    <DialogButton
                      tone={DIALOG_TONE.primary}
                      data-testid={`galvo-lens-activate-${slot.id}`}
                      disabled={locked}
                      onClick={() => void handleActivate(slot.id)}
                    >
                      {t('dialog.device_settings.galvo_lens_activate')}
                    </DialogButton>
                  )}
                  <DialogButton
                    data-testid={`galvo-lens-edit-${slot.id}`}
                    disabled={locked}
                    onClick={() => openEdit(slot)}
                  >
                    {t('dialog.device_settings.galvo_lens_edit')}
                  </DialogButton>
                  <DialogButton
                    tone={DIALOG_TONE.danger}
                    data-testid={`galvo-lens-delete-${slot.id}`}
                    disabled={locked}
                    onClick={() => void handleDelete(slot.id)}
                  >
                    {t('dialog.device_settings.galvo_lens_delete')}
                  </DialogButton>
                </div>
              </div>
            );
          })}
        </div>
      )}

      {editorMode === 'closed' ? (
        <div className="flex justify-end pt-1">
          <DialogButton
            data-testid="galvo-lens-add-btn"
            disabled={locked}
            onClick={openAdd}
          >
            {t('dialog.device_settings.galvo_lens_add')}
          </DialogButton>
        </div>
      ) : (
        draft && (
          <div
            data-testid="galvo-lens-editor"
            className="space-y-2 rounded-bb-control border border-bb-border bg-bb-surface-2 p-2.5"
          >
            <div className="text-label font-medium text-bb-text">
              {editorMode === 'add'
                ? t('dialog.device_settings.galvo_lens_add')
                : t('dialog.device_settings.galvo_lens_edit_title')}
            </div>

            <div className="space-y-1">
              <div className="text-hint text-bb-text-muted">
                {t('dialog.device_settings.galvo_lens_quick_fill')}
              </div>
              <div className="flex flex-wrap gap-1.5" data-testid="galvo-lens-quick-chips">
                {COMMON_LENS_CHIPS.map((chip) => (
                  <DialogButton
                    key={chip.focalMm}
                    data-testid={`galvo-lens-chip-${chip.focalMm}`}
                    disabled={locked}
                    onClick={() => applyQuickChip(chip)}
                  >
                    {`${chip.focalMm} mm`}
                  </DialogButton>
                ))}
              </div>
            </div>

            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <label className="flex flex-col gap-1 text-label">
                <span className="text-bb-text-muted">
                  {t('dialog.device_settings.galvo_lens_name')}
                </span>
                <input
                  type="text"
                  data-testid="galvo-lens-name-input"
                  className={dialogControlClassName}
                  value={draft.name}
                  disabled={locked}
                  onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                />
              </label>
              <label className="flex flex-col gap-1 text-label">
                <span className="text-bb-text-muted">
                  {t('dialog.device_settings.galvo_lens_focal_length')}
                </span>
                <input
                  type="number"
                  data-testid="galvo-lens-focal-input"
                  className={dialogControlClassName}
                  min={1}
                  step={1}
                  value={draft.focalLengthText}
                  disabled={locked}
                  onChange={(e) => setDraft({ ...draft, focalLengthText: e.target.value })}
                />
              </label>
            </div>

            <div className="space-y-1">
              <NumberInput
                label={t('dialog.device_settings.galvo_lens_field_width')}
                testId="galvo-lens-width-input"
                value={draft.fieldWidthMm}
                min={10}
                max={1000}
                step={1}
                commit="blur"
                disabled={locked}
                onChange={(value) => setDraft({ ...draft, fieldWidthMm: value })}
              />
              <NumberInput
                label={t('dialog.device_settings.galvo_lens_field_height')}
                testId="galvo-lens-height-input"
                value={draft.fieldHeightMm}
                min={10}
                max={1000}
                step={1}
                commit="blur"
                disabled={locked}
                onChange={(value) => setDraft({ ...draft, fieldHeightMm: value })}
              />
            </div>

            <div className="space-y-1 border-t border-bb-border pt-2">
              <Toggle
                testId="galvo-lens-swap-xy"
                label={t('dialog.device_settings.galvo_lens_swap_xy')}
                checked={draft.swapXy}
                disabled={locked}
                onChange={(checked) => setDraft({ ...draft, swapXy: checked })}
              />
              <Toggle
                testId="galvo-lens-flip-x"
                label={t('dialog.device_settings.galvo_lens_flip_x')}
                checked={draft.flipX}
                disabled={locked}
                onChange={(checked) => setDraft({ ...draft, flipX: checked })}
              />
              <Toggle
                testId="galvo-lens-flip-y"
                label={t('dialog.device_settings.galvo_lens_flip_y')}
                checked={draft.flipY}
                disabled={locked}
                onChange={(checked) => setDraft({ ...draft, flipY: checked })}
              />
            </div>

            {jcz && (
              <label className="flex flex-col gap-1 border-t border-bb-border pt-2 text-label">
                <span className="text-bb-text-muted">
                  {t('dialog.device_settings.galvo_lens_cor_file')}
                </span>
                <input
                  type="text"
                  data-testid="galvo-lens-cor-input"
                  className={dialogControlClassName}
                  value={draft.corFilePath}
                  disabled={locked}
                  onChange={(e) => setDraft({ ...draft, corFilePath: e.target.value })}
                />
              </label>
            )}

            {bsl && (
              <label className="flex flex-col gap-1 border-t border-bb-border pt-2 text-label">
                <span className="text-bb-text-muted">
                  {t('dialog.device_settings.galvo_lens_bsl_area_file')}
                </span>
                <input
                  type="text"
                  data-testid="galvo-lens-bsl-area-input"
                  className={dialogControlClassName}
                  value={draft.bslAreaProfile}
                  disabled={locked}
                  onChange={(e) => setDraft({ ...draft, bslAreaProfile: e.target.value })}
                />
              </label>
            )}

            <div className="space-y-1 border-t border-bb-border pt-2">
              <NumberInput
                label={t('dialog.device_settings.galvo_pointer_offset_x')}
                testId="galvo-lens-pointer-offset-x"
                value={draft.pointerOffsetX}
                min={-25}
                max={25}
                step={0.1}
                commit="blur"
                disabled={locked}
                onChange={(value) => setDraft({ ...draft, pointerOffsetX: value })}
              />
              <NumberInput
                label={t('dialog.device_settings.galvo_pointer_offset_y')}
                testId="galvo-lens-pointer-offset-y"
                value={draft.pointerOffsetY}
                min={-25}
                max={25}
                step={0.1}
                commit="blur"
                disabled={locked}
                onChange={(value) => setDraft({ ...draft, pointerOffsetY: value })}
              />
              <NumberInput
                label={t('dialog.device_settings.galvo_pointer_scale_x')}
                testId="galvo-lens-pointer-scale-x"
                value={draft.pointerScaleX}
                min={50}
                max={150}
                step={0.5}
                commit="blur"
                disabled={locked}
                onChange={(value) => setDraft({ ...draft, pointerScaleX: value })}
              />
              <NumberInput
                label={t('dialog.device_settings.galvo_pointer_scale_y')}
                testId="galvo-lens-pointer-scale-y"
                value={draft.pointerScaleY}
                min={50}
                max={150}
                step={0.5}
                commit="blur"
                disabled={locked}
                onChange={(value) => setDraft({ ...draft, pointerScaleY: value })}
              />
            </div>

            <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
              <DialogButton
                data-testid="galvo-lens-cancel-btn"
                disabled={busy}
                onClick={closeEditor}
              >
                {t('common.cancel')}
              </DialogButton>
              <DialogButton
                tone={DIALOG_TONE.primary}
                data-testid="galvo-lens-save-btn"
                disabled={locked || !editingSlotValid}
                onClick={() => void handleSave()}
              >
                {t('common.save')}
              </DialogButton>
            </div>
          </div>
        )
      )}

      {status && (
        <p role="status" className="text-label text-bb-text-muted" data-testid="galvo-lens-status">
          {status}
        </p>
      )}
      {error && (
        <p role="alert" className="text-label text-bb-warning-fg" data-testid="galvo-lens-error">
          {error}
        </p>
      )}
    </DeviceSection>
  );
}
