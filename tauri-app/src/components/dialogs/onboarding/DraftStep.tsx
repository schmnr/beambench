import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { onboardingService } from '../../../services/onboardingService';
import { useMachineStore } from '../../../stores/machineStore';
import { scanFailure, useOnboardingStore } from '../../../stores/onboardingStore';
import { BED_DIMENSION_MAX_MM } from '../../../types/machine';
import { controllerSetup, type ControllerSetup, type ParsedGrblSettings } from '../../../types/onboarding';
import { Button } from '../../shared/Button';
import { dialogControlClassName } from '../../shared/DialogPrimitives';
import { Field } from '../../shared/Field';
import { TextInput } from '../../shared/TextInput';

type SerialTarget = Extract<ControllerSetup, { kind: 'serial' }>;
const names = {
  grbl: 'option_grbl', grbl_hal: 'option_grblhal', fluid_nc: 'option_fluidnc',
  marlin: 'option_marlin', snapmaker: 'option_snapmaker', smoothieware: 'option_smoothieware',
} as const;

export function canDraft(
  target: ControllerSetup,
  settings?: ParsedGrblSettings | null,
): target is SerialTarget {
  if (target.kind !== 'serial') return false;
  if (['marlin', 'snapmaker', 'smoothieware'].includes(target.driver)) return true;
  const power = settings?.s_value_max ?? 0;
  return Number.isInteger(power) && power > 0 && power <= 0xffffffff;
}

function travel(value?: number | null) {
  return value != null && value >= 20 && value <= BED_DIMENSION_MAX_MM ? value : null;
}

export function DraftStep({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const { triage, probedPort, dossier, draftInput, goToStep, delivering } = useOnboardingStore();
  const settings = triage?.parsed_grbl_settings;
  const x = travel(settings?.travel_x_mm);
  const y = travel(settings?.travel_y_mm);
  // Keep edits local to this selection. A visit to the report can replace
  // its object even when the user hasn't changed the model or work area.
  const prior = draftInput && draftInput.triage === triage && draftInput.probedPort === probedPort
    ? draftInput : null;
  const [model, setModel] = useState(prior && prior.dossier.brand_and_model === dossier.brand_and_model
    ? prior.model : dossier.brand_and_model);
  const [width, setWidth] = useState(prior && prior.dossier.workspace_mm?.[0] === dossier.workspace_mm?.[0]
    ? prior.width : String(dossier.workspace_mm?.[0] ?? x ?? ''));
  const [height, setHeight] = useState(prior && prior.dossier.workspace_mm?.[1] === dossier.workspace_mm?.[1]
    ? prior.height : String(dossier.workspace_mm?.[1] ?? y ?? ''));
  const [saved, setSaved] = useState<Awaited<ReturnType<typeof onboardingService.createDraftProfile>> | null>(null);
  const target = triage && controllerSetup(triage, probedPort);
  if (!target || !canDraft(target, settings)) return null;
  const w = travel(Number(width));
  const h = travel(Number(height));
  const differs = w && h && ((x !== null && w !== x) || (y !== null && h !== y));

  function back() {
    if (!triage || !probedPort) return;
    useOnboardingStore.setState({ draftInput: { triage, probedPort, dossier, model, width, height } });
    goToStep('found');
  }

  async function save() {
    if (!target || target.kind !== 'serial' || !model.trim() || !w || !h || saved) return;
    const store = useOnboardingStore;
    const { session, delivering } = store.getState();
    if (delivering) return;
    store.setState({ delivering: true, error: null });
    try {
      const profile = await onboardingService.createDraftProfile({
        ...dossier, brand_and_model: model.trim(), workspace_mm: [w, h],
      }, target);
      if (session !== store.getState().session) return;
      setSaved(profile);
      void useMachineStore.getState().loadProfiles();
    } catch (error) {
      if (session === store.getState().session) store.setState(scanFailure(error));
    } finally {
      if (session === store.getState().session) store.setState({ delivering: false });
    }
  }

  if (saved) {
    return (
      <div className="space-y-3 text-label text-bb-text" role="status">
        <div className="font-semibold">{saved.name}</div>
        <p>{t('dialog.machine_profile.saved')} · {saved.bed_width_mm} × {saved.bed_height_mm} {t('panels.measurement.unit_mm')}</p>
        <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.draft_review')}</p>
        <Button tone="primary" onClick={onClose}>{t('dialog.feedback.done')}</Button>
      </div>
    );
  }
  return (
    <form className="space-y-4" onSubmit={(event) => { event.preventDefault(); void save(); }}>
      <p className="text-label text-bb-text">
        {t(`controller_choice.${names[target.driver]}`)} · {target.port.port_name} · {target.baud}
        {settings?.s_value_max != null && ` · $30=${settings.s_value_max}`}
        {settings?.laser_mode && ` · $32=${Number(settings.laser_mode)}`}
      </p>
      {settings?.laser_mode === false && (
        <p role="status" className="text-hint text-bb-warning-fg">{t('dialog.onboarding.laser_mode_off')}</p>
      )}
      <Field label={t('dialog.onboarding.field_brand_model')}>
        <TextInput
          label={t('dialog.onboarding.field_brand_model')}
          required
          maxLength={128}
          disabled={delivering}
          value={model}
          onChange={setModel}
          placeholder={t('dialog.onboarding.field_brand_model_placeholder')}
          inputWidthClassName="w-60 max-w-full"
        />
      </Field>
      <Field label={t('dialog.onboarding.field_work_area')}>
        <div className="flex items-center gap-1.5 text-label text-bb-text">
          <input type="number" value={width} onChange={(e) => setWidth(e.target.value)}
            required min={20} max={BED_DIMENSION_MAX_MM} step="any" disabled={delivering}
            className={`${dialogControlClassName} w-24`} aria-label={t('dialog.onboarding.field_work_width')}
            placeholder={t('dialog.onboarding.field_work_width')} />
          ×
          <input type="number" value={height} onChange={(e) => setHeight(e.target.value)}
            required min={20} max={BED_DIMENSION_MAX_MM} step="any" disabled={delivering}
            className={`${dialogControlClassName} w-24`} aria-label={t('dialog.onboarding.field_work_height')}
            placeholder={t('dialog.onboarding.field_work_height')} />
        </div>
      </Field>
      {differs && w && h && (
        <p role="status" data-testid="draft-size-warning" className="text-hint text-bb-warning-fg">
          {t('dialog.onboarding.draft_smaller', { size: `${Math.min(w, x ?? w)} × ${Math.min(h, y ?? h)}` })}
        </p>
      )}
      <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.draft_review')}</p>
      <div className="flex flex-wrap justify-end gap-2">
        <Button disabled={delivering} onClick={back}>{t('dialog.onboarding.back_button')}</Button>
        <Button type="submit" tone="primary" data-testid="draft-save" disabled={!model.trim() || !w || !h} busy={delivering}>
          {t('common.save')}
        </Button>
      </div>
    </form>
  );
}
