import { useTranslation } from 'react-i18next';
import { localizeBackendMessage } from '../../i18n/errors';
import type { JobProgress, MachineStatus } from '../../types/machine';

/** Pn is a current input snapshot. Do not infer the cause of an earlier alarm. */
export function ControllerInputs({ status }: { status: MachineStatus | null }) {
  const { t } = useTranslation();
  const alarm = status?.run_state === 'alarm' ? status.run_substate : undefined;
  if (!status?.pin_states && alarm === undefined) return null;
  const inputs = [...new Set(status?.pin_states)];
  const axes = inputs.filter((pin) => 'XYZ'.includes(pin)).join(', ');
  const inputNames: Record<string, string> = {
    D: t('panels.machine.status.run_state.door'),
    H: t('panels.machine.status.run_state.hold'),
    P: t('panels.machine.status.input_probe'),
    R: t('panels.machine.status.input_reset'),
    S: t('panels.machine.status.input_cycle_start'),
  };
  const other = inputs.filter((pin) => !'XYZ'.includes(pin))
    .map((pin) => inputNames[pin] ? `${pin} · ${inputNames[pin]}` : pin)
    .join(', ');
  const labels = [
    alarm !== undefined && localizeBackendMessage(`GRBL alarm ${alarm}`),
    axes && t('panels.machine.status.active_limits', { axes }),
    other && t('panels.machine.status.active_inputs', { pins: other }),
  ];
  return <span role="status" className="break-words text-label font-medium">{labels.filter(Boolean).join(' · ')}</span>;
}

export function GrblPauseNotice({ pause }: { pause: JobProgress['grbl_pause'] }) {
  const { t } = useTranslation();
  if (!pause) return null;
  return (
    <span role="status" className="text-label text-bb-warning-fg">
      {pause === 'waiting' ? t('errors.grbl_resume_blocked') : t(`panels.machine.status.pause_${pause}`)}
    </span>
  );
}
