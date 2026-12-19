import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { listen } from '@tauri-apps/api/event';
import { invoke } from '../../../services/invoke';
import {
  followupFeatures,
  type FollowupFeature,
  type Trace,
} from '../../../services/laserEvidence';
import { useOnboardingStore, useReportDossier } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { isUsbCaptureUnsupportedPlatform } from '../../../utils/platform';
import { Button } from '../../shared/Button';
import { DIALOG_TONE, DialogNotice } from '../../shared/DialogPrimitives';
import { TextInput } from '../../shared/TextInput';

const ACCESSORY_KEYS = ['work_light', 'interlock', 'focus', 'sources', 'rotary', 'camera'] as const;
type AccessoryKey = typeof ACCESSORY_KEYS[number];

const STEP = {
  followupIdle: 'followup_idle',
  step1Idle: 'step1_idle',
  step2: 'step2',
  step3: 'step3',
  step4: 'step4',
  step5: 'step5',
} as const;

type CaptureRunner = { (): Promise<boolean> };

const OBSERVATION_BY_FEATURE: Record<FollowupFeature, string> = {
  work_light: 'work_light',
  frame: 'frame',
  rotary: 'rotary',
  focus: 'focus',
  interlock: 'interlock',
  sources: 'source',
  camera: 'camera',
  board_revision: 'board_revision',
};

function hasDuplex(trace?: Trace): boolean {
  if (!trace) return false;
  if (trace.frames?.length) {
    return trace.frames.some((f) => f.direction === 'out') && trace.frames.some((f) => f.direction === 'in');
  }
  return trace.count > 0 && trace.inbound > 0 && trace.inbound < trace.count;
}

function hasDataPipeTraffic(trace?: Trace): boolean {
  if (!trace) return false;
  if ((trace.dataOut ?? 0) > 0 || (trace.dataIn ?? 0) > 0) return true;
  return Boolean(trace.frames?.some((f) => f.endpoint === 0x02 || f.endpoint === 0x84));
}

function countOutIn(trace?: Trace): { out: number; incoming: number } {
  if (!trace) return { out: 0, incoming: 0 };
  if (trace.frames?.length) {
    let out = 0;
    let incoming = 0;
    for (const f of trace.frames) {
      if (f.direction === 'out') out += 1;
      else incoming += 1;
    }
    return { out, incoming };
  }
  return { out: Math.max(0, trace.count - trace.inbound), incoming: trace.inbound };
}

export function GalvoCaptureChecklist() {
  const { t } = useTranslation();
  const ck = (key: string) => `dialog.onboarding.checklist.${key}`;
  const triage = useOnboardingStore((s) => s.triage);
  const dossier = useReportDossier();
  const evidence = useOnboardingStore((s) => s.evidence);
  const busy = useOnboardingStore((s) => s.busy);
  const captureMode = useOnboardingStore((s) => s.captureMode);
  const selectedFollowups = useOnboardingStore((s) => s.followupFeatures);
  const toggleFollowupFeature = useOnboardingStore((s) => s.toggleFollowupFeature);
  const updateDossier = useOnboardingStore((s) => s.updateDossier);
  const updateEvidence = useOnboardingStore((s) => s.updateEvidence);
  const captureEvidence = useOnboardingStore((s) => s.captureEvidence);
  const remote = useRemoteHostStore((s) => s.enabled);

  const [skippedSteps, setSkippedSteps] = useState<string[]>([]);
  const [activeTask, setActiveTask] = useState<string | null>(null);
  const [liveCounts, setLiveCounts] = useState<number[] | null>(null);
  const [stopping, setStopping] = useState(false);

  const usbCaptureUnsupported = isUsbCaptureUnsupportedPlatform();
  const usbDevices = triage?.diff.usb_devices ?? [];
  const singleUsbDevice = !remote && usbDevices.length === 1 ? usbDevices[0] : null;
  const canRecordLiveUsb = !usbCaptureUnsupported && singleUsbDevice !== null;

  const sessions = evidence.sessions ?? [];
  const connectTrace = evidence.connect?.trace;
  const idleTrace = evidence.idle?.trace;
  const step1Recorded = hasDuplex(connectTrace) || hasDuplex(idleTrace);
  const step1Counts = hasDuplex(connectTrace) ? countOutIn(connectTrace) : countOutIn(idleTrace);

  const step2Filled = Boolean(
    dossier.laser_sources.trim() ||
    evidence.software?.trim() ||
    evidence.settings?.trim() ||
    evidence.configuration?.length,
  );

  const frameMatches = sessions.filter((s) => s.observed === 'frame' || s.observed === 'preview');
  const frameSession =
    [...frameMatches].reverse().find((s) => hasDuplex(s.trace)) ??
    frameMatches[frameMatches.length - 1];
  const step3Recorded = hasDuplex(frameSession?.trace);

  const sweepMatches = sessions.filter(
    (s) => s.observed === 'parameters' || (s.observed === 'unspecified' && hasDataPipeTraffic(s.trace)),
  );
  const sweepSession =
    [...sweepMatches].reverse().find((s) => hasDuplex(s.trace) && hasDataPipeTraffic(s.trace)) ??
    [...sweepMatches].reverse().find((s) => hasDuplex(s.trace)) ??
    sweepMatches[sweepMatches.length - 1];
  const step4Recorded = hasDuplex(sweepSession?.trace);
  const step4HasDataPipe = hasDataPipeTraffic(sweepSession?.trace);

  const accessoryEnabled = (key: AccessoryKey): boolean => {
    switch (key) {
      case 'work_light':
        return selectedFollowups.includes('work_light');
      case 'interlock':
        return dossier.peripherals.door_interlock;
      case 'focus':
        return dossier.peripherals.autofocus;
      case 'sources':
        return selectedFollowups.includes('sources');
      case 'rotary':
        return dossier.peripherals.rotary;
      case 'camera':
        return dossier.peripherals.camera;
    }
  };

  const toggleAccessory = (key: AccessoryKey, checked: boolean) => {
    if (key === 'work_light' || key === 'sources') {
      const currentlyOn = selectedFollowups.includes(key);
      if (currentlyOn !== checked) toggleFollowupFeature(key);
      return;
    }
    const peripheralMap = {
      interlock: 'door_interlock',
      focus: 'autofocus',
      rotary: 'rotary',
      camera: 'camera',
    } as const;
    updateDossier({
      peripherals: { ...dossier.peripherals, [peripheralMap[key]]: checked },
    });
  };

  const activeAccessories = ACCESSORY_KEYS.filter(accessoryEnabled);
  const accessorySessionRecorded = (key: FollowupFeature) =>
    sessions.some((s) => s.observed === OBSERVATION_BY_FEATURE[key] && hasDuplex(s.trace)) ||
    Boolean(evidence.supplements?.some((s) => s.feature === key));

  const toggleSkip = (stepId: string) => {
    setSkippedSteps((current) =>
      current.includes(stepId) ? current.filter((id) => id !== stepId) : [...current, stepId],
    );
  };

  const runLiveRecord = async (
    taskId: string,
    runCapture: CaptureRunner,
  ) => {
    if (!canRecordLiveUsb || busy || activeTask) return;
    setActiveTask(taskId);
    setLiveCounts(null);
    setStopping(false);
    let detach: (() => void) | undefined;
    try {
      try {
        detach = await listen<number[]>('onboarding-usb-progress', (ev) => setLiveCounts(ev.payload));
      } catch {
        // Optional live counter channel.
      }
      await runCapture();
    } finally {
      detach?.();
      setActiveTask(null);
      setStopping(false);
    }
  };

  const finishLongRecording = async () => {
    setStopping(true);
    try {
      if (!(await invoke<boolean>('onboarding_finish_recording'))) setStopping(false);
    } catch {
      setStopping(false);
    }
  };

  const recordConnect = () => void runLiveRecord('step1_connect', () => captureEvidence('connect', { mode: 'rawUsb' }));
  const recordIdle = (taskId: string) => void runLiveRecord(taskId, () => captureEvidence('idle', { mode: 'rawUsb' }));
  const recordFrame = () => void runLiveRecord('step3_frame', () =>
    captureEvidence('idle', { mode: 'rawUsb', session: true, observed: 'frame' }));
  const recordSweep = () => void runLiveRecord('step4_sweep', () =>
    captureEvidence('idle', { mode: 'rawUsb', session: 'normal', observed: 'parameters' }));
  const recordFeatureSession = (taskId: string, feature: FollowupFeature) =>
    void runLiveRecord(taskId, () =>
      captureEvidence('idle', { mode: 'rawUsb', session: true, observed: OBSERVATION_BY_FEATURE[feature] }));

  const statusText = (recorded: boolean, skipped: boolean) =>
    recorded
      ? t(ck('status_recorded'))
      : skipped
        ? t(ck('status_skipped'))
        : t(ck('status_pending'));

  const renderLiveStatus = (isLong: boolean) => {
    if (!activeTask) return null;
    return (
      <div className="space-y-1 rounded-bb-control border border-bb-border bg-bb-bg p-2 text-hint">
        {liveCounts && (
          <p role="status">
            {t('dialog.onboarding.evidence.liveCounts', {
              out: liveCounts[0],
              incoming: liveCounts[1],
              kb: Math.ceil(liveCounts[2] / 1024),
            })}
            {(!liveCounts[0] || !liveCounts[1]) && t('dialog.onboarding.evidence.noDuplex')}
          </p>
        )}
        {!liveCounts && <p role="status">{t('dialog.onboarding.evidence.running')}</p>}
        {isLong && (
          <Button disabled={stopping} onClick={() => void finishLongRecording()}>
            {t('dialog.onboarding.evidence.finishOnly')}
          </Button>
        )}
      </div>
    );
  };

  const renderFollowupMode = () => (
    <div className="space-y-3" data-testid="missing-feature-checklist">
      <div className="space-y-2 rounded-bb-control border border-bb-border bg-bb-bg p-3">
        <div className="text-label font-medium text-bb-text">{t(ck('followup_pick_title'))}</div>
        <p className="text-hint text-bb-text-muted">{t(ck('followup_pick_hint'))}</p>
        <div className="grid grid-cols-2 gap-1.5">
          {followupFeatures.map((feature) => (
            <label key={feature} className="flex cursor-pointer items-center gap-1.5 text-label text-bb-text">
              <input type="checkbox"
                checked={selectedFollowups.includes(feature)}
                disabled={busy || Boolean(activeTask)}
                onChange={() => toggleFollowupFeature(feature)}
                data-testid={`followup-feature-${feature}`}
              />
              <span>{t(ck(`feature_${feature}`))}</span>
            </label>
          ))}
        </div>
        <TextInput
          stacked
          label={t(ck('previous_report_label'))}
          value={evidence.previous ?? ''}
          maxLength={72}
          disabled={busy || Boolean(activeTask)}
          placeholder={t(ck('previous_report_placeholder'))}
          onChange={(value) => updateEvidence({ previous: value })}
          data-testid="followup-previous-report-input"
        />
      </div>

      <div className="space-y-2 rounded-bb-control border border-bb-border bg-bb-bg p-3" data-testid="followup-step-baseline">
        <div className="flex items-center justify-between gap-2">
          <span className="text-label font-medium text-bb-text">{t(ck('followup_step1_title'))}</span>
          <span className="text-hint text-bb-text-muted">
            {statusText(hasDuplex(idleTrace), skippedSteps.includes(STEP.followupIdle))}
          </span>
        </div>
        <p className="text-hint text-bb-text-muted">{t(ck('followup_step1_desc'))}</p>
        <div className="flex flex-wrap gap-1.5">
          {canRecordLiveUsb && (
            <Button
              tone="primary"
              disabled={busy || Boolean(activeTask)}
              onClick={() => recordIdle(STEP.followupIdle)}
              data-testid="checklist-record-idle-btn"
            >
              {t(ck('record_idle_btn'))}
            </Button>
          )}
          {!hasDuplex(idleTrace) && (
            <Button
              tone="quiet"
              disabled={busy || Boolean(activeTask)}
              onClick={() => toggleSkip(STEP.followupIdle)}
            >
              {skippedSteps.includes(STEP.followupIdle) ? t(ck('unskip_btn')) : t(ck('skip_btn'))}
            </Button>
          )}
        </div>
        {activeTask === 'followup_idle' && renderLiveStatus(false)}
      </div>

      <div className="space-y-2 rounded-bb-control border border-bb-border bg-bb-bg p-3" data-testid="followup-step-toggle">
        <div className="flex items-center justify-between gap-2">
          <span className="text-label font-medium text-bb-text">{t(ck('followup_step2_title'))}</span>
          <span className="text-hint text-bb-text-muted">
            {selectedFollowups.length
              ? statusText(selectedFollowups.some(accessorySessionRecorded), false)
              : t(ck('select_feature_prompt'))}
          </span>
        </div>
        {selectedFollowups.length === 0 ? (
          <p className="text-hint text-bb-text-muted">{t(ck('followup_none_selected'))}</p>
        ) : (
          <div className="space-y-2">
            {selectedFollowups.map((feature) => (
              <div
                key={feature}
                className="space-y-1 border-t border-bb-border pt-2 first:border-t-0 first:pt-0"
                data-testid={`followup-feature-row-${feature}`}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="text-label font-medium text-bb-text">{t(ck(`feature_${feature}`))}</span>
                  <span className="text-hint text-bb-text-muted">
                    {accessorySessionRecorded(feature) ? t(ck('status_recorded')) : t(ck('status_pending'))}
                  </span>
                </div>
                <p className="text-hint text-bb-text-muted">{t(ck(`feature_guide_${feature}`))}</p>
                {canRecordLiveUsb && (
                  <Button
                    disabled={busy || Boolean(activeTask) || sessions.length >= 8}
                    onClick={() => recordFeatureSession(`followup_${feature}`, feature)}
                    data-testid={`checklist-record-followup-${feature}`}
                  >
                    {t(ck('record_feature_btn'))}
                  </Button>
                )}
                {activeTask === `followup_${feature}` && renderLiveStatus(false)}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );

  const renderFullMode = () => (
    <div className="space-y-3" data-testid="galvo-full-checklist">
      <div className="space-y-2 rounded-bb-control border border-bb-border bg-bb-bg p-3" data-testid="checklist-step-1">
        <div className="flex items-center justify-between gap-2">
          <span className="text-label font-medium text-bb-text">{t(ck('step1_title'))}</span>
          <span className="text-hint text-bb-text-muted">{statusText(step1Recorded, false)}</span>
        </div>
        <p className="text-hint text-bb-text-muted">{t(ck('step1_desc'))}</p>
        {step1Recorded && (
          <p className="text-hint text-bb-text" data-testid="checklist-step-1-counts">
            {t(ck('traffic_counts'), { out: step1Counts.out, incoming: step1Counts.incoming })}
          </p>
        )}
        {canRecordLiveUsb && (
          <div className="flex flex-wrap gap-1.5">
            <Button
              tone="primary"
              disabled={busy || Boolean(activeTask)}
              onClick={recordConnect}
              data-testid="checklist-record-connect-btn"
            >
              {t(ck('record_connect_btn'))}
            </Button>
            <Button
              disabled={busy || Boolean(activeTask)}
              onClick={() => recordIdle(STEP.step1Idle)}
              data-testid="checklist-record-idle-btn"
            >
              {t(ck('record_idle_btn'))}
            </Button>
          </div>
        )}
        {(activeTask === 'step1_connect' || activeTask === STEP.step1Idle) && renderLiveStatus(false)}
      </div>

      <div className="space-y-2 rounded-bb-control border border-bb-border bg-bb-bg p-3" data-testid="checklist-step-2">
        <div className="flex items-center justify-between gap-2">
          <span className="text-label font-medium text-bb-text">{t(ck('step2_title'))}</span>
          <span className="text-hint text-bb-text-muted">
            {step2Filled
              ? t(ck('status_details_added'))
              : skippedSteps.includes(STEP.step2)
                ? t(ck('status_skipped'))
                : t(ck('status_optional'))}
          </span>
        </div>
        <p className="text-hint text-bb-text-muted">{t(ck('step2_desc'))}</p>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <TextInput
            stacked
            label={t('dialog.onboarding.evidence.software')}
            value={evidence.software ?? ''}
            maxLength={100}
            disabled={busy || Boolean(activeTask)}
            placeholder={t(ck('step2_software_placeholder'))}
            onChange={(value) => updateEvidence({ software: value })}
          />
          <TextInput
            stacked
            label={t(ck('step2_specs_label'))}
            value={evidence.settings ?? ''}
            maxLength={100}
            disabled={busy || Boolean(activeTask)}
            placeholder={t(ck('step2_specs_placeholder'))}
            onChange={(value) => updateEvidence({ settings: value })}
          />
        </div>
        <p className="text-hint text-bb-text-muted">{t(ck('step2_privacy_note'))}</p>
        {!step2Filled && (
          <Button tone="quiet" disabled={busy || Boolean(activeTask)} onClick={() => toggleSkip(STEP.step2)}>
            {skippedSteps.includes(STEP.step2) ? t(ck('unskip_btn')) : t(ck('skip_btn'))}
          </Button>
        )}
      </div>

      <div className="space-y-2 rounded-bb-control border border-bb-border bg-bb-bg p-3" data-testid="checklist-step-3">
        <div className="flex items-center justify-between gap-2">
          <span className="text-label font-medium text-bb-text">{t(ck('step3_title'))}</span>
          <span className="text-hint text-bb-text-muted">
            {statusText(step3Recorded, skippedSteps.includes(STEP.step3))}
          </span>
        </div>
        <p className="text-hint text-bb-text-muted">{t(ck('step3_desc'))}</p>
        <div className="flex flex-wrap gap-1.5">
          {canRecordLiveUsb && (
            <Button
              disabled={busy || Boolean(activeTask) || sessions.length >= 8}
              onClick={recordFrame}
              data-testid="checklist-record-frame-btn"
            >
              {t(ck('record_frame_btn'))}
            </Button>
          )}
          {!step3Recorded && (
            <Button tone="quiet" disabled={busy || Boolean(activeTask)} onClick={() => toggleSkip(STEP.step3)}>
              {skippedSteps.includes(STEP.step3) ? t(ck('unskip_btn')) : t(ck('skip_btn'))}
            </Button>
          )}
        </div>
        {activeTask === 'step3_frame' && renderLiveStatus(false)}
      </div>

      <div className="space-y-2 rounded-bb-control border border-bb-border bg-bb-bg p-3" data-testid="checklist-step-4">
        <div className="flex items-center justify-between gap-2">
          <span className="text-label font-medium text-bb-text">{t(ck('step4_title'))}</span>
          <span className="text-hint text-bb-text-muted">
            {statusText(step4Recorded, skippedSteps.includes(STEP.step4))}
          </span>
        </div>
        <p className="text-hint text-bb-text-muted">{t(ck('step4_desc'))}</p>
        {step4Recorded && (
          <p className="text-hint text-bb-text" data-testid="checklist-step-4-pipe">
            {step4HasDataPipe ? t(ck('step4_data_pipe_seen')) : t(ck('step4_control_only'))}
          </p>
        )}
        <div className="flex flex-wrap gap-1.5">
          {canRecordLiveUsb && (
            <Button
              disabled={busy || Boolean(activeTask) || sessions.length >= 8}
              onClick={recordSweep}
              data-testid="checklist-record-sweep-btn"
            >
              {t(ck('record_sweep_btn'))}
            </Button>
          )}
          {!step4Recorded && (
            <Button tone="quiet" disabled={busy || Boolean(activeTask)} onClick={() => toggleSkip(STEP.step4)}>
              {skippedSteps.includes(STEP.step4) ? t(ck('unskip_btn')) : t(ck('skip_btn'))}
            </Button>
          )}
        </div>
        {activeTask === 'step4_sweep' && renderLiveStatus(true)}
      </div>

      <div className="space-y-2 rounded-bb-control border border-bb-border bg-bb-bg p-3" data-testid="checklist-step-5">
        <div className="flex items-center justify-between gap-2">
          <span className="text-label font-medium text-bb-text">{t(ck('step5_title'))}</span>
          <span className="text-hint text-bb-text-muted">
            {activeAccessories.some(accessorySessionRecorded)
              ? t(ck('status_recorded'))
              : skippedSteps.includes(STEP.step5)
                ? t(ck('status_skipped'))
                : t(ck('status_optional'))}
          </span>
        </div>
        <p className="text-hint text-bb-text-muted">{t(ck('step5_desc'))}</p>
        <div className="grid grid-cols-2 gap-1.5">
          {ACCESSORY_KEYS.map((key) => (
            <label key={key} className="flex cursor-pointer items-center gap-1.5 text-label text-bb-text">
              <input type="checkbox"
                checked={accessoryEnabled(key)}
                disabled={busy || Boolean(activeTask)}
                onChange={(ev) => toggleAccessory(key, ev.target.checked)}
                data-testid={`checklist-accessory-toggle-${key}`}
              />
              <span>{t(ck(`feature_${key}`))}</span>
            </label>
          ))}
        </div>
        {activeAccessories.length > 0 && (
          <div className="space-y-2 border-t border-bb-border pt-2">
            {activeAccessories.map((key) => (
              <div key={key} className="space-y-1" data-testid={`checklist-accessory-row-${key}`}>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-label font-medium text-bb-text">{t(ck(`feature_${key}`))}</span>
                  <span className="text-hint text-bb-text-muted">
                    {accessorySessionRecorded(key) ? t(ck('status_recorded')) : t(ck('status_pending'))}
                  </span>
                </div>
                <p className="text-hint text-bb-text-muted">{t(ck(`feature_guide_${key}`))}</p>
                {canRecordLiveUsb && (
                  <Button
                    disabled={busy || Boolean(activeTask) || sessions.length >= 8}
                    onClick={() => recordFeatureSession(`step5_${key}`, key)}
                    data-testid={`checklist-record-accessory-${key}`}
                  >
                    {t(ck('record_accessory_btn'))}
                  </Button>
                )}
                {activeTask === `step5_${key}` && renderLiveStatus(false)}
              </div>
            ))}
          </div>
        )}
        {!activeAccessories.some(accessorySessionRecorded) && (
          <Button tone="quiet" disabled={busy || Boolean(activeTask)} onClick={() => toggleSkip(STEP.step5)}>
            {skippedSteps.includes(STEP.step5) ? t(ck('unskip_btn')) : t(ck('skip_btn'))}
          </Button>
        )}
      </div>
    </div>
  );

  return (
    <section
      className="space-y-3 rounded-bb-panel border border-bb-border p-3 text-label text-bb-text"
      data-testid="galvo-capture-checklist"
    >
      <div className="space-y-1">
        <div className="font-medium text-bb-text">
          {t(ck(captureMode === 'followup' ? 'title_followup' : 'title_full'))}
        </div>
        <p className="text-hint text-bb-text-muted">{t(ck('partial_submission_note'))}</p>
      </div>

      {usbCaptureUnsupported && (
        <DialogNotice tone={DIALOG_TONE.info} testId="checklist-windows-only">
          {t('dialog.onboarding.evidence.usbWindowsOnly')}
        </DialogNotice>
      )}

      {!usbCaptureUnsupported && !singleUsbDevice && !remote && (
        <DialogNotice tone={DIALOG_TONE.info} testId="checklist-needs-single-usb">
          {t(ck('needs_single_usb'))}
        </DialogNotice>
      )}

      <DialogNotice tone={DIALOG_TONE.info} testId="checklist-traffic-vs-verified">
        {t(ck('traffic_vs_verified_note'))}
      </DialogNotice>

      {captureMode === 'followup' ? renderFollowupMode() : renderFullMode()}
    </section>
  );
}
