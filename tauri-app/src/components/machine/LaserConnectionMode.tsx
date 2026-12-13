import { useTranslation } from 'react-i18next';
import { remoteJobActive, useRemoteHostStore } from '../../stores/remoteHostStore';
import { useMachineStore } from '../../stores/machineStore';
import { Select } from '../shared/Select';

const LOCAL_MODE = 'local';
const REMOTE_MODE = 'remote';

export function LaserConnectionMode() {
  const { t } = useTranslation();
  const enabled = useRemoteHostStore((s) => s.enabled);
  const busy = useRemoteHostStore((s) => s.busy);
  const snapshot = useRemoteHostStore((s) => s.snapshot);
  const localSession = useMachineStore((s) => s.sessionState);
  // Leaving remote mode sends Stop to this computer instead of the host. The
  // last known host state decides, so a lost link mid-job keeps the hold.
  const hostJobHoldsMode = enabled && remoteJobActive(snapshot);
  const locked = busy || hostJobHoldsMode || (!enabled && localSession !== 'disconnected');
  return (
    <div className="flex flex-col gap-1">
      <Select
        label={t('remote_host.mode')}
        value={enabled ? REMOTE_MODE : LOCAL_MODE}
        options={[
          { value: LOCAL_MODE, label: t('remote_host.local') },
          { value: REMOTE_MODE, label: t('remote_host.remote') },
        ]}
        disabled={locked}
        onChange={(value) => {
          if (locked) return;
          useRemoteHostStore.setState({ enabled: value === REMOTE_MODE });
        }}
      />
      {hostJobHoldsMode && (
        <span className="text-hint text-bb-warning-fg" role="status">
          {t('remote_host.switch_blocked')}
        </span>
      )}
    </div>
  );
}
