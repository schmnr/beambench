import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Eye, EyeOff, Save, Send } from '../../../icons';
import { Button } from '../../shared/Button';
import { feedbackService } from '../../../services/feedbackService';
import { onboardingService } from '../../../services/onboardingService';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { isUserCancel } from '../../../utils/userCancel';
import type { DiagnosticBundleV1, FeedbackReportInput } from '../../../types/feedback';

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
  const [preview, setPreview] = useState<DiagnosticBundleV1 | null>(null);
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

  const rememberIfFingerprinted = async (): Promise<boolean> => {
    if (!triage?.fingerprint) return false;
    await onboardingService.rememberLaser(triage.fingerprint, dossier, true);
    return true;
  };

  const handleTogglePreview = async () => {
    if (previewOpen) {
      setPreviewOpen(false);
      return;
    }
    setBusyAction('preview');
    setError(null);
    try {
      const bundle = await feedbackService.previewReport(reportInput);
      setPreview(bundle);
      setPreviewOpen(true);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleSubmit = async () => {
    setBusyAction('submit');
    setError(null);
    try {
      const response = await feedbackService.submitReport(reportInput);
      const remembered = await rememberIfFingerprinted();
      markSent({ reportId: response.report_id, remembered });
    } catch (err) {
      setError(String(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleSave = async () => {
    setBusyAction('save');
    setError(null);
    try {
      const saved = await feedbackService.saveReport(reportInput);
      const remembered = await rememberIfFingerprinted();
      markSent({ savedPath: saved.path, remembered });
    } catch (err) {
      if (!isUserCancel(err)) {
        setError(String(err));
      }
    } finally {
      setBusyAction(null);
    }
  };

  const deviceCount = triage
    ? triage.diff.usb_devices.length +
      triage.diff.serial_ports.length +
      triage.diff.cameras.length +
      triage.diff.network_interfaces.length
    : 0;

  return (
    <div className="space-y-4" data-testid="onboarding-review-step">
      <div className="space-y-1.5 rounded border border-bb-border bg-bb-bg p-3 text-xs text-bb-text">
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

      <div className="rounded border border-bb-border">
        <button
          type="button"
          disabled={busyAction !== null}
          className="flex w-full items-center justify-between px-3 py-2 text-left text-xs font-medium text-bb-text hover:bg-bb-hover disabled:opacity-50"
          onClick={() => void handleTogglePreview()}
          data-testid="onboarding-preview-toggle"
        >
          <span>{t('dialog.feedback.what_gets_sent')}</span>
          {previewOpen ? <EyeOff size={14} /> : <Eye size={14} />}
        </button>
        {previewOpen && (
          <div className="border-t border-bb-border p-3">
            <pre
              className="max-h-56 overflow-auto rounded bg-bb-bg p-2 text-[11px] text-bb-text"
              data-testid="onboarding-preview-json"
            >
              {preview ? JSON.stringify(preview, null, 2) : t('dialog.feedback.loading')}
            </pre>
          </div>
        )}
      </div>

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
            onClick={() => void handleSave()}
            data-testid="onboarding-save-file-btn"
          >
            {t('dialog.feedback.save_report_to_file')}
          </Button>
          <Button
            tone="primary"
            icon={<Send size={14} />}
            busy={busyAction === 'submit'}
            disabled={busyAction !== null && busyAction !== 'submit'}
            onClick={() => void handleSubmit()}
            data-testid="onboarding-submit-btn"
          >
            {t('dialog.feedback.send_to_beam_bench')}
          </Button>
        </div>
      </div>
    </div>
  );
}
