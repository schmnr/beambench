import { useTranslation } from 'react-i18next';
import { useOnboardingStore, type ReportProblem } from '../../../stores/onboardingStore';
import { Select } from '../../shared/Select';

export function ReportQuestion({
  readOnly,
  disabled,
  onChange,
}: {
  readOnly?: boolean;
  disabled?: boolean;
  onChange?: () => void;
}) {
  const { t } = useTranslation();
  const problem = useOnboardingStore((s) => s.problem);
  const labels: Record<ReportProblem, string> = {
    '': t('dialog.onboarding.motion_unknown'),
    preset: t('panels.machine.preset.laser_not_listed'),
    not_found: t('dialog.onboarding.not_found'),
    connection: t('dialog.onboarding.evidence.failed'),
    disconnect: t('dialog.onboarding.evidence.area_disconnected'),
    other: t('dialog.onboarding.evidence.other'),
  };
  if (readOnly) return <p>{labels[problem]}</p>;
  return (
    <Select
      label={t('dialog.onboarding.problem')}
      value={problem}
      disabled={disabled}
      options={Object.entries(labels).map(([value, label]) => ({ value, label }))}
      onChange={(value) => {
        useOnboardingStore.setState({ problem: value as ReportProblem });
        onChange?.();
      }}
    />
  );
}
