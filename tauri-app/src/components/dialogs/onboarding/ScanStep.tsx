import { PresetMatches, type SetupHandler } from '../../machine/PresetMatches';
import { TextInput } from '../../shared/TextInput';
import { useTranslation } from 'react-i18next';
import { Button } from '../../shared/Button';
import { DIALOG_TONE, DialogNotice } from '../../shared/DialogPrimitives';
import { SegmentedControl } from '../../shared/SegmentedControl';
import type { CaptureMode } from '../../../services/laserEvidence';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { isUsbCaptureUnsupportedPlatform } from '../../../utils/platform';

export function OnboardingPresetSearch({ setup }: { setup?: SetupHandler }) {
  const { t } = useTranslation();
  const model = useOnboardingStore(s => s.dossier.brand_and_model);
  const updateDossier = useOnboardingStore(s => s.updateDossier);
  const busy = useOnboardingStore((s) => s.busy);
  return (
    <>
      <TextInput stacked label={t('dialog.onboarding.search_preset')} value={model} disabled={busy}
        onChange={brand_and_model => updateDossier({ brand_and_model })} maxLength={200}
        placeholder={t('dialog.onboarding.field_brand_model_placeholder')} />
      <PresetMatches query={model} setup={setup} disabled={busy} />
    </>
  );
}

export function ScanStep({ resuming = false, setup }: { resuming?: boolean; setup?: SetupHandler }) {
  const { t } = useTranslation();
  const remoteMode = useRemoteHostStore((s) => s.enabled);
  const goToStep = useOnboardingStore((s) => s.goToStep);
  const scanPhase = useOnboardingStore((s) => s.scanPhase);
  const advanced = useOnboardingStore((s) => s.advancedCapture);
  const blind = useOnboardingStore((s) => !!s.evidence.unknown);
  const update = useOnboardingStore((s) => s.updateEvidence);
  const scanFailed = useOnboardingStore(s => s.scanOutcome === 'scan_failed');
  const manual = useOnboardingStore((s) => s.manualReport);
  const busy = useOnboardingStore((s) => s.busy);
  const captureBaseline = useOnboardingStore((s) => s.captureBaseline);
  const captureAttached = useOnboardingStore((s) => s.captureAttached);
  const skipToNetworkDossier = useOnboardingStore((s) => s.skipToNetworkDossier);
  const captureMode = useOnboardingStore((s) => s.captureMode);
  const setCaptureMode = useOnboardingStore((s) => s.setCaptureMode);
  const usbCaptureUnsupported = isUsbCaptureUnsupportedPlatform();

  const captureModeOptions: ReadonlyArray<{ value: CaptureMode; label: string }> = [
    { value: 'full', label: t('dialog.onboarding.checklist.mode_full') },
    { value: 'followup', label: t('dialog.onboarding.checklist.mode_followup') },
  ];

  return (
    <div className="space-y-4" data-testid="onboarding-scan-step">
      {remoteMode && (
        <DialogNotice tone={DIALOG_TONE.warning} role="alert" testId="onboarding-remote-mode-warning">
          {t('dialog.onboarding.remote_mode_blocked')}
        </DialogNotice>
      )}

      {!resuming && scanPhase === 'before' && (
        <div className="space-y-2 border-b border-bb-border pb-3">
          <div className="space-y-1.5" data-testid="onboarding-capture-mode-picker">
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
            {usbCaptureUnsupported && (
              <p className="text-hint text-bb-text-muted" data-testid="scan-windows-requirement-hint">
                {t('dialog.onboarding.evidence.usbWindowsOnly')}
              </p>
            )}
          </div>
          <OnboardingPresetSearch setup={setup} />
          <p className="text-label text-bb-text-muted">{t('dialog.onboarding.evidence.start')}</p>
        </div>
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
            {advanced && !resuming && (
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
          <Button tone="quiet" disabled={busy} wrap onClick={manual}>{t(scanFailed ? 'dialog.onboarding.report_scan' : 'dialog.onboarding.evidence.manual')}</Button>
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
      {!resuming && (
        <label className="flex items-center gap-2 text-label">
          <input type="checkbox" checked={advanced} disabled={busy || blind}
            onChange={event => useOnboardingStore.setState({ advancedCapture: event.target.checked })} />
          {t('dialog.onboarding.evidence.advancedCapture')}
        </label>
      )}
      {advanced && !remoteMode && !resuming && (
        <label className="block text-label">
          <input type="checkbox" checked={blind} disabled={busy}
            onChange={event => update({ unknown: event.target.checked })} />
          {t('dialog.onboarding.evidence.neutralMode')}
        </label>
      )}
    </div>
  );
}
