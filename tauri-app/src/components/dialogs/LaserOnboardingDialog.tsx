import { Button } from '../shared/Button';
import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { X } from '../../icons';
import { wrapBackendError } from '../../i18n/errors';
import { useOnboardingStore, type OnboardingWizardStep } from '../../stores/onboardingStore';
import {
  controllerSetup, type ControllerSetup, type LaserFingerprint, type MotionKind, type OnboardingDossierInput, type RememberedLaser,
} from '../../types/onboarding';
import type { CaptureMode } from '../../services/laserEvidence';
import { resumeMatch, type LaserNews, type StartupNotice } from '../../services/onboardingNews';
import { refreshLaserCatalog } from '../../services/laserCatalog';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogNotice, DialogSectionHeader } from '../shared/DialogPrimitives';
import { IconButton } from '../shared/IconButton';
import { DraftStep } from './onboarding/DraftStep';
import { TryStep } from './onboarding/TryStep';
import { DossierStep } from './onboarding/DossierStep';
import { FoundStep } from './onboarding/FoundStep';
import { ReviewStep } from './onboarding/ReviewStep';
import { ScanStep } from './onboarding/ScanStep';
import { SentStep } from './onboarding/SentStep';

type SetupHandler = (target: ControllerSetup) => void;
export interface OnboardingOpenOptions {
  mode?: CaptureMode;
  motionKind?: MotionKind;
  previousReportId?: string;
}

const OnboardingContext = createContext<{
  active: boolean;
  openJcz: (dossier: OnboardingDossierInput, port: string, setup?: SetupHandler) => void;
  open: (setup: SetupHandler, notice?: StartupNotice, model?: string, options?: OnboardingOpenOptions) => void;
  /** Opens the wizard on Review, to send what galvo laser setup read. */
  openReview: (
    dossier: OnboardingDossierInput,
    fingerprint: LaserFingerprint | null,
    recordId?: string | null,
    setup?: SetupHandler,
  ) => void;
}>({
  active: false,
  openJcz: () => { throw new Error('OnboardingHost is missing'); },
  open: () => { throw new Error('OnboardingHost is missing'); },
  openReview: () => { throw new Error('OnboardingHost is missing'); },
});

export function useOnboardingHost() {
  return useContext(OnboardingContext);
}

// The wizard and its backend session are shared by every launch point.
export function OnboardingHost({ children }: { children: ReactNode }) {
  const [request, setRequest] = useState<{ setup?: SetupHandler; notice?: StartupNotice } | null>(null);
  const open = (setup: SetupHandler, notice?: StartupNotice, model?: string, options?: OnboardingOpenOptions) => {
    if (!request) {
      const store = useOnboardingStore.getState();
      if (model || options?.motionKind) {
        store.updateDossier({
          ...(model ? { brand_and_model: model } : {}),
          ...(options?.motionKind ? { motion_kind: options.motionKind } : {}),
        });
      }
      if (options?.mode) store.setCaptureMode(options.mode);
      if (options && 'previousReportId' in options) {
        store.updateEvidence({ previous: options.previousReportId });
      }
    }
    setRequest((current) => current ?? { setup, notice });
  };
  const openJcz = (dossier: OnboardingDossierInput, port: string, setup?: SetupHandler) => {
    if (request) return;
    void useOnboardingStore.getState().startReview(dossier, null, port);
    setRequest({ setup });
  };
  const openReview = (
    dossier: OnboardingDossierInput,
    fingerprint: LaserFingerprint | null,
    recordId?: string | null,
    setup?: SetupHandler,
  ) => {
    if (request) return;
    void useOnboardingStore.getState().startReview(dossier, fingerprint, undefined, recordId);
    setRequest({ setup });
  };

  return (
    <OnboardingContext.Provider value={{ active: !!request, open, openReview, openJcz }}>
      {children}
      {request && (
        <LaserOnboardingDialog
          resumeLaser={request.notice?.laser}
          news={request.notice?.news}
          onSetupKnownController={request.setup}
          onClose={() => setRequest(null)}
        />
      )}
    </OnboardingContext.Provider>
  );
}

const TITLE_ID = 'laser-onboarding-heading';
const STEPS: readonly OnboardingWizardStep[] = ['scan', 'found', 'dossier', 'review', 'sent'];
/** A Wi-Fi or network laser skips the scan result and goes straight to the details. */
const NETWORK_STEPS: readonly OnboardingWizardStep[] = STEPS.filter((name) => name !== 'found');

/** The wizard has always opened on its first control (Close). */
function firstEnabledButton(dialog: HTMLElement): HTMLElement | null {
  return dialog.querySelector<HTMLElement>('button:not([disabled])');
}

export interface LaserOnboardingDialogProps {
  onClose: () => void;
  resumeLaser?: RememberedLaser;
  news?: LaserNews;
  onSetupKnownController?: SetupHandler;
}

export function LaserOnboardingDialog({
  onClose,
  resumeLaser,
  news,
  onSetupKnownController,
}: LaserOnboardingDialogProps) {
  const { t } = useTranslation();
  const step = useOnboardingStore((s) => s.step);
  const triage = useOnboardingStore((s) => s.triage);
  const probedPort = useOnboardingStore((s) => s.probedPort);
  const saved = useOnboardingStore((s) => Boolean(s.savedReportPath));
  const delivering = useOnboardingStore((s) => s.delivering);
  const error = useOnboardingStore((s) => s.error);
  const reset = useOnboardingStore((s) => s.reset);
  const manual = useOnboardingStore((s) => s.manual);
  const busy = useOnboardingStore((s) => s.busy);
  const networkOnly = useOnboardingStore((s) => s.networkOnly);
  const galvoReview = useOnboardingStore((s) => s.galvoReview);
  const galvoStaged = useOnboardingStore((s) => s.galvoStaged);

  // Opening the wizard looks for laser news, whatever the startup check setting.
  useEffect(() => { refreshLaserCatalog(); }, []);

  // While a report is being delivered Escape does nothing, and, as before,
  // it does not reach anything behind the wizard either.
  useEffect(() => {
    if (!delivering) return undefined;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented) event.stopPropagation();
    };
    document.addEventListener('keydown', onKeyDown);
    return () => document.removeEventListener('keydown', onKeyDown);
  }, [delivering]);

  const handleClose = () => {
    reset();
    onClose();
  };

  const choosePreset = !resumeLaser && onSetupKnownController ? (target: ControllerSetup) => {
    if (target.kind !== 'preset' || busy || delivering) return;
    handleClose();
    onSetupKnownController(target);
  } : undefined;

  const handleSetupKnown = () => {
    const { triage, probedPort } = useOnboardingStore.getState();
    if (!triage || triage.tier !== 'known_protocol') return;
    if (resumeLaser && resumeMatch(resumeLaser, news, triage, probedPort) !== 'matched') return;
    const target = controllerSetup(triage, probedPort);
    reset();
    onClose();
    onSetupKnownController?.(target);
  };

  const stepName = (name: OnboardingWizardStep) =>
    name === 'scan'
      ? t('dialog.onboarding.title_scan')
      : name === 'found'
        ? t('dialog.onboarding.title_found')
        : name === 'draft'
          ? t('dialog.onboarding.draft')
          : name === 'simulate'
            ? t('dialog.onboarding.simulate')
            : name === 'dossier'
              ? t('dialog.onboarding.title_dossier')
              : name === 'review'
                ? t('dialog.onboarding.title_review')
                : saved ? t('dialog.feedback.report_saved') : t('dialog.onboarding.title_sent');

  // A remembered device may have moved. Reconfirm it before offering any action.
  const next = news?.new_steps[0];
  const request = news?.new_recording_requests[0];
  const nextTitle = request ? t(request.title_key) : next === 'stop' ? t('dialog.quality_test.stop')
    : next ? t(`dialog.onboarding.${next}`)
    : null;
  const match = resumeLaser && triage ? resumeMatch(resumeLaser, news, triage, probedPort) : undefined;
  const showNext = step === 'scan' || (step === 'found' && match === 'matched');

  const steps = resumeLaser && !request && (step === 'scan' || step === 'found' || step === 'simulate') ? STEPS.slice(0, 2) : networkOnly || manual ? NETWORK_STEPS : STEPS;
  // Draft and Try branch off What was found, so that step stays marked.
  const current = steps.indexOf(step === 'draft' || step === 'simulate' ? 'found' : step);

  return createPortal(
    <MovableResizableDialogFrame
      title={stepName(step)}
      titleId={TITLE_ID}
      testId="laser-onboarding-dialog"
      initialWidth={580}
      initialHeight={620}
      fitContent
      minWidth={420}
      minHeight={360}
      onRequestClose={handleClose}
      closeOnEscape={!delivering}
      initialFocus={firstEnabledButton}
      zIndexClassName="z-[9750]"
      headerActions={(
        <IconButton
          size="header"
          icon={<X size={14} />}
          label={t('common.close')}
          disabled={delivering}
          onClick={handleClose}
        />
      )}
    >
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto px-[18px] py-3">
        {error && (
          <DialogNotice tone={DIALOG_TONE.error} role="alert" testId="onboarding-error">
            {wrapBackendError(error)}
          </DialogNotice>
        )}

        {step === 'found' && match === 'mismatch' && (
          <DialogNotice tone={DIALOG_TONE.warning} role="alert">
            {t('dialog.onboarding.different_laser')}
          </DialogNotice>
        )}

        <section className="overflow-hidden rounded-bb-panel bg-bb-panel shadow-bb-panel">
          <DialogSectionHeader
            title={t('panels.machine.preset.laser_not_listed')}
            description={galvoReview ? undefined : (
              <ol className="flex flex-wrap gap-x-4 gap-y-1">
                {steps.map((name, index) => (
                  <li
                    key={name}
                    aria-current={index === current ? 'step' : undefined}
                    className={index === current ? 'font-semibold text-bb-accent' : 'text-bb-text-muted'}
                  >
                    {`${index + 1}. ${stepName(name)}`}
                  </li>
                ))}
              </ol>
            )}
          />
          <div className="space-y-3 p-3">
            {showNext && resumeLaser && news?.laser_id === resumeLaser.id && nextTitle && (
              <div className="border-b border-bb-border pb-3 text-label text-bb-text" data-testid="onboarding-next">
                {resumeLaser.brand_and_model} · {nextTitle}
                <p className="mt-1 text-hint text-bb-text-muted">
                  {!request && next ? t('dialog.onboarding.check_unavailable') : t('dialog.onboarding.evidence.follow')}
                  {match === 'matched' && request && t(request.instruction_key, { defaultValue: '' })}
                </p>
              </div>
            )}
            {step === 'found' && match === 'matched' && resumeLaser && (request || next) && (
              <Button disabled={busy} onClick={() => {
                const store = useOnboardingStore.getState();
                store.updateEvidence({
                  request: request?.id ?? next,
                  recordingId: request?.id,
                  ...(resumeLaser.last_report_id ? { previous: resumeLaser.last_report_id } : {}),
                  limit: Math.max(1, Math.min(12, request?.max_seconds ?? 12)),
                });
                store.updateDossier({ brand_and_model: resumeLaser.brand_and_model });
                useOnboardingStore.setState({ fingerprintOverride: resumeLaser.fingerprint });
                store.goToStep('dossier');
              }}>{t('dialog.onboarding.evidence.respond')}</Button>
            )}
            {step === 'scan' && <ScanStep setup={choosePreset} resuming={!!resumeLaser} />}
            {step === 'draft' && <DraftStep onClose={handleClose} />}
            {step === 'simulate' && <TryStep />}
            {step === 'found' && (
              <FoundStep
                setup={choosePreset}
                resumeLaser={resumeLaser}
                match={match}
                onSetupKnownController={onSetupKnownController && handleSetupKnown}
              />
            )}
            {step === 'dossier' && <DossierStep setup={choosePreset} />}
            {step === 'review' && galvoReview && !galvoStaged && busy && (
              <p role="status" className="text-label text-bb-text-muted">{t('dialog.feedback.loading')}</p>
            )}
            {step === 'review' && (!galvoReview || galvoStaged) && <ReviewStep setup={choosePreset} />}
            {step === 'sent' && <SentStep onDone={handleClose} />}
          </div>
        </section>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
