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

  const [previewOpen, setPreviewOpen] = useState(false);
  const [preview, setPreview] = useState<unknown>(null);
  const [busyAction, setBusyAction] = useState<'preview' | 'save' | 'submit' | null>(null);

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
      description: null,
      notes: notesSummary,
      reply_to_email: replyToEmail.trim() || null,
      include_project_file: false,
      source_context: {
        source: 'laser_onboarding',
        feature: 'machine_onboarding',
      },
    }),
    [dossier.brand_and_model, notesSummary, replyToEmail],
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

  const deliver = async (action: 'save' | 'submit') => {
    setBusyAction(action);
    useOnboardingStore.setState({ delivering: true, error: null });
    try {
      const receipt = action === 'submit'
        ? { reportId: (await feedbackService.submitReport(reportInput)).report_id }
        : { savedPath: (await feedbackService.saveReport(reportInput)).path };
      if (!isCurrent()) return;
      // A subsequent local write failure must never invite a second submission.
      markSent({ ...receipt, remembered: false });
      if (triage?.fingerprint) {
        try {
          await onboardingService.rememberLaser(triage.fingerprint, dossier, action === 'submit');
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
          {networkOnly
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
            disabled={busyAction !== null && busyAction !== 'save'}
            onClick={handleSave}
            data-testid="onboarding-save-file-btn"
          >
            {t('dialog.feedback.save_report_to_file')}
          </Button>
          <Button
            tone="primary"
            icon={<Send size={14} />}
            busy={busyAction === 'submit'}
            disabled={busyAction !== null && busyAction !== 'submit'}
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
