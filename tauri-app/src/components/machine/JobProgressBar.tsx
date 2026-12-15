import { localizeBackendMessage } from '../../i18n/errors';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';
import { depthPassText } from '../../utils/depthPass';
import { jobPartText } from '../../utils/partText';
import { JOB_STATE_FILL_CLASSES, JOB_STATE_TEXT_CLASSES } from './stateColors';

function formatTime(secs: number): string {
  if (secs <= 0) return '0:00';

  const totalSeconds = Math.round(secs);

  if (totalSeconds < 3600) {
    const minutes = Math.floor(totalSeconds / 60);
    const seconds = totalSeconds % 60;
    return `${minutes}:${seconds.toString().padStart(2, '0')}`;
  }

  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  return `${hours}:${minutes.toString().padStart(2, '0')}:${seconds.toString().padStart(2, '0')}`;
}

/**
 * Progress of the current job: a large percentage with the times, then a thin
 * bar in the state's colour. The line count sits in the Laser panel's state row.
 */
export function JobProgressBar() {
  const { t, i18n } = useTranslation();
  const jobProgress = useMachineStore((s) => s.jobProgress);

  if (!jobProgress) return null;

  const progressPercent = jobProgress.total_lines > 0
    ? (jobProgress.acknowledged_lines / jobProgress.total_lines) * 100
    : 0;
  // Rounded down so the readout never says 100% before the last line is done.
  const shownPercent = Math.max(0, Math.min(100, Math.floor(progressPercent)));
  const percentText = new Intl.NumberFormat(i18n.resolvedLanguage, {
    style: 'percent',
    maximumFractionDigits: 0,
  }).format(shownPercent / 100);

  const stateClass = JOB_STATE_TEXT_CLASSES[jobProgress.state] ?? 'text-bb-text-muted';
  const fillClass = JOB_STATE_FILL_CLASSES[jobProgress.state] ?? 'bg-bb-text-dim';
  const isFinishing = jobProgress.state === 'running' && progressPercent >= 99.9;

  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
        <span className="flex items-baseline gap-2">
          <strong className="text-readout font-medium tracking-[-0.02em] text-bb-text tabular-nums">
            {percentText}
          </strong>
          <span className={`text-hint font-medium ${stateClass}`}>
            {t(`panels.machine.job_progress.state.${jobProgress.state}`)}
          </span>
        </span>
        <span className="flex flex-wrap gap-x-2 text-label text-bb-text-soft tabular-nums">
          <span>{t('panels.machine.job_progress.elapsed', { time: formatTime(jobProgress.elapsed_secs) })}</span>
          <span>
            {t('panels.machine.job_progress.remaining', {
              time: formatTime(jobProgress.estimated_remaining_secs),
            })}
          </span>
        </span>
      </div>

      <div
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={shownPercent}
        aria-valuetext={percentText}
        className="h-[5px] overflow-hidden rounded-[3px] bg-bb-track shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]"
      >
        <div
          data-testid="job-progress-fill"
          className={`h-full rounded-[3px] transition-[width] ${fillClass}`}
          style={{ width: `${progressPercent}%` }}
        />
      </div>

      {jobProgress.part && (
        <div className="text-hint text-bb-text-muted" data-testid="job-part">
          {jobPartText(t, jobProgress.part)}
        </div>
      )}

      {jobProgress.depth_pass && (
        <div className="text-hint text-bb-text-muted">
          {depthPassText(t, jobProgress.depth_pass)}
        </div>
      )}

      {jobProgress.state === 'ready_to_run' && (
        <div className="text-hint text-bb-text-muted">
          {t('panels.machine.job_progress.physical_start')}
        </div>
      )}

      {isFinishing && (
        <div className="text-hint text-bb-text-muted">
          {t('panels.machine.job_progress.finishing')}
        </div>
      )}

      {jobProgress.state === 'failed' && jobProgress.error_message && (
        <div className="text-hint text-bb-error-fg">
          {localizeBackendMessage(jobProgress.error_message)}
        </div>
      )}
    </div>
  );
}
