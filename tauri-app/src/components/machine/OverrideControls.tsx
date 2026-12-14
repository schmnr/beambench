import { useTranslation } from 'react-i18next';
import type { OverrideAction } from '../../types/machine';
import { useMachineStore } from '../../stores/machineStore';
import { machineService } from '../../services/machineService';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import { Button } from '../shared/Button';
import { Section } from '../shared/Panel';
import { Tooltip } from '../shared/Tooltip';

const DECREASE_STEPS: { action: OverrideAction; label: string }[] = [
  { action: 'decrease_10', label: '-10%' },
  { action: 'decrease_1', label: '-1%' },
];
const INCREASE_STEPS: { action: OverrideAction; label: string }[] = [
  { action: 'increase_1', label: '+1%' },
  { action: 'increase_10', label: '+10%' },
];
const RESET_ACTION: OverrideAction = 'reset';

/** 24px buttons with no side padding, so five fit beside the row label at panel width. */
const STEP_BUTTON_CLASS = '!h-6 w-full !px-0';

function OverrideRow({
  label,
  percent,
  resetLabel,
  onAction,
}: {
  label: string;
  percent: number;
  resetLabel: string;
  onAction: (action: OverrideAction) => void;
}) {
  return (
    <div
      role="group"
      aria-label={label}
      className="grid grid-cols-[minmax(44px,max-content)_repeat(5,minmax(0,1fr))] items-center gap-1"
    >
      <span className="pr-1 text-bb-text-soft">{label}</span>
      {DECREASE_STEPS.map((step) => (
        <Button key={step.action} className={STEP_BUTTON_CLASS} onClick={() => onAction(step.action)}>
          {step.label}
        </Button>
      ))}
      <Tooltip label={resetLabel}>
        <Button
          tone="tint"
          className={`${STEP_BUTTON_CLASS} tabular-nums`}
          aria-label={`${percent}% ${resetLabel}`}
          onClick={() => onAction(RESET_ACTION)}
        >
          {percent}%
        </Button>
      </Tooltip>
      {INCREASE_STEPS.map((step) => (
        <Button key={step.action} className={STEP_BUTTON_CLASS} onClick={() => onAction(step.action)}>
          {step.label}
        </Button>
      ))}
    </div>
  );
}

export function OverrideControls() {
  const { t } = useTranslation();
  const machineStatus = useMachineStore((s) => s.machineStatus);
  const feedPercent = machineStatus?.feed_override ?? 100;
  const spindlePercent = machineStatus?.spindle_override ?? 100;

  const handleFeed = async (action: OverrideAction) => {
    try {
      await machineService.setFeedOverride(action);
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    }
  };

  const handleSpindle = async (action: OverrideAction) => {
    try {
      await machineService.setSpindleOverride(action);
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    }
  };

  const handleResetAll = async () => {
    try {
      await machineService.resetAllOverrides();
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    }
  };

  const resetLabel = t('panels.machine.overrides.reset_to_100');

  return (
    <Section
      title={t('panels.machine.overrides.title')}
      actions={
        <Button tone="quiet" className="-my-1" onClick={() => void handleResetAll()}>
          {t('panels.machine.overrides.reset_all')}
        </Button>
      }
    >
      <OverrideRow
        label={t('panels.machine.overrides.feed')}
        percent={feedPercent}
        resetLabel={resetLabel}
        onAction={(action) => void handleFeed(action)}
      />
      <OverrideRow
        label={t('panels.machine.overrides.power')}
        percent={spindlePercent}
        resetLabel={resetLabel}
        onAction={(action) => void handleSpindle(action)}
      />
    </Section>
  );
}
