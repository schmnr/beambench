import { useTranslation } from 'react-i18next';
import { Copy, FolderOpen } from '../../../icons';
import { Button } from '../../shared/Button';
import { feedbackService } from '../../../services/feedbackService';
import { useOnboardingStore } from '../../../stores/onboardingStore';

interface SentStepProps {
  onDone: () => void;
}

export function SentStep({ onDone }: SentStepProps) {
  const { t } = useTranslation();
  const sentWithBundle = useOnboardingStore((s) => s.sentWithBundle);
  const submittedReportId = useOnboardingStore((s) => s.submittedReportId);
  const savedReportPath = useOnboardingStore((s) => s.savedReportPath);
  const delivering = useOnboardingStore((s) => s.delivering);
  const goToStep = useOnboardingStore((s) => s.goToStep);
  const remembered = useOnboardingStore((s) => s.remembered);

  return (
    <div className="space-y-4" data-testid="onboarding-sent-step">
      <p className="text-label text-bb-text">
        {savedReportPath
          ? t('dialog.onboarding.saved_local')
          : remembered
            ? t('dialog.onboarding.sent_remembered')
            : t('dialog.onboarding.sent_network_only')}
      </p>

      {sentWithBundle && <p role="status">{t('dialog.onboarding.evidence.bundleReceived')}</p>}
      {submittedReportId && (
        <div className="break-all rounded-bb-control border border-bb-border bg-bb-bg p-3 font-mono text-title text-bb-text">
          {submittedReportId}
        </div>
      )}

      {savedReportPath && (
        <div className="break-all rounded-bb-control border border-bb-border bg-bb-bg p-3 font-mono text-label text-bb-text">
          {savedReportPath}
        </div>
      )}

      <div className="flex justify-end gap-2">
        {submittedReportId && (
          <Button
            tone="default"
            icon={<Copy size={14} />}
            onClick={() => {
              void navigator.clipboard?.writeText(submittedReportId);
            }}
          >
            {t('dialog.feedback.copy')}
          </Button>
        )}
        {savedReportPath && (
          <Button
            tone="default"
            icon={<FolderOpen size={14} />}
            onClick={() => {
              void feedbackService.revealReport(savedReportPath);
            }}
          >
            {t('dialog.feedback.reveal')}
          </Button>
        )}
        {savedReportPath && (
          <Button disabled={delivering} onClick={() => goToStep('review')}>
            {t('dialog.onboarding.review_and_send_button')}
          </Button>
        )}
        <Button tone="primary" disabled={delivering} onClick={onDone} data-testid="onboarding-done-btn">
          {t('dialog.feedback.done')}
        </Button>
      </div>
    </div>
  );
}
