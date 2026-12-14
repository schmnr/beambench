import { useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { X } from '../../icons';
import { useFocusTrap } from '../../hooks/useFocusTrap';
import { wrapBackendError } from '../../i18n/errors';
import { useOnboardingStore } from '../../stores/onboardingStore';
import { DossierStep } from './onboarding/DossierStep';
import { FoundStep } from './onboarding/FoundStep';
import { ReviewStep } from './onboarding/ReviewStep';
import { ScanStep } from './onboarding/ScanStep';
import { SentStep } from './onboarding/SentStep';

export interface LaserOnboardingDialogProps {
  onClose: () => void;
  onSetupKnownController?: () => void;
}

export function LaserOnboardingDialog({
  onClose,
  onSetupKnownController,
}: LaserOnboardingDialogProps) {
  const { t } = useTranslation();
  const step = useOnboardingStore((s) => s.step);
  const error = useOnboardingStore((s) => s.error);
  const reset = useOnboardingStore((s) => s.reset);
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(dialogRef, true);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        reset();
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onClose, reset]);

  const handleClose = () => {
    reset();
    onClose();
  };

  const handleSetupKnown = () => {
    reset();
    onClose();
    onSetupKnownController?.();
  };

  const stepHeading =
    step === 'scan'
      ? t('dialog.onboarding.title_scan')
      : step === 'found'
        ? t('dialog.onboarding.title_found')
        : step === 'dossier'
          ? t('dialog.onboarding.title_dossier')
          : step === 'review'
            ? t('dialog.onboarding.title_review')
            : t('dialog.onboarding.title_sent');

  return (
    <div
      ref={dialogRef}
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

          {step === 'scan' && <ScanStep />}
          {step === 'found' && <FoundStep onSetupKnownController={handleSetupKnown} />}
          {step === 'dossier' && <DossierStep />}
          {step === 'review' && <ReviewStep />}
          {step === 'sent' && <SentStep onDone={handleClose} />}
        </div>
      </div>
    </div>
  );
}
