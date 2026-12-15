import { plan } from '../../../services/laserEvidenceAnalysis';
import { DriverBundle } from './DriverBundle';
import { supportReport } from '../../../services/laserEvidence';
import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Eye, EyeOff, Save, Send } from '../../../icons';
import { Button } from '../../shared/Button';
import { DIALOG_TONE, DialogButton } from '../../shared/DialogPrimitives';
import { feedbackService } from '../../../services/feedbackService';
import { onboardingService } from '../../../services/onboardingService';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { isUserCancel } from '../../../utils/userCancel';
import type { FeedbackReportInput } from '../../../types/feedback';

export function ReviewStep() {
  const { t } = useTranslation();
  const triage = useOnboardingStore((s) => s.triage);
  const dossier = useOnboardingStore((s) => s.dossier);
  const replyToEmail = useOnboardingStore((s) => s.replyToEmail);
  const networkOnly = useOnboardingStore((s) => s.networkOnly);
  const goToStep = useOnboardingStore((s) => s.goToStep);
  const markSent = useOnboardingStore((s) => s.markSent);
  const setError = useOnboardingStore((s) => s.setError);
  const galvoReview = useOnboardingStore((s) => s.galvoReview);
  const fingerprintOverride = useOnboardingStore((s) => s.fingerprintOverride);

  const evidence = useOnboardingStore((s) => s.evidence);
  const manual = useOnboardingStore((s) => s.manual);
  const packet = useMemo(() => supportReport(evidence, triage, networkOnly), [evidence, triage, networkOnly]);
  const findings = useMemo(() => plan(evidence, dossier, triage, packet.transport), [evidence, dossier, triage, packet.transport]);
  const completed = evidence.recordingId !== 'bsl-passive-status-v1' ||
    (evidence.build?.trim() && evidence.validation && findings.traces.some((r) => r.offlineCheck && r.statusRequests >= 2));
  const hasTrace = Boolean(packet.idle || packet.connect);
  const [approved, setApproved] = useState(false);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [preview, setPreview] = useState<unknown>(null);
  const [busyAction, setBusyAction] = useState<'preview' | 'save' | 'submit' | 'bundle' | null>(null);

  const notesSummary = useMemo(() => {
    const parts: string[] = [];
    if (dossier.laser_sources.trim()) parts.push(`Sources: ${dossier.laser_sources.trim()}`);
    parts.push(`Motion: ${dossier.motion_kind}`);
    if (dossier.workspace_mm) {
      parts.push(`Work area: ${dossier.workspace_mm[0]} x ${dossier.workspace_mm[1]} mm`);
    }
    if (networkOnly) parts.push('Connection: Wi-Fi or network cable');
    if (dossier.manual_url?.trim()) parts.push(`Manual: ${dossier.manual_url.trim()}`);
    if (dossier.willing_to_test) parts.push('Willing to test new versions: yes');
    if (dossier.notes.trim()) parts.push(dossier.notes.trim());
    return parts.join('\n') || dossier.brand_and_model.trim();
  }, [dossier, networkOnly]);

  const reportInput = useMemo<FeedbackReportInput>(
    () => ({
      kind: 'connectivity',
      title: dossier.brand_and_model.trim(),
      description: manual || Object.values(evidence).some(Boolean) ? JSON.stringify(packet) : null,
      notes: notesSummary,
      reply_to_email: replyToEmail.trim() || null,
      include_project_file: false,
      source_context: {
        source: 'laser_onboarding',
        feature: 'machine_onboarding',
      },
    }),
    [dossier.brand_and_model, notesSummary, replyToEmail, packet, manual, evidence],
  );

  const session = useOnboardingStore((s) => s.session);
  const isCurrent = () => useOnboardingStore.getState().session === session;

  const handleTogglePreview = async () => {
    if (previewOpen) {
      setPreviewOpen(false);
      return;
    }
    setBusyAction('preview');
    setError(null);
    try {
      const request = await feedbackService.previewOnboardingReport(reportInput);
      if (!isCurrent()) return;
      setPreview(request);
      setPreviewOpen(true);
    } catch (err) {
      if (isCurrent()) setError(String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const [nonce] = useState(() => Array.from(crypto.getRandomValues(new Uint8Array(32)),
    (byte) => byte.toString(16).padStart(2, '0')).join(''));
  const deliver = async (action: 'save' | 'submit', attachment?: string) => {
    if (busyAction || useOnboardingStore.getState().delivering || (hasTrace && !approved && !attachment)) return;
    setBusyAction(attachment ? 'bundle' : action);
    useOnboardingStore.setState({ delivering: true, error: null });
    try {
      const receipt = attachment
        ? { reportId: (await feedbackService.submitDiscoveryReport({
          ...reportInput,
          description: JSON.stringify(packet, (key, value) => key === 'prefixHex' ? undefined : value),
        }, attachment, nonce)).report_id, withBundle: true }
        : action === 'submit'
        ? { reportId: (await feedbackService.submitReport(reportInput)).report_id }
        : { savedPath: (await feedbackService.saveReport(reportInput)).path };
      if (!isCurrent()) return;
      // A subsequent local write failure must never invite a second submission.
      markSent({ ...receipt, remembered: false });
      // A galvo review, or a resumed request, is about a laser already
      // remembered: a scan alone cannot tell lasers with one board apart.
      const fingerprint = fingerprintOverride ?? triage?.fingerprint;
      if (fingerprint) {
        try {
          if (action === 'submit' && hasTrace && completed && evidence.recordingId) {
            await onboardingService.rememberLaser(fingerprint, dossier, true, evidence.recordingId);
          } else {
            await onboardingService.rememberLaser(fingerprint, dossier, action === 'submit');
          }
          if (isCurrent()) useOnboardingStore.setState({ remembered: true });
        } catch {
          if (isCurrent()) setError(t('dialog.onboarding.remember_failed'));
        }
      }
    } catch (err) {
      if (isCurrent() && !isUserCancel(err)) setError(String(err));
    } finally {
      if (isCurrent()) useOnboardingStore.setState({ delivering: false });
      setBusyAction(null);
    }
  };

  const handleBundle = (attachment: string) => void deliver('submit', attachment);
  const handleSave = () => void deliver('save');
  const handleSubmit = () => void deliver('submit');

  const deviceCount = triage
    ? triage.diff.usb_devices.length +
      triage.diff.serial_ports.length +
      triage.diff.cameras.length +
      triage.diff.network_interfaces.length
    : 0;

  return (
    <div className="space-y-4" data-testid="onboarding-review-step">
      <div className="space-y-1.5 rounded-bb-control border border-bb-border bg-bb-bg p-3 text-label text-bb-text">
        <div className="font-semibold">{dossier.brand_and_model}</div>
        <div className="text-bb-text-muted">
          {galvoReview ? t('dialog.onboarding.review_galvo_setup_included')
            : manual ? t('dialog.onboarding.evidence.manualSummary') : networkOnly
            ? t('dialog.onboarding.review_network_only')
            : t('dialog.onboarding.review_devices_count', { count: deviceCount })}
        </div>
        {triage && triage.probe_transcript.length > 0 && (
          <div className="text-bb-text-muted">
            {t('dialog.onboarding.review_probe_included', {
              count: triage.probe_transcript.length,
            })}
          </div>
        )}
        <div className="text-bb-text-muted">
          {t('dialog.onboarding.review_diff_only_note')}
        </div>
      </div>

      <details className="space-y-2 text-label text-bb-text">
        <summary className="cursor-pointer">{t('dialog.onboarding.evidence.developer')}</summary>
        <ul>{findings.next.map((k) => <li key={k}>{t('dialog.onboarding.evidence.need_' + k)}</li>)}</ul>
        {!findings.next.length && <p>{t('dialog.onboarding.evidence.allCollected')}</p>}
        <pre className="max-h-48 overflow-auto text-hint">{JSON.stringify(findings, null, 2)}</pre>
      </details>
      {!completed && <p>{t('dialog.onboarding.evidence.candidateMissing')}</p>}
      <DriverBundle disabled={busyAction !== null} sending={busyAction === 'bundle'}
        onSend={handleBundle} />
      <div className="space-y-2 rounded-bb-control border border-bb-border p-3 text-label text-bb-text">
        <strong>{t('dialog.onboarding.evidence.reportName')}</strong>
        <p>{t('dialog.onboarding.evidence.validationNote')}</p>
        <strong>{t('dialog.onboarding.evidence.coverage')}</strong>
        <p>{packet.missing.length ? t('dialog.onboarding.evidence.gaps', { gaps: packet.missing.join(', ') })
          : t('dialog.onboarding.evidence.unverified')}</p>
        {hasTrace && (
          <>
            <p>{t('dialog.onboarding.evidence.reviewHint')}</p>
            <pre className="max-h-44 overflow-auto whitespace-pre-wrap break-all bg-bb-bg p-2 font-mono text-hint">
              {JSON.stringify({ idle: packet.idle, connect: packet.connect }, null, 2)}
            </pre>
            <label className="flex items-start gap-2">
              <input type="checkbox" checked={approved} disabled={busyAction !== null}
                onChange={(e) => setApproved(e.target.checked)} />
              {t('dialog.onboarding.evidence.approve')}
            </label>
          </>
        )}
      </div>

      <section className="overflow-hidden rounded-bb-panel border border-bb-border">
        <DialogButton
          tone={DIALOG_TONE.quiet}
          disabled={busyAction !== null}
          className="w-full justify-between"
          onClick={() => void handleTogglePreview()}
          data-testid="onboarding-preview-toggle"
        >
          <span>{t('dialog.feedback.what_gets_sent')}</span>
          {previewOpen ? <EyeOff size={14} /> : <Eye size={14} />}
        </DialogButton>
        {previewOpen && (
          <div className="border-t border-bb-border p-3">
            <pre
              className="max-h-56 overflow-auto rounded-bb-control bg-bb-bg p-2 text-hint text-bb-text"
              data-testid="onboarding-preview-json"
            >
              {preview ? JSON.stringify(preview, null, 2) : t('dialog.feedback.loading')}
            </pre>
          </div>
        )}
      </section>

      <div className="flex flex-wrap items-center justify-between gap-2 pt-2">
        <Button
          tone="default"
          disabled={busyAction !== null}
          onClick={() => goToStep('dossier')}
        >
          {t('dialog.onboarding.back_button')}
        </Button>
        <div className="flex flex-wrap gap-2">
          <Button
            tone="default"
            icon={<Save size={14} />}
            busy={busyAction === 'save'}
            disabled={(hasTrace && !approved) || (busyAction !== null && busyAction !== 'save')}
            onClick={handleSave}
            data-testid="onboarding-save-file-btn"
          >
            {t('dialog.feedback.save_report_to_file')}
          </Button>
          <Button
            tone="default"
            icon={<Send size={14} />}
            busy={busyAction === 'submit'}
            disabled={(hasTrace && !approved) || (busyAction !== null && busyAction !== 'submit')}
            onClick={handleSubmit}
            data-testid="onboarding-submit-btn"
          >
            {t('dialog.feedback.send_to_beam_bench')}
          </Button>
        </div>
      </div>
    </div>
  );
}
