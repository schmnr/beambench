import { PresetMatches, type SetupHandler } from '../../machine/PresetMatches';
import { ReportQuestion } from './ReportQuestion';
import { ownerSpecs, specFields, type CaptureMode } from '../../../services/laserEvidence';
import { EvidencePanel } from './EvidencePanel';
import { GalvoCaptureChecklist } from './GalvoCaptureChecklist';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '../../shared/Button';
import { Field } from '../../shared/Field';
import { TextInput } from '../../shared/TextInput';
import { TextArea } from '../../shared/TextArea';
import { dialogControlClassName } from '../../shared/DialogPrimitives';
import { SegmentedControl } from '../../shared/SegmentedControl';
import { useReportDossier, useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import type { MotionKind, OnboardingPeripherals } from '../../../types/onboarding';

const PERIPHERAL_KEYS: ReadonlyArray<keyof OnboardingPeripherals> = [
  'homing',
  'autofocus',
  'air_assist',
  'door_interlock',
  'camera',
  'rotary',
];

export function DossierStep({ setup }: { setup?: SetupHandler }) {
  const { t } = useTranslation();
  const dossier = useReportDossier();
  const specs = useOnboardingStore(s => s.evidence.ownerSpecs);
  const updateEvidence = useOnboardingStore(s => s.updateEvidence);
  const hasEvidence = useOnboardingStore((s) => !!(s.evidence.configuration?.length || s.evidence.connect?.trace.frames ||
    s.evidence.idle?.trace.frames || s.evidence.supplements?.length || s.evidence.trials?.length));
  const advanced = useOnboardingStore(s => s.advancedCapture || !!s.evidence.request);
  const replyToEmail = useOnboardingStore((s) => s.replyToEmail);
  const networkOnly = useOnboardingStore((s) => s.networkOnly);
  const manual = useOnboardingStore((s) => s.manual);
  const busy = useOnboardingStore((s) => s.busy);
  const updateDossier = useOnboardingStore((s) => s.updateDossier);
  const setReplyToEmail = useOnboardingStore((s) => s.setReplyToEmail);
  const goToStep = useOnboardingStore((s) => s.goToStep);
  const galvoReview = useOnboardingStore((s) => s.galvoReview !== null);
  const stageAndReview = useOnboardingStore((s) => s.stageAndReview);
  const triage = useOnboardingStore((s) => s.triage);
  const captureMode = useOnboardingStore((s) => s.captureMode);
  const setCaptureMode = useOnboardingStore((s) => s.setCaptureMode);
  const remote = useRemoteHostStore((s) => s.enabled);

  const hasGalvoUsb = Boolean(triage?.diff.usb_devices.some(
    (d) => (d.vendor_id === 0x04b4 && d.product_id === 0x1004) || (d.vendor_id === 0x9588 && d.product_id === 0x9899),
  ));
  const showGalvoChecklist = !galvoReview && !remote && (
    dossier.motion_kind === 'galvo' || captureMode === 'followup' || hasGalvoUsb
  );
  const captureModeOptions: ReadonlyArray<{ value: CaptureMode; label: string }> = [
    { value: 'full', label: t('dialog.onboarding.checklist.mode_full') },
    { value: 'followup', label: t('dialog.onboarding.checklist.mode_followup') },
  ];

  const [widthText, setWidthText] = useState(
    dossier.workspace_mm ? String(dossier.workspace_mm[0]) : '',
  );
  const [heightText, setHeightText] = useState(
    dossier.workspace_mm ? String(dossier.workspace_mm[1]) : '',
  );
  const [modelError, setModelError] = useState<string | null>(null);

  // An adapter label alone cannot identify a laser. Leave reports possible
  // for owners who only have a device name or a USB capture.
  const adapterOnly = /^\d+(?:[.,]\d+)?\s*(?:w|watts?|вт|瓦)$/iu.test(dossier.brand_and_model.trim()) ||
    /^(?:(?:pci|usb)[ -]?serial(?: (?:port|device))?|usb[ -]?serial[ -]?ch34[01]|com\d+)(?: \(com\d+\))?$/i
    .test(dossier.brand_and_model.trim());

  const motionOptions: ReadonlyArray<{ value: MotionKind; label: string }> = [
    { value: 'gantry', label: t('dialog.onboarding.motion_gantry') },
    { value: 'galvo', label: t('dialog.onboarding.motion_galvo') },
    { value: 'unknown', label: t('dialog.onboarding.motion_unknown') },
  ];

  const saveDimensions = () => {
    const w = Number(widthText);
    const h = Number(heightText);
    const workspace_mm: [number, number] | null =
      widthText.trim() && heightText.trim() && Number.isFinite(w) && Number.isFinite(h) && w > 0 && h > 0
        ? [w, h]
        : null;
    updateDossier({ workspace_mm });
  };

  const handleReview = async () => {
    if (!dossier.brand_and_model.trim()) {
      setModelError(t('dialog.onboarding.validation_model_required'));
      return;
    }
    setModelError(null);
    saveDimensions();
    await stageAndReview();
  };

  return (
    <div className="space-y-3" data-testid="onboarding-dossier-step">
      <Field
        label={t('dialog.onboarding.field_brand_model')}
        error={modelError ?? undefined}
      >
        <TextInput
          label={t('dialog.onboarding.field_brand_model')}
          maxLength={200} value={dossier.brand_and_model}
          onChange={(value) => {
            setModelError(null);
            updateDossier({ brand_and_model: value });
          }}
          placeholder={t('dialog.onboarding.field_brand_model_placeholder')}
          inputWidthClassName="w-64"
          data-testid="onboarding-model-input"
        />
      </Field>

      {adapterOnly && (
        <p role="status" className="text-hint text-bb-warning-fg">{t('dialog.onboarding.model_hint')}</p>
      )}
      {setup && !advanced && !hasEvidence && <PresetMatches query={dossier.brand_and_model} setup={setup} galvo={dossier.motion_kind === 'galvo'} disabled={busy} />}
      {!galvoReview && <ReportQuestion />}
      {hasEvidence && <div className="flex items-center justify-between gap-2">
        <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.evidence.shortPath')}</p>
        <Button tone="primary" disabled={busy} onClick={() => void handleReview()}>
          {t('dialog.onboarding.evidence.quickReview')}
        </Button>
      </div>}

      <details className="space-y-3" open={galvoReview || undefined}>
        <summary className="cursor-pointer text-label">{t('dialog.onboarding.field_laser_sources')} · {t('dialog.onboarding.field_work_area')} · {t('dialog.onboarding.field_extras')}</summary>
      <Field label={t('dialog.onboarding.field_laser_sources')}>
        <TextInput
          label={t('dialog.onboarding.field_laser_sources')}
          maxLength={300} value={dossier.laser_sources}
          onChange={(value) => updateDossier({ laser_sources: value })}
          placeholder={t('dialog.onboarding.field_laser_sources_placeholder')}
          inputWidthClassName="w-64"
          data-testid="onboarding-sources-input"
        />
      </Field>

      <Field label={t('dialog.onboarding.field_motion_kind')}>
        <SegmentedControl
          label={t('dialog.onboarding.field_motion_kind')}
          value={dossier.motion_kind}
          options={motionOptions}
          onChange={(motion_kind) => updateDossier({ motion_kind })}
        />
      </Field>

      <Field label={t('dialog.onboarding.field_work_area')}>
        <div className="flex items-center gap-1.5">
          <input type="number" min={1} value={widthText}
            onChange={(e) => setWidthText(e.target.value)}
            aria-label={t('dialog.onboarding.field_work_width')}
            placeholder={t('dialog.onboarding.field_work_width')}
            className={`${dialogControlClassName} w-24`}
          />
          <span className="text-label text-bb-text-muted" aria-hidden="true">×</span>
          <input type="number" min={1} value={heightText}
            onChange={(e) => setHeightText(e.target.value)}
            aria-label={t('dialog.onboarding.field_work_height')}
            placeholder={t('dialog.onboarding.field_work_height')}
            className={`${dialogControlClassName} w-24`}
          />
        </div>
      </Field>

      <div className="space-y-1.5">
        <div className="text-label text-bb-text-soft">
          {t('dialog.onboarding.field_extras')}
        </div>
        <div className="grid grid-cols-3 gap-2">
          {PERIPHERAL_KEYS.map((key) => (
            <label
              key={key}
              className="flex cursor-pointer items-center gap-1.5 text-label text-bb-text"
            >
              <input type="checkbox"
                checked={dossier.peripherals[key]}
                onChange={(e) =>
                  updateDossier({
                    peripherals: { ...dossier.peripherals, [key]: e.target.checked },
                  })
                }
              />
              <span>{t(`dialog.onboarding.extra_${key}`)}</span>
            </label>
          ))}
        </div>
      </div>

      <Field label={t('dialog.onboarding.field_manual_url')}>
        <TextInput
          label={t('dialog.onboarding.field_manual_url')}
          type="url"
          maxLength={1024} value={dossier.manual_url ?? ''}
          onChange={(value) =>
            updateDossier({ manual_url: value.trim() ? value : null })
          }
          placeholder={t('dialog.onboarding.field_manual_url_placeholder')}
          inputWidthClassName="w-64"
        />
      </Field>
      </details>
      <label className="flex cursor-pointer items-center gap-2 text-label text-bb-text">
        <input type="checkbox"
          checked={dossier.willing_to_test}
          onChange={(e) => updateDossier({ willing_to_test: e.target.checked })}
          data-testid="onboarding-willing-to-test"
        />
        <span>{t('dialog.onboarding.field_willing_to_test')}</span>
      </label>

      <Field label={t('dialog.onboarding.field_optional_email')}>
        <TextInput
          label={t('dialog.onboarding.field_optional_email')}
          type="email"
          maxLength={320} value={replyToEmail}
          onChange={setReplyToEmail}
          placeholder={t('dialog.onboarding.field_optional_email_placeholder')}
          inputWidthClassName="w-64"
        />
      </Field>

      {dossier.willing_to_test && !replyToEmail.trim() &&
        <p role="status" className="text-hint text-bb-warning-fg">{t('dialog.onboarding.email_hint')}</p>}

      <TextArea
        label={t('dialog.onboarding.field_notes')}
        rows={3}
        maxLength={8000} value={dossier.notes}
        onChange={(value) => updateDossier({ notes: value })}
        placeholder={t('dialog.onboarding.field_notes_placeholder')}
      />

      {!galvoReview && (
        <div className="space-y-1.5 rounded-bb-control border border-bb-border bg-bb-bg p-2.5" data-testid="dossier-capture-mode">
          <div className="text-label font-medium text-bb-text">
            {t('dialog.onboarding.checklist.mode_label')}
          </div>
          <SegmentedControl
            label={t('dialog.onboarding.checklist.mode_label')}
            value={captureMode}
            options={captureModeOptions}
            onChange={setCaptureMode}
          />
          <p className="text-hint text-bb-text-muted">
            {t(captureMode === 'followup'
              ? 'dialog.onboarding.checklist.mode_followup_hint'
              : 'dialog.onboarding.checklist.mode_full_hint')}
          </p>
        </div>
      )}

      {showGalvoChecklist && <GalvoCaptureChecklist />}

      {!galvoReview && (
        <details>
          <summary className="cursor-pointer">{t('dialog.onboarding.evidence.ownerSpecs')}</summary>
          <p className="my-2 text-hint text-bb-text-muted">{t('dialog.onboarding.evidence.specHint')}</p>
          {specFields.map(key => (
            <label key={key} className="mb-2 block">
              {t('dialog.onboarding.evidence.' + key)}
              <textarea className="block w-full rounded-bb-control border border-bb-border bg-bb-bg p-2"
                rows={2} maxLength={600} disabled={busy} value={specs?.[key] ?? ''}
                onChange={event => {
                  const next = { ...specs, [key]: event.target.value };
                  updateEvidence({ ownerSpecs: ownerSpecs(next) ? next : undefined });
                }} />
            </label>
          ))}
        </details>
      )}

      {!galvoReview && (
        <details className="space-y-2" open={advanced || hasEvidence || undefined}>
          <summary className="cursor-pointer text-label">{t('dialog.onboarding.evidence.moreDetails')}</summary>
          <EvidencePanel />
        </details>
      )}

      <div className="flex justify-between pt-2">
        {!galvoReview && <Button
          tone="default"
          disabled={busy}
          onClick={() => {
            saveDimensions();
            goToStep(networkOnly || manual ? 'scan' : 'found');
          }}
        >
          {t('dialog.onboarding.back_button')}
        </Button>}
        <Button
          tone="primary"
          busy={busy}
          onClick={() => void handleReview()}
          data-testid="onboarding-review-send-btn"
        >
          {t('dialog.onboarding.review_and_send_button')}
        </Button>
      </div>
    </div>
  );
}
