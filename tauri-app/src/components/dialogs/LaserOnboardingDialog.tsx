import { useEffect } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { X } from '../../icons';
import { wrapBackendError } from '../../i18n/errors';
import { useOnboardingStore, type OnboardingWizardStep } from '../../stores/onboardingStore';
import { controllerSetup, type ControllerSetup } from '../../types/onboarding';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogNotice, DialogSectionHeader } from '../shared/DialogPrimitives';
import { IconButton } from '../shared/IconButton';
import { DossierStep } from './onboarding/DossierStep';
import { FoundStep } from './onboarding/FoundStep';
import { ReviewStep } from './onboarding/ReviewStep';
import { ScanStep } from './onboarding/ScanStep';
import { SentStep } from './onboarding/SentStep';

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
  onSetupKnownController?: (target: ControllerSetup) => void;
}

export function LaserOnboardingDialog({
  onClose,
  onSetupKnownController,
}: LaserOnboardingDialogProps) {
  const { t } = useTranslation();
  const step = useOnboardingStore((s) => s.step);
  const saved = useOnboardingStore((s) => Boolean(s.savedReportPath));
  const delivering = useOnboardingStore((s) => s.delivering);
  const error = useOnboardingStore((s) => s.error);
  const reset = useOnboardingStore((s) => s.reset);
  const networkOnly = useOnboardingStore((s) => s.networkOnly);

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

  const handleSetupKnown = () => {
    const { triage, probedPort } = useOnboardingStore.getState();
    if (!triage || triage.tier !== 'known_protocol') return;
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
        : name === 'dossier'
          ? t('dialog.onboarding.title_dossier')
          : name === 'review'
            ? t('dialog.onboarding.title_review')
            : saved ? t('dialog.feedback.report_saved') : t('dialog.onboarding.title_sent');

  const steps = networkOnly ? NETWORK_STEPS : STEPS;
  const current = steps.indexOf(step);

  return createPortal(
    <MovableResizableDialogFrame
      title={stepName(step)}
      titleId={TITLE_ID}
      testId="laser-onboarding-dialog"
      initialWidth={580}
      initialHeight={620}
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

        <section className="overflow-hidden rounded-bb-panel bg-bb-panel shadow-bb-panel">
          <DialogSectionHeader
            title={t('panels.machine.preset.laser_not_listed')}
            description={(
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
            {step === 'scan' && <ScanStep />}
            {step === 'found' && <FoundStep onSetupKnownController={handleSetupKnown} />}
            {step === 'dossier' && <DossierStep />}
            {step === 'review' && <ReviewStep />}
            {step === 'sent' && <SentStep onDone={handleClose} />}
          </div>
        </section>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
