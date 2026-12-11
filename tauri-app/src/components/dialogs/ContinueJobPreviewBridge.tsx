import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { buildTimeline, DEFAULT_RAPID_SPEED_MM_MIN, timeAtSequence } from '../../canvas/previewTimeline';
import { useJobRecoveryStore } from '../../stores/jobRecoveryStore';
import { useMachineStore } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import type { Layer } from '../../types/project';
import { PreviewWindow } from './PreviewWindow';

const EMPTY_LAYERS: Layer[] = [];

/**
 * Shows the frozen preview of a stopped job so the user can pick the restart
 * point. Closing it backs out of the choice; the stopped job stays saved.
 */
export function ContinueJobPreviewBridge() {
  const { t } = useTranslation();
  const phase = useJobRecoveryStore((s) => s.phase);
  const plan = useJobRecoveryStore((s) => s.plan);
  const selected = useJobRecoveryStore((s) => s.selected);
  const projectName = useJobRecoveryStore((s) => s.summary?.project_name ?? null);
  const select = useJobRecoveryStore((s) => s.select);
  const startHere = useJobRecoveryStore((s) => s.startHere);
  const frameRemaining = useJobRecoveryStore((s) => s.frameRemaining);
  // A frame is a job: Start is unavailable while it runs, as in Laser Control.
  const jobActive = useMachineStore((s) => {
    const state = s.jobProgress?.state;
    return state === 'preparing' || state === 'ready_to_run' || state === 'running' || state === 'paused';
  });
  const cancelChoosing = useJobRecoveryStore((s) => s.cancelChoosing);
  const layers = useProjectStore((s) => s.project?.layers) ?? EMPTY_LAYERS;
  const workspace = useProjectStore((s) => s.project?.workspace) ?? null;

  const restartTimes = useMemo(() => {
    if (!plan) return [];
    const timeline = buildTimeline(plan.preview, [], DEFAULT_RAPID_SPEED_MM_MIN, false);
    return plan.restart_points.map((point) => timeAtSequence(timeline, point.sequence, point.fraction));
  }, [plan]);

  if (!plan || (phase !== 'choosing' && phase !== 'starting')) return null;

  return (
    <PreviewWindow
      title={projectName ?? t('dialog.preview.title')}
      data={plan.preview}
      previewState="current"
      layers={layers}
      workspace={workspace}
      // Once Start Here is sent the job is starting; closing then would drop its result.
      onClose={() => { if (phase === 'choosing') cancelChoosing(); }}
      continueMode={{
        restartTimes,
        selected,
        onSelect: select,
        onStartHere: () => { void startHere(); },
        onFrame: () => { void frameRemaining(); },
        starting: phase === 'starting' || jobActive,
      }}
    />
  );
}
