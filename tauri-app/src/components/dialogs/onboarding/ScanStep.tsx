import { useEffect, useState } from 'react';
import { invoke } from '../../../services/invoke';
import { G3Idle } from './G3Idle';
import { useTranslation } from 'react-i18next';
import { Button } from '../../shared/Button';
import { DIALOG_TONE, DialogNotice } from '../../shared/DialogPrimitives';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';

export function ScanStep({ resuming = false }: { resuming?: boolean }) {
  const { t } = useTranslation();
  const remoteMode = useRemoteHostStore((s) => s.enabled);
  const goToStep = useOnboardingStore((s) => s.goToStep);
  const scanPhase = useOnboardingStore((s) => s.scanPhase);
  const blind = useOnboardingStore((s) => !!s.evidence.unknown);
  const update = useOnboardingStore((s) => s.updateEvidence);
  const manual = useOnboardingStore((s) => s.manualReport);
  const busy = useOnboardingStore((s) => s.busy);
  const captureBaseline = useOnboardingStore((s) => s.captureBaseline);
  const captureAttached = useOnboardingStore((s) => s.captureAttached);
  const skipToNetworkDossier = useOnboardingStore((s) => s.skipToNetworkDossier);

  const [recording, setRecording] = useState(false);
  const [pilot, showPilot] = useState(false);
  useEffect(() => {
    if (remoteMode || resuming) return;
    let active = true;
    void Promise.resolve(invoke<boolean>('onboarding_has_pilot')).then((ok) => { if (active) showPilot(ok); }).catch(() => {});
    return () => { active = false; };
  }, [remoteMode, resuming]);
  const canRecord = pilot && !resuming && !remoteMode && scanPhase === 'before';
  if (recording && canRecord) {
    return <G3Idle disabled={busy} onBack={() => setRecording(false)} />;
  }

  return (
    <div className="space-y-4" data-testid="onboarding-scan-step">
      {remoteMode && (
        <DialogNotice tone={DIALOG_TONE.warning} role="alert" testId="onboarding-remote-mode-warning">
          {t('dialog.onboarding.remote_mode_blocked')}
        </DialogNotice>
      )}

      {!resuming && scanPhase === 'before' && (
        <p className="text-label text-bb-text-muted">{t('dialog.onboarding.evidence.start')}</p>
      )}
      {!remoteMode && !resuming && (
        <label className="block text-label">
          <input type="checkbox" checked={blind} disabled={busy}
            onChange={event => update({ unknown: event.target.checked })} />
          {t('dialog.onboarding.evidence.neutralMode')}
        </label>
      )}
      {scanPhase === 'before' ? (
        <div className="space-y-3">
          <p className="text-label text-bb-text">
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
          <p className="text-label text-bb-text">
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
        <div className="flex flex-wrap gap-2 border-t border-bb-border pt-3">
          <Button disabled={busy} wrap onClick={manual}>{t('dialog.onboarding.evidence.manual')}</Button>
          <Button
            tone="quiet"
            wrap
            disabled={busy}
            onClick={skipToNetworkDossier}
            data-testid="onboarding-network-skip-btn"
          >
            {t('dialog.onboarding.network_laser_link')}
          </Button>
        </div>
      )}
      {canRecord && !blind && (
        <div className="space-y-2 border-t border-bb-border pt-3">
          <p className="text-label text-bb-text">{t('dialog.onboarding.g3.choice')}</p>
          <Button disabled={busy} onClick={() => setRecording(true)}>{t('dialog.onboarding.g3.open')}</Button>
        </div>
      )}
    </div>
  );
}
