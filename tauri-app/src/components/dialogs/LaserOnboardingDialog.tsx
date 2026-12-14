import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { X } from '../../icons';
import { useFocusTrap } from '../../hooks/useFocusTrap';
import { wrapBackendError } from '../../i18n/errors';
import { useOnboardingStore } from '../../stores/onboardingStore';
import { controllerSetup, type ControllerSetup, type RememberedLaser } from '../../types/onboarding';
import { resumeMatch, type LaserNews, type StartupNotice } from '../../services/onboardingNews';
import { DraftStep } from './onboarding/DraftStep';
import { TryStep } from './onboarding/TryStep';
import { DossierStep } from './onboarding/DossierStep';
import { FoundStep } from './onboarding/FoundStep';
import { ReviewStep } from './onboarding/ReviewStep';
import { ScanStep } from './onboarding/ScanStep';
import { SentStep } from './onboarding/SentStep';

type SetupHandler = (target: ControllerSetup) => void;

const OnboardingContext = createContext<{
  active: boolean;
  open: (setup: SetupHandler, notice?: StartupNotice) => void;
}>({
  active: false,
  open: () => { throw new Error('OnboardingHost is missing'); },
});

export function useOnboardingHost() {
  return useContext(OnboardingContext);
}

// The wizard and its backend session are shared by every launch point.
export function OnboardingHost({ children }: { children: ReactNode }) {
  const [request, setRequest] = useState<{ setup: SetupHandler; notice?: StartupNotice } | null>(null);
  const open = (setup: SetupHandler, notice?: StartupNotice) => {
    setRequest((current) => current ?? { setup, notice });
  };

  return (
    <OnboardingContext.Provider value={{ active: !!request, open }}>
      {children}
      {request && createPortal(
        <LaserOnboardingDialog
          resumeLaser={request.notice?.laser}
          news={request.notice?.news}
          onSetupKnownController={request.setup}
          onClose={() => setRequest(null)}
        />,
        document.body,
      )}
    </OnboardingContext.Provider>
  );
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
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(dialogRef, true);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented) {
        event.stopPropagation();
        if (delivering) return;
        event.preventDefault();
        reset();
        onClose();
      }
    };
    document.addEventListener('keydown', onKeyDown);
    return () => document.removeEventListener('keydown', onKeyDown);
  }, [onClose, reset, delivering]);

  const handleClose = () => {
    reset();
    onClose();
  };

  const handleSetupKnown = () => {
    const { triage, probedPort } = useOnboardingStore.getState();
    if (!triage || triage.tier !== 'known_protocol') return;
    if (resumeLaser && resumeMatch(resumeLaser, news, triage, probedPort) !== 'matched') return;
    const target = controllerSetup(triage, probedPort);
    reset();
    onClose();
    onSetupKnownController?.(target);
  };

  const stepHeading = {
    scan: t('dialog.onboarding.title_scan'),
    found: t('dialog.onboarding.title_found'),
    draft: t('dialog.onboarding.draft'),
    simulate: t('dialog.onboarding.simulate'),
    dossier: t('dialog.onboarding.title_dossier'),
    review: t('dialog.onboarding.title_review'),
    sent: saved ? t('dialog.feedback.report_saved') : t('dialog.onboarding.title_sent'),
  }[step];

  // A remembered device may have moved. Reconfirm it before offering any action.
  const next = news?.new_steps[0];
  const request = news?.new_recording_requests[0];
  const nextTitle = next === 'stop' ? t('dialog.quality_test.stop')
    : next ? t(`dialog.onboarding.${next}`)
    : request ? t(request.title_key) : null;
  const match = resumeLaser && triage ? resumeMatch(resumeLaser, news, triage, probedPort) : undefined;
  const showNext = step === 'scan' || (step === 'found' && match === 'matched');

  return (
    <div
      ref={dialogRef}
      data-bb-dialog-frame
      role="dialog"
      aria-modal="true"
      aria-labelledby="laser-onboarding-heading"
      data-testid="laser-onboarding-dialog"
      className="fixed inset-0 z-[9750] flex items-center justify-center bg-black/35 px-4"
    >
      <div className="flex max-h-[90vh] w-[580px] max-w-full flex-col rounded-lg border border-bb-border bg-bb-panel shadow-2xl">
        <div className="flex items-center justify-between border-b border-bb-border px-5 py-3">
          <h2 id="laser-onboarding-heading" className="text-sm font-semibold text-bb-text">
            {stepHeading}
          </h2>
          <button
            type="button"
            aria-label={t('common.close')}
            disabled={delivering}
            onClick={handleClose}
            className="rounded p-1 text-bb-text-dim hover:bg-bb-hover"
          >
            <X size={16} />
          </button>
        </div>

        <div className="min-h-0 flex-1 overflow-auto px-5 py-4">
          {error && (
            <div
              role="alert"
              data-testid="onboarding-error"
              className="mb-3 rounded border border-bb-error-border bg-bb-error-bg px-3 py-2 text-xs text-bb-error-fg"
            >
              {wrapBackendError(error)}
            </div>
          )}

          {showNext && resumeLaser && news?.laser_id === resumeLaser.id && nextTitle && (
            <div className="mb-4 border-b border-bb-border pb-3 text-sm text-bb-text" data-testid="onboarding-next">
              {resumeLaser.brand_and_model} · {nextTitle}
              <p className="mt-1 text-xs text-bb-text-muted">
                {next ? t('dialog.onboarding.check_unavailable') : t('dialog.onboarding.recording_unavailable')}
              </p>
            </div>
          )}
          {step === 'scan' && <ScanStep resuming={!!resumeLaser} />}
          {step === 'draft' && <DraftStep onClose={handleClose} />}
          {step === 'simulate' && <TryStep />}
          {step === 'found' && (
            <FoundStep resumeLaser={resumeLaser} match={match}
              onSetupKnownController={onSetupKnownController && handleSetupKnown} />
          )}
          {step === 'dossier' && <DossierStep />}
          {step === 'review' && <ReviewStep />}
          {step === 'sent' && <SentStep onDone={handleClose} />}
        </div>
      </div>
    </div>
  );
}
