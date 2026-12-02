import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';

const DONE_MARK = '✓';
const TODO_MARK = '○';
const FRAME_STEP_TEST_ID = 'galvo-check-frame';
const STOP_STEP_TEST_ID = 'galvo-check-stop';

/**
 * The first-use checks for the connected galvo board: what is done, what is
 * still needed before Start unlocks, and whether the power limit applies.
 * Renders nothing unless a galvo board is connected and a check is open.
 */
export function GalvoFirstUseChecks() {
  const { t } = useTranslation();
  const status = useMachineStore((state) => state.galvoFirstUseStatus);
  const sessionState = useMachineStore((state) => state.sessionState);
  const jobState = useMachineStore((state) => state.jobProgress?.state ?? null);
  const refresh = useMachineStore((state) => state.refreshGalvoFirstUseStatus);

  // A frame that ends, a Stop, a finished mark, a connect or a disconnect can
  // each change the checks. All of them change one of these two values.
  useEffect(() => {
    void refresh();
  }, [refresh, sessionState, jobState]);

  if (!status?.board_connected) return null;
  if (status.dry_run_complete && status.power_cap_percent === null) return null;

  const step = (done: boolean, label: string, testId: string) => (
    <li className="flex items-start gap-2" data-testid={testId} data-done={done}>
      <span aria-hidden="true">{done ? DONE_MARK : TODO_MARK}</span>
      <span>
        {label}
        <span className="sr-only">
          {' '}
          {done ? t('galvo_checks.step_done') : t('galvo_checks.step_todo')}
        </span>
      </span>
    </li>
  );

  return (
    <div
      role="status"
      data-testid="galvo-first-use-checks"
      className="space-y-1 rounded border border-bb-warning-border bg-bb-warning-bg px-3 py-2 text-xs text-bb-warning-fg"
    >
      <div className="font-semibold">{t('galvo_checks.title')}</div>
      {!status.dry_run_complete && (
        <>
          <ul className="space-y-1">
            {step(
              status.pointer_frame_completed,
              t('galvo_checks.frame_step'),
              FRAME_STEP_TEST_ID,
            )}
            {step(
              status.stop_pressed_during_frame,
              t('galvo_checks.stop_step'),
              STOP_STEP_TEST_ID,
            )}
          </ul>
          <p>{t('galvo_checks.start_locked')}</p>
        </>
      )}
      {status.power_cap_percent !== null && (
        <p data-testid="galvo-check-power-cap">
          {t('galvo_checks.power_capped', { percent: status.power_cap_percent })}
        </p>
      )}
    </div>
  );
}
