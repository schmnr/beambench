import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { Crosshair, RotateCcw } from '../../icons';
import { usePrintAndCutStore } from '../../stores/printAndCutStore';
import { useProjectStore } from '../../stores/projectStore';
import { useMachineStore } from '../../stores/machineStore';
import { Button } from '../shared/Button';
import { MACHINE_STATE_BANNER_TONE_CLASS } from './MachineStateBanner';

interface PrintAndCutBannerProps {
  disabled?: boolean;
}

/**
 * Persistent status pill mounted in the Laser panel whenever 2-point Print & Cut
 * registration is active, with a 1-click Reset control so operators never run
 * an unrelated job under a stale alignment transform.
 */
export function PrintAndCutBanner({ disabled = false }: PrintAndCutBannerProps) {
  const { t } = useTranslation();
  const state = usePrintAndCutStore((s) => s.state);
  const loading = usePrintAndCutStore((s) => s.loading);
  const fetchState = usePrintAndCutStore((s) => s.fetchState);
  const clear = usePrintAndCutStore((s) => s.clear);
  const projectId = useProjectStore((s) => s.project?.metadata.project_id ?? null);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);

  useEffect(() => {
    void fetchState();
  }, [fetchState, projectId, activeProfileId]);

  if (!state?.active || !state.alignment) {
    return null;
  }

  const rotation = state.alignment.rotation_deg.toFixed(2);
  const scale = (state.alignment.scale * 100).toFixed(2);

  return (
    <div
      role="status"
      data-testid="print-and-cut-active-banner"
      className={`flex items-center justify-between gap-2 rounded-bb-card px-2.5 py-2 ${MACHINE_STATE_BANNER_TONE_CLASS.paused}`}
    >
      <div className="flex min-w-0 items-center gap-2">
        <Crosshair size={15} className="shrink-0" aria-hidden />
        <div className="min-w-0">
          <div className="truncate text-label font-semibold">
            {t('panels.machine.laser.print_and_cut_active')}
          </div>
          <div className="truncate text-hint tabular-nums opacity-90">
            {t('panels.machine.laser.print_and_cut_summary', { rotation, scale })}
          </div>
        </div>
      </div>
      <Button
        data-testid="print-and-cut-banner-reset"
        tone="default"
        disabled={disabled || loading}
        icon={<RotateCcw size={13} aria-hidden />}
        onClick={() => {
          void clear().catch(() => undefined);
        }}
      >
        {t('panels.machine.laser.print_and_cut_reset')}
      </Button>
    </div>
  );
}
