import { useTranslation } from 'react-i18next';
import { remoteJobActive, useRemoteHostStore } from '../../stores/remoteHostStore';
import { useMachineStore } from '../../stores/machineStore';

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
    <label className="flex flex-col gap-1 text-xs text-bb-text-muted">
      {t('remote_host.mode')}
      <select
        className="rounded border border-bb-border bg-bb-bg px-2 py-1.5 text-bb-text"
        value={enabled ? 'remote' : 'local'}
        disabled={locked}
        onChange={(event) => {
          if (locked) return;
          useRemoteHostStore.setState({ enabled: event.target.value === 'remote' });
        }}
      >
        <option value="local">{t('remote_host.local')}</option>
        <option value="remote">{t('remote_host.remote')}</option>
      </select>
      {hostJobHoldsMode && (
        <span className="text-bb-warning-fg" role="status">
          {t('remote_host.switch_blocked')}
        </span>
      )}
    </label>
  );
}
