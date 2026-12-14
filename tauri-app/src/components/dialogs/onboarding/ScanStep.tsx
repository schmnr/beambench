import { useTranslation } from 'react-i18next';
import { Button } from '../../shared/Button';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';

export function ScanStep({ resuming = false }: { resuming?: boolean }) {
  const { t } = useTranslation();
  const remoteMode = useRemoteHostStore((s) => s.enabled);
  const goToStep = useOnboardingStore((s) => s.goToStep);
  const scanPhase = useOnboardingStore((s) => s.scanPhase);
  const busy = useOnboardingStore((s) => s.busy);
  const captureBaseline = useOnboardingStore((s) => s.captureBaseline);
  const captureAttached = useOnboardingStore((s) => s.captureAttached);
  const skipToNetworkDossier = useOnboardingStore((s) => s.skipToNetworkDossier);

  return (
    <div className="space-y-4" data-testid="onboarding-scan-step">
      {remoteMode && (
        <div
          role="alert"
          data-testid="onboarding-remote-mode-warning"
          className="rounded border border-bb-warning-border bg-bb-warning-bg px-3 py-2 text-xs text-bb-warning-fg"
        >
          {t('dialog.onboarding.remote_mode_blocked')}
        </div>
      )}

      {scanPhase === 'before' ? (
        <div className="space-y-3">
          <p className="text-sm text-bb-text">
            {t('dialog.onboarding.scan_before_prompt')}
          </p>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              tone="primary"
              busy={busy}
              disabled={remoteMode}
              onClick={() => void captureBaseline()}
              data-testid="onboarding-scan-before-btn"
            >
              {t('dialog.onboarding.scan_button')}
            </Button>
            {!resuming && (
              <Button
                disabled={busy}
                onClick={() => goToStep('simulate')}
                data-testid="onboarding-simulate-btn"
              >
                {t('dialog.onboarding.simulate')}
              </Button>
            )}
          </div>
        </div>
      ) : (
        <div className="space-y-3">
          <p className="text-sm text-bb-text">
            {t('dialog.onboarding.scan_after_prompt')}
          </p>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              tone="primary"
              busy={busy}
              disabled={remoteMode}
              onClick={() => void captureAttached()}
              data-testid="onboarding-scan-after-btn"
            >
              {t('dialog.onboarding.scan_again_button')}
            </Button>
          </div>
        </div>
      )}

      {!resuming && (
        <div className="border-t border-bb-border pt-3">
          <button
            type="button"
            className="text-xs text-bb-accent underline underline-offset-2 hover:text-bb-accent-hover"
            disabled={busy}
            onClick={skipToNetworkDossier}
            data-testid="onboarding-network-skip-btn"
          >
            {t('dialog.onboarding.network_laser_link')}
          </button>
        </div>
      )}
    </div>
  );
}
