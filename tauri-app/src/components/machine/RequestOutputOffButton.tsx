import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { wrapBackendError } from '../../i18n/errors';
import { invoke } from '../../services/invoke';
import { useNotificationStore } from '../../stores/notificationStore';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { Button } from '../shared/Button';

export function RequestOutputOffButton() {
  const { t } = useTranslation();
  const remote = useRemoteHostStore(s => s.enabled);
  const [pending, setPending] = useState(false);
  if (remote) return null;

  async function requestOff() {
    if (pending || useRemoteHostStore.getState().enabled) return;
    setPending(true);
    try {
      await invoke('request_output_off');
      // Only live status clears the warning. Never retry the previous move.
      useNotificationStore.getState().push(t('panels.diagnostics.off_requested'), 'info');
    } catch (error) {
      useNotificationStore.getState().push(wrapBackendError(String(error)), 'warning');
    } finally {
      setPending(false);
    }
  }

  return (
    <Button disabled={pending} onClick={() => void requestOff()}>
      {t('panels.diagnostics.request_off')}
    </Button>
  );
}
